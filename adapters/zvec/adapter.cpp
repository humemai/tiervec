// zvec (github.com/alibaba/zvec v0.9.0) behind the C interface of bakeoff.h, over zvec's own C API (zvec/c_api.h).
//
// One handle = one zvec collection (string primary key = the id, one FP32 vector field with an HNSW index) in a temporary directory that
// bk_close destroys. M and ef_construction are zvec's defaults, 50 and 500 (src/include/zvec/core/interface/constants.h lines 38 and 39).
// The index is INT8 quantized ("quantize":"none" keeps FP32); cosine and L2 are zvec's own metrics.
// bk_build inserts in batches and calls optimize(), which seals the writing segment and builds the HNSW index. Later writes go to a new
// writing segment. bk_update is zvec's upsert, bk_remove its delete by primary key. bk_maintain calls optimize() when the rows added, deleted,
// or replaced since the last one reach 10 percent (added rows are searched one by one until then); optimize() itself purges deleted rows only above 30 percent (src/db/common/constants.h
// line 44). No "search_beside_write": zvec's documentation makes no such promise.
#include <algorithm>
#include <atomic>
#include <mutex>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <filesystem>
#include <fstream>
#include <memory>
#include <string>
#include <unordered_set>
#include <vector>

#include <unistd.h>

#include "../../include/bakeoff.h"
#include "../common/cpu.h"
#include "zvec/c_api.h"

#ifndef ZVEC_COMMIT
#define ZVEC_COMMIT "unknown"
#endif

namespace fs = std::filesystem;

namespace {
thread_local std::string tls_error;
constexpr size_t kBatch = 1024;  // zvec's kMaxWriteBatchSize
}

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  uint32_t threads = 1;
  int m = 50, ef_construction = 500;
  bool int8 = true, fp16 = false;  // neither: float32
  zvec_collection_t* col = nullptr;
  std::string dir;  // temporary directory; the collection is dir/c
  std::unordered_set<uint64_t> live;
  // bk_maintain runs on a second thread: what it shares with the driver thread is atomic
  std::atomic<uint64_t> changed{0}, optimizes{0}, nlive{0};
  std::mutex err_mtx;
  bool touched = false;
  std::string err;
};

namespace {

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) {
    std::lock_guard<std::mutex> g(h->err_mtx);
    h->err = msg;
  } else {
    tls_error = msg;
  }
  return code;
}

int zfail(bk_index* h, const char* what, int code = BK_E_INTERNAL) {
  char* m = nullptr;
  std::string s = std::string("zvec ") + what + " failed";
  if (zvec_get_last_error(&m) == ZVEC_OK && m) { s += std::string(": ") + m; zvec_free(m); }
  return fail(h, code, s);
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                                       \
  }                                                                                                        \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("adapter: ") + e.what()); } \
  catch (...) { return fail(h, BK_E_INTERNAL, "adapter: unknown exception"); }

// the value text of "key" in a flat JSON object, or "" when absent
std::string json_value(const std::string& s, const char* key) {
  size_t p = s.find(std::string("\"") + key + "\"");
  if (p == std::string::npos) return "";
  p = s.find(':', p);
  if (p == std::string::npos) return "";
  p = s.find_first_not_of(" \t\r\n\"", p + 1);
  if (p == std::string::npos) return "";
  return s.substr(p, s.find_first_of(",}\" \t\r\n", p) - p);
}

bool valid_vec(bk_index* h, const float* v) {
  double s = 0;
  for (uint32_t i = 0; i < h->dim; ++i) {
    if (!std::isfinite(v[i])) return false;
    s += (double)v[i] * v[i];
  }
  return h->metric != BK_METRIC_COSINE || s > 0;
}

// once per process: zvec's configuration is global, so the first handle's thread count is the one of its pools
int init_library(uint32_t threads) {
  if (zvec_is_initialized()) return ZVEC_OK;
  zvec_config_data_t* c = zvec_config_data_create();
  if (!c) return -1;
  zvec_config_data_set_query_thread_count(c, threads);
  zvec_config_data_set_optimize_thread_count(c, threads);
  zvec_config_data_set_log_config(c, zvec_config_log_create_console(ZVEC_LOG_LEVEL_ERROR));
  int rc = zvec_initialize(c);
  zvec_config_data_destroy(c);
  return rc == ZVEC_ERROR_ALREADY_EXISTS ? ZVEC_OK : rc;
}

