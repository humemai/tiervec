// The baseline of the small-memories test (humemai/tiervec#331): no index. Every search scans all rows, kept as float32 in one block (unit
// length for cosine, so that a distance is 1 - the dot product). Single thread. bk_save writes the block and the ids to one file; bk_load reads
// the whole file into memory.
#include <algorithm>
#include <cmath>
#include <cstdio>
#include <cstring>
#include <string>
#include <unistd.h>
#include <unordered_map>
#include <vector>

#include "../../include/bakeoff.h"
#include "../common/cpu.h"

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  std::vector<float> rows;
  std::vector<uint64_t> ids;
  std::unordered_map<uint64_t, size_t> at;
  std::vector<float> query;
  std::vector<std::pair<float, uint64_t>> hits;
};

namespace {
thread_local std::string tls_error;
thread_local const void* tls_owner = nullptr;

int fail(const void* h, int code, const char* what) {
  tls_owner = h;
  tls_error = what;
  return code;
}

// The vector as it is kept: unit length for cosine. False for a component that is not finite, or a zero vector under cosine.
bool prepare(uint32_t dim, int metric, const float* v, float* out) {
  double sum = 0;
  for (uint32_t i = 0; i < dim; ++i) {
    if (!std::isfinite(v[i])) return false;
    sum += (double)v[i] * v[i];
  }
  if (metric != BK_METRIC_COSINE) {
    std::memcpy(out, v, dim * sizeof(float));
    return true;
  }
  if (sum == 0) return false;
  const float scale = (float)(1.0 / std::sqrt(sum));
  for (uint32_t i = 0; i < dim; ++i) out[i] = v[i] * scale;
  return true;
}

float distance(const bk_index* h, const float* a, const float* b) {
  float s = 0;
  if (h->metric == BK_METRIC_COSINE) {
#pragma omp simd reduction(+ : s)
    for (uint32_t i = 0; i < h->dim; ++i) s += a[i] * b[i];
    return 1.0f - s;
  }
#pragma omp simd reduction(+ : s)
  for (uint32_t i = 0; i < h->dim; ++i) s += (a[i] - b[i]) * (a[i] - b[i]);
  return s;
}

int append(bk_index* h, uint64_t id, const float* v) {
  if (!v) return fail(h, BK_E_ARG, "vector is NULL");
  if (id >= (1ull << 63)) return fail(h, BK_E_ARG, "id is 2^63 or more");
  if (h->at.count(id)) return fail(h, BK_E_EXISTS, "the id is live");
  const size_t n = h->ids.size();
  h->rows.resize((n + 1) * h->dim);
  if (!prepare(h->dim, h->metric, v, h->rows.data() + n * h->dim)) {
    h->rows.resize(n * h->dim);
    return fail(h, BK_E_ARG, "vector is not finite, or zero under cosine");
  }
  h->ids.push_back(id);
  h->at[id] = n;
  return BK_OK;
}

bk_index* make(uint32_t dim, int metric, const char* params) {
  auto* h = new bk_index();
  h->dim = dim;
  h->metric = metric;
  if (const char* p = params ? std::strstr(params, "\"capacity_hint\":") : nullptr) {
    const size_t n = std::strtoull(p + 16, nullptr, 10);
    if (n <= (1u << 24)) {
      h->rows.reserve(n * dim);
      h->ids.reserve(n);
      h->at.reserve(n);
    }
  }
  return h;
}

bool bad_open(uint32_t dim, int metric, const char* params, uint32_t threads) {
  if (dim == 0 || dim > 65536 || threads == 0 || (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE)) return true;
  if (!params || !*params) return false;
  const std::string p(params);
  const size_t first = p.find_first_not_of(" \t\r\n"), last = p.find_last_not_of(" \t\r\n");
  return first == std::string::npos || p[first] != '{' || p[last] != '}';
}

constexpr char kMagic[8] = {'b', 'k', 'e', 'x', 'a', 'c', 't', '1'};
}  // namespace

