// vsag (HGraph) behind the C interface of bakeoff.h. C++ adapter over vsag's C++ API at the release in PIN (Apache-2.0); the source is
// fetched by fetch.sh and built by build-deps.sh, never copied here. The C API of vsag is not used: at this release it has no remove.
//
// params: {"base":"sq8"|"sq4"|"sq8_uniform"|"sq4_uniform"|"fp16"|"fp32"|"rabitq8", "rerank":"fp16"|"fp32"|"none", "max_degree":32, "ef_construction":200, "remove_batch":1, "graph_type":"nsw"|"odescent"}.
//   base       the codes the graph walk reads (sq8 and sq4 are trained per dimension, once, in bk_build)
//   rerank     the exact copy that the final candidates are scored with again ("use_reorder"); "none": the codes are all that is stored
//   max_degree out-degree of the base layer (the layers above get max_degree / 2), the same meaning as R of DiskANN3 and 2*M of hnswlib and FAISS
//   remove_batch  deletes per FORCE_REMOVE call, 1..100000 (below); 0 = never: vsag's default delete, the marked rows stay stored and are searched through
//   graph_type   how bk_build makes the graph: "nsw" (vsag's default, rows inserted one by one) or "odescent"; later adds are nsw inserts either way
// Memory: vsag allocates codes and graph in whole zero-filled blocks, by default of 128 MiB (include/vsag/options.h). A force remove frees the last
// block as soon as the rows end below it, and the next add allocates it again. The adapter sets 2 MiB (vsag::Options::set_block_size_limit, a
// documented option): less unused memory at small sizes and no 128 MiB allocation inside a call.
// Build: with nsw and more than 65,536 rows, bk_build gives vsag a random 65,536 of them first (its Build, which trains the codes on at most that
// many rows of the first batch) and Adds the rest in chunks, so that under cosine no second copy of all rows is held. odescent needs one Build.
// The graph is built on the exact copy when there is one, else on the codes (vsag's default, build_by_base false).
// Deletes: bk_remove only marks (MARK_REMOVE: searches walk through the row and never return it). bk_maintain, on the driver's second thread, then
// takes remove_batch marked rows and removes them with one FORCE_REMOVE call ("support_force_remove", "use_reverse_edges"): their neighbours are
// pruned again, the last rows move into the holes, and the storage shrinks (whole blocks are returned). One call is one "full_cleanup" in bk_stats,
// with its wall and CPU time; "dead_rows" are the marked rows still stored. The shrink leaves the capacity at the exact row count, so the next Add
// resizes (new neighbour locks and visited lists for every row: about 13 ms at 1,000,000 rows).
// Beside what a batch runs: HGraph declares SUPPORT_ADD_SEARCH_DELETE_CONCURRENT for this index (src/algorithm/hgraph/hgraph_build.cpp,
// InitFeatures), and adds and searches take force_remove_mutex_ shared while the batch takes it alone, so vsag makes them wait. It declares
// nothing for a remove beside a remove, and CheckIdExist reads the label map without a lock, so the adapter's write_mu lets bk_add, bk_remove,
// a batch, and bk_stats run one at a time, in the order they came; that wait counts in the latency of the call. A bk_maintain call removes a whole
// batch whatever budget_us says: remove_batch sets how long it runs.
// malloc_trim(0) runs once, after the build. Not after a batch: measured at 16 rows a batch, it returned 20 KB a batch on average (above 1 MB in 2 of
// 394), because a stream that adds as much as it removes returns no block.
// vsag adds a marked label again as a second row under the same label, and FORCE_REMOVE of that label would then take the new row. So an id that is
// added while its old row waits gets a fresh internal label (from 2^62 up; ids must be below 2^62) that searches translate back.
// vsag does not save its marks, so bk_save first removes the pending rows (a save changes the graph) and writes the fresh labels to labels.txt.
// base "rabitq8" (vsag's split RaBitQ codes in its "fused" datacell: a 1-bit filter code and 7 more bits, 800 bytes a row at 768 dimensions before
// the graph) is the exception: vsag's other split layout cannot add to a built index without the full vectors, and the fused one has no force
// remove. So its deletes are never followed by a batch, whatever remove_batch says: the marked rows stay in memory until a rebuild (there is none), a re-added id
// takes a new label, and bk_save writes the marks to marks.txt, which bk_load applies again.
// Updates: UpdateVector without force, as vsag's documentation (index_lifecycle.md) says: it rewrites the vector in place when no neighbour is nearer to the
// new vector than the old one is, and refuses otherwise; then the adapter removes and adds, two calls
// with nothing between them in the order of the caller. HGraph declares SUPPORT_UPDATE_VECTOR_CONCURRENT; the stream sends one operation at a time, so no search reads the row then.
// Threads: searches run beside adds and removes ("search_beside_write"). The library says so itself: HGraph declares SUPPORT_SEARCH_CONCURRENT,
// SUPPORT_ADD_SEARCH_CONCURRENT and SUPPORT_ADD_SEARCH_DELETE_CONCURRENT (src/algorithm/hgraph/hgraph_build.cpp at the commit in PIN), and a
// force remove takes its exclusive lock against searches. The adapter guards what it adds: the label maps and the error text.
// base "rabitq8": the fused datacell declares neither of the two ADD_SEARCH features (InitFeatures), so the adapter holds its own lock there, a
// search shared and an add or remove alone; the wait counts in the latency.
// Cosine: the adapter normalizes and uses vsag's L2 on unit vectors (distance / 2 = 1 - cosine), as the FAISS adapter does. vsag's own "cosine"
// metric ranks codes by 1 - the inner product with the decoded row, whose length is not 1 (scalar_quantizer.cpp, ComputeDistImpl): at 100,000
// rows of 768 dimensions with sq8 codes and no rerank it stopped at recall 0.900, and L2 on the same unit rows reached 0.975. L2 is squared.
// Filtered search: vsag's own `Filter` class (include/vsag/filter.h) passed to `KnnSearch`, with `ValidRatio` set to the share of the live
// rows that pass, which the library uses to choose how to search; the adapter keeps the tag of each id and the count of each tag.
// `skip_ratio` is 0, not vsag's default 0.2: with the default the filtered walk passes over some rejected neighbors, and a row that had just been
// written was then not found by its owner (the "filtered search" conformance test failed under L2 in 7 to 20 of 20 runs over three param sets, and in 0 of 20 with 0).
// Training: the codes need data, so bk_add before any bk_build is BK_E_STATE ("add_before_build": false).
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <chrono>
#include <condition_variable>
#include <cstring>
#include <fstream>
#include <map>
#include <memory>
#include <mutex>
#include <numeric>
#include <random>
#include <shared_mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include <malloc.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include <vsag/vsag.h>

