// hnswlib behind the C interface of bakeoff.h (humemai/tiervec#752). Reference adapter, C++.
//
// Deletes: hnswlib marks a row deleted (markDelete) and leaves it in the graph for navigation; a later add with replace_deleted=true
// reuses the slot of one deleted row (the graph edges of the old row stay and are repaired by hnswlib's update step). Updates: addPoint on a live
// label is hnswlib's own update (the vector is replaced in place and the neighbours are re-linked), so native_update is true. A removed id that
// is added again before its slot is reused is unmarked and updated in place: hnswlib's replace path would otherwise leave two slots with one
// label and break its label table (checked in the conformance test "removed ids are never returned").
// Threads: no "search_beside_write". The library's README says of add_items "Thread-safe with other `add_items` calls, but not with
// `knn_query`", so `bakeoff beside` holds its lock around the calls.
// Filtered search: hnswlib's own filter, a `BaseFilterFunctor` passed to `searchKnn` (hnswlib/hnswlib.h); the adapter keeps the tag of each
// label for it.
// Cosine: hnswlib has no cosine space; the adapter stores unit vectors and uses the inner-product space (distance 1 - dot).
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <memory>
#include <string>
#include <thread>
#include <unordered_set>
#include <vector>

#include <sys/stat.h>
#include <unistd.h>

#include <fstream>
#include <sstream>

#include "../../include/bakeoff.h"
#include "../common/cpu.h"
#include "../common/tags.h"
#include "hnswlib/hnswlib.h"

#ifndef HNSWLIB_COMMIT
#define HNSWLIB_COMMIT "unknown"
#endif

namespace {

thread_local std::string tls_error;

struct Params {
  size_t M = 16, ef_construction = 200, capacity = 1024, seed = 100;
};

// ---- a parser for a flat JSON object of numbers, strings, booleans and null (nested values are skipped); returns false on anything malformed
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
    // a JSON number: -? int frac? exp?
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
  // reads {"key": number, ...}: fills `num` for the keys it knows and ignores the rest
  bool parse(Params* out) {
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
      if (!skip_value()) return false;
      std::string raw(vs, p);
      double v;
      char* e = nullptr;
      v = std::strtod(raw.c_str(), &e);
      bool is_num = e && *e == 0 && !raw.empty();
      bool known = key == "M" || key == "ef_construction" || key == "capacity_hint" || key == "random_seed";
      if (known) {
        // a known key needs a finite number in [0, 2^53]; casting anything larger to size_t would be undefined
        if (!is_num || !(v >= 0 && v <= 9007199254740992.0)) return false;
        if (key == "M") out->M = (size_t)v;
        else if (key == "ef_construction") out->ef_construction = (size_t)v;
        else if (key == "capacity_hint") out->capacity = (size_t)v;
        else out->seed = (size_t)v;
      }
      ws();
      if (p < end && *p == ',') { ++p; continue; }
      if (p < end && *p == '}') { ++p; ws(); return p == end; }
      return false;
    }
  }
};

}  // namespace

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  bool cosine = false;
  uint32_t threads = 1;
  Params prm;
  std::unique_ptr<hnswlib::SpaceInterface<float>> space;
  std::unique_ptr<hnswlib::HierarchicalNSW<float>> hnsw;
  bool touched = false;  // a row was added: build is then BK_E_STATE
  std::string err;
  std::vector<float> scratch;  // normalized copy for cosine
  bk_common::Tags tags;        // for the filtered search
};

namespace {

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) h->err = msg; else tls_error = msg;
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                  \
  }                                                                                   \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("hnswlib: ") + e.what()); } \
  catch (...) { return fail(h, BK_E_INTERNAL, "hnswlib: unknown exception"); }

bool finite_vec(const float* v, uint32_t dim) {
  for (uint32_t i = 0; i < dim; ++i) if (!std::isfinite(v[i])) return false;
  return true;
}

bool has_length(const float* v, uint32_t dim) {
  double s = 0;
  for (uint32_t i = 0; i < dim; ++i) s += (double)v[i] * v[i];
  return s > 0 && std::isfinite(s);
}

