// NGT behind the C interface of bakeoff.h. C++ adapter over NGT's C++ API at the release in PIN (Apache-2.0); the source is fetched by
// fetch.sh and built by build-deps.sh, never copied here.
//
// Index: an ANNG graph with NGT's vantage-point tree for the start nodes (NGT::Index, GraphAndTree, in memory). QG is not used: it is a conversion of a
// finished graph and has no add or delete. QBG is not used: its remove searches for the blob and rewrites it, and it needs BLAS and LAPACK; not tried.
// params: {"object":"f16" (default)|"qsuint8"|"f32", "edges":16, "epsilon_build":0.1, "search_edges":0}.
//   object  how a row is stored. "qsuint8": NGT's scalar 8-bit integers, one scale and offset, fixed from the rows of bk_build. There is no exact copy.
//   edges   edgeSizeForCreation: each new row links to its `edges` nearest and they link back, so the mean degree is about 2 * edges (16 gives the 32 links
//           of the other libraries; ANNG has no maximum degree and no build beam, the build effort is epsilon_build).
// Adds: the row is put in the object repository and inserted into graph and tree on its own (the same call createIndex makes; createIndex itself would
// scan every row). Deletes: NGT::Index::remove unlinks the node, reconnects its neighbours and frees the object; NGT reuses the number for a later row,
// so the adapter keeps the maps between ids and NGT numbers. Updates: no call here; the driver removes and adds.
// Threads: the driver calls from one thread; only the bulk build (createIndex) uses `threads` threads.
// Cosine: NGT's "normalized cosine" (it normalizes itself; distance 1 - cosine similarity). L2: NGT returns the root, the adapter squares it.
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <fstream>
#include <map>
#include <memory>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include <sys/stat.h>
#include <unistd.h>

#include "NGT/Index.h"

#include "../../include/bakeoff.h"
#include "../common/cpu.h"

#ifndef NGT_TAG
#define NGT_TAG "unknown"
#endif
#ifndef NGT_COMMIT
#define NGT_COMMIT "unknown"
#endif