#include "simd/simd_status.h"  // private headers of the pinned source: which kernels the dispatch takes
namespace vsag {
SimdStatus setup_simd();
}

#include "../../include/bakeoff.h"
#include "../common/cpu.h"
#include "../common/tags.h"

#ifndef VSAG_TAG
#define VSAG_TAG "unknown"
#endif
#ifndef VSAG_COMMIT
#define VSAG_COMMIT "unknown"
#endif

namespace {

// the error text is per thread: a search and a write may fail at the same time, and each thread reads its own
thread_local std::string tls_error;
thread_local const void* tls_owner = nullptr;  // the handle it belongs to, nullptr for bk_open and bk_load

struct Params {
  std::string base = "sq8", rerank = "fp16";
  size_t max_degree = 32, ef_construction = 200, remove_batch = 1;
  std::string graph_type = "nsw";
};

constexpr int64_t kFreshLabel = 1LL << 62;
constexpr uint64_t kBlockBytes = 2ULL << 20;  // vsag's allocation block (above)
constexpr uint64_t kTrainRows = 65536;        // vsag trains codes on at most this many rows (MAX_TRAIN_COUNT, src/common.h)
constexpr uint64_t kAddRows = 16384;          // rows of each later Add of a chunked build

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
  if (num(kv, "max_degree", 4, 128, &v, &bad)) prm->max_degree = (size_t)v;
  if (num(kv, "ef_construction", 1, 1000, &v, &bad)) prm->ef_construction = (size_t)v;
  auto pick = [&](const char* key, std::string* to, std::initializer_list<const char*> allowed) {
    auto it = kv.find(key);
    if (it == kv.end()) return;
    for (const char* a : allowed)
      if (it->second == a) { *to = a; return; }
    bad = true;
  };
  if (num(kv, "remove_batch", 0, 100000, &v, &bad)) prm->remove_batch = (size_t)v;
  pick("base", &prm->base, {"sq8", "sq4", "sq8_uniform", "sq4_uniform", "fp16", "fp32", "rabitq8"});
  pick("rerank", &prm->rerank, {"fp16", "fp32", "none"});
  pick("graph_type", &prm->graph_type, {"nsw", "odescent"});
  if (prm->base == "rabitq8" && !kv.count("rerank")) prm->rerank = "none";
  if (prm->base == "rabitq8" && prm->rerank != "none") bad = true;  // its rerank reads its own 8-bit code: rerank must be "none"
  return !bad && prm->max_degree <= prm->ef_construction;
}

}  // namespace

// first come, first served: std::mutex would let the maintenance thread, which asks again at once, take the lock batch after batch while a write waits
class FairMutex {
  std::mutex m;
  std::condition_variable turn;
  uint64_t next = 0, serving = 0;