#define GUARD_BEGIN try {
#define GUARD_END(h)                                   \
  }                                                    \
  catch (const std::exception& e) {                    \
    return fail(h, BK_E_INTERNAL, e.what());           \
  }                                                    \
  catch (...) {                                        \
    return fail(h, BK_E_INTERNAL, "unknown exception"); \
  }

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
  return "{" BK_CPU_FEATURES_JSON
         ",\"name\":\"exact\",\"version\":\"1\",\"commit\":\"\",\"license\":\"Apache-2.0\",\"language\":\"c++\",\"metrics\":[\"l2\",\"cosine\"],"
         "\"code_widths\":[32],\"rerank\":\"none\",\"vectors\":\"ram\",\"borrows_vectors\":false,\"native_update\":true,\"native_delete\":true,"
         "\"delete_note\":\"the last row moves into the hole\",\"filters\":false,\"maintain\":false,\"maintain_concurrent\":false,\"persist\":true,"
         "\"effort_name\":\"none: every search is exact\",\"effort_grid\":[10],\"effort_auto\":true,\"abi\":1}";
}

int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  if (!out || bad_open(dim, metric, params_json, threads)) return fail(nullptr, BK_E_ARG, "bad argument");
  *out = make(dim, metric, params_json);
  return BK_OK;
  GUARD_END(nullptr)
}

int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  if (!path || !out || bad_open(dim, metric, params_json, threads)) return fail(nullptr, BK_E_ARG, "bad argument");
  FILE* f = std::fopen(path, "rb");
  if (!f) return fail(nullptr, BK_E_IO, "cannot open the file");
  char magic[8];
  uint32_t head[2];
  uint64_t n = 0;
  bool ok = std::fread(magic, 1, 8, f) == 8 && !std::memcmp(magic, kMagic, 8) && std::fread(head, 4, 2, f) == 2 && std::fread(&n, 8, 1, f) == 1;
  if (ok && (head[0] != dim || (int)head[1] != metric)) {
    std::fclose(f);
    return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
  }
  ok = ok && std::fseek(f, 0, SEEK_END) == 0 && (uint64_t)std::ftell(f) == 24 + n * (8 + 4ull * dim) && std::fseek(f, 24, SEEK_SET) == 0;
  bk_index* h = nullptr;
  if (ok) {
    h = make(dim, metric, params_json);
    h->ids.resize(n);
    h->rows.resize(n * dim);
    ok = std::fread(h->ids.data(), 8, n, f) == n && std::fread(h->rows.data(), 4, n * dim, f) == n * dim;
  }
  std::fclose(f);
  if (!ok) {
    delete h;
    return fail(nullptr, BK_E_IO, "the file is damaged");
  }
  for (size_t i = 0; i < n; ++i) h->at[h->ids[i]] = i;
  *out = h;
  return BK_OK;
  GUARD_END(nullptr)
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  GUARD_BEGIN
  if (!h || (n && (!ids || !vectors))) return fail(h, BK_E_ARG, "NULL argument");
  if (!h->ids.empty()) return fail(h, BK_E_STATE, "the index holds rows");
  for (uint64_t i = 0; i < n; ++i) {
    const int rc = append(h, ids[i], vectors + i * h->dim);
    if (rc != BK_OK) {
      h->rows.clear();
      h->ids.clear();
      h->at.clear();
      return rc;
    }
  }
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  GUARD_BEGIN
  if (!h) return fail(h, BK_E_ARG, "no index");
  return append(h, id, vector);
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t id, const float* vector) {
  GUARD_BEGIN
  if (!h || !vector) return fail(h, BK_E_ARG, "NULL argument");
  const auto it = h->at.find(id);
  if (it == h->at.end()) return fail(h, BK_E_NOT_FOUND, "the id is not live");
  h->query.resize(h->dim);
  if (!prepare(h->dim, h->metric, vector, h->query.data())) return fail(h, BK_E_ARG, "vector is not finite, or zero under cosine");
  std::copy(h->query.begin(), h->query.end(), h->rows.begin() + it->second * h->dim);
  return BK_OK;
  GUARD_END(h)
}

