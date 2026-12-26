// RaBitQ-Library's HNSW behind the C interface of bakeoff.h. Apache-2.0 library, pinned in PIN, built by the Makefile
// from the fetched source (not vendored). The public class `rabitqlib::HnswIndex` is used as documented (docs/docs/index/hnsw.md and usage.md).
//
// Codes. The index stores RaBitQ codes of `nbits` bits per component (params "nbits", 1 to 9; the benchmark runs 4 and 8) and no raw vector:
// results are ranked by the distance estimate from the codes, with no rerank. M = 16 (32 base links), ef_construction = 200, 16 centroids
// (the library's default), seed 100. Cosine is the library's own cosine metric. The library needs dim >= 64: smaller vectors are padded with
// zeros, which changes neither squared L2 nor cosine.
//
// The first add into an empty graph trains the centroids and links the rows by exact distances from the caller's buffer; every later add links
// through the stored codes (the library's "How added points are linked"). bk_build of up to "build_batch" rows is that first add; a larger one
// trains on a sample and adds in batches (below). `add_before_build` is false.
//
// Deletes. `remove` only marks: the row keeps its codes, links and slot, the search walks through it and never returns it, and a later add
// does not reuse the slot. The adapter adds no filter. Space comes back only by building the graph again from the live rows, which bk_maintain
// does once `rebuild_dead_frac` (default 0.1, the rule of the FAISS HNSW adapter) of the stored rows are marked: on the maintenance thread,
// with the threads of the build, beside the searches and writes, which the old graph keeps serving. The writes made meanwhile are replayed into
// the new graph before the swap, the last few (kReplayStep) under the lock, or all that is left after kMaxRounds. The library keeps no raw
// vector to rebuild from, so the adapter keeps the pointers of the vectors in the driver's block of rows (`borrows_vectors`), as an application
// would read them back from its own store; bk_stats reports the size of the vectors the caller has to keep for that as "borrowed_bytes".
// After bk_load the pointers are gone, so a loaded index is not rebuilt while a loaded row is live.
//
// Room. A graph that the adapter builds is reserved for the rows it will hold until its own rebuild (room_for, params "reserve_factor"), and the
// reserved slots are resident. A loaded index keeps the capacity its file has (the library saves it) and gets no new reserve, and one
// built from no rows gets no room. bk_stats counts a "capacity_doublings" when an add found no room all the same, and reports "full_cleanups"
// (the rebuilds), "full_cleanup_ms", and "full_cleanup_cpu_ms", cumulative since bk_open.
//
// A build and a rebuild train the centroids on a sample and add the rows a batch at a time (params "build_batch", default 100000, and
// "rebuild_batch", default 10000), as the library advises: one add of all rows makes a normalized copy of all of them, about 2.9 GiB at
// 1,000,000 rows of 768 dimensions. The sample is a tenth of the rows, at least 10,000 and 256 for each centroid, evenly over them. The price:
// only the first batch is linked by exact distances, the others through their codes, and it takes longer (a rebuild of 100,000 rows in ten
// batches about twice as long). The benchmark's settings line has 0 for a rebuild. 0 takes one block, and so does an index of no more rows than a batch. The old and the new graph are both held
// until the swap. After bk_build and after each rebuild the adapter calls malloc_trim(0), outside the lock, so that freed memory is returned.

#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <memory>
#include <mutex>
#include <shared_mutex>
#include <string>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include <malloc.h>
#include <pthread.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include <rabitqlib/index/hnsw_index.hpp>

#include "../../include/bakeoff.h"
#include <rabitqlib/utils/cpu_features.hpp>

#include "../common/cpu.h"

#ifndef RABITQ_TAG
#define RABITQ_TAG "unknown"
#endif
#ifndef RABITQ_COMMIT
#define RABITQ_COMMIT "unknown"
#endif