std::string make_tmp() {
  const char* t = std::getenv("TMPDIR");
  std::string s = std::string(t && *t ? t : "/tmp") + "/bk-zvec-XXXXXX";
  return mkdtemp(s.data()) ? s : std::string();
}

int create_collection(bk_index* h) {
  zvec_index_params_t* ip = zvec_index_params_create(ZVEC_INDEX_TYPE_HNSW);
  zvec_field_schema_t* f = zvec_field_schema_create("v", ZVEC_DATA_TYPE_VECTOR_FP32, false, h->dim);
  zvec_collection_schema_t* s = zvec_collection_schema_create("bk");
  int rc = (ip && f && s) ? ZVEC_OK : -1;
  if (rc == ZVEC_OK) rc = zvec_index_params_set_metric_type(ip, h->metric == BK_METRIC_COSINE ? ZVEC_METRIC_TYPE_COSINE : ZVEC_METRIC_TYPE_L2);
  if (rc == ZVEC_OK) rc = zvec_index_params_set_hnsw_params(ip, h->m, h->ef_construction);
  if (rc == ZVEC_OK && h->int8) rc = zvec_index_params_set_quantize_type(ip, ZVEC_QUANTIZE_TYPE_INT8);
  if (rc == ZVEC_OK && h->fp16) rc = zvec_index_params_set_quantize_type(ip, ZVEC_QUANTIZE_TYPE_FP16);
  if (rc == ZVEC_OK) rc = zvec_field_schema_set_index_params(f, ip);
  if (rc == ZVEC_OK) rc = zvec_collection_schema_add_field(s, f);
  if (rc == ZVEC_OK) rc = zvec_collection_create_and_open((h->dir + "/c").c_str(), s, nullptr, &h->col);
  int out = rc == ZVEC_OK ? BK_OK : zfail(nullptr, "create collection");
  if (s) zvec_collection_schema_destroy(s);
  if (f) zvec_field_schema_destroy(f);
  if (ip) zvec_index_params_destroy(ip);
  return out;
}

void drop(bk_index* h) {
  if (h->col) zvec_collection_close(h->col);
  h->col = nullptr;
  std::error_code ec;
  if (!h->dir.empty()) fs::remove_all(h->dir, ec);
}

int make(uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out, const char* load_path) {
  if (!out) return fail(nullptr, BK_E_ARG, "out is NULL");
  *out = nullptr;
  if (dim == 0 || dim > 20000) return fail(nullptr, BK_E_ARG, "dim must be 1..20000");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  auto h = std::make_unique<bk_index>();
  h->dim = dim; h->metric = metric; h->threads = threads;
  if (params && *params) {
    std::string p = params;
    size_t a = p.find_first_not_of(" \t\r\n"), b = p.find_last_not_of(" \t\r\n");
    if (a == std::string::npos || p[a] != '{' || p[b] != '}') return fail(nullptr, BK_E_ARG, "params is not a JSON object");
    std::string v;
    if (!(v = json_value(p, "M")).empty()) h->m = std::atoi(v.c_str());
    if (!(v = json_value(p, "ef_construction")).empty()) h->ef_construction = std::atoi(v.c_str());
    if (!(v = json_value(p, "quantize")).empty()) {
      if (v != "int8" && v != "fp16" && v != "none") return fail(nullptr, BK_E_ARG, "quantize must be int8, fp16 or none");
      h->int8 = v == "int8";
      h->fp16 = v == "fp16";
    }
  }
  if (h->m < 2 || h->ef_construction < 1) return fail(nullptr, BK_E_ARG, "M must be >= 2 and ef_construction >= 1");
  if (init_library(threads) != ZVEC_OK) return zfail(nullptr, "initialize");

  if (load_path) {
    std::ifstream meta(std::string(load_path) + "/meta.txt");
    std::string tag;
    uint32_t sdim = 0;
    int smetric = -1;
    uint64_t n = 0;
    uint64_t saved_changed = 0;
    if (!(meta >> tag >> sdim >> smetric >> saved_changed >> n) || tag != "bk-zvec-1") return fail(nullptr, BK_E_IO, "no saved zvec index at this path");
    if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
    h->changed = saved_changed;
    for (uint64_t i = 0, id; i < n; ++i) {
      if (!(meta >> id)) return fail(nullptr, BK_E_IO, "meta.txt is cut short");
      h->live.insert(id);
    }
    h->nlive = h->live.size();
    h->touched = true;
  }
  h->dir = make_tmp();
  if (h->dir.empty()) return fail(nullptr, BK_E_IO, "cannot create a temporary directory");
  int rc = BK_OK;
  if (load_path) {
    std::error_code ec;
    fs::copy(std::string(load_path) + "/c", h->dir + "/c", fs::copy_options::recursive, ec);
    if (ec || zvec_collection_open((h->dir + "/c").c_str(), nullptr, &h->col) != ZVEC_OK) rc = zfail(nullptr, "load", BK_E_IO);
  } else {
    rc = create_collection(h.get());
  }
  if (rc != BK_OK) { drop(h.get()); return rc; }
  *out = h.release();
  return BK_OK;
}