namespace {

thread_local std::string tls_error;

struct Params {
  std::string object = "f16";
  size_t edges = 16;
  size_t search_edges = 0;  // edgeSizeForSearch: links of a node that a search follows; 0, the C++ default: all
  double epsilon_build = 0.1;
};

// ---- a parser for a flat JSON object (numbers, strings, booleans, null; nested values skipped); the value is kept as text
struct Json {
  const char* p;
  const char* end;
  void ws() { while (p < end && (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r')) ++p; }
  bool str(std::string* out) {
    if (p >= end || *p != '"') return false;
    ++p;
    while (p < end && *p != '"') {
      if (*p == '\\') ++p;
      if (p < end && out) out->push_back(*p);
      ++p;
    }
    if (p >= end) return false;
    ++p;
    return true;
  }
  bool skip_value(int depth = 0) {
    ws();
    if (p >= end || depth > 16) return false;
    if (*p == '"') return str(nullptr);
    if (*p == '{' || *p == '[') {
      char close = *p == '{' ? '}' : ']';
      ++p;
      ws();
      if (p < end && *p == close) { ++p; return true; }
      for (;;) {
        ws();
        if (close == '}') { if (!str(nullptr)) return false; ws(); if (p >= end || *p != ':') return false; ++p; }
        if (!skip_value(depth + 1)) return false;
        ws();
        if (p < end && *p == ',') { ++p; continue; }
        if (p < end && *p == close) { ++p; return true; }
        return false;
      }
    }
    for (const char* lit : {"true", "false", "null"}) {
      size_t n = std::strlen(lit);
      if ((size_t)(end - p) >= n && std::strncmp(p, lit, n) == 0) { p += n; return true; }
    }
    const char* s = p;
    if (p < end && *p == '-') ++p;
    if (p >= end || !std::isdigit((unsigned char)*p)) return false;
    if (*p == '0') ++p; else while (p < end && std::isdigit((unsigned char)*p)) ++p;
    if (p < end && *p == '.') {
      ++p;
      if (p >= end || !std::isdigit((unsigned char)*p)) return false;
      while (p < end && std::isdigit((unsigned char)*p)) ++p;
    }
    if (p < end && (*p == 'e' || *p == 'E')) {
      ++p;
      if (p < end && (*p == '+' || *p == '-')) ++p;
      if (p >= end || !std::isdigit((unsigned char)*p)) return false;
      while (p < end && std::isdigit((unsigned char)*p)) ++p;
    }
    return p > s;
  }
  bool parse(std::map<std::string, std::string>* kv) {
    ws();
    if (p >= end || *p != '{') return false;
    ++p;
    ws();
    if (p < end && *p == '}') { ++p; ws(); return p == end; }
    for (;;) {
      std::string key;
      ws();
      if (!str(&key)) return false;
      ws();
      if (p >= end || *p != ':') return false;
      ++p;
      ws();
      const char* vs = p;
      std::string sval;
      if (p < end && *p == '"') { const char* q = p; if (!str(&sval)) return false; (void)q; }
      else { if (!skip_value()) return false; sval.assign(vs, p); }
      (*kv)[key] = sval;
      ws();
      if (p < end && *p == ',') { ++p; continue; }
      if (p < end && *p == '}') { ++p; ws(); return p == end; }
      return false;
    }
  }
};

bool num(const std::map<std::string, std::string>& kv, const char* key, double lo, double hi, double* out, bool* bad) {
  auto it = kv.find(key);
  if (it == kv.end()) return false;
  char* e = nullptr;
  double v = std::strtod(it->second.c_str(), &e);
  if (!e || *e || it->second.empty() || !(v >= lo && v <= hi)) { *bad = true; return false; }
  *out = v;
  return true;
}

bool parse_params(const char* json, Params* prm) {
  std::map<std::string, std::string> kv;
  if (json && *json) {
    Json j{json, json + std::strlen(json)};
    if (!j.parse(&kv)) return false;
  }
  bool bad = false;
  double v;
  if (num(kv, "edges", 4, 200, &v, &bad)) prm->edges = (size_t)v;
  if (num(kv, "search_edges", 0, 1000, &v, &bad)) prm->search_edges = (size_t)v;
  if (num(kv, "epsilon_build", 0, 1, &v, &bad)) prm->epsilon_build = v;
  auto it = kv.find("object");
  if (it != kv.end()) {
    if (it->second == "qsuint8" || it->second == "f16" || it->second == "f32") prm->object = it->second;
    else bad = true;
  }
  return !bad;
}

}  // namespace

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  bool cosine = false;
  uint32_t threads = 1;
  Params prm;
  std::unique_ptr<NGT::Index> index;
  std::unordered_map<uint64_t, NGT::ObjectID> oid_of;
  std::vector<uint64_t> id_of;  // by NGT number (from 1)
  bool built = false;
  std::vector<float> scratch;
  std::string err;
};

namespace {

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) h->err = msg; else tls_error = msg;
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                        \
  }                                                                                         \
  catch (std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("ngt: ") + e.what()); } \
  catch (...) { return fail(h, BK_E_INTERNAL, "ngt: unknown exception"); }

bool finite_vec(const float* v, uint32_t dim) {
  for (uint32_t i = 0; i < dim; ++i) if (!std::isfinite(v[i])) return false;
  return true;
}

bool has_length(const float* v, uint32_t dim) {
  double s = 0;
  for (uint32_t i = 0; i < dim; ++i) s += (double)v[i] * v[i];
  return s > 0 && std::isfinite(s);
}

void map_id(bk_index* h, uint64_t id, NGT::ObjectID oid) {
  if (h->id_of.size() <= oid) h->id_of.resize(std::max<size_t>(oid + 1, h->id_of.size() * 3 / 2), UINT64_MAX);
  h->id_of[oid] = id;
  h->oid_of[id] = oid;
}

