// usearch behind the C interface of bakeoff.h. Library: usearch 2.26.6 (commit in PIN), C++ header API (index_dense_t), SIMD
// kernels from NumKong with run-time CPU dispatch. The `main` branch of usearch is a 3.0 rewrite without delete: not used.
//
// Index: HNSW (one graph, vectors stored beside it). Stored scalar kind by params: "dtype": "f32" (default), "bf16", "f16" or "i8". bf16 is what usearch's
// README recommends for modern CPUs; i8 is lossy by design (see below). Settings: "connectivity" (M, default 16, usearch's default),
// "expansion_add" (default 128, usearch's default), "build_threads" (default 1, see Threads), "capacity_hint".
// Metrics: cosine (usearch cos_k: 1 - cosine similarity, computed on the stored scalars with norms, so the adapter does not normalize) and L2
// (l2sq_k, squared). dtype i8 is valid for cosine only: usearch stores trunc(127 * x / ||x||) and drops the length; with L2 the open fails (BK_E_ARG).
//
// Deletes: native. remove(key) puts the slot on usearch's free list and writes the free key into the node, and every search skips such nodes
// (they stay in the graph as stepping stones). The adapter keeps no deleted set and filters nothing. A later add takes the oldest free slot and
// re-links it with the new vector (index_gt::update); usearch's own source says "TODO: Go through existing neighbors removing reverse links", so
// the edges that other nodes already had to that slot stay and now point at the new vector. Vector memory of a freed slot is reused too.
// Updates: usearch has no update of a live key (add of a live key is an error), so native_update is false and the driver calls remove then add.
// Maintenance: none (bk_maintain does nothing). usearch's compact() rebuilds the node and vector tables, so it cannot run beside a search or a write;
// measured here at 20,000 rows after 20% removes: memory use and capacity unchanged, 0.34 s (a search for every node), so in 2.26.6 it only reorders
// slots and reclaims nothing. isolate() erases the edges that lead to freed nodes (a scan of every node, about 18 ms per 100,000 rows, not safe beside
// a search); in this stream a freed slot is taken by the next add at once, so it has almost nothing to prune and a run per update is out of reach.
// Visibility: immediate. Threads: usearch is concurrent by design, but threads that add at the same time strand nodes (usearch issue 735, open; measured
// here: 3.1% of 50,000 rows not found by their own vector with 3 threads, 0.12% with 1), so bk_build is serial unless "build_threads" asks for up to `threads`.
// The stream is single-threaded anyway.
// Persistence: usearch's own save/load (one file) plus meta.txt (dimension, metric, dtype, free slots).
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <cstring>
#include <fstream>
#include <map>
#include <memory>
#include <string>
#include <thread>
#include <unordered_set>
#include <vector>

#include <sys/stat.h>
#include <unistd.h>

#include <usearch/index_dense.hpp>

#include "../../include/bakeoff.h"
#include "../common/cpu.h"

#ifndef USEARCH_COMMIT
#define USEARCH_COMMIT "unknown"
#endif

using namespace unum::usearch;

namespace {

thread_local std::string tls_error;

struct Params {
  size_t connectivity = 16, expansion_add = 128, capacity = 1024, build_threads = 1;
  std::string dtype = "f32";
};

// ---- a parser for a flat JSON object: keys with numbers, strings, booleans, null (nested values are skipped); false on anything malformed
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
      bool is_string = p < end && *p == '"';
      std::string sval;
      if (is_string) { if (!str(&sval)) return false; } else if (!skip_value()) return false;
      std::string raw(vs, p);
      double v = 0;
      char* e = nullptr;
      v = std::strtod(raw.c_str(), &e);
      bool is_num = !is_string && e && *e == 0 && !raw.empty();
      bool num_key = key == "connectivity" || key == "expansion_add" || key == "capacity_hint" || key == "build_threads";
      if (num_key) {
        // a known number key needs a finite number in [0, 2^53]; casting anything larger to size_t would be undefined
        if (!is_num || !(v >= 0 && v <= 9007199254740992.0)) return false;
        if (key == "connectivity") out->connectivity = (size_t)v;
        else if (key == "expansion_add") out->expansion_add = (size_t)v;
        else if (key == "capacity_hint") out->capacity = (size_t)v;
        else out->build_threads = (size_t)v;
      } else if (key == "dtype") {
        if (!is_string || (sval != "f32" && sval != "bf16" && sval != "f16" && sval != "i8")) return false;
        out->dtype = sval;
      }
      ws();
      if (p < end && *p == ',') { ++p; continue; }
      if (p < end && *p == '}') { ++p; ws(); return p == end; }
      return false;
    }
  }
};