 public:
  void lock() {
    std::unique_lock<std::mutex> lk(m);
    const uint64_t mine = next++;
    turn.wait(lk, [&] { return serving == mine; });
  }
  void unlock() {
    {
      std::lock_guard<std::mutex> lk(m);
      ++serving;
    }
    turn.notify_all();
  }
};

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  bool cosine = false;
  uint32_t threads = 1;
  Params prm;
  vsag::IndexPtr index;
  bool built = false;
  uint64_t force_removes = 0, remove_batches = 0, relabelled_adds = 0, in_place_updates = 0;
  double cleanup_ms = 0, cleanup_cpu_ms = 0;  // of the FORCE_REMOVE calls
  FairMutex write_mu;  // one of bk_add, bk_remove, a removal batch, bk_stats at a time (Deletes at the top)
  std::vector<int64_t> pending;               // labels marked, not yet force removed
  std::unordered_set<int64_t> pending_set;    // the same labels
  std::unordered_map<int64_t, int64_t> label_by_id, id_by_label;  // live rows whose label is not their id
  int64_t next_label = kFreshLabel;

  bool fused() const { return prm.base == "rabitq8"; }  // no add beside a search: see the top
  bool marks_only() const { return fused() || prm.remove_batch == 0; }  // no force remove: see the top

  int64_t label_of(uint64_t id) const {
    auto it = label_by_id.find((int64_t)id);
    return it == label_by_id.end() ? (int64_t)id : it->second;
  }
  // 2^62 and up are the fresh labels
  static uint64_t id_limit() { return (uint64_t)kFreshLabel; }
  bk_common::Tags tags;                               // for the filtered search
  std::unordered_map<uint32_t, uint64_t> tag_rows;    // live rows of each tag
  void retag(uint64_t id, uint32_t tag) {
    --tag_rows[tags.get(id)];
    ++tag_rows[tag];
    tags.set(id, tag);
  }
  std::shared_mutex labels_mu;        // searches read the label maps while a write changes them
  std::shared_mutex fused_mu;         // rabitq8 only: a write runs alone (see Threads at the top)
  std::atomic<int> fused_writers{0};  // a search waits while one is queued: glibc lets new readers pass a waiting writer
  std::atomic<bool> used_fresh{false};  // a fresh label was made or loaded: an unmapped one of 2^62 and up is not a row's id
};

namespace {

int fail(bk_index* h, int code, const std::string& msg) {
  tls_owner = h;
  tls_error = msg;
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                         \
  }                                                                                          \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("vsag: ") + e.what()); } \
  catch (...) { return fail(h, BK_E_INTERNAL, "vsag: unknown exception"); }

bool finite_vec(const float* v, uint32_t dim) {
  for (uint32_t i = 0; i < dim; ++i) if (!std::isfinite(v[i])) return false;
  return true;
}

bool has_length(const float* v, uint32_t dim) {
  double s = 0;
  for (uint32_t i = 0; i < dim; ++i) s += (double)v[i] * v[i];
  return s > 0 && std::isfinite(s);
}

std::string create_json(const bk_index* h) {
  const Params& p = h->prm;
  // rabitq8: vsag's split RaBitQ codes, 1 bit that the walk filters by and 7 more bits that the reorder reads ("x+y split", docs rabitq_split.md)
  const std::string codes = p.base == "rabitq8"
      ? "\"base_quantization_type\":\"rabitq\",\"precise_quantization_type\":\"rabitq\",\"rabitq_bits_per_dim_base\":1,"
        "\"rabitq_bits_per_dim_precise\":7,\"rabitq_bits_per_dim_query\":32,\"use_reorder\":true"
      : "\"base_quantization_type\":\"" + p.base + "\"";
  std::string s = std::string("{\"dtype\":\"float32\",\"metric_type\":\"") + "l2" + "\",\"dim\":" + std::to_string(h->dim) +
                  ",\"index_param\":{" + codes + ",\"max_degree\":" + std::to_string(p.max_degree) +
                  ",\"ef_construction\":" + std::to_string(p.ef_construction) + ",\"build_thread_count\":" + std::to_string(h->threads) +
                  "";
  if (h->fused()) s += ",\"rabitq_fused_datacell\":true";
  else if (!h->marks_only()) s += ",\"use_reverse_edges\":true,\"support_force_remove\":true";
  if (p.graph_type != "nsw") s += ",\"graph_type\":\"" + p.graph_type + "\"";
  if (p.rerank != "none") s += ",\"use_reorder\":true,\"precise_quantization_type\":\"" + p.rerank + "\"";
  return s + "}}";
}

bool new_index(bk_index* h, std::string* why) {
  auto made = vsag::Factory::CreateIndex("hgraph", create_json(h));
  if (!made.has_value()) { *why = "vsag create: " + made.error().message; return false; }
  h->index = made.value();
  return true;
}

double thread_cpu_ms() {
  timespec t{};
  clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t);
  return t.tv_sec * 1e3 + t.tv_nsec / 1e6;
}

// one FORCE_REMOVE call, so one shrink, for the `count` longest marked rows; the caller holds write_mu
int flush_removes(bk_index* h, size_t count) {
  if (count == 0) return BK_OK;
  const std::vector<int64_t> batch(h->pending.begin(), h->pending.begin() + count);
  const auto wall = std::chrono::steady_clock::now();
  const double cpu = thread_cpu_ms();
  auto r = h->index->Remove(batch, vsag::RemoveMode::FORCE_REMOVE);
  h->cleanup_ms += std::chrono::duration<double, std::milli>(std::chrono::steady_clock::now() - wall).count();
  h->cleanup_cpu_ms += thread_cpu_ms() - cpu;
  if (!r.has_value()) return fail(h, BK_E_INTERNAL, "vsag remove: " + r.error().message);
  if (r.value() != count)
    return fail(h, BK_E_INTERNAL, "vsag removed " + std::to_string(r.value()) + " of " + std::to_string(count) + " rows");
  h->force_removes += count;
  ++h->remove_batches;
  h->pending.erase(h->pending.begin(), h->pending.begin() + count);
  for (const int64_t label : batch) h->pending_set.erase(label);
  return BK_OK;
}