int make(uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out, const char* load_path) {
  if (!out) return fail(nullptr, BK_E_ARG, "out is NULL");
  *out = nullptr;
  if (dim == 0 || dim > 65536) return fail(nullptr, BK_E_ARG, "dim must be 1..65536");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  auto h = std::make_unique<bk_index>();
  h->dim = dim; h->metric = metric; h->cosine = metric == BK_METRIC_COSINE; h->threads = threads;
  if (!parse_params(params, &h->prm)) return fail(nullptr, BK_E_ARG, "params: broken JSON or a value out of range");
  h->scratch.resize(dim);
  if (load_path) {
    std::ifstream meta(std::string(load_path) + "/meta.txt");
    std::string tag, object;
    uint32_t sdim = 0;
    int smetric = -1;
    size_t n = 0;
    if (!(meta >> tag >> sdim >> smetric >> object >> n) || tag != "bk-ngt-1") return fail(nullptr, BK_E_IO, "no saved ngt index at this path");
    if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
    h->prm.object = object;
    h->index = std::make_unique<NGT::Index>(std::string(load_path) + "/ngt");
    for (size_t i = 0; i < n; ++i) {
      uint64_t id;
      NGT::ObjectID oid;
      if (!(meta >> id >> oid)) return fail(nullptr, BK_E_IO, "meta.txt is cut short");
      map_id(h.get(), id, oid);
    }
    h->built = true;
  } else {
    NGT::Property prop;
    prop.dimension = (int)dim;
    prop.threadPoolSize = (int)threads;
    prop.objectType = h->prm.object == "f32" ? NGT::ObjectSpace::ObjectType::Float
                      : h->prm.object == "f16" ? NGT::ObjectSpace::ObjectType::Float16 : NGT::ObjectSpace::ObjectType::Qsuint8;
    prop.distanceType = h->cosine ? NGT::ObjectSpace::DistanceTypeNormalizedCosine : NGT::ObjectSpace::DistanceTypeL2;
    prop.indexType = NGT::Index::Property::IndexType::GraphAndTree;
    prop.graphType = NGT::NeighborhoodGraph::GraphTypeANNG;
    prop.edgeSizeForCreation = (int16_t)h->prm.edges;
    prop.edgeSizeForSearch = (int16_t)h->prm.search_edges;
    prop.insertionRadiusCoefficient = (float)(1.0 + h->prm.epsilon_build);
    h->index = std::make_unique<NGT::Index>(prop);
  }
  h->index->disableLog();
  *out = h.release();
  return BK_OK;
}

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
  return "{\"name\":\"ngt\",\"version\":\"" NGT_TAG "\",\"commit\":\"" NGT_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[8,16,32],\"code_note\":\"ANNG; qsuint8 is scalar 8 bit with one scale\","
         "\"rerank\":\"none: the graph walk is on the stored form\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":false,\"native_delete\":true,"
         "\"delete_note\":\"the node is unlinked, its neighbours are reconnected and the object is freed at once; a later row reuses the number\","
         "\"filters\":true,\"add_before_build\":false,\"maintain\":false,\"maintain_concurrent\":false,\"persist\":true,"
         "\"effort_name\":\"search exploration coefficient (1 + epsilon)\",\"effort_grid\":[1.0,1.02,1.05,1.08,1.1,1.15,1.2,1.3,1.5,1.75,2.0,2.5,3.0,4.0,5.0,6.0,8.0,10.0,14.0,20.0],\"effort_auto\":false,\"abi\":1," BK_CPU_FEATURES_JSON "}";
}

int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  return make(dim, metric, params_json, threads, out, nullptr);
  GUARD_END(nullptr)
}