namespace {

thread_local std::string tls_error;

struct Params {
  size_t nbits = 8, M = 16, ef_construction = 200, num_clusters = 16, seed = 100;
  double rebuild_dead_frac = 0.1;
  size_t build_batch = 100000;   // rows bk_build adds at a time; 0: all in one block
  size_t rebuild_batch = 10000;  // rows a rebuild copies and adds at a time; 0: all in one block
  double reserve_factor = 0;     // slots reserved for each row of a build; 0: what rebuild_dead_frac needs (room_for)
};

// a flat JSON object of numbers, strings, booleans and null; unknown keys are ignored; false on anything malformed
struct Json {
  const char* p;
  const char* end;
  void ws() { while (p < end && std::isspace((unsigned char)*p)) ++p; }
  bool eat(char c) { ws(); if (p < end && *p == c) { ++p; return true; } return false; }
  bool str(std::string* out) {
    if (!eat('"')) return false;
    while (p < end && *p != '"') {
      if (*p == '\\') return false;  // no key of ours needs an escape
      if (out) out->push_back(*p);
      ++p;
    }
    return p < end && *p++ == '"';
  }
  bool parse(Params* out) {
    if (!eat('{')) return false;
    if (eat('}')) { ws(); return p == end; }
    for (;;) {
      std::string key;
      if (!str(&key) || !eat(':')) return false;
      ws();
      bool is_num = false;
      double v = 0;
      if (p < end && *p == '"') {
        if (!str(nullptr)) return false;
      } else if (end - p >= 4 && (!std::strncmp(p, "true", 4) || !std::strncmp(p, "null", 4))) {
        p += 4;
      } else if (end - p >= 5 && !std::strncmp(p, "false", 5)) {
        p += 5;
      } else {
        char* e = nullptr;
        v = std::strtod(p, &e);
        if (e == p || !std::isfinite(v)) return false;
        p = e;
        is_num = true;
      }
      size_t* dst = key == "nbits" ? &out->nbits : key == "M" ? &out->M : key == "ef_construction" ? &out->ef_construction
                    : key == "num_clusters" ? &out->num_clusters : key == "random_seed" ? &out->seed
                    : key == "rebuild_batch" ? &out->rebuild_batch : key == "build_batch" ? &out->build_batch : nullptr;
      if (dst) {
        if (!is_num || !(v >= 0 && v <= 4294967295.0)) return false;
        *dst = (size_t)v;
      } else if (key == "reserve_factor") {
        if (!is_num || !(v == 0 || (v >= 1 && v <= 16))) return false;
        out->reserve_factor = v;
      } else if (key == "rebuild_dead_frac") {
        if (!is_num || !(v > 0 && v < 1)) return false;
        out->rebuild_dead_frac = v;
      }
      if (eat(',')) continue;
      if (eat('}')) { ws(); return p == end; }
      return false;
    }
  }
};

// one graph and the adapter's tables of it; the library's ids are 0, 1, 2 in the order of the adds
struct Graph {
  std::unique_ptr<rabitqlib::HnswIndex> ix;
  std::vector<uint64_t> ext;      // library id -> the caller's id
  std::vector<const float*> ptr;  // library id -> the borrowed vector (null after bk_load)
  std::vector<uint8_t> dead;
  std::unordered_map<uint64_t, uint32_t> live;
  size_t n_dead = 0;
};

struct LogOp {
  uint64_t id;
  const float* vector;  // null: a remove
};

}  // namespace

struct bk_index {
  uint32_t dim = 0, pdim = 0;
  int metric = 0;
  uint32_t threads = 1;
  Params prm;
  Graph g;
  bool built = false;
  mutable std::shared_mutex mu;
  bool rebuilding = false;   // under mu: from the list of rows until the rebuild is counted
  bool logging = false;      // under mu: until the swap, writes are logged for the new graph
  std::vector<LogOp> log;    // under mu: the writes made during a rebuild
  uint64_t rebuilds = 0, rows_rebuilt = 0;            // under mu
  double cleanup_ms = 0, cleanup_cpu_ms = 0;          // under mu
  mutable std::atomic<uint64_t> capacity_doublings{0};  // counted by graph_add, on either thread
  clockid_t owner_clock = CLOCK_THREAD_CPUTIME_ID;     // the thread that built or loaded the index: the driver's
  pthread_t owner{};
  std::string err, err_copy;  // err_copy: what bk_last_error gave out
  std::mutex err_mu;          // bk_maintain fails on its own thread
};