scalar_kind_t kind_of(const std::string& d) { return d == "bf16" ? scalar_kind_t::bf16_k : d == "f16" ? scalar_kind_t::f16_k : d == "i8" ? scalar_kind_t::i8_k : scalar_kind_t::f32_k; }
int bits_of(const std::string& d) { return d == "f16" || d == "bf16" ? 16 : d == "i8" ? 8 : 32; }

}  // namespace

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  bool cosine = false;
  uint32_t threads = 1;
  Params prm;
  std::unique_ptr<index_dense_t> idx;
  bool touched = false;  // a row was added: build is then BK_E_STATE
  uint64_t free_slots = 0;  // freed slots that no add has taken yet (usearch's free list; its size is not public)
  size_t effort_set = 0;
  std::string err;
};

namespace {

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) h->err = msg; else tls_error = msg;
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                  \
  }                                                                                   \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("usearch: ") + e.what()); } \
  catch (...) { return fail(h, BK_E_INTERNAL, "usearch: unknown exception"); }

bool finite_vec(const float* v, uint32_t dim) {
  for (uint32_t i = 0; i < dim; ++i) if (!std::isfinite(v[i])) return false;
  return true;
}

bool has_length(const float* v, uint32_t dim) {
  double s = 0;
  for (uint32_t i = 0; i < dim; ++i) s += (double)v[i] * v[i];
  return s > 0 && std::isfinite(s);
}

std::string make_error(const char* what, const char* e) { return std::string("usearch ") + what + ": " + (e ? e : "error"); }

// builds the usearch index object (empty); `load_path` is filled by the caller afterwards
int make_index(bk_index* h, const std::string& dtype) {
  metric_punned_t m(h->dim, h->cosine ? metric_kind_t::cos_k : metric_kind_t::l2sq_k, kind_of(dtype));
  index_dense_config_t cfg(h->prm.connectivity, h->prm.expansion_add, 64);
  auto r = index_dense_t::make(m, cfg, default_free_value<default_key_t>(), index_limits_t(std::max<size_t>(h->prm.capacity, 16), h->threads));
  if (!r) return fail(nullptr, BK_E_INTERNAL, make_error("make", r.error.what()));
  h->idx = std::make_unique<index_dense_t>(std::move(r.index));
  h->prm.dtype = dtype;
  return BK_OK;
}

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
    if (!j.parse(&h->prm)) return fail(nullptr, BK_E_ARG, "params is not a JSON object of plain values (dtype is f32, bf16, f16 or i8)");
  }
  if (h->prm.connectivity < 2 || h->prm.connectivity > 1000 || h->prm.expansion_add < 1) return fail(nullptr, BK_E_ARG, "connectivity must be 2..1000 and expansion_add >= 1");
  if (h->prm.dtype == "i8" && !h->cosine) return fail(nullptr, BK_E_ARG, "dtype i8 is valid for cosine only (usearch normalizes and drops the length)");
  if (h->prm.capacity > ((size_t)1 << 32) - 2) return fail(nullptr, BK_E_ARG, "capacity_hint is above what 32-bit slots hold");
  if (load_path) {
    std::ifstream meta(std::string(load_path) + "/meta.txt");
    std::string tag, dt;
    uint32_t sdim = 0;
    int smetric = -1;
    uint64_t sfree = 0;
    if (!(meta >> tag >> sdim >> smetric >> dt >> sfree) || tag != "bk-usearch-1" || (dt != "f32" && dt != "bf16" && dt != "f16" && dt != "i8"))
      return fail(nullptr, BK_E_IO, "no saved usearch index at this path");
    if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
    int rc = make_index(h.get(), dt);  // the saved dtype wins over the params
    if (rc != BK_OK) return rc;
    auto lr = h->idx->load((std::string(load_path) + "/index.usearch").c_str());
    if (!lr) return fail(nullptr, BK_E_IO, make_error("load", lr.error.what()));
    h->free_slots = sfree;
    h->touched = true;
    // load sizes the index to what the file holds: leave room for the writes that follow
    if (!h->idx->try_reserve(index_limits_t(std::max<size_t>(h->prm.capacity, h->idx->capacity() + h->idx->capacity() / 8 + 16), h->threads)))
      return fail(nullptr, BK_E_INTERNAL, "usearch: cannot reserve memory after load");
  } else {
    int rc = make_index(h.get(), h->prm.dtype);
    if (rc != BK_OK) return rc;
  }
  *out = h.release();
  return BK_OK;
}