// the vector as stored: unit length for cosine. Returns false for a zero vector.
bool prepare(bk_index* h, const float* v, float* out) {
  if (!h->cosine) { std::memcpy(out, v, sizeof(float) * h->dim); return true; }
  double s = 0;
  for (uint32_t i = 0; i < h->dim; ++i) s += (double)v[i] * v[i];
  if (!(s > 0) || !std::isfinite(s)) return false;
  double inv = 1.0 / std::sqrt(s);  // double: 1/1e-40 does not fit a float
  for (uint32_t i = 0; i < h->dim; ++i) out[i] = (float)(v[i] * inv);
  return true;
}

bool is_live(bk_index* h, uint64_t id) {
  auto it = h->hnsw->label_lookup_.find(id);
  return it != h->hnsw->label_lookup_.end() && !h->hnsw->isMarkedDeleted(it->second);
}
bool in_table(bk_index* h, uint64_t id) { return h->hnsw->label_lookup_.count(id) != 0; }

int make(uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out, const char* load_path) {
  if (!out) return fail(nullptr, BK_E_ARG, "out is NULL");
  *out = nullptr;
  if (dim == 0 || dim > 65536) return fail(nullptr, BK_E_ARG, "dim must be 1..65536");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  auto h = std::make_unique<bk_index>();
  h->dim = dim; h->metric = metric; h->cosine = metric == BK_METRIC_COSINE; h->threads = threads;
  if (params && *params) {
    Json j{params, params + std::strlen(params)};
    if (!j.parse(&h->prm)) return fail(nullptr, BK_E_ARG, "params is not a JSON object of plain values");
  }
  if (h->prm.M < 2 || h->prm.M > 1000 || h->prm.ef_construction < 1) return fail(nullptr, BK_E_ARG, "M must be 2..1000 and ef_construction >= 1");
  if (h->cosine) h->space = std::make_unique<hnswlib::InnerProductSpace>(dim);
  else h->space = std::make_unique<hnswlib::L2Space>(dim);
  h->scratch.resize(dim);
  size_t cap = std::max<size_t>(h->prm.capacity, 16);
  if (load_path) {
    // the saved path is a directory with index.bin (hnswlib's file) and meta.txt (dimension and metric: hnswlib's file has neither, and a
    // wrong dimension would make its distance functions read past the stored vectors)
    std::ifstream meta(std::string(load_path) + "/meta.txt");
    std::string tag;
    uint32_t sdim = 0;
    int smetric = -1;
    if (!(meta >> tag >> sdim >> smetric) || tag != "bk-hnswlib-1") return fail(nullptr, BK_E_IO, "no saved hnswlib index at this path");
    if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
    // hnswlib throws on a missing or damaged file
    h->hnsw = std::make_unique<hnswlib::HierarchicalNSW<float>>(h->space.get(), std::string(load_path) + "/index.bin", false, cap, true);
    h->touched = true;
  } else {
    h->hnsw = std::make_unique<hnswlib::HierarchicalNSW<float>>(h->space.get(), cap, h->prm.M, h->prm.ef_construction, h->prm.seed, true);
  }
  *out = h.release();
  return BK_OK;
}

void grow_if_full(bk_index* h) {
  auto& g = *h->hnsw;
  if (g.cur_element_count >= g.max_elements_ && g.deleted_elements.empty()) g.resizeIndex(g.max_elements_ + g.max_elements_ / 2 + 16);
}

struct OwnerFilter : hnswlib::BaseFilterFunctor {
  const bk_common::Tags* tags;
  uint32_t tag;
  OwnerFilter(const bk_common::Tags* t, uint32_t g) : tags(t), tag(g) {}
  bool operator()(hnswlib::labeltype label) override { return tags->get(label) == tag; }
};