zvec_doc_t* make_doc(bk_index* h, uint64_t id, const float* v) {
  zvec_doc_t* d = zvec_doc_create();
  if (!d) return nullptr;
  zvec_doc_set_pk(d, std::to_string(id).c_str());
  if (zvec_doc_add_field_by_value(d, "v", ZVEC_DATA_TYPE_VECTOR_FP32, v, sizeof(float) * h->dim) != ZVEC_OK) {
    zvec_doc_destroy(d);
    return nullptr;
  }
  return d;
}

// inserts (or upserts) n rows, n <= kBatch
int write_rows(bk_index* h, const uint64_t* ids, const float* vectors, size_t n, bool upsert) {
  std::vector<const zvec_doc_t*> docs;
  int rc = BK_OK;
  for (size_t i = 0; i < n && rc == BK_OK; ++i) {
    zvec_doc_t* d = make_doc(h, ids[i], vectors + i * h->dim);
    if (d) docs.push_back(d); else rc = zfail(h, "make document");
  }
  if (rc == BK_OK) {
    size_t ok = 0, bad = 0;
    auto e = upsert ? zvec_collection_upsert(h->col, docs.data(), docs.size(), &ok, &bad)
                    : zvec_collection_insert(h->col, docs.data(), docs.size(), &ok, &bad);
    if (e != ZVEC_OK || ok != n || bad != 0) rc = zfail(h, upsert ? "upsert" : "insert");
  }
  for (const zvec_doc_t* d : docs) zvec_doc_destroy(const_cast<zvec_doc_t*>(d));
  return rc;
}

// zvec lets writes and reads go on during optimize() (src/db/collection.cc, CollectionImpl::optimize, "Phase 2: lock-free optimize. Readers and
// writers proceed freely."), so bk_maintain calls it on the second thread. Rows that change while it runs count towards the next one.
int optimize(bk_index* h) {
  const uint64_t seen = h->changed.load();
  if (zvec_collection_optimize(h->col) != ZVEC_OK) return zfail(h, "optimize");
  h->changed -= seen;
  ++h->optimizes;
  return BK_OK;
}

bool bad_id(uint64_t id) { return id >> 63; }

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
  return "{\"name\":\"zvec\",\"version\":\"0.9.0\",\"commit\":\"" ZVEC_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[8,16,32],\"code_note\":\"INT8 scalar quantization, or fp16 or float32 (the parameter quantize); the writing segment is searched as zvec does it\","
         "\"rerank\":\"codes (zvec's refiner is off)\",\"vectors\":\"mapped\",\"borrows_vectors\":false,"
         "\"native_update\":true,\"native_delete\":true,"
         "\"delete_note\":\"delete by primary key marks the row; optimize() purges marked rows only above 30 percent\","
         "\"filters\":true,\"maintain\":true,\"maintain_concurrent\":true,\"persist\":true,"
         "\"effort_name\":\"ef (search beam)\",\"effort_grid\":[10,20,30,40,60,80,100,120,160,200,240,320,400,480,640,800,1000,1500,2000],\"effort_auto\":false,\"abi\":1," BK_CPU_FEATURES_JSON "}";
}