int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  if (!path) return fail(nullptr, BK_E_ARG, "path is NULL");
  try {
    return make(dim, metric, params_json, threads, out, path);
  } catch (std::exception& e) {
    return fail(nullptr, BK_E_IO, std::string("ngt load: ") + e.what());
  } catch (...) {
    return fail(nullptr, BK_E_IO, "ngt load failed");
  }
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (n && (!ids || !vectors)) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  if (h->built) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  if (n == 0) return BK_OK;
  {
    std::unordered_set<uint64_t> seen;
    seen.reserve(n * 2);
    for (uint64_t i = 0; i < n; ++i) {
      if (ids[i] >= (1ULL << 63)) return fail(h, BK_E_ARG, "id must be below 2^63");
      if (!seen.insert(ids[i]).second) return fail(h, BK_E_ARG, "duplicate id in bk_build");
    }
  }
  for (uint64_t i = 0; i < n; ++i) {
    const float* v = vectors + i * h->dim;
    if (!finite_vec(v, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
    if (h->cosine && !has_length(v, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");
  }
  // append puts the rows in the repository (numbers 1..n in order) and, for qsuint8, takes the scale and offset from them; createIndex builds the graph
  h->index->append(vectors, (size_t)n);
  h->index->createIndex(h->threads);
  h->oid_of.reserve(n * 2);
  for (uint64_t i = 0; i < n; ++i) map_id(h, ids[i], (NGT::ObjectID)(i + 1));
  h->built = true;
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (id >= (1ULL << 63)) return fail(h, BK_E_ARG, "id must be below 2^63");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (h->cosine && !has_length(vector, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");
  if (!h->built) return fail(h, BK_E_STATE, "the scale of the codes is set in bk_build: add before build is not supported");
  if (h->oid_of.count(id)) return fail(h, BK_E_EXISTS, "id is live");
  std::vector<float> v(vector, vector + h->dim);
  NGT::ObjectID oid = (NGT::ObjectID)h->index->insert(v);
  static_cast<NGT::GraphIndex&>(h->index->getIndex()).insert(oid);
  map_id(h, id, oid);
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t, const float*) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  return fail(h, BK_E_UNSUPPORTED, "no update: remove and add");
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  auto it = h->oid_of.find(id);
  if (it == h->oid_of.end()) return fail(h, BK_E_NOT_FOUND, "id is not live");
  h->index->remove(it->second);
  h->id_of[it->second] = UINT64_MAX;
  h->oid_of.erase(it);
  return BK_OK;
  GUARD_END(h)
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!query || !out_ids || !out_distances || !out_n) return fail(h, BK_E_ARG, "NULL argument");
  if (k == 0) return fail(h, BK_E_ARG, "k must be >= 1");
  if (!(effort > 0) || !std::isfinite(effort)) return fail(h, BK_E_ARG, "effort must be a positive number");
  if (!finite_vec(query, h->dim)) return fail(h, BK_E_ARG, "the query has a non-finite component");
  *out_n = 0;
  if (h->cosine && !has_length(query, h->dim)) return fail(h, BK_E_ARG, "a zero query under cosine");
  if (!h->built || h->oid_of.empty()) return BK_OK;
  std::vector<float> q(query, query + h->dim);
  NGT::SearchQuery sc(q);
  NGT::ObjectDistances results;
  sc.setResults(&results);
  sc.setSize(k);
  sc.setEpsilon((float)(effort - 1.0));
  h->index->search(sc);
  uint32_t n = 0;
  for (size_t i = 0; i < results.size() && n < k; ++i) {
    const auto oid = results[i].id;
    // a number that NGT returns but that holds no live row (never seen in the checks) is passed on as an impossible id, so that the driver sees it
    out_ids[n] = oid < h->id_of.size() ? h->id_of[oid] : UINT64_MAX;
    out_distances[n] = h->cosine ? results[i].distance : results[i].distance * results[i].distance;
    ++n;
  }
  *out_n = n;
  return BK_OK;
  GUARD_END(h)
}

int bk_maintain(bk_index* h, uint64_t, uint32_t* did_work) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (!did_work) return fail(h, BK_E_ARG, "did_work is NULL");
  *did_work = 0;
  return BK_OK;
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  const int bits = h->prm.object == "f32" ? 32 : h->prm.object == "f16" ? 16 : 8;
  std::string s = "{\"code_bits\":" + std::to_string(bits) + ",\"object\":\"" + h->prm.object + "\",\"elements\":" + std::to_string(h->oid_of.size()) +
                  ",\"edges\":" + std::to_string(h->prm.edges) + ",\"epsilon_build\":" + std::to_string(h->prm.epsilon_build) +
                  ",\"threads_build\":" + std::to_string(h->threads) + "}";
  if (needed) *needed = s.size() + 1;
  if (!buf || cap < s.size() + 1) return fail(h, BK_E_ARG, "stats buffer too small");
  std::memcpy(buf, s.c_str(), s.size() + 1);
  return BK_OK;
  GUARD_END(h)
}

int bk_save(bk_index* h, const char* path) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (!path) return fail(h, BK_E_ARG, "path is NULL");
  if (access(path, F_OK) == 0) return fail(h, BK_E_IO, "path exists already");
  if (!h->built) return fail(h, BK_E_STATE, "nothing to save before bk_build");
  try {
    if (mkdir(path, 0777) != 0) return fail(h, BK_E_IO, "cannot create the directory");
    h->index->saveIndex(std::string(path) + "/ngt");
    std::ofstream meta(std::string(path) + "/meta.txt");
    meta << "bk-ngt-1 " << h->dim << " " << h->metric << " " << h->prm.object << " " << h->oid_of.size() << "\n";
    for (const auto& kv : h->oid_of) meta << kv.first << " " << kv.second << "\n";
    meta.close();
    if (!meta) return fail(h, BK_E_IO, "cannot write meta.txt");
    return BK_OK;
  } catch (std::exception& e) {
    return fail(h, BK_E_IO, std::string("ngt save: ") + e.what());
  } catch (...) {
    return fail(h, BK_E_IO, "ngt save failed");
  }
}

const char* bk_last_error(bk_index* h) { return h ? h->err.c_str() : tls_error.c_str(); }

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