int search_rows(bk_index* h, const float* query, uint32_t k, double effort, hnswlib::BaseFilterFunctor* filter, uint64_t* out_ids,
                float* out_distances, uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!query || !out_ids || !out_distances || !out_n) return fail(h, BK_E_ARG, "NULL argument");
  if (k == 0) return fail(h, BK_E_ARG, "k must be >= 1");
  if (!(effort > 0) || !std::isfinite(effort)) return fail(h, BK_E_ARG, "effort must be a positive number");
  if (!finite_vec(query, h->dim)) return fail(h, BK_E_ARG, "the query has a non-finite component");
  *out_n = 0;
  if (!prepare(h, query, h->scratch.data())) return fail(h, BK_E_ARG, "a zero query under cosine");
  h->hnsw->setEf(std::max<size_t>(effort >= 4294967295.0 ? (size_t)4294967295u : (size_t)effort, k));
  auto res = h->hnsw->searchKnn(h->scratch.data(), k, filter);  // largest distance first
  uint32_t n = 0;
  std::vector<std::pair<float, hnswlib::labeltype>> v;
  while (!res.empty()) { v.push_back(res.top()); res.pop(); }
  // nothing is dropped here: hnswlib skips the rows marked deleted itself, and a row that it should not return has to be seen by the driver
  for (size_t i = v.size(); i-- > 0 && n < k;) {
    out_ids[n] = v[i].second;
    out_distances[n] = v[i].first;
    ++n;
  }
  *out_n = n;
  return BK_OK;
  GUARD_END(h)
}

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
  return "{\"name\":\"hnswlib\",\"version\":\"0.8.0+\",\"commit\":\"" HNSWLIB_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[32],\"code_note\":\"float32, no quantization\","
         "\"rerank\":\"none: the graph walk is on the full float32 vectors\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":true,\"native_delete\":true,"
         "\"delete_note\":\"markDelete leaves the row in the graph as a stepping stone; add(replace_deleted=true) reuses the slot of one deleted row; space of deleted rows is never returned\","
         "\"filters\":true,\"maintain\":false,\"maintain_concurrent\":false,\"persist\":true,"
         "\"effort_name\":\"ef (search beam)\",\"effort_grid\":[10,20,30,40,60,80,100,120,160,200,240,320,400,480,640,800,1000],\"effort_auto\":false,\"abi\":1," BK_CPU_FEATURES_JSON "}";
}

int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  return make(dim, metric, params_json, threads, out, nullptr);
  GUARD_END(nullptr)
}