class OwnerFilter : public vsag::Filter {
 public:
  OwnerFilter(bk_index* h, uint32_t tag, float ratio) : h_(h), tag_(tag), ratio_(ratio) {}
  bool CheckValid(int64_t label) const override {
    if (label >= kFreshLabel && h_->used_fresh) {
      std::shared_lock<std::shared_mutex> lk(h_->labels_mu);
      auto it = h_->id_by_label.find(label);
      if (it == h_->id_by_label.end()) return false;
      label = it->second;
    }
    return h_->tags.get((uint64_t)label) == tag_;
  }
  float ValidRatio() const override { return ratio_; }

 private:
  bk_index* h_;
  uint32_t tag_;
  float ratio_;
};

vsag::DatasetPtr rows(const bk_index* h, int64_t n, const int64_t* ids, const float* vectors) {
  auto d = vsag::Dataset::Make();
  d->NumElements(n)->Dim(h->dim)->Ids(ids)->Float32Vectors(vectors)->Owner(false);
  return d;
}

// `n` rows of `dim` to unit length, from `in` to `out` (which may be the same memory)
void normalize(const float* in, float* out, uint64_t n, uint32_t dim) {
  for (uint64_t i = 0; i < n; ++i, in += dim, out += dim) {
    double s = 0;
    for (uint32_t j = 0; j < dim; ++j) s += (double)in[j] * in[j];
    const double scale = 1.0 / std::sqrt(s);  // in double: of a tiny row it does not fit a float
    for (uint32_t j = 0; j < dim; ++j) out[j] = (float)(in[j] * scale);
  }
}

// the rows as the index takes them: under cosine a copy of unit length (the caller has checked that each has a length)
const float* unit(const bk_index* h, const float* v, uint64_t n, std::vector<float>& buf) {
  if (!h->cosine) return v;
  buf.resize(n * h->dim);
  normalize(v, buf.data(), n, h->dim);
  return buf.data();
}

// Build of n checked rows: in one call, or (nsw, more than kTrainRows rows) a random kTrainRows of them and then the rest in Adds of kAddRows
int build_rows(bk_index* h, uint64_t n, const std::vector<int64_t>& labels, const float* vectors) {
  const bool parts = h->prm.graph_type == "nsw" && n > kTrainRows;
  std::vector<uint64_t> order;  // the rows as they are handed over: the random first part, then the others as they came
  if (parts) {
    std::vector<uint64_t> all(n);
    std::iota(all.begin(), all.end(), 0);
    std::mt19937_64 rng(n);
    for (uint64_t i = 0; i < kTrainRows; ++i) std::swap(all[i], all[i + rng() % (n - i)]);
    std::vector<bool> first(n, false);
    for (uint64_t i = 0; i < kTrainRows; ++i) first[all[i]] = true;
    order.assign(all.begin(), all.begin() + kTrainRows);
    for (uint64_t i = 0; i < n; ++i)
      if (!first[i]) order.push_back(i);
  }
  std::vector<float> part_rows, normalized;  // one of the two is filled: the parts, or all rows under cosine
  std::vector<int64_t> ids;
  for (uint64_t at = 0; at < n;) {
    const uint64_t m = !parts ? n : at == 0 ? kTrainRows : std::min(kAddRows, n - at);
    const float* v = vectors;
    const int64_t* l = labels.data();
    if (parts) {
      if (at == kTrainRows) std::vector<float>().swap(part_rows);  // the later parts are smaller: give the first one's memory back
      part_rows.resize(m * h->dim);
      ids.resize(m);
      for (uint64_t i = 0; i < m; ++i) {
        const float* from = vectors + order[at + i] * h->dim;
        if (h->cosine)
          normalize(from, &part_rows[i * h->dim], 1, h->dim);
        else
          std::memcpy(&part_rows[i * h->dim], from, h->dim * sizeof(float));
        ids[i] = labels[order[at + i]];
      }
      v = part_rows.data();
      l = ids.data();
    } else {
      v = unit(h, vectors, n, normalized);
    }
    auto part = rows(h, (int64_t)m, l, v);
    auto r = at == 0 ? h->index->Build(part) : h->index->Add(part);
    if (!r.has_value()) return fail(h, BK_E_INTERNAL, "vsag build: " + r.error().message);
    if (!r.value().empty()) return fail(h, BK_E_INTERNAL, "vsag build rejected " + std::to_string(r.value().size()) + " rows");
    at += m;
  }
  return BK_OK;
}