int bk_remove(bk_index* h, uint64_t id) {
  GUARD_BEGIN
  if (!h) return fail(h, BK_E_ARG, "no index");
  const auto it = h->at.find(id);
  if (it == h->at.end()) return fail(h, BK_E_NOT_FOUND, "the id is not live");
  const size_t i = it->second, last = h->ids.size() - 1;
  h->at.erase(it);
  if (i != last) {
    std::copy(h->rows.begin() + last * h->dim, h->rows.end(), h->rows.begin() + i * h->dim);
    h->ids[i] = h->ids[last];
    h->at[h->ids[i]] = i;
  }
  h->ids.pop_back();
  h->rows.resize(last * h->dim);
  return BK_OK;
  GUARD_END(h)
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
  GUARD_BEGIN
  if (!h || !query || !out_ids || !out_distances || !out_n || k == 0 || std::isnan(effort)) return fail(h, BK_E_ARG, "bad argument");
  h->query.resize(h->dim);
  if (!prepare(h->dim, h->metric, query, h->query.data())) return fail(h, BK_E_ARG, "query is not finite, or zero under cosine");
  h->hits.clear();
  for (size_t i = 0; i < h->ids.size(); ++i) h->hits.emplace_back(distance(h, h->query.data(), h->rows.data() + i * h->dim), h->ids[i]);
  const size_t n = std::min<size_t>(k, h->hits.size());
  std::partial_sort(h->hits.begin(), h->hits.begin() + n, h->hits.end());
  for (size_t i = 0; i < n; ++i) {
    out_distances[i] = h->hits[i].first;
    out_ids[i] = h->hits[i].second;
  }
  *out_n = (uint32_t)n;
  return BK_OK;
  GUARD_END(h)
}

int bk_maintain(bk_index* h, uint64_t budget_us, uint32_t* did_work) {
  (void)budget_us;
  if (!h || !did_work) return fail(h, BK_E_ARG, "bad argument");
  *did_work = 0;
  return BK_OK;
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  GUARD_BEGIN
  if (!h) return fail(h, BK_E_ARG, "no index");
  const std::string s = "{\"rows\":" + std::to_string(h->ids.size()) + ",\"code_bits\":32,\"saved_full_vector_bytes\":" +
                        std::to_string(h->rows.size() * 4) + "}";
  if (needed) *needed = s.size() + 1;
  if (!buf || cap < s.size() + 1) return fail(h, BK_E_ARG, "the buffer is too small");
  std::memcpy(buf, s.c_str(), s.size() + 1);
  return BK_OK;
  GUARD_END(h)
}

int bk_save(bk_index* h, const char* path) {
  GUARD_BEGIN
  if (!h || !path) return fail(h, BK_E_ARG, "NULL argument");
  FILE* f = std::fopen(path, "wbx");
  if (!f) return fail(h, BK_E_IO, "the path exists or cannot be made");
  const uint32_t head[2] = {h->dim, (uint32_t)h->metric};
  const uint64_t n = h->ids.size();
  bool ok = std::fwrite(kMagic, 1, 8, f) == 8 && std::fwrite(head, 4, 2, f) == 2 && std::fwrite(&n, 8, 1, f) == 1 &&
            std::fwrite(h->ids.data(), 8, n, f) == n && std::fwrite(h->rows.data(), 4, h->rows.size(), f) == h->rows.size();
  ok = ok && std::fflush(f) == 0 && fsync(fileno(f)) == 0;
  ok = std::fclose(f) == 0 && ok;
  if (!ok) return fail(h, BK_E_IO, "the write failed");
  return BK_OK;
  GUARD_END(h)
}

const char* bk_last_error(bk_index* h) { return tls_owner == h ? tls_error.c_str() : ""; }

int bk_close(bk_index* h) {
  delete h;
  return BK_OK;
}

}  // extern "C"