namespace {

using Lock = std::unique_lock<std::shared_mutex>;

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) {
    std::lock_guard<std::mutex> lk(h->err_mu);
    h->err = msg;
  } else {
    tls_error = msg;
  }
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                                              \
  }                                                                                                               \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("rabitqlib: ") + e.what()); }       \
  catch (...) { return fail(h, BK_E_INTERNAL, "rabitqlib: unknown exception"); }

// null when the vector is usable, else why not
const char* bad_vector(const bk_index* h, const float* v) {
  double s = 0;
  for (uint32_t i = 0; i < h->dim; ++i) {
    if (!std::isfinite(v[i])) return "a vector has a non-finite component";
    s += (double)v[i] * v[i];
  }
  if (h->metric == BK_METRIC_COSINE && !(s > 0)) return "a zero vector under cosine";
  return nullptr;
}

constexpr size_t kMinRoom = 2048;

// Slots to reserve in a graph of n rows, so that the library never doubles it: a doubling rebuilds the record block under the exclusive lock.
// A slot is taken by every add and update since the graph was built, and a graph lives until it is rebuilt at rebuild_dead_frac, plus the rows
// added while the rebuild runs: the old graph takes the writes of the stream until the swap. When the rebuild starts a graph of n rows holds
// 1.19 n at 0.1 and 1.47 n at 0.2 in the driver's write mix (50 percent add, 30 update, 20 delete), 1.11 n and 1.25 n in the aging mix. The
// streams add about 142 and 126 slots a second (their paced rates), and a rebuild of 100,000 rows took 148 s and 110 s on a busy laptop with
// 2 threads: 0.21 n and 0.16 n more, 1.40 n at 0.1 and 1.63 n at 0.2. So 1.5 n up to 0.1 and 1.75 n above it: enough for a rebuild of 100,000
// rows that takes up to about 210 s and 190 s. A rebuild_dead_frac above 0.2 needs its own reserve_factor. Never fewer than kMinRoom slots,
// since no graph below 1,000 stored rows is rebuilt.
size_t room_for(const bk_index* h, size_t n) {
  const double f = h->prm.reserve_factor > 0 ? h->prm.reserve_factor : h->prm.rebuild_dead_frac <= 0.1 ? 1.5 : 1.75;
  return std::max((size_t)((double)n * f) + 16, kMinRoom);
}

double clock_ms(clockid_t c) {
  timespec t{};
  return clock_gettime(c, &t) == 0 ? (double)t.tv_sec * 1e3 + (double)t.tv_nsec / 1e6 : 0.0;
}

std::unique_ptr<rabitqlib::HnswIndex> new_index(const bk_index* h) {
  rabitqlib::HnswOptions o;
  o.metric = h->metric == BK_METRIC_COSINE ? rabitqlib::METRIC_COSINE : rabitqlib::METRIC_L2;
  o.nbits = h->prm.nbits;
  o.num_clusters = h->prm.num_clusters;
  o.M = h->prm.M;
  o.ef_construction = h->prm.ef_construction;
  o.seed = (uint32_t)h->prm.seed;
  return std::make_unique<rabitqlib::HnswIndex>(h->pdim, o);
}

void graph_add(const bk_index* h, Graph& g, uint64_t id, const float* v) {
  std::vector<float> padded;
  const float* p = v;
  if (h->pdim != h->dim) {
    padded.assign(h->pdim, 0.0f);
    std::memcpy(padded.data(), v, sizeof(float) * h->dim);
    p = padded.data();
  }
  rabitqlib::AddOptions a;
  a.num_threads = 1;
  const size_t capacity = g.ix->capacity();
  const auto lib = (uint32_t)g.ix->add(p, 1, a);
  if (g.ix->capacity() != capacity) ++h->capacity_doublings;
  g.ext.push_back(id);
  g.ptr.push_back(v);
  g.dead.push_back(0);
  g.live[id] = lib;
}