int make(uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out, const char* load_path) {
  if (!out) return fail(nullptr, BK_E_ARG, "out is NULL");
  *out = nullptr;
  if (dim == 0 || dim > 65536) return fail(nullptr, BK_E_ARG, "dim must be 1..65536");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  static const bool initialized = [] { vsag::Options::Instance().logger()->SetLevel(vsag::Logger::kERR); vsag::Options::Instance().set_block_size_limit(kBlockBytes); vsag::init(); return true; }();
  (void)initialized;
  auto h = std::make_unique<bk_index>();
  h->dim = dim; h->metric = metric; h->cosine = metric == BK_METRIC_COSINE; h->threads = threads;
  if (!parse_params(params, &h->prm)) return fail(nullptr, BK_E_ARG, "params: broken JSON or a value out of range");
  if (load_path) {
    size_t fresh_labels = 0;  // meta.txt says how many pairs labels.txt must hold
    std::ifstream meta(std::string(load_path) + "/meta.txt");
    std::string tag, base, rerank;
    uint32_t sdim = 0;
    int smetric = -1;
    size_t md = 0, ef = 0;
    if (!(meta >> tag >> sdim >> smetric >> base >> rerank >> md >> ef) || tag != "bk-vsag-2") return fail(nullptr, BK_E_IO, "no saved vsag index at this path");
    if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
    if (!(meta >> fresh_labels)) fresh_labels = 0;
    const std::string graph_type = h->prm.graph_type;
    h->prm = Params{base, rerank, md, ef, h->prm.remove_batch};  // the batch size is the caller's, not the saved index's
    h->prm.graph_type = graph_type;
    std::string why;
    if (!new_index(h.get(), &why)) return fail(nullptr, BK_E_IO, why);
    std::ifstream in(std::string(load_path) + "/index.vsag", std::ios::binary);
    if (!in) return fail(nullptr, BK_E_IO, "no index.vsag at this path");
    auto r = h->index->Deserialize(in);
    if (!r.has_value()) return fail(nullptr, BK_E_IO, "vsag load: " + r.error().message);
    h->built = true;
    h->tag_rows[0] = (uint64_t)h->index->GetNumElements();  // tags do not survive a load: every row is tag 0
    std::ifstream labels(std::string(load_path) + "/labels.txt");
    for (size_t i = 0; i < fresh_labels; ++i) {
      int64_t id = 0, label = 0;
      if (!(labels >> id >> label)) return fail(nullptr, BK_E_IO, "labels.txt is missing or short");
      h->used_fresh = true;
      h->label_by_id[id] = label;
      h->id_by_label[label] = id;
      h->next_label = std::max(h->next_label, label + 1);
    }
    if (h->marks_only()) {
      std::ifstream marks(std::string(load_path) + "/marks.txt");
      size_t count = 0;
      if (!(marks >> count)) return fail(nullptr, BK_E_IO, "marks.txt is missing or short");
      for (size_t i = 0; i < count; ++i) {
        int64_t label = 0;
        if (!(marks >> label)) return fail(nullptr, BK_E_IO, "marks.txt is missing or short");
        h->pending.push_back(label);
        h->pending_set.insert(label);
        if (label >= kFreshLabel) {  // a marked row holds it: it is never given out again
          h->used_fresh = true;
          h->next_label = std::max(h->next_label, label + 1);
        }
      }
      h->tag_rows[0] -= std::min<uint64_t>(h->tag_rows[0], count);
      if (count) {
        auto removed = h->index->Remove(h->pending, vsag::RemoveMode::MARK_REMOVE);
        if (!removed.has_value() || removed.value() != count) return fail(nullptr, BK_E_IO, "cannot apply the saved marks");
      }
    }
  } else if (std::string why; !new_index(h.get(), &why)) {
    return fail(nullptr, BK_E_ARG, why);
  }
  *out = h.release();
  return BK_OK;
}

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

static std::string library_simd() {
  const vsag::SimdStatus s = vsag::setup_simd();
  std::string out;
  if (s.dist_support_avx2 && s.runtime_has_avx2) out += "\"avx2\"";
  if (s.dist_support_avx512f && s.runtime_has_avx512f) out += out.empty() ? "\"avx512\"" : ",\"avx512\"";
  return "[" + out + "]";
}