int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  if (!path) return fail(nullptr, BK_E_ARG, "path is NULL");
  try {
    return make(dim, metric, params_json, threads, out, path);
  } catch (const std::exception& e) {
    return fail(nullptr, BK_E_IO, std::string("hnswlib load: ") + e.what());
  }
  GUARD_END(nullptr)
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (n && (!ids || !vectors)) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  if (h->touched || h->hnsw->cur_element_count != 0) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  if (n == 0) return BK_OK;
  {
    std::unordered_set<uint64_t> seen;
    seen.reserve(n * 2);
    for (uint64_t i = 0; i < n; ++i)
      if (!seen.insert(ids[i]).second) return fail(h, BK_E_ARG, "duplicate id in bk_build");
  }
  for (uint64_t i = 0; i < n; ++i) {
    const float* v = vectors + i * h->dim;
    if (!finite_vec(v, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
    if (h->cosine && !has_length(v, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");  // before any row is added
  }
  if (n > h->hnsw->max_elements_) h->hnsw->resizeIndex(n + n / 8 + 16);
  std::atomic<uint64_t> next{0};
  std::atomic<int> bad{0};
  auto work = [&]() {
    try {
      std::vector<float> buf(h->dim);
      for (;;) {
        uint64_t i = next.fetch_add(1);
        if (i >= n || bad.load()) return;
        if (!prepare(h, vectors + i * h->dim, buf.data())) { bad = 1; return; }
        h->hnsw->addPoint(buf.data(), ids[i]);
      }
    } catch (...) { bad = 2; }  // an exception must not leave the thread
  };
  // hnswlib's own advice: the first rows alone, then the rest in parallel
  std::vector<std::thread> pool;
  uint32_t t = std::max<uint32_t>(1, h->threads);
  try {
    for (uint32_t i = 0; i < t; ++i) pool.emplace_back(work);
  } catch (...) { bad = 2; }  // no thread could start: join the ones that did
  for (auto& th : pool) th.join();
  h->touched = true;
  if (bad == 1) return fail(h, BK_E_ARG, "a zero vector under cosine");
  if (bad == 2) return fail(h, BK_E_INTERNAL, "hnswlib addPoint failed during build");
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (!prepare(h, vector, h->scratch.data())) return fail(h, BK_E_ARG, "a zero vector under cosine");
  if (is_live(h, id)) return fail(h, BK_E_EXISTS, "id is live");
  h->touched = true;
  h->tags.set(id, 0);
  if (in_table(h, id)) {
    // removed earlier and its slot not reused yet: bring the slot back and update it in place
    h->hnsw->unmarkDelete(id);
    h->hnsw->addPoint(h->scratch.data(), id, false);
    return BK_OK;
  }
  grow_if_full(h);
  h->hnsw->addPoint(h->scratch.data(), id, true);  // reuses a deleted slot when there is one
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (!prepare(h, vector, h->scratch.data())) return fail(h, BK_E_ARG, "a zero vector under cosine");
  if (!is_live(h, id)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  h->hnsw->addPoint(h->scratch.data(), id, false);  // hnswlib's update of a live label
  return BK_OK;
  GUARD_END(h)
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!is_live(h, id)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  h->hnsw->markDelete(id);
  return BK_OK;
  GUARD_END(h)
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
  return search_rows(h, query, k, effort, nullptr, out_ids, out_distances, out_n);
}

int bk_search_filtered(bk_index* h, const float* query, uint32_t k, double effort, uint32_t tag, uint64_t* out_ids, float* out_distances,
                       uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  OwnerFilter filter(&h->tags, tag);
  return search_rows(h, query, k, effort, &filter, out_ids, out_distances, out_n);
}

int bk_build_tagged(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors, const uint32_t* tags) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (n && !tags) return fail(h, BK_E_ARG, "tags is NULL");
  GUARD_BEGIN
  if (int rc = bk_build(h, n, ids, vectors); rc != BK_OK) return rc;
  for (uint64_t i = 0; i < n; ++i) h->tags.set(ids[i], tags[i]);
  return BK_OK;
  GUARD_END(h)
}

int bk_add_tagged(bk_index* h, uint64_t id, const float* vector, uint32_t tag) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (int rc = bk_add(h, id, vector); rc != BK_OK) return rc;
  h->tags.set(id, tag);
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
  auto& g = *h->hnsw;
  std::string s = "{\"code_bits\":32,\"elements\":" + std::to_string(g.getCurrentElementCount()) +
                  ",\"deleted_slots\":" + std::to_string(g.getDeletedCount()) +
                  ",\"max_elements\":" + std::to_string(g.getMaxElements()) +
                  ",\"M\":" + std::to_string(g.M_) + ",\"ef_construction\":" + std::to_string(g.ef_construction_) +
                  ",\"bytes_held\":" + std::to_string((uint64_t)g.getMaxElements() * g.size_data_per_element_) +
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
  try {
    if (mkdir(path, 0777) != 0) return fail(h, BK_E_IO, "cannot create the directory");
    {
      std::ofstream meta(std::string(path) + "/meta.txt");
      meta << "bk-hnswlib-1 " << h->dim << " " << h->metric << "\n";
      if (!meta) return fail(h, BK_E_IO, "cannot write meta.txt");
    }
    h->hnsw->saveIndex(std::string(path) + "/index.bin");
    return BK_OK;
  } catch (const std::exception& e) {
    return fail(h, BK_E_IO, std::string("hnswlib save: ") + e.what());
  } catch (...) {
    return fail(h, BK_E_IO, "hnswlib save failed");
  }
}

const char* bk_last_error(bk_index* h) { return h ? h->err.c_str() : tls_error.c_str(); }

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