int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  return make(dim, metric, params_json, threads, out, nullptr);
  GUARD_END(nullptr)
}

int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  if (!path) return fail(nullptr, BK_E_ARG, "path is NULL");
  return make(dim, metric, params_json, threads, out, path);
  GUARD_END(nullptr)
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (n && (!ids || !vectors)) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  if (h->touched) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  if (n == 0) return BK_OK;
  std::unordered_set<uint64_t> seen;
  seen.reserve(n * 2);
  for (uint64_t i = 0; i < n; ++i) {
    if (bad_id(ids[i]) || !seen.insert(ids[i]).second) return fail(h, BK_E_ARG, "duplicate or too large id");
    if (!valid_vec(h, vectors + i * h->dim)) return fail(h, BK_E_ARG, "a non-finite or (cosine) zero vector");
  }
  h->touched = true;
  for (uint64_t i = 0; i < n; i += kBatch)
    if (int rc = write_rows(h, ids + i, vectors + i * h->dim, std::min<uint64_t>(kBatch, n - i), false); rc != BK_OK) return rc;
  h->live = std::move(seen);
  h->nlive = h->live.size();
  return optimize(h);
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector || bad_id(id) || !valid_vec(h, vector)) return fail(h, BK_E_ARG, "bad id or vector");
  if (h->live.count(id)) return fail(h, BK_E_EXISTS, "id is live");
  h->touched = true;
  if (int rc = write_rows(h, &id, vector, 1, false); rc != BK_OK) return rc;
  h->live.insert(id);
  ++h->nlive;
  ++h->changed;
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector || bad_id(id) || !valid_vec(h, vector)) return fail(h, BK_E_ARG, "bad id or vector");
  if (!h->live.count(id)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  if (int rc = write_rows(h, &id, vector, 1, true); rc != BK_OK) return rc;
  ++h->changed;
  return BK_OK;
  GUARD_END(h)
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!h->live.count(id)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  std::string pk = std::to_string(id);
  const char* p = pk.c_str();
  size_t ok = 0, bad = 0;
  if (zvec_collection_delete(h->col, &p, 1, &ok, &bad) != ZVEC_OK || ok != 1) return zfail(h, "delete");
  h->live.erase(id);
  --h->nlive;
  ++h->changed;
  return BK_OK;
  GUARD_END(h)
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!query || !out_ids || !out_distances || !out_n) return fail(h, BK_E_ARG, "NULL argument");
  if (k == 0 || k > 100000) return fail(h, BK_E_ARG, "k must be 1..100000");
  if (!(effort > 0) || !std::isfinite(effort)) return fail(h, BK_E_ARG, "effort must be a positive number");
  if (!valid_vec(h, query)) return fail(h, BK_E_ARG, "a non-finite or (cosine) zero query");
  *out_n = 0;
  if (h->live.empty()) return BK_OK;
  zvec_vector_query_t* q = zvec_vector_query_create();
  if (!q) return zfail(h, "create query");
  int ef = (int)std::max<double>(std::min(effort, 1e6), k);
  zvec_hnsw_query_params_t* qp = zvec_query_params_hnsw_create(ef, 0.0f, false, false);
  int rc = qp ? zvec_vector_query_set_hnsw_params(q, qp) : -1;  // q owns qp after this
  if (rc != ZVEC_OK && qp) zvec_query_params_hnsw_destroy(qp);
  if (rc == ZVEC_OK) rc = zvec_vector_query_set_field_name(q, "v");
  if (rc == ZVEC_OK) rc = zvec_vector_query_set_query_vector(q, query, sizeof(float) * h->dim);
  if (rc == ZVEC_OK) rc = zvec_vector_query_set_topk(q, (int)k);
  zvec_doc_t** res = nullptr;
  size_t n = 0;
  if (rc == ZVEC_OK) rc = zvec_collection_query(h->col, q, &res, &n);
  int out = BK_OK;
  if (rc != ZVEC_OK) out = zfail(h, "query");
  else {
    uint32_t w = 0;
    for (size_t i = 0; i < n && w < k; ++i, ++w) {
      const char* pk = zvec_doc_get_pk_pointer(res[i]);
      out_ids[w] = pk ? std::strtoull(pk, nullptr, 10) : UINT64_MAX;  // nothing is dropped: a wrong row has to be seen by the driver
      out_distances[w] = zvec_doc_get_score(res[i]);
    }
    *out_n = w;
  }
  if (res) zvec_docs_free(res, n);
  zvec_vector_query_destroy(q);
  return out;
  GUARD_END(h)
}