const char* bk_capabilities(void) {
  static const std::string caps = std::string("{" BK_CPU_FEATURES_JSON ",\"library_simd\":") + library_simd() + ",\"name\":\"vsag\",\"version\":\"" VSAG_TAG "\",\"commit\":\"" VSAG_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[4,8,16,32],\"code_note\":\"HGraph; scalar codes trained per dimension, or base rabitq8: a 1-bit RaBitQ filter code and 7 more bits\","
         "\"rerank\":\"a float16 (or float32) copy in ram, or none: by params\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":true,\"native_delete\":true,"
         "\"delete_note\":\"a delete only marks (never returned by a search); bk_maintain force removes remove_batch marked rows in one call: "
         "neighbours are pruned again, the last rows move into the holes, storage shrinks. base rabitq8 or remove_batch 0: the marks stay, the space is not reclaimed\","
         "\"search_beside_write\":true,"
         "\"filters\":true,\"add_before_build\":false,\"maintain\":true,\"maintain_concurrent\":true,\"persist\":true,"
         "\"effort_name\":\"ef_search\",\"effort_grid\":[10,20,30,40,60,80,100,120,160,200,240,320,400,480,640,800,1000],\"effort_auto\":false,\"abi\":1}";
  return caps.c_str();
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
  } catch (const std::exception& e) {
    return fail(nullptr, BK_E_IO, std::string("vsag load: ") + e.what());
  } catch (...) {
    return fail(nullptr, BK_E_IO, "vsag load failed");
  }
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (n && (!ids || !vectors)) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  if (h->built) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  if (n == 0) return BK_OK;
  std::vector<int64_t> labels(n);
  {
    std::unordered_set<uint64_t> seen;
    seen.reserve(n * 2);
    for (uint64_t i = 0; i < n; ++i) {
      if (ids[i] >= h->id_limit()) return fail(h, BK_E_ARG, "id too large (below 2^62)");
      if (!seen.insert(ids[i]).second) return fail(h, BK_E_ARG, "duplicate id in bk_build");
      labels[i] = (int64_t)ids[i];
    }
  }
  for (uint64_t i = 0; i < n; ++i) {
    const float* v = vectors + i * h->dim;
    if (!finite_vec(v, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
    if (h->cosine && !has_length(v, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");
  }
  if (int rc = build_rows(h, n, labels, vectors); rc != BK_OK) return rc;
  malloc_trim(0);  // what the build used and freed goes back to the system, once
  h->built = true;
  h->tag_rows[0] += n;
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (id >= h->id_limit()) return fail(h, BK_E_ARG, "id too large (below 2^62)");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (h->cosine && !has_length(vector, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");
  if (!h->built) return fail(h, BK_E_STATE, "the codes are trained in bk_build: add before build is not supported");
  std::lock_guard<FairMutex> writing(h->write_mu);
  if (h->index->CheckIdExist(h->label_of(id))) return fail(h, BK_E_EXISTS, "id is live");
  // the id's own label is taken while its old row is still stored
  const bool fresh = h->pending_set.count((int64_t)id) != 0;
  const int64_t label = fresh ? h->next_label : (int64_t)id;
  if (fresh) h->used_fresh = true;  // before the row is there for a search to find
  std::vector<float> normalized;
  auto part = rows(h, 1, &label, unit(h, vector, 1, normalized));
  std::unique_lock<std::shared_mutex> alone(h->fused_mu, std::defer_lock);
  if (h->fused()) { ++h->fused_writers; alone.lock(); --h->fused_writers; }
  auto r = h->index->Add(part);  // the lock stays until the label maps know the row
  if (!r.has_value()) return fail(h, BK_E_INTERNAL, "vsag add: " + r.error().message);
  if (!r.value().empty()) return fail(h, BK_E_INTERNAL, "vsag add rejected the row");
  h->tags.set(id, 0);
  ++h->tag_rows[0];
  if (fresh) {
    std::unique_lock<std::shared_mutex> lk(h->labels_mu);
    h->label_by_id[(int64_t)id] = label;
    h->id_by_label[label] = (int64_t)id;
    ++h->next_label;
    ++h->relabelled_adds;
  }
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (id >= h->id_limit()) return fail(h, BK_E_ARG, "id too large (below 2^62)");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (h->cosine && !has_length(vector, h->dim)) return fail(h, BK_E_ARG, "a zero vector under cosine");
  uint32_t tag = 0;
  {
    std::lock_guard<FairMutex> writing(h->write_mu);
    const int64_t label = h->label_of(id);
    if (!h->built || !h->index->CheckIdExist(label)) return fail(h, BK_E_NOT_FOUND, "id is not live");
    tag = h->tags.get(id);
    if (!h->fused()) {
      std::vector<float> normalized;
      auto r = h->index->UpdateVector(label, rows(h, 1, &label, unit(h, vector, 1, normalized)), false);
      if (!r.has_value()) return fail(h, BK_E_INTERNAL, "vsag update: " + r.error().message);
      if (r.value()) { ++h->in_place_updates; return BK_OK; }
    }
  }
  // the new vector is too far from the old one: vsag's documentation (index_lifecycle.md) says to remove and add
  if (int rc = bk_remove(h, id); rc != BK_OK) return rc;
  if (int rc = bk_add(h, id, vector); rc != BK_OK) return rc;
  if (tag != 0) {
    std::lock_guard<FairMutex> writing(h->write_mu);
    h->retag(id, tag);
  }
  return BK_OK;
  GUARD_END(h)
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (id >= h->id_limit()) return fail(h, BK_E_ARG, "id too large (below 2^62)");
  std::lock_guard<FairMutex> writing(h->write_mu);
  const int64_t label = h->label_of(id);
  if (!h->built || !h->index->CheckIdExist(label)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  std::unique_lock<std::shared_mutex> alone(h->fused_mu, std::defer_lock);
  if (h->fused()) { ++h->fused_writers; alone.lock(); --h->fused_writers; }
  auto r = h->index->Remove(label, vsag::RemoveMode::MARK_REMOVE);
  if (alone.owns_lock()) alone.unlock();
  if (!r.has_value()) return fail(h, BK_E_INTERNAL, "vsag remove: " + r.error().message);
  if (r.value() != 1) return fail(h, BK_E_INTERNAL, "vsag removed " + std::to_string(r.value()) + " rows");
  --h->tag_rows[h->tags.get(id)];
  if (label != (int64_t)id) {
    std::unique_lock<std::shared_mutex> lk(h->labels_mu);
    h->label_by_id.erase((int64_t)id);
    h->id_by_label.erase(label);
  }
  h->pending.push_back(label);
  h->pending_set.insert(label);
  return BK_OK;
  GUARD_END(h)
}

static int search_rows(bk_index* h, const float* query, uint32_t k, double effort, const uint32_t* tag, uint64_t* out_ids, float* out_distances,
                       uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!query || !out_ids || !out_distances || !out_n) return fail(h, BK_E_ARG, "NULL argument");
  if (k == 0) return fail(h, BK_E_ARG, "k must be >= 1");
  if (!(effort > 0) || !std::isfinite(effort)) return fail(h, BK_E_ARG, "effort must be a positive number");
  if (!finite_vec(query, h->dim)) return fail(h, BK_E_ARG, "the query has a non-finite component");
  *out_n = 0;
  if (h->cosine && !has_length(query, h->dim)) return fail(h, BK_E_ARG, "a zero query under cosine");
  if (!h->built || h->index->GetNumElements() == 0) return BK_OK;
  size_t ef = std::max<size_t>((size_t)std::min(effort, 1e7), k);
  auto q = vsag::Dataset::Make();
  std::vector<float> normalized;
  q->NumElements(1)->Dim(h->dim)->Float32Vectors(unit(h, query, 1, normalized))->Owner(false);
  // rabitq_one_bit_search: the documented path of split codes, where the 1-bit lower bound decides which rows get the 8-bit distance
  const std::string how = "{\"hgraph\":{\"ef_search\":" + std::to_string(ef) + (h->prm.base == "rabitq8" ? ",\"rabitq_one_bit_search\":true" : "") +
                          (tag ? ",\"skip_ratio\":0}}" : "}}");
  auto search = [&]() {
    if (!tag) return h->index->KnnSearch(q, k, how);
    const float ratio = (float)h->tag_rows[*tag] / (float)std::max<int64_t>(1, h->index->GetNumElements());
    return h->index->KnnSearch(q, k, how, std::make_shared<OwnerFilter>(h, *tag, std::min(ratio, 1.0f)));
  };
  std::shared_lock<std::shared_mutex> beside(h->fused_mu, std::defer_lock);
  if (h->fused()) {
    while (h->fused_writers.load()) std::this_thread::yield();
    beside.lock();
  }
  auto r = search();
  if (beside.owns_lock()) beside.unlock();
  if (!r.has_value()) return fail(h, BK_E_INTERNAL, "vsag search: " + r.error().message);
  const auto& res = r.value();
  uint32_t n = (uint32_t)std::min<int64_t>(res->GetDim(), k);
  uint32_t kept = 0;
  for (uint32_t i = 0; i < n; ++i) {
    int64_t label = res->GetIds()[i];
    if (label >= kFreshLabel) {
      std::shared_lock<std::shared_mutex> lk(h->labels_mu);
      auto it = h->id_by_label.find(label);
      if (it != h->id_by_label.end()) label = it->second;
      else if (h->used_fresh) continue;  // removed, or not yet entered, by a write that runs beside this search
    }
    out_ids[kept] = (uint64_t)label;
    out_distances[kept] = h->cosine ? res->GetDistances()[i] / 2 : res->GetDistances()[i];
    ++kept;
  }
  *out_n = kept;
  return BK_OK;
  GUARD_END(h)
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
  return search_rows(h, query, k, effort, nullptr, out_ids, out_distances, out_n);
}

int bk_search_filtered(bk_index* h, const float* query, uint32_t k, double effort, uint32_t tag, uint64_t* out_ids, float* out_distances,
                       uint32_t* out_n) {
  return search_rows(h, query, k, effort, &tag, out_ids, out_distances, out_n);
}

int bk_build_tagged(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors, const uint32_t* tags) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (n && !tags) return fail(h, BK_E_ARG, "tags is NULL");
  GUARD_BEGIN
  if (int rc = bk_build(h, n, ids, vectors); rc != BK_OK) return rc;
  for (uint64_t i = 0; i < n; ++i) h->retag(ids[i], tags[i]);
  return BK_OK;
  GUARD_END(h)
}

int bk_add_tagged(bk_index* h, uint64_t id, const float* vector, uint32_t tag) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (int rc = bk_add(h, id, vector); rc != BK_OK) return rc;
  h->retag(id, tag);
  return BK_OK;
  GUARD_END(h)
}

int bk_maintain(bk_index* h, uint64_t, uint32_t* did_work) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (!did_work) return fail(h, BK_E_ARG, "did_work is NULL");
  *did_work = 0;
  GUARD_BEGIN
  if (h->marks_only()) return BK_OK;
  std::lock_guard<FairMutex> writing(h->write_mu);
  if (h->pending.size() < h->prm.remove_batch) return BK_OK;  // one whole batch a call; the rest waits and is counted in dead_rows
  if (int rc = flush_removes(h, h->prm.remove_batch); rc != BK_OK) return rc;
  *did_work = 1;
  return BK_OK;
  GUARD_END(h)
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  std::lock_guard<FairMutex> writing(h->write_mu);
  const int bits = h->prm.base.rfind("sq8", 0) == 0 || h->prm.base == "rabitq8" ? 8 : h->prm.base.rfind("sq4", 0) == 0 ? 4 : h->prm.base == "fp16" ? 16 : 32;
  // the full-precision rows that bk_save writes: the exact copy (params rerank), and the walked rows themselves with base fp16 or fp32
  const uint64_t width = (h->prm.rerank == "fp32" ? 4 : h->prm.rerank == "fp16" ? 2 : 0) + (h->prm.base == "fp32" ? 4 : h->prm.base == "fp16" ? 2 : 0);
  const uint64_t full = (h->built ? (uint64_t)h->index->GetNumElements() : 0) * h->dim * width;
  std::string s = "{\"saved_full_vector_bytes\":" + std::to_string(full) + ",\"code_bits\":" + std::to_string(bits) + ",\"base\":\"" + h->prm.base + "\",\"rerank\":\"" + h->prm.rerank +
                  "\",\"elements\":" + std::to_string(h->built ? h->index->GetNumElements() : 0) +
                  ",\"max_degree\":" + std::to_string(h->prm.max_degree) + ",\"ef_construction\":" + std::to_string(h->prm.ef_construction) +
                  ",\"force_removes\":" + std::to_string(h->force_removes) + ",\"adapter_write_lock\":" + (h->fused() ? "true" : "false") + ",\"remove_batch\":" + std::to_string(h->prm.remove_batch) + ",\"graph_type\":\"" + h->prm.graph_type + "\",\"block_bytes\":" + std::to_string(kBlockBytes) +
                  ",\"remove_batches\":" + std::to_string(h->remove_batches) + ",\"removes_pending\":" + std::to_string(h->pending.size()) +
                  ",\"in_place_updates\":" + std::to_string(h->in_place_updates) + ",\"relabelled_adds\":" + std::to_string(h->relabelled_adds) +
                  ",\"dead_rows\":" + std::to_string(h->pending.size()) + ",\"full_cleanups\":" + std::to_string(h->remove_batches) +
                  ",\"full_cleanup_ms\":" + std::to_string((uint64_t)h->cleanup_ms) + ",\"full_cleanup_cpu_ms\":" + std::to_string((uint64_t)h->cleanup_cpu_ms) +
                  ",\"bytes_held\":" + std::to_string(h->built ? h->index->GetMemoryUsage() : 0) +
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
    std::lock_guard<FairMutex> writing(h->write_mu);
    if (!h->marks_only()) {
      if (int rc = flush_removes(h, h->pending.size()); rc != BK_OK) return rc;  // vsag does not save its marks: the rows would come back
    }
    if (mkdir(path, 0777) != 0) return fail(h, BK_E_IO, "cannot create the directory");
    std::ofstream out(std::string(path) + "/index.vsag", std::ios::binary);
    auto r = h->index->Serialize(out);
    if (!r.has_value()) return fail(h, BK_E_IO, "vsag save: " + r.error().message);
    out.close();
    std::ofstream meta(std::string(path) + "/meta.txt");
    meta << "bk-vsag-2 " << h->dim << " " << h->metric << " " << h->prm.base << " " << h->prm.rerank << " " << h->prm.max_degree << " "
         << h->prm.ef_construction;
    if (!h->label_by_id.empty()) meta << " " << h->label_by_id.size();
    meta << "\n";
    meta.close();
    if (!h->label_by_id.empty()) {
      std::ofstream labels(std::string(path) + "/labels.txt");
      for (const auto& [id, label] : h->label_by_id) labels << id << " " << label << "\n";
      labels.close();
      if (!labels) return fail(h, BK_E_IO, "cannot write the labels");
    }
    if (h->marks_only()) {
      std::ofstream marks(std::string(path) + "/marks.txt");
      marks << h->pending.size() << "\n";
      for (const int64_t label : h->pending) marks << label << "\n";
      marks.close();
      if (!marks) return fail(h, BK_E_IO, "cannot write the marks");
    }
    if (!out || !meta) return fail(h, BK_E_IO, "cannot write the index");
    return BK_OK;
  } catch (const std::exception& e) {
    return fail(h, BK_E_IO, std::string("vsag save: ") + e.what());
  } catch (...) {
    return fail(h, BK_E_IO, "vsag save failed");
  }
}

const char* bk_last_error(bk_index* h) { return h == tls_owner ? tls_error.c_str() : ""; }

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