void graph_remove(Graph& g, uint64_t id) {
  auto it = g.live.find(id);
  if (it == g.live.end()) return;
  const rabitqlib::Id lib = it->second;
  g.ix->remove(&lib, 1);
  g.dead[it->second] = 1;
  ++g.n_dead;
  g.live.erase(it);
}

// the adapter's tables of a graph whose first n library ids are the rows at(0..n)
template <class At>
void graph_tables(Graph& g, size_t n, size_t room, At at) {
  g.ext.reserve(room);
  g.ptr.reserve(room);
  g.dead.assign(n, 0);
  g.live.reserve(n + n / 8);
  for (size_t i = 0; i < n; ++i) {
    g.ext.push_back(at(i).first);
    g.ptr.push_back(at(i).second);
    g.live[at(i).first] = (uint32_t)i;
  }
}

// A graph of the n rows at(0..n), as (id, vector). In one block (`contiguous`, when the caller has one of the right width) the first add trains
// the centroids and links by exact distances. In batches (usage.md, "train on a representative sample, then add the vectors in batches") the
// rows are copied a batch at a time, the first batch is linked by exact distances, and the later ones through the codes.
template <class At>
void graph_fill(const bk_index* h, Graph& g, size_t n, At at, const float* contiguous, size_t batch, size_t threads) {
  std::vector<float> block;
  auto copy = [&](size_t count, auto row) {  // block = the rows row(0..count)
    block.assign(count * h->pdim, 0.0f);
    for (size_t i = 0; i < count; ++i) std::memcpy(block.data() + i * h->pdim, at(row(i)).second, sizeof(float) * h->dim);
  };
  rabitqlib::AddOptions a;
  a.num_threads = threads;
  size_t room = room_for(h, n);
  // Without the memory for the room the index stands as it is, with none (a failed reserve leaves it unchanged).
  auto make_room = [&] {
    try {
      g.ix->reserve(room);
    } catch (const std::bad_alloc&) {
      room = n;
    }
  };
  try {
    // training needs at least a row a centroid; one block trains one centroid a row when there are fewer
    if (batch == 0 || n <= batch || n < h->prm.num_clusters) {
      if (!contiguous || h->pdim != h->dim) {
        copy(n, [](size_t i) { return i; });
        contiguous = block.data();
      }
      g.ix->add(contiguous, n, a);
      std::vector<float>().swap(block);  // freed before the reserve below
      // Room for the marked rows and the adds. After the add, never before it: the first add into an untrained index builds a second index
      // of the same capacity and moves it in, so a block reserved first would be held, zero-filled, beside the new one and then thrown away.
      // The library zero-fills what it reserves.
      make_room();
    } else {
      const size_t sample = std::min(n, std::max({n / 10, size_t{10000}, 256 * h->prm.num_clusters}));
      copy(sample, [&](size_t i) { return i * n / sample; });  // evenly over the whole list, the latest rows too
      g.ix->train(block.data(), sample, threads);
      std::vector<float>().swap(block);
      make_room();  // trained: the adds go into this index
      for (size_t first = 0; first < n; first += batch) {
        const size_t count = std::min(batch, n - first);
        copy(count, [&](size_t i) { return first + i; });
        g.ix->add(block.data(), count, a);
      }
    }
    graph_tables(g, n, room, at);
  } catch (...) {
    g = Graph();  // no rows in the library without the tables: a build can be tried again
    g.ix = new_index(h);
    throw;
  }
}

// Logged writes a rebuild replays under the exclusive lock at a time. An add through the codes costs 1 to 2 ms, so a step holds searches back
// for a few ms. Each round replays outside the lock what came in during the one before. When that is still more than a step after kMaxRounds
// (writes about as fast as the replay, or faster), the whole backlog is replayed under the lock, so that a rebuild always ends.
constexpr size_t kReplayStep = 4;
constexpr int kMaxRounds = 16;

void apply(const bk_index* h, Graph& g, const std::vector<LogOp>& ops) {
  for (const auto& op : ops) {
    if (op.vector) graph_add(h, g, op.id, op.vector);
    else graph_remove(g, op.id);
  }
}