int bk_maintain(bk_index* h, uint64_t, uint32_t* did_work) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (!did_work) return fail(h, BK_E_ARG, "did_work is NULL");
  GUARD_BEGIN
  *did_work = 0;
  const uint64_t changed = h->changed.load();
  if (changed == 0 || changed * 10 < h->nlive.load()) return BK_OK;
  if (int rc = optimize(h); rc != BK_OK) return rc;
  *did_work = 1;
  return BK_OK;
  GUARD_END(h)
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  std::string s = std::string("{\"code_bits\":") + (h->int8 ? "8" : h->fp16 ? "16" : "32") + ",\"M\":" + std::to_string(h->m) +
                  ",\"ef_construction\":" + std::to_string(h->ef_construction) + ",\"live\":" + std::to_string(h->live.size()) +
                  ",\"changed_since_optimize\":" + std::to_string(h->changed.load()) + ",\"optimizes\":" + std::to_string(h->optimizes.load()) +
                  ",\"threads\":" + std::to_string(h->threads) + "}";
  if (needed) *needed = s.size() + 1;
  if (!buf || cap < s.size() + 1) return fail(h, BK_E_ARG, "stats buffer too small");
  std::memcpy(buf, s.c_str(), s.size() + 1);
  return BK_OK;
  GUARD_END(h)
}

// a flushed and closed copy of the collection directory, plus meta.txt with the live ids
int bk_save(bk_index* h, const char* path) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (!path) return fail(h, BK_E_ARG, "path is NULL");
  GUARD_BEGIN
  if (access(path, F_OK) == 0) return fail(h, BK_E_IO, "path exists already");
  std::error_code ec;
  if (!fs::create_directory(path, ec)) return fail(h, BK_E_IO, "cannot create the directory");
  if (zvec_collection_flush(h->col) != ZVEC_OK) return zfail(h, "flush", BK_E_IO);
  if (zvec_collection_close(h->col) != ZVEC_OK) return zfail(h, "close", BK_E_INTERNAL);
  h->col = nullptr;
  fs::copy(h->dir + "/c", std::string(path) + "/c", fs::copy_options::recursive, ec);
  if (zvec_collection_open((h->dir + "/c").c_str(), nullptr, &h->col) != ZVEC_OK) return zfail(h, "reopen");
  if (ec) return fail(h, BK_E_IO, "cannot copy the collection: " + ec.message());
  std::ofstream meta(std::string(path) + "/meta.txt");
  meta << "bk-zvec-1 " << h->dim << " " << h->metric << " " << h->changed.load() << " " << h->live.size() << "\n";
  for (uint64_t id : h->live) meta << id << "\n";
  meta.close();
  return meta ? BK_OK : fail(h, BK_E_IO, "cannot write meta.txt");
  GUARD_END(h)
}

const char* bk_last_error(bk_index* h) {
  if (!h) return tls_error.c_str();
  // a copy for the calling thread: bk_maintain may set the text on its own thread meanwhile
  thread_local std::string copy;
  try {
    std::lock_guard<std::mutex> g(h->err_mtx);
    copy = h->err;
    return copy.c_str();
  } catch (...) {
    return "zvec: cannot copy the error text";
  }
}

int bk_close(bk_index* h) {
  try {
    if (h) drop(h);
    delete h;
  } catch (...) {}
  return BK_OK;
}

}  // extern "C"