// room for one more slot: usearch fails an add beyond its capacity ("Reserve capacity ahead"), and a free slot is taken first
int ensure_room(bk_index* h) {
  if (h->free_slots > 0) return BK_OK;
  size_t cap = h->idx->capacity();
  if (h->idx->size() + h->free_slots < cap) return BK_OK;
  if (!h->idx->try_reserve(index_limits_t(cap + cap / 2 + 16, h->threads))) return fail(h, BK_E_FULL, "usearch: cannot reserve more capacity");
  return BK_OK;
}

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
  return "{\"name\":\"usearch\",\"version\":\"2.26.6\",\"commit\":\"" USEARCH_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[32,16,8],"
         "\"code_note\":\"params dtype: f32 (default), bf16, f16, i8. i8 is cosine only: usearch stores trunc(127*x/|x|), so it drops the length and keeps about 5 levels per component at 768 dimensions\","
         "\"rerank\":\"none: the graph walk and the result distances use the stored scalars\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":false,\"native_delete\":true,"
         "\"delete_note\":\"remove puts the slot on the free list and marks the node; searches skip it, it stays in the graph; the next add takes the oldest free slot and re-links it (stale incoming edges stay: a TODO in usearch's update); compact reorders slots and keeps freed nodes, isolate is a full scan that only helps between a remove and the add that reuses the slot, so neither is used; memory is never returned\","
         "\"filters\":true,\"maintain\":false,\"maintain_concurrent\":false,\"persist\":true,"
         "\"effort_name\":\"expansion_search (beam width)\",\"effort_grid\":[16,24,32,48,64,96,128,192,256,384,512,768,1024,1536,2048],\"effort_auto\":false,\"abi\":1," BK_CPU_FEATURES_JSON "}";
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
  if (h->touched || h->idx->size() != 0 || h->free_slots != 0) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  if (n == 0) return BK_OK;
  if (n > ((uint64_t)1 << 32) - 2) return fail(h, BK_E_FULL, "more rows than 32-bit slots hold");
  {
    std::unordered_set<uint64_t> seen;
    seen.reserve(n * 2);
    for (uint64_t i = 0; i < n; ++i) {
      if (ids[i] >> 63) return fail(h, BK_E_ARG, "id is 2^63 or more");
      if (!seen.insert(ids[i]).second) return fail(h, BK_E_ARG, "duplicate id in bk_build");
    }
  }
  for (uint64_t i = 0; i < n; ++i) {
    const float* v = vectors + i * h->dim;
    if (!finite_vec(v, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
    if (h->cosine && !has_length(v, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");  // before any row is added
  }
  size_t want = std::max<size_t>(n + n / 8 + 16, h->prm.capacity);
  if (want > h->idx->capacity() && !h->idx->try_reserve(index_limits_t(want, h->threads))) return fail(h, BK_E_FULL, "usearch: cannot reserve memory for the build");
  h->touched = true;
  std::atomic<uint64_t> next{0};
  std::atomic<int> bad{0};
  std::string first_error;
  std::mutex error_mutex;
  auto work = [&](size_t tid) {
    try {
      for (;;) {
        uint64_t i = next.fetch_add(1);
        if (i >= n || bad.load()) return;
        auto r = h->idx->add(ids[i], vectors + i * h->dim, tid);
        if (!r) {
          std::lock_guard<std::mutex> g(error_mutex);
          if (first_error.empty()) first_error = r.error.what() ? r.error.what() : "add failed";
          bad = 2;
          return;
        }
      }
    } catch (...) { bad = 2; }  // an exception must not leave the thread
  };
  std::vector<std::thread> pool;
  // usearch strands nodes when threads add at the same time (its issue 735, open): by default the build is serial; build_threads raises it up to `threads`
  uint32_t t = std::max<uint32_t>(1, h->prm.build_threads == 0 ? h->threads : (uint32_t)std::min<size_t>(h->prm.build_threads, h->threads));
  try {
    for (uint32_t i = 0; i < t; ++i) pool.emplace_back(work, (size_t)i);
  } catch (...) { bad = 2; }  // no thread could start: join the ones that did
  for (auto& th : pool) th.join();
  if (bad == 2) return fail(h, BK_E_INTERNAL, "usearch add failed during build: " + first_error);
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (id >> 63) return fail(h, BK_E_ARG, "id is 2^63 or more");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (h->cosine && !has_length(vector, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");
  if (h->idx->contains(id)) return fail(h, BK_E_EXISTS, "id is live");
  int rc = ensure_room(h);
  if (rc != BK_OK) return rc;
  h->touched = true;
  bool took_free = h->free_slots > 0;
  auto r = h->idx->add(id, vector, 0);
  if (!r) return fail(h, BK_E_INTERNAL, make_error("add", r.error.what()));
  if (took_free) --h->free_slots;
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t, const float*) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  return fail(h, BK_E_UNSUPPORTED, "usearch has no update of a live key; the driver removes and adds");
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (id >> 63 || !h->idx->contains(id)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  auto r = h->idx->remove(id);
  if (!r) return fail(h, BK_E_INTERNAL, make_error("remove", r.error.what()));
  if (r.completed != 1) return fail(h, BK_E_INTERNAL, "usearch remove did not remove exactly one row");
  ++h->free_slots;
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
  size_t ef = std::max<size_t>(effort >= 4294967295.0 ? (size_t)4294967295u : (size_t)effort, k);
  if (ef != h->effort_set) { h->idx->change_expansion_search(ef); h->effort_set = ef; }
  if (h->idx->size() == 0) return BK_OK;
  // no filter here: usearch skips the freed nodes itself, and a row that it should not return has to be seen by the driver
  auto r = h->idx->search(query, k, 0);
  if (!r) return fail(h, BK_E_INTERNAL, make_error("search", r.error.what()));
  size_t n = r.dump_to(out_ids, out_distances);
  *out_n = (uint32_t)std::min<size_t>(n, k);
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
  auto ms = h->idx->memory_stats();
  std::string s = std::string("{\"code_bits\":") + std::to_string(bits_of(h->prm.dtype)) + ",\"dtype\":\"" + h->prm.dtype + "\"" +
                  ",\"kernel\":\"" + h->idx->metric().isa_name() + "\"" +
                  ",\"simd_available\":\"" + hardware_acceleration_available() + "\"" +
                  ",\"simd_compiled\":\"" + hardware_acceleration_compiled() + "\"" +
                  ",\"elements\":" + std::to_string(h->idx->size()) + ",\"free_slots\":" + std::to_string(h->free_slots) +
                  ",\"capacity\":" + std::to_string(h->idx->capacity()) +
                  ",\"connectivity\":" + std::to_string(h->prm.connectivity) + ",\"expansion_add\":" + std::to_string(h->prm.expansion_add) +
                  ",\"bytes_held\":" + std::to_string((uint64_t)h->idx->memory_usage()) +
                  ",\"graph_bytes\":" + std::to_string((uint64_t)ms.graph_allocated) + ",\"vector_bytes\":" + std::to_string((uint64_t)ms.vectors_allocated) +
                  ",\"threads_build\":" + std::to_string(std::max<uint32_t>(1, h->prm.build_threads == 0 ? h->threads : (uint32_t)std::min<size_t>(h->prm.build_threads, h->threads))) + "}";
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
      meta << "bk-usearch-1 " << h->dim << " " << h->metric << " " << h->prm.dtype << " " << h->free_slots << "\n";
      if (!meta) return fail(h, BK_E_IO, "cannot write meta.txt");
    }
    auto r = h->idx->save((std::string(path) + "/index.usearch").c_str());
    if (!r) return fail(h, BK_E_IO, make_error("save", r.error.what()));
    return BK_OK;
  } catch (const std::exception& e) {
    return fail(h, BK_E_IO, std::string("usearch save: ") + e.what());
  } catch (...) {
    return fail(h, BK_E_IO, "usearch save failed");
  }
}

const char* bk_last_error(bk_index* h) { return h ? h->err.c_str() : tls_error.c_str(); }

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