void note_owner(bk_index* h) {
  h->owner = pthread_self();
  if (pthread_getcpuclockid(h->owner, &h->owner_clock) != 0) h->owner_clock = CLOCK_THREAD_CPUTIME_ID;
}

int make(uint32_t dim, int metric, const char* params, uint32_t threads, std::unique_ptr<bk_index>* out) {
  if (dim == 0 || dim > 65536) return fail(nullptr, BK_E_ARG, "dim must be 1..65536");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  auto h = std::make_unique<bk_index>();
  h->dim = dim;
  h->pdim = std::max<uint32_t>(dim, 64);
  h->metric = metric;
  h->threads = threads;
  if (params && *params) {
    Json j{params, params + std::strlen(params)};
    if (!j.parse(&h->prm)) return fail(nullptr, BK_E_ARG, "params is not a JSON object of plain values");
  }
  const Params& p = h->prm;
  if (p.nbits < 1 || p.nbits > 9 || p.M < 2 || p.M > 10000 || p.ef_construction < 1 || p.num_clusters < 1)
    return fail(nullptr, BK_E_ARG, "nbits must be 1..9, M 2..10000, ef_construction and num_clusters >= 1");
  h->g.ix = new_index(h.get());
  note_owner(h.get());
  *out = std::move(h);
  return BK_OK;
}

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

static std::string library_simd() {  // what its dispatch chooses from (src/simd/dispatch.cpp asks these)
  if (rabitqlib::cpu::has_avx512_core()) return "[\"avx2\",\"avx512\"]";
  return rabitqlib::cpu::has_avx2() ? "[\"avx2\"]" : "[]";
}

const char* bk_capabilities(void) {
  static const std::string caps = std::string("{" BK_CPU_FEATURES_JSON ",\"library_simd\":") + library_simd() + ",\"name\":\"rabitqlib\",\"version\":\"" RABITQ_TAG "\",\"commit\":\"" RABITQ_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[1,2,3,4,5,6,7,8,9],\"code_note\":\"RaBitQ, params nbits (default 8) bits per component\","
         "\"rerank\":\"codes\",\"vectors\":\"borrowed\",\"borrows_vectors\":true,\"native_update\":false,\"native_delete\":true,"
         "\"delete_note\":\"remove only marks: codes, links and slot are kept and never reused; the adapter rebuilds the graph from the borrowed vectors in bk_maintain once rebuild_dead_frac (default 0.1) of the stored rows are marked\","
         "\"filters\":false,\"add_before_build\":false,\"maintain\":true,\"maintain_concurrent\":true,\"persist\":true,"
         "\"effort_name\":\"ef_search\",\"effort_grid\":[10,20,40,60,80,100,120,160,200,240,320,400,480,640,800,1000,1400,2000,2800,4000],"
         "\"effort_auto\":false,\"abi\":1}";
  return caps.c_str();
}

int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  if (!out) return fail(nullptr, BK_E_ARG, "out is NULL");
  *out = nullptr;
  std::unique_ptr<bk_index> h;
  const int rc = make(dim, metric, params_json, threads, &h);
  if (rc == BK_OK) *out = h.release();
  return rc;
  GUARD_END(nullptr)
}

int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  if (!out || !path) return fail(nullptr, BK_E_ARG, "path or out is NULL");
  *out = nullptr;
  std::unique_ptr<bk_index> h;
  const int rc = make(dim, metric, params_json, threads, &h);
  if (rc != BK_OK) return rc;
  std::ifstream meta(std::string(path) + "/meta.bin", std::ios::binary);
  char tag[12] = {};
  uint32_t sdim = 0;
  int32_t smetric = -1;
  uint8_t built = 0;
  uint64_t n = 0;
  meta.read(tag, 11);
  meta.read((char*)&sdim, 4);
  meta.read((char*)&smetric, 4);
  meta.read((char*)&built, 1);
  meta.read((char*)&n, 8);
  if (!meta || std::strcmp(tag, "bk-rabitq-1") != 0 || n > (1ull << 32)) return fail(nullptr, BK_E_IO, "no saved RaBitQ index at this path");
  if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
  Graph& g = h->g;
  g.ext.resize(n);
  g.dead.resize(n);
  g.ptr.assign(n, nullptr);
  meta.read((char*)g.ext.data(), n * 8);
  meta.read((char*)g.dead.data(), n);
  if (!meta) return fail(nullptr, BK_E_IO, "meta.bin is truncated");
  for (uint64_t i = 0; i < n; ++i) {
    if (g.dead[i]) ++g.n_dead;
    else g.live[g.ext[i]] = (uint32_t)i;
  }
  if (n) {
    try {
      g.ix = std::make_unique<rabitqlib::HnswIndex>(rabitqlib::HnswIndex::load((std::string(path) + "/index.bin").c_str()));
    } catch (const std::exception& e) {
      return fail(nullptr, BK_E_IO, std::string("rabitqlib load: ") + e.what());
    }
    if (g.ix->num_stored_points() != n || g.ix->dim() != h->pdim) return fail(nullptr, BK_E_IO, "index.bin and meta.bin disagree");
    // the file's settings win over params: stats and a later rebuild use them
    h->prm.nbits = g.ix->nbits();
    h->prm.M = g.ix->M();
    h->prm.ef_construction = g.ix->ef_construction();
    h->prm.num_clusters = g.ix->num_clusters();
  }
  h->built = built != 0;
  *out = h.release();
  return BK_OK;
  GUARD_END(nullptr)
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (n && (!ids || !vectors)) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  Lock lk(h->mu);
  if (!h->g.ext.empty()) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  {
  std::unordered_set<uint64_t> seen;
  seen.reserve(n * 2);
  for (uint64_t i = 0; i < n; ++i) {
    if (!seen.insert(ids[i]).second || ids[i] >= (1ull << 63)) return fail(h, BK_E_ARG, "duplicate or too large id in bk_build");
    if (const char* why = bad_vector(h, vectors + i * h->dim)) return fail(h, BK_E_ARG, why);
  }
  }  // the set of ids is freed here, before the trim below
  note_owner(h);
  if (n == 0) {
    h->built = true;
    return BK_OK;
  }
  auto at = [&](size_t i) { return std::pair<uint64_t, const float*>(ids[i], vectors + i * h->dim); };
  graph_fill(h, h->g, n, at, vectors, h->prm.build_batch, h->threads);
  h->built = true;
  lk.unlock();
  malloc_trim(0);  // the sample and the batches go back to the system
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector || id >= (1ull << 63)) return fail(h, BK_E_ARG, "vector is NULL or the id is too large");
  if (const char* why = bad_vector(h, vector)) return fail(h, BK_E_ARG, why);
  Lock lk(h->mu);
  if (!h->built) return fail(h, BK_E_STATE, "bk_add before bk_build: the library trains on the first add");
  if (h->g.live.count(id)) return fail(h, BK_E_EXISTS, "id is live");
  graph_add(h, h->g, id, vector);
  if (h->logging) h->log.push_back({id, vector});
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t, const float*) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  return fail(h, BK_E_UNSUPPORTED, "the library has no update: remove and add");
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  Lock lk(h->mu);
  if (!h->g.live.count(id)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  graph_remove(h->g, id);
  if (h->logging) h->log.push_back({id, nullptr});
  return BK_OK;
  GUARD_END(h)
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!query || !out_ids || !out_distances || !out_n) return fail(h, BK_E_ARG, "NULL argument");
  if (k == 0) return fail(h, BK_E_ARG, "k must be >= 1");
  if (!(effort > 0) || !std::isfinite(effort)) return fail(h, BK_E_ARG, "effort must be a positive number");
  if (const char* why = bad_vector(h, query)) return fail(h, BK_E_ARG, why);
  *out_n = 0;
  std::shared_lock<std::shared_mutex> lk(h->mu);
  const Graph& g = h->g;
  if (g.live.empty()) return BK_OK;
  std::vector<float> padded;
  const float* q = query;
  if (h->pdim != h->dim) {
    padded.assign(h->pdim, 0.0f);
    std::memcpy(padded.data(), query, sizeof(float) * h->dim);
    q = padded.data();
  }
  std::vector<rabitqlib::Id> ids(k);
  std::vector<float> dist(k);
  rabitqlib::GraphSearchOptions o;
  // removed rows take places in the candidate list, so the effort grows with their share, as the library's hnsw.md ("Choosing ef_search after removals") says
  const double stored = (double)g.ext.size(), share = stored / (stored - (double)g.n_dead);  // live rows remain, or the search returned above
  o.ef_search = (size_t)std::max(1.0, std::min(std::ceil(std::max(effort, (double)k) * share), 4294967295.0));  // the library refuses 0
  o.num_threads = 1;
  g.ix->search(q, 1, k, ids.data(), dist.data(), o);
  uint32_t n = 0;
  for (uint32_t i = 0; i < k; ++i) {
    if (ids[i] == rabitqlib::kNoId) continue;
    // no filter here: the library skips removed rows itself, and a row that it should not return has to be seen by the driver
    out_ids[n] = g.ext.at((size_t)ids[i]);
    out_distances[n] = dist[i];
    ++n;
  }
  *out_n = n;
  return BK_OK;
  GUARD_END(h)
}

int bk_maintain(bk_index* h, uint64_t, uint32_t* did_work) {
  if (!h || !did_work) return fail(h, BK_E_ARG, "bad argument");
  GUARD_BEGIN
  *did_work = 0;
  std::vector<std::pair<uint64_t, const float*>> rows;
  {
    Lock lk(h->mu);
    const Graph& g = h->g;
    if (h->rebuilding) return BK_OK;  // one rebuild at a time, whoever calls
    const size_t stored = g.ext.size();
    if (stored < 1000 || g.live.empty() || (double)g.n_dead < h->prm.rebuild_dead_frac * (double)stored) return BK_OK;
    rows.reserve(g.live.size());
    for (size_t i = 0; i < stored; ++i) {
      if (g.dead[i]) continue;
      if (!g.ptr[i]) return BK_OK;  // a loaded index has no vectors to rebuild from
      rows.emplace_back(g.ext[i], g.ptr[i]);
    }
    h->rebuilding = h->logging = true;
    h->log.clear();
  }
  Graph fresh, old;  // the old graph is freed below, after the locks are released
  // CPU of a rebuild: the process less the driver's thread, which serves the stream beside it (when that thread itself rebuilds, all of it).
  // The library's build threads are gone when it returns, so their own clocks cannot be read; other threads of the caller count too.
  const bool beside = !pthread_equal(h->owner, pthread_self());
  const double wall0 = clock_ms(CLOCK_MONOTONIC), cpu0 = clock_ms(CLOCK_PROCESS_CPUTIME_ID), own0 = beside ? clock_ms(h->owner_clock) : 0;
  try {
    fresh.ix = new_index(h);
    // with the threads of the build: `fresh` is this thread's own, and the library takes the number with the call, so no other call gets more
    graph_fill(h, fresh, rows.size(), [&](size_t i) { return rows[i]; }, nullptr, h->prm.rebuild_batch, h->threads);
    // catch up outside the lock while there is more than a step to do, then finish under it
    for (int round = 0;; ++round) {
      std::vector<LogOp> ops;
      {
        Lock lk(h->mu);
        if (h->log.size() <= kReplayStep || round >= kMaxRounds) {
          apply(h, fresh, h->log);
          h->log.clear();
          h->logging = false;
          old = std::move(h->g);
          h->g = std::move(fresh);
          break;
        }
        ops.swap(h->log);
      }
      apply(h, fresh, ops);
    }
  } catch (...) {
    Lock lk(h->mu);
    h->rebuilding = h->logging = false;
    h->log.clear();
    throw;
  }
  // the old graph and the list of rows are freed and returned to the system outside the lock, within the rebuild's time
  const size_t n_rows = rows.size();
  old = Graph();
  std::vector<std::pair<uint64_t, const float*>>().swap(rows);
  malloc_trim(0);
  {
    Lock lk(h->mu);
    h->rebuilding = false;
    ++h->rebuilds;
    h->rows_rebuilt += n_rows;
    h->cleanup_ms += clock_ms(CLOCK_MONOTONIC) - wall0;
    h->cleanup_cpu_ms += std::max(0.0, clock_ms(CLOCK_PROCESS_CPUTIME_ID) - cpu0 - (beside ? clock_ms(h->owner_clock) - own0 : 0));
  }
  *did_work = 1;
  return BK_OK;
  GUARD_END(h)
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  std::shared_lock<std::shared_mutex> lk(h->mu);
  const Graph& g = h->g;
  const size_t capacity = g.ix && !g.ext.empty() ? g.ix->capacity() : 0;
  // an estimate: codes, 2 M base links and about 32 bytes of factors and ids per slot
  const uint64_t bytes = (uint64_t)capacity * (h->pdim * h->prm.nbits / 8 + 2 * h->prm.M * 4 + 32);
  // the vectors of the live rows that the caller has to keep for a rebuild (none for rows of a loaded index)
  uint64_t borrowed = 0;
  for (size_t i = 0; i < g.ptr.size(); ++i)
    if (!g.dead[i] && g.ptr[i]) borrowed += (uint64_t)h->dim * sizeof(float);
  // the library stores codes and no raw vector, so a save holds no full-precision vector
  const std::string s = "{\"borrowed_bytes\":" + std::to_string(borrowed) + ",\"saved_full_vector_bytes\":0,\"code_bits\":" + std::to_string(h->prm.nbits) +
                        ",\"live\":" + std::to_string(g.live.size()) +
                        ",\"stored\":" + std::to_string(g.ext.size()) + ",\"dead_rows\":" + std::to_string(g.n_dead) +
                        ",\"capacity\":" + std::to_string(capacity) + ",\"M\":" + std::to_string(h->prm.M) +
                        ",\"ef_construction\":" + std::to_string(h->prm.ef_construction) + ",\"rebuilds\":" + std::to_string(h->rebuilds) +
                        ",\"rows_rebuilt\":" + std::to_string(h->rows_rebuilt) +
                        ",\"full_cleanups\":" + std::to_string(h->rebuilds) + ",\"full_cleanup_ms\":" + std::to_string((uint64_t)h->cleanup_ms) +
                        ",\"full_cleanup_cpu_ms\":" + std::to_string((uint64_t)h->cleanup_cpu_ms) +
                        ",\"capacity_doublings\":" + std::to_string(h->capacity_doublings.load()) + ",\"rebuild_active\":" + std::to_string(h->rebuilding ? 1 : 0) +
                        ",\"bytes_held\":" + std::to_string(bytes) + ",\"threads_build\":" + std::to_string(h->threads) + "}";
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
    std::shared_lock<std::shared_mutex> lk(h->mu);
    const Graph& g = h->g;
    const uint32_t dim = h->dim;
    const int32_t metric = h->metric;
    const uint8_t built = h->built;
    const uint64_t n = g.ext.size();
    std::ofstream meta(std::string(path) + "/meta.bin", std::ios::binary);
    meta.write("bk-rabitq-1", 11);
    meta.write((const char*)&dim, 4);
    meta.write((const char*)&metric, 4);
    meta.write((const char*)&built, 1);
    meta.write((const char*)&n, 8);
    meta.write((const char*)g.ext.data(), n * 8);
    meta.write((const char*)g.dead.data(), n);
    if (!meta.flush()) return fail(h, BK_E_IO, "cannot write meta.bin");
    if (n) g.ix->save((std::string(path) + "/index.bin").c_str());
    return BK_OK;
  } catch (const std::exception& e) {
    return fail(h, BK_E_IO, std::string("rabitqlib save: ") + e.what());
  } catch (...) {
    return fail(h, BK_E_IO, "rabitqlib save failed");
  }
}

const char* bk_last_error(bk_index* h) {
  if (!h) return tls_error.c_str();
  // a copy: bk_maintain may set the text on its own thread while the caller reads it
  try {
    std::lock_guard<std::mutex> lk(h->err_mu);
    h->err_copy = h->err;
    return h->err_copy.c_str();
  } catch (...) {
    return "rabitqlib: cannot copy the error text";
  }
}

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
