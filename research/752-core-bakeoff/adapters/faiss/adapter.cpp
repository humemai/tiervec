// FAISS (C++ API) behind the C interface of bakeoff.h (humemai/tiervec#752). MIT licensed library, linked statically, built from the pinned tag
// by build-deps.sh (not vendored). One adapter, several FAISS indexes, chosen by params {"index": ...}:
//
//   ivfflat     IndexIVFFlat                     float32 lists, no codes. Native remove_ids (hash direct map), native add.
//   ivfpq       IndexIVFPQ (8-bit PQ)            codes in lists, hash direct map, exact rerank of rerank_k candidates from a float32 store.
//   ivfpqfs     IndexIVFPQFastScan (4-bit PQ)    packed blocks (32 rows). remove_ids scans every list (no direct map for block lists).
//   ivfrabitq   IndexIVFRaBitQ (nb_bits 1..9)    RaBitQ codes, hash direct map, rerank as above.
//   ivfrabitqfs IndexIVFRaBitQFastScan           packed RaBitQ blocks, remove_ids scans.
//   hnswflat    IndexHNSWFlat                    float32 graph. No delete in FAISS.
//   hnswsq      IndexHNSWSQ (8-bit)              8-bit graph, optional float32 rerank. No delete in FAISS.
//
// Deletes. The IVF indexes delete natively (`remove_ids` with an IDSelectorArray) and the adapter adds no filter: an id that FAISS still returned
// reaches the driver. HNSW has no delete (IndexHNSW does not override remove_ids): the adapter marks the row dead and excludes it with an
// IDSelector in every search (SearchParametersHNSW::sel), so `native_delete` is false for those kinds; an update is a dead mark plus an add
// under a new internal row. bk_maintain rebuilds the graph from the live rows when the dead share passes `rebuild_dead_frac` (default 0.1): on
// the maintenance thread, beside the searches and writes, with the writes that arrive meanwhile caught up before the swap. The swap exchanges
// pointers under the lock and does no work per row. Memory is about doubled while a rebuild runs, and every rebuild is counted in bk_stats.
//
// Rerank. IndexRefine cannot remove rows (its flat refine index is addressed by position), so the code-based kinds keep a float32 copy of
// each live row in the adapter (`rerank_k` > 0, "rerank": "fp32 in ram") and re-rank the `rerank_k` candidates of the code search exactly.
// That copy is memory the library's own refine index would also need; it is counted in bytes_held. rerank_k 0 returns the code distances.
//
// Filtered search: FAISS's own `IDSelector` in the search parameters (`SearchParametersHNSW::sel`, `IVFSearchParameters::sel`); the adapter
// keeps the tag of each id for it. In the HNSW kinds the selector also excludes the dead rows. The walk itself does not change, so a user
// with few rows needs a large efSearch.
// Training. IVF centroids, PQ codebooks and SQ8 ranges are trained inside bk_build on `train_n` rows (default 64 * nlist, spread over the
// build rows), so `add_before_build` is false. Cosine: the adapter normalizes and uses L2 on unit vectors (distance / 2 = 1 - cosine).
// Threads: bk_build and the graph rebuild in bk_maintain use `threads` OpenMP threads; every other call uses one (OMP_NUM_THREADS of the process is not read).
// No "search_beside_write": the FAISS wiki ("Threads and asynchronous calls") says "Faiss CPU indices are thread-safe for concurrent searches,
// and other operations that do not change the index. A multithreaded use of functions that change the index needs to implement mutual
// exclusion", so `bakeoff beside` holds its lock around the calls.
// BLAS: FAISS needs a BLAS and LAPACK for k-means; build-deps.sh builds OpenBLAS (pinned, OpenMP, no Fortran) next to it and links it dynamically.
//
// Settings worth running at 1,000,000 x 768 (params; all other keys default; sources: faiss/IndexIVF*.h, the FAISS wiki "Guidelines to choose an index"
// (nlist 4 to 16 times sqrt(n)), faiss/impl/HNSW.h):
//   float32 IVF   {"index":"ivfflat"}                                       nlist auto 4096; no codes, exact distances
//   4-bit PQ      {"index":"ivfpqfs","rerank_k":400}                         192 sub-quantizers of 4 bits = 96 bytes a row; FastScan
//   RaBitQ 1 bit  {"index":"ivfrabitqfs","rerank_k":400}                     1 bit per component plus factors (about 104 bytes a row)
//   float32 graph {"index":"hnswflat","M":32,"ef_construction":200}          dead rows excluded by a selector, rebuilt at 10 percent dead
//   8-bit graph   {"index":"hnswsq","rerank_k":0}                            codes only, no fp32 copy
//   RaBitQ graph  {"index":"hnswrabitq","nb_bits":8,"rerank_k":0}            IndexHNSWRaBitQ: a 1-bit estimate first, the 8-bit distance only where
//                 the bound cannot rule the row out (SM_RABITQ, nb_bits >= 2). 788 bytes a row at 768 dimensions. L2 only, so cosine is L2 on
//                 unit rows. FAISS prunes the graph's links by 1-bit distances, and its reconstruct() gives only the 1-bit part: the rebuild
//                 decodes the whole code itself for the link search and copies the stored codes unchanged.
//   HNSW kinds also take "keep_max_size_level0":true (off by default, as in FAISS).
// Each code kind also runs with "rerank_k":0 to show the memory of the codes alone (the fp32 rerank copy is 3.07 GB at 1,000,000 rows).
// Conformance runs on 2,000 rows of 32 dimensions, where codes rank poorly: run the code kinds with "rerank_k":2000 there (the other kinds with defaults).
#include <algorithm>
#include <atomic>
#include <chrono>
#include <cmath>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <fstream>
#include <functional>
#include <memory>
#include <numeric>
#include <shared_mutex>
#include <string>
#include <thread>
#include <unordered_map>
#include <vector>

#include <omp.h>
#include <pthread.h>
#include <time.h>
#ifdef __GLIBC__
#include <malloc.h>
#endif

#include <faiss/IndexFlatCodes.h>
#include <faiss/impl/maybe_owned_vector.h>
#include <sys/stat.h>
#include <unistd.h>

#include <faiss/IndexFlat.h>
#include <faiss/IndexHNSW.h>
#include <faiss/IndexIVFFlat.h>
#include <faiss/IndexIVFPQ.h>
#include <faiss/IndexIVFPQFastScan.h>
#include <faiss/IndexIVFRaBitQ.h>
#include <faiss/IndexIVFRaBitQFastScan.h>
#include <faiss/IndexRaBitQ.h>
#include <faiss/IndexScalarQuantizer.h>
#include <faiss/impl/IDSelector.h>
#include <faiss/index_io.h>
#include <faiss/utils/utils.h>

#include "../../include/bakeoff.h"
#include "../common/cpu.h"
#include "../common/tags.h"

#ifndef FAISS_TAG
#define FAISS_TAG "unknown"
#endif
#ifndef FAISS_COMMIT
#define FAISS_COMMIT "unknown"
#endif

namespace {

thread_local std::string tls_error;
using faiss::idx_t;
constexpr uint32_t NOSLOT = 0xFFFFFFFFu;

enum class Kind { IVFFlat, IVFPQ, IVFPQFS, IVFRaBitQ, IVFRaBitQFS, HNSWFlat, HNSWSQ, HNSWRaBitQ };

struct Params {
  Kind kind = Kind::IVFFlat;
  std::string kind_name = "ivfflat";
  size_t nlist = 0;           // 0: nearest power of two of 4 * sqrt(n) at build
  size_t train_n = 0;         // 0: 64 * nlist (HNSW SQ: 100000)
  bool keep_max_size_level0 = false;  // HNSW kinds: FAISS fills the pruned links of level 0 (IndexHNSW.h, off by default)
  bool quantizer_hnsw = false;  // coarse quantizer: flat (exact) or an HNSW graph (for nlist >= 16384)
  size_t pq_m = 0;            // 0: d/4 for 4-bit, d/8 for 8-bit (largest divisor of d not above that)
  size_t pq_nbits = 0;        // 0: 4 for ivfpqfs, 8 for ivfpq
  size_t rabitq_bits = 1;
  size_t nb_bits = 8;         // hnswrabitq: bits a dimension of the stored code, 2 to 9
  size_t rabitq_qb = 0;       // query bits. 0: the library's default of the index (4 for ivfrabitq, 8 for ivfrabitqfs)
  size_t rerank_k = 100;      // 0: no rerank
  size_t M = 32, ef_construction = 200;
  double rebuild_dead_frac = 0.1;
  size_t capacity = 0;
};

// ---- flat JSON object parser: numbers, strings, booleans; nested values are skipped; false on anything malformed
struct Json {
  const char* p;
  const char* end;
  void ws() { while (p < end && (*p == ' ' || *p == '\t' || *p == '\n' || *p == '\r')) ++p; }
  bool str(std::string* out) {
    if (p >= end || *p != '"') return false;
    ++p;
    while (p < end && *p != '"') {
      if (*p == '\\') return false;  // no key or value of ours needs an escape: refused, never read as another word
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
  bool parse(Params* out, std::string* why) {
    ws();
    if (p >= end || *p != '{') { *why = "params is not a JSON object"; return false; }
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
      if (key == "keep_max_size_level0") {
        if (raw != "true" && raw != "false") { *why = key + " must be true or false"; return false; }
        out->keep_max_size_level0 = raw == "true";
      } else if (key == "index" || key == "quantizer") {
        if (raw.size() < 2 || raw.front() != '"') { *why = key + " must be a string"; return false; }
        std::string v = raw.substr(1, raw.size() - 2);
        if (key == "quantizer") {
          if (v != "flat" && v != "hnsw") { *why = "quantizer must be flat or hnsw"; return false; }
          out->quantizer_hnsw = v == "hnsw";
        } else {
          static const std::pair<const char*, Kind> kinds[] = {{"ivfflat", Kind::IVFFlat}, {"ivfpq", Kind::IVFPQ}, {"ivfpqfs", Kind::IVFPQFS},
              {"ivfrabitq", Kind::IVFRaBitQ}, {"ivfrabitqfs", Kind::IVFRaBitQFS}, {"hnswflat", Kind::HNSWFlat}, {"hnswsq", Kind::HNSWSQ},
              {"hnswrabitq", Kind::HNSWRaBitQ}};
          bool ok = false;
          for (auto& k : kinds) if (v == k.first) { out->kind = k.second; out->kind_name = v; ok = true; }
          if (!ok) { *why = "unknown index kind " + v; return false; }
        }
      } else {
        char* e = nullptr;
        double v = std::strtod(raw.c_str(), &e);
        bool is_num = e && *e == 0 && !raw.empty();
        struct Num { const char* name; size_t Params::*sz; };
        static const Num nums[] = {{"nlist", &Params::nlist}, {"train_n", &Params::train_n}, {"pq_m", &Params::pq_m}, {"pq_nbits", &Params::pq_nbits},
            {"rabitq_bits", &Params::rabitq_bits}, {"rabitq_qb", &Params::rabitq_qb}, {"nb_bits", &Params::nb_bits}, {"rerank_k", &Params::rerank_k}, {"M", &Params::M},
            {"ef_construction", &Params::ef_construction}, {"capacity_hint", &Params::capacity}};
        bool known = false;
        for (auto& n : nums) if (key == n.name) {
          known = true;
          if (!is_num || !(v >= 0 && v <= 9007199254740992.0)) { *why = key + " must be a non-negative number"; return false; }
          out->*(n.sz) = (size_t)v;
        }
        if (!known && key == "rebuild_dead_frac") {
          if (!is_num || !(v > 0 && v < 1)) { *why = "rebuild_dead_frac must be in (0,1)"; return false; }
          out->rebuild_dead_frac = v;
        }
      }
      ws();
      if (p < end && *p == ',') { ++p; continue; }
      if (p < end && *p == '}') { ++p; ws(); return p == end; }
      return false;
    }
  }
};

// excludes the dead rows of an HNSW index in every search (accepted = alive)
struct AliveSel : faiss::IDSelector {
  const uint8_t* dead = nullptr;
  size_t n = 0;
  bool is_member(idx_t i) const override { return i >= 0 && (size_t)i < n && !dead[i]; }
};

// the rows of one owner: `alive` and `int2ext` for HNSW (internal rows), neither for IVF (the ids are the caller's)
struct OwnerSel : faiss::IDSelector {
  const bk_common::Tags* tags = nullptr;
  uint32_t tag = 0;
  const AliveSel* alive = nullptr;
  const uint64_t* int2ext = nullptr;
  bool is_member(idx_t i) const override {
    if (alive && !alive->is_member(i)) return false;
    return tags->get(int2ext ? int2ext[i] : (uint64_t)i) == tag;
  }
};

// float32 rows in blocks of 65536 rows: growing never copies old rows, so no add stalls on a reallocation of gigabytes
struct RowStore {
  static constexpr size_t SH = 16, BLK = size_t(1) << SH;
  uint32_t dim = 0;
  size_t n = 0;
  std::vector<std::unique_ptr<float[]>> blocks;
  void ensure(size_t rows) {
    while (blocks.size() * BLK < rows) blocks.emplace_back(new float[BLK * dim]);
    if (rows > n) n = rows;
  }
  float* row(size_t i) { return blocks[i >> SH].get() + (i & (BLK - 1)) * dim; }
  const float* row(size_t i) const { return blocks[i >> SH].get() + (i & (BLK - 1)) * dim; }
  size_t append(const float* v) { size_t i = n; ensure(n + 1); std::memcpy(row(i), v, sizeof(float) * dim); return i; }
  void clear() { blocks.clear(); n = 0; }
  size_t bytes() const { return blocks.size() * BLK * dim * 4; }
};

// at[h->side] is the row in use. IVF: store slot (NOSLOT: none), side stays 0. HNSW: internal row; the other entry is the row in the graph that is
// being rebuilt, so a swap flips `side` and touches no row (it is valid only when rb_ext and rb_src agree, see rb_row).
struct Live { uint32_t at[2]; };

}  // namespace

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  bool cosine = false;
  uint32_t threads = 1;
  Params prm;
  size_t nlist_used = 0;
  std::unique_ptr<faiss::Index> index;
  faiss::IndexIVF* ivf = nullptr;
  faiss::IndexHNSW* hnsw = nullptr;
  bool built = false;
  std::string err;
  mutable std::shared_mutex mu;  // the HNSW rebuild reads beside the driver thread
  std::atomic<int> writers_waiting{0};  // a glibc rwlock prefers readers: the maintenance thread backs off while a write waits

  std::unordered_map<uint64_t, Live> live;
  // float32 rerank store. IVF: rows by slot (free list). HNSW (sq): row = internal row.
  RowStore store;
  std::vector<uint32_t> free_slots;
  uint32_t nslots = 0;
  // HNSW
  std::vector<uint64_t> int2ext;
  std::vector<uint8_t> dead;
  bk_common::Tags tags;  // for the filtered search; written under the exclusive lock
  size_t n_dead = 0;
  int side = 0;
  // rebuild state. rb_index, rb_store and rb_next: maintenance thread only. The rest is written under the exclusive lock.
  bool rb_active = false;
  std::unique_ptr<faiss::IndexHNSW> rb_index;
  std::vector<uint64_t> rb_ext;
  std::vector<uint32_t> rb_src;
  std::vector<uint8_t> rb_dead;
  size_t rb_n_dead = 0;
  RowStore rb_store;
  size_t rb_next = 0;
  uint64_t rebuilds = 0, rb_rows_copied = 0;
  std::atomic<uint64_t> reallocations{0};  // arrays of a graph that an add moved (after the build)
  // the calls of bk_maintain that worked on a rebuild: wall and CPU, for bk_stats
  std::atomic<uint64_t> cleanup_us{0}, cleanup_cpu_us{0};
  // the thread that called bk_open or bk_load (the driver's), whose CPU is not the rebuild's when the calls run beside it. Its clock is
  // taken while it is alive: a clock id of a thread that has exited reads as an error, a pthread_t of one must not be used
  pthread_t opener = pthread_self();
  clockid_t opener_clock{};
  bool has_opener_clock = pthread_getcpuclockid(pthread_self(), &opener_clock) == 0;
  std::vector<float> scratch;
};

namespace {

// glibc keeps freed memory resident: the build and each rebuild hand it back (tiervec does that for itself)
void trim_heap() {
#ifdef __GLIBC__
  malloc_trim(0);
#endif
}

uint64_t cpu_us(clockid_t c) {
  timespec t{};
  return clock_gettime(c, &t) == 0 ? (uint64_t)t.tv_sec * 1000000u + (uint64_t)t.tv_nsec / 1000u : 0;
}

// Adds the wall time of its scope and the CPU of the process during it, less the driver thread when the scope runs beside that thread
// (an upper bound when searches run too)
struct CleanupTimer {
  bk_index* h;
  clockid_t other{};
  bool beside = false;
  std::chrono::steady_clock::time_point t0 = std::chrono::steady_clock::now();
  uint64_t p0 = cpu_us(CLOCK_PROCESS_CPUTIME_ID), o0 = 0;
  explicit CleanupTimer(bk_index* h) : h(h) {
    beside = !pthread_equal(pthread_self(), h->opener) && h->has_opener_clock;
    other = h->opener_clock;
    if (beside) o0 = cpu_us(other);
  }
  ~CleanupTimer() {
    const uint64_t p = cpu_us(CLOCK_PROCESS_CPUTIME_ID) - p0, o1 = beside ? cpu_us(other) : 0, o = o1 > o0 ? o1 - o0 : 0;
    h->cleanup_cpu_us += p > o ? p - o : 0;
    h->cleanup_us += (uint64_t)std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - t0).count();
  }
};

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) h->err = msg; else tls_error = msg;
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                                         \
  }                                                                                                          \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("faiss: ") + e.what()); }       \
  catch (...) { return fail(h, BK_E_INTERNAL, "faiss: unknown exception"); }

bool finite_vec(const float* v, uint32_t dim) {
  for (uint32_t i = 0; i < dim; ++i) if (!std::isfinite(v[i])) return false;
  return true;
}

// the vector as stored: unit length for cosine. false for a zero vector.
bool prepare(const bk_index* h, const float* v, float* out) {
  if (!h->cosine) { std::memcpy(out, v, sizeof(float) * h->dim); return true; }
  double s = 0;
  for (uint32_t i = 0; i < h->dim; ++i) s += (double)v[i] * v[i];
  if (!(s > 0) || !std::isfinite(s)) return false;
  double inv = 1.0 / std::sqrt(s);
  for (uint32_t i = 0; i < h->dim; ++i) out[i] = (float)(v[i] * inv);
  return true;
}

bool is_hnsw(const bk_index* h) { return h->prm.kind == Kind::HNSWFlat || h->prm.kind == Kind::HNSWSQ || h->prm.kind == Kind::HNSWRaBitQ; }
bool uses_store(const bk_index* h) {
  switch (h->prm.kind) {
    case Kind::IVFFlat: case Kind::HNSWFlat: return false;
    default: return h->prm.rerank_k > 0;
  }
}

size_t pow2_near(double x) {
  size_t p = 1;
  while ((double)p * 1.4142135 < x) p <<= 1;
  return p;
}

size_t divisor_at_most(size_t d, size_t m) {
  if (m < 1) m = 1;
  if (m > d) m = d;
  while (m > 1 && d % m) --m;
  return m;
}

void set_omp(int n) { omp_set_num_threads(n < 1 ? 1 : n); }

// Room in the HNSW arrays for the rows that a graph may come to hold (graph_room: "capacity_hint" live rows and the dead ones), so that adds do not move them: FAISS's own
// levels, offsets, neighbors, and flat codes (MaybeOwnedVector: its public owned_data is reserved and c_ptr set again, nothing is added). Reserved
// pages that are never written take no memory. Not reachable, because FAISS makes them anew in every add call: its visited tables. A loaded index
// (bk_load) gets no reservation. The IVF kinds are not covered.
template <class T>
static void reserve_owned(faiss::MaybeOwnedVector<T>& v, size_t n) {
  if (!v.is_owned) return;
  v.owned_data.reserve(n);
  v.c_ptr = v.owned_data.data();
}
static void reserve_graph(faiss::IndexHNSW& ix, size_t rows) {
  faiss::HNSW& g = ix.hnsw;
  reserve_owned(g.levels, rows);
  reserve_owned(g.offsets, rows + 1);
  // a node has cum_nneighbor_per_level[1] links on the lowest level and, on average, little more than one above it
  reserve_owned(g.neighbors, rows * (size_t)(g.cum_nneighbor_per_level.at(1) + 2));
  if (auto* flat = dynamic_cast<faiss::IndexFlatCodes*>(ix.storage)) reserve_owned(flat->codes, rows * flat->code_size);
}

// The rows a graph is reserved for. It holds the dead rows too, up to the share that starts a rebuild, and goes on taking the writes while the
// rebuild runs (as many rows again on top of that: a quarter was passed when 20,000 rows aged at 3,000 operations a second, ten times the
// stream's rate). Only written pages take memory, so this is generous.
size_t graph_room(const bk_index* h, size_t live) {
  const size_t cap = std::max(live, h->prm.capacity);
  return (size_t)((double)cap / (1.0 - std::min(h->prm.rebuild_dead_frac, 0.5))) + cap;
}

// Where the growing arrays of a graph and its row maps are. An add that moved one of them copied it inside a timed call: bk_stats counts that.
struct Places {
  const void* p[6];
  Places(const faiss::IndexHNSW& ix, const std::vector<uint64_t>& ext, const std::vector<uint8_t>& dead) {
    const auto* flat = dynamic_cast<const faiss::IndexFlatCodes*>(ix.storage);
    p[0] = ix.hnsw.levels.data(); p[1] = ix.hnsw.offsets.data(); p[2] = ix.hnsw.neighbors.data();
    p[3] = flat ? flat->codes.data() : nullptr; p[4] = ext.data(); p[5] = dead.data();
  }
  uint64_t moved_since(const Places& was) const {
    uint64_t k = 0;
    for (int i = 0; i < 6; ++i) k += p[i] != was.p[i];
    return k;
  }
};

// builds the FAISS index for `n` rows (n only sizes nlist and the training sample)
void make_index(bk_index* h, size_t n) {
  const Params& p = h->prm;
  const int d = (int)h->dim;
  auto quantizer = [&](size_t nlist) -> faiss::Index* {
    if (p.quantizer_hnsw) {
      auto* q = new faiss::IndexHNSWFlat(d, 32, faiss::METRIC_L2);
      q->hnsw.efConstruction = 100;
      return q;
    }
    return new faiss::IndexFlatL2(d);
  };
  size_t nlist = p.nlist ? p.nlist : pow2_near(4.0 * std::sqrt((double)std::max<size_t>(n, 1)));
  nlist = std::max<size_t>(1, std::min(nlist, std::max<size_t>(1, n / 4)));
  h->nlist_used = nlist;
  faiss::IndexIVF* ivf = nullptr;
  switch (p.kind) {
    case Kind::IVFFlat: ivf = new faiss::IndexIVFFlat(quantizer(nlist), d, nlist, faiss::METRIC_L2); break;
    case Kind::IVFPQ: {
      size_t nb = p.pq_nbits ? p.pq_nbits : 8;
      size_t m = divisor_at_most(d, p.pq_m ? p.pq_m : d / (nb == 4 ? 4 : 8));
      ivf = new faiss::IndexIVFPQ(quantizer(nlist), d, nlist, m, nb, faiss::METRIC_L2);
      break;
    }
    case Kind::IVFPQFS: {
      size_t m = divisor_at_most(d, p.pq_m ? p.pq_m : d / 4);
      if (m % 2) m = divisor_at_most(d, m - 1);  // FastScan packs two 4-bit codes per byte
      ivf = new faiss::IndexIVFPQFastScan(quantizer(nlist), d, nlist, m, 4, faiss::METRIC_L2, 32);
      break;
    }
    case Kind::IVFRaBitQ:
      ivf = new faiss::IndexIVFRaBitQ(quantizer(nlist), d, nlist, faiss::METRIC_L2, true, (uint8_t)p.rabitq_bits);
      break;
    case Kind::IVFRaBitQFS:
      ivf = new faiss::IndexIVFRaBitQFastScan(quantizer(nlist), d, nlist, faiss::METRIC_L2, 32, true, (uint8_t)p.rabitq_bits);
      break;
    case Kind::HNSWFlat: h->hnsw = new faiss::IndexHNSWFlat(d, (int)p.M, faiss::METRIC_L2); break;
    case Kind::HNSWSQ: h->hnsw = new faiss::IndexHNSWSQ(d, faiss::ScalarQuantizer::QT_8bit, (int)p.M, faiss::METRIC_L2); break;
    case Kind::HNSWRaBitQ: {
      h->hnsw = new faiss::IndexHNSWRaBitQ(d, (int)p.M, (uint8_t)p.nb_bits, faiss::METRIC_L2);
      if (p.rabitq_qb > 0) dynamic_cast<faiss::IndexRaBitQ*>(h->hnsw->storage)->qb = (uint8_t)p.rabitq_qb;
      break;
    }
  }
  if (ivf) {
    ivf->own_fields = true;
    h->ivf = ivf;
    h->index.reset(ivf);
    if (p.kind == Kind::IVFFlat || p.kind == Kind::IVFPQ || p.kind == Kind::IVFRaBitQ) ivf->set_direct_map_type(faiss::DirectMap::Hashtable);
  } else {
    h->hnsw->hnsw.efConstruction = (int)p.ef_construction;
    h->hnsw->keep_max_size_level0 = p.keep_max_size_level0;
    h->hnsw->use_visited_hashset = true;  // a single add would otherwise clear a ntotal-byte visited table
    h->index.reset(h->hnsw);
  }
}

uint32_t alloc_slot(bk_index* h) {
  if (!h->free_slots.empty()) { uint32_t s = h->free_slots.back(); h->free_slots.pop_back(); return s; }
  uint32_t s = h->nslots++;
  h->store.ensure(h->nslots);
  return s;
}

int parse_params(bk_index* h, const char* params_json) {
  std::string pj = params_json ? params_json : "";
  if (pj.empty()) pj = "{}";
  Json j{pj.data(), pj.data() + pj.size()};
  std::string why = "params JSON is malformed";
  if (!j.parse(&h->prm, &why)) return fail(nullptr, BK_E_ARG, why);
  if (h->prm.kind == Kind::HNSWRaBitQ && (h->prm.nb_bits < 2 || h->prm.nb_bits > 9)) return fail(nullptr, BK_E_ARG, "hnswrabitq: nb_bits must be 2 to 9");
  Params& p = h->prm;
  if (p.rabitq_bits < 1 || p.rabitq_bits > 9) return fail(nullptr, BK_E_ARG, "rabitq_bits must be 1..9");
  if (p.rabitq_qb > 8) return fail(nullptr, BK_E_ARG, "rabitq_qb must be 0 (the library's default) to 8");
  if (p.M < 2 || p.M > 256) return fail(nullptr, BK_E_ARG, "M must be 2..256");
  if (p.pq_nbits != 0 && p.pq_nbits != 4 && p.pq_nbits != 8) return fail(nullptr, BK_E_ARG, "pq_nbits must be 4 or 8");
  return BK_OK;
}

int make(uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out) {
  if (!out) return fail(nullptr, BK_E_ARG, "out is NULL");
  *out = nullptr;
  if (dim == 0 || dim > 65536) return fail(nullptr, BK_E_ARG, "dim must be 1..65536");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  auto h = std::make_unique<bk_index>();
  h->dim = dim;
  h->metric = metric;
  h->cosine = metric == BK_METRIC_COSINE;
  h->threads = threads;
  h->store.dim = dim;
  h->rb_store.dim = dim;
  int rc = parse_params(h.get(), params);
  if (rc != BK_OK) return rc;
  *out = h.release();
  return BK_OK;
}

// the row of a live id in the graph being rebuilt, or NOSLOT when its current row is not copied yet
uint32_t rb_row(const bk_index* h, uint64_t id, const Live& l) {
  if (!h->rb_active) return NOSLOT;
  uint32_t j = l.at[1 - h->side];
  return j < h->rb_ext.size() && h->rb_ext[j] == id && h->rb_src[j] == l.at[h->side] ? j : NOSLOT;
}

struct WriterGate {
  bk_index* h;
  explicit WriterGate(bk_index* x) : h(x) { h->writers_waiting.fetch_add(1); }
  ~WriterGate() { h->writers_waiting.fetch_sub(1); }
};

bool id_ok(uint64_t id) { return id < (1ull << 63); }

// ---- the search ranking of one result list
struct Cand { float d; uint64_t id; };

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

// FAISS says which SIMD level it was compiled with ("OPTIMIZE AVX2 " or "OPTIMIZE AVX512 ")
static std::string library_simd() {
  const std::string o = faiss::get_compile_options();
  if (o.find("AVX512") != std::string::npos) return "[\"avx2\",\"avx512\"]";
  return o.find("AVX2") != std::string::npos ? "[\"avx2\"]" : "[]";
}

const char* bk_capabilities(void) {
  static const std::string caps = std::string("{") +
      BK_CPU_FEATURES_JSON ",\"library_simd\":" + library_simd() + ","
      "\"name\":\"faiss\",\"version\":\"" FAISS_TAG "\",\"commit\":\"" FAISS_COMMIT "\",\"license\":\"MIT\",\"language\":\"c++\","
      "\"metrics\":[\"l2\",\"cosine\"],"
      "\"code_widths\":[32,8,4,1],"
      "\"code_note\":\"by params.index: ivfflat and hnswflat 32 bits; hnswsq 8 bits; hnswrabitq 8 bits (nb_bits) with a 1-bit estimate first, 788 bytes a row at d=768; ivfpq 8-bit PQ (bits per sub-quantizer, 96 bytes a row at d=768); "
      "ivfpqfs 4-bit PQ FastScan (96 bytes at d=768 with pq_m 192); ivfrabitq and ivfrabitqfs rabitq_bits per component (1 by default)\","
      "\"rerank\":\"fp32 in ram (rerank_k candidates, adapter-side copy) for the code-based kinds; none for ivfflat and hnswflat\","
      "\"vectors\":\"ram\",\"borrows_vectors\":false,"
      "\"native_update\":false,\"native_delete\":true,"
      "\"delete_note\":\"ivf*: IndexIVF::remove_ids (hash direct map for ivfflat, ivfpq, ivfrabitq; ivfpqfs and ivfrabitqfs scan every list), space "
      "returns at once. hnswflat, hnswsq and hnswrabitq: FAISS has no delete; the adapter marks the row dead, excludes it with an IDSelector, and rebuilds the graph "
      "in bk_maintain at 10 percent dead (native_delete is false for those three kinds)\","
      "\"filters\":true,\"add_before_build\":false,"
      "\"maintain\":true,\"maintain_concurrent\":true,\"persist\":true,"
      "\"effort_name\":\"ivf*: nprobe; hnsw*: efSearch (at least k)\","
      "\"effort_grid\":[1,2,3,4,6,8,12,16,24,32,48,64,96,128,192,256,384,512,768,1024,1536,2048],"
      "\"effort_auto\":true,\"abi\":1}";
  return caps.c_str();
}

int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  GUARD_BEGIN
  return make(dim, metric, params_json, threads, out);
  GUARD_END(nullptr)
}

// bk_build and bk_build_from: get(first, count) gives rows first .. first + count - 1, count <= block, valid until the next call
static int build_impl(bk_index* h, uint64_t n, const uint64_t* ids, const std::function<const float*(uint64_t, uint64_t)>& get, uint64_t block) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (h->built || !h->live.empty()) return fail(h, BK_E_STATE, "build needs an empty index that was never built");
  if (n == 0) return BK_OK;
  if (!ids) return fail(h, BK_E_ARG, "ids is NULL");
  const uint32_t d = h->dim;
  const uint64_t part = std::max<uint64_t>(1, std::min(block, n));
  for (uint64_t i = 0; i < n; ++i) if (!id_ok(ids[i])) return fail(h, BK_E_ARG, "id must be below 2^63");
  for (uint64_t at = 0; at < n; at += part) {
    const uint64_t cnt = std::min(part, n - at);
    const float* v = get(at, cnt);
    if (!v) return fail(h, BK_E_INTERNAL, "the rows cannot be read");
    for (uint64_t i = 0; i < cnt; ++i) {
      if (!finite_vec(v + i * d, d)) return fail(h, BK_E_ARG, "vector has a NaN or infinite component");
      if (!h->cosine) continue;
      double s = 0;
      for (uint32_t c = 0; c < d; ++c) s += (double)v[i * d + c] * v[i * d + c];
      if (!(s > 0) || !std::isfinite(s)) return fail(h, BK_E_ARG, "zero vector under cosine");
    }
  }
  std::unordered_map<uint64_t, Live> live;
  const size_t cap = std::max<size_t>(n, h->prm.capacity);
  live.reserve(is_hnsw(h) ? std::max<size_t>(n + n / 8, cap) : n + n / 8);
  for (uint64_t i = 0; i < n; ++i) if (!live.emplace(ids[i], Live{{NOSLOT, NOSLOT}}).second) return fail(h, BK_E_ARG, "duplicate id in build");
  set_omp((int)h->threads);
  make_index(h, n);
  // the rows as stored (unit length for cosine), in chunks to bound the copy: this copy counts in FAISS's peak memory and is ours, not FAISS's.
  // FAISS adds a batch above 100 rows in parallel.
  // 10,000 rows a time, as every library of the comparison is given them; without cosine nothing is copied.
  const size_t chunk = std::min<uint64_t>(10000, part);
  std::vector<float> buf;
  auto rows = [&](size_t lo, size_t cnt) -> const float* {
    const float* v = get(lo, cnt);
    if (!v) throw std::runtime_error("the rows cannot be read");
    if (!h->cosine) return v;
    buf.resize(cnt * d);
    for (size_t i = 0; i < cnt; ++i) prepare(h, v + i * d, buf.data() + i * d);
    return buf.data();
  };
  // training sample: evenly spread rows
  size_t train_n = h->prm.train_n ? h->prm.train_n : (is_hnsw(h) ? 100000 : 64 * h->nlist_used);
  train_n = std::min<size_t>(train_n, n);
  auto train_row = [&](size_t i) { return (size_t)((double)i * (double)n / (double)train_n); };
  // a tiny sample is padded to 256 rows by repeating rows, on both paths below
  const bool minmax = h->prm.kind == Kind::HNSWSQ, mean = h->prm.kind == Kind::HNSWRaBitQ;
  if (!h->index->is_trained && (minmax || mean)) {
    // SQ8 keeps only the range of each dimension (RS_minmax) and RaBitQ only the centre, so the same rows are read one at a time and given to
    // train() as two rows (minimum, maximum) or one (mean, summed in float as IndexRaBitQ::train does): no copy of the whole sample
    std::vector<float> one(d), lo(d), hi(d), sum(d, 0.0f);
    const size_t pad = std::max<size_t>(train_n, std::max<size_t>(h->nlist_used, 256));
    for (size_t i = 0; i < pad; ++i) {
      const float* v = get(i < train_n ? train_row(i) : i % n, 1);
      if (!v) return fail(h, BK_E_INTERNAL, "the rows cannot be read");
      prepare(h, v, one.data());
      for (uint32_t c = 0; c < d; ++c) {
        lo[c] = i ? std::min(lo[c], one[c]) : one[c];
        hi[c] = i ? std::max(hi[c], one[c]) : one[c];
        sum[c] += one[c];
      }
    }
    if (mean) {
      for (uint32_t c = 0; c < d; ++c) sum[c] /= (float)pad;
      h->index->train(1, sum.data());
    } else {
      lo.insert(lo.end(), hi.begin(), hi.end());
      h->index->train(2, lo.data());
    }
  } else if (!h->index->is_trained) {
    // k-means and PQ need at least as many points as centroids (256 for 8-bit PQ): a tiny build repeats its rows to reach that
    size_t pad_n = std::max<size_t>(train_n, std::max<size_t>(h->nlist_used, 256));
    std::vector<float> sample(pad_n * d);
    for (size_t i = 0; i < pad_n; ++i) {
      size_t src = i < train_n ? (size_t)((double)i * (double)n / (double)train_n) : (i % n);
      const float* v = get(src, 1);
      if (!v) return fail(h, BK_E_INTERNAL, "the rows cannot be read");
      prepare(h, v, sample.data() + i * d);
    }
    h->index->train((idx_t)pad_n, sample.data());
  }
  if (is_hnsw(h)) {
    const size_t room = graph_room(h, n);
    reserve_graph(*h->hnsw, room);
    h->int2ext.reserve(room);
    h->dead.reserve(room);
    h->int2ext.assign(ids, ids + n);
    h->dead.assign(n, 0);
  }
  for (size_t lo = 0; lo < n; lo += chunk) {
    size_t cnt = std::min<size_t>(chunk, n - lo);
    const float* x = rows(lo, cnt);
    if (is_hnsw(h)) {
      h->hnsw->add((idx_t)cnt, x);
    } else {
      std::vector<idx_t> iid(cnt);
      for (size_t i = 0; i < cnt; ++i) iid[i] = (idx_t)ids[lo + i];
      h->ivf->add_with_ids((idx_t)cnt, x, iid.data());
    }
    if (uses_store(h)) {
      h->store.ensure(lo + cnt);
      for (size_t i = 0; i < cnt; ++i) std::memcpy(h->store.row(lo + i), x + i * d, sizeof(float) * d);
    }
  }
  if (uses_store(h) && !is_hnsw(h)) h->nslots = (uint32_t)n;
  for (uint64_t i = 0; i < n; ++i) {
    Live& l = live[ids[i]];
    if (is_hnsw(h) || uses_store(h)) l.at[0] = (uint32_t)i;
  }
  h->live = std::move(live);
  h->built = true;
  set_omp(1);
  std::vector<float>().swap(buf);
  trim_heap();
  return BK_OK;
  GUARD_END(h)
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (n && !vectors) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  const uint32_t d = h->dim;
  return build_impl(h, n, ids, [vectors, d](uint64_t first, uint64_t) { return vectors + first * d; }, n);
}

int bk_build_from(bk_index* h, uint64_t n, const uint64_t* ids, bk_rows_fn rows, void* ctx, uint64_t block) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (n && !rows) return fail(h, BK_E_ARG, "rows is NULL");
  return build_impl(h, n, ids, [rows, ctx](uint64_t first, uint64_t count) { return rows(ctx, first, count); }, block);
}

// the row's tag is set in the same locked section as the row
static int add_row(bk_index* h, uint64_t id, const float* vector, uint32_t tag) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector || !id_ok(id)) return fail(h, BK_E_ARG, "bad id or vector");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "vector has a NaN or infinite component");
  h->scratch.resize(h->dim);
  if (!prepare(h, vector, h->scratch.data())) return fail(h, BK_E_ARG, "zero vector under cosine");
  if (!h->built) return fail(h, BK_E_STATE, "this index needs bk_build (training) before bk_add");
  if (h->live.count(id)) return fail(h, BK_E_EXISTS, "id is live");
  set_omp(1);
  WriterGate gate(h);
  std::unique_lock<std::shared_mutex> lk(h->mu);
  h->tags.set(id, tag);
  Live l{{NOSLOT, NOSLOT}};
  if (is_hnsw(h)) {
    l.at[h->side] = (uint32_t)h->hnsw->ntotal;
    const Places was(*h->hnsw, h->int2ext, h->dead);
    h->hnsw->add(1, h->scratch.data());
    h->int2ext.push_back(id);
    h->dead.push_back(0);
    h->reallocations += Places(*h->hnsw, h->int2ext, h->dead).moved_since(was);
    if (uses_store(h)) h->store.append(h->scratch.data());
  } else {
    idx_t iid = (idx_t)id;
    h->ivf->add_with_ids(1, h->scratch.data(), &iid);
    if (uses_store(h)) {
      l.at[0] = alloc_slot(h);
      std::memcpy(h->store.row(l.at[0]), h->scratch.data(), sizeof(float) * h->dim);
    }
  }
  h->live.emplace(id, l);
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) { return add_row(h, id, vector, 0); }

int bk_add_batch(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors, const uint32_t* tags) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (n == 0) return BK_OK;
  if (!ids || !vectors) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  if (!h->built) return fail(h, BK_E_STATE, "this index needs bk_build (training) before bk_add");
  const size_t d = h->dim;
  std::vector<float> rows(n * d);
  std::unordered_map<uint64_t, uint64_t> seen;
  for (uint64_t i = 0; i < n; ++i) {
    if (!id_ok(ids[i])) return fail(h, BK_E_ARG, "bad id");
    if (!finite_vec(vectors + i * d, d)) return fail(h, BK_E_ARG, "vector has a NaN or infinite component");
    if (!prepare(h, vectors + i * d, rows.data() + i * d)) return fail(h, BK_E_ARG, "zero vector under cosine");
    if (h->live.count(ids[i]) || !seen.emplace(ids[i], i).second) return fail(h, BK_E_EXISTS, "id is live or comes twice");
  }
  set_omp((int)h->threads);
  {
    WriterGate gate(h);
    std::unique_lock<std::shared_mutex> lk(h->mu);
    const size_t first = is_hnsw(h) ? (size_t)h->hnsw->ntotal : 0;
    if (is_hnsw(h)) {
      const Places was(*h->hnsw, h->int2ext, h->dead);
      h->hnsw->add((idx_t)n, rows.data());
      h->int2ext.insert(h->int2ext.end(), ids, ids + n);
      h->dead.insert(h->dead.end(), n, 0);
      h->reallocations += Places(*h->hnsw, h->int2ext, h->dead).moved_since(was);
    } else {
      std::vector<idx_t> iid(ids, ids + n);
      h->ivf->add_with_ids((idx_t)n, rows.data(), iid.data());
    }
    for (uint64_t i = 0; i < n; ++i) {
      h->tags.set(ids[i], tags ? tags[i] : 0);
      Live l{{NOSLOT, NOSLOT}};
      if (is_hnsw(h)) {
        l.at[h->side] = (uint32_t)(first + i);
        if (uses_store(h)) h->store.append(rows.data() + i * d);
      } else if (uses_store(h)) {
        l.at[0] = alloc_slot(h);
        std::memcpy(h->store.row(l.at[0]), rows.data() + i * d, sizeof(float) * d);
      }
      h->live.emplace(ids[i], l);
    }
  }
  set_omp(1);
  return BK_OK;
  GUARD_END(h)
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  auto it = h->live.find(id);
  if (it == h->live.end()) return fail(h, BK_E_NOT_FOUND, "id is not live");
  set_omp(1);
  WriterGate gate(h);
  std::unique_lock<std::shared_mutex> lk(h->mu);
  if (is_hnsw(h)) {
    h->dead[it->second.at[h->side]] = 1;
    ++h->n_dead;
    uint32_t j = rb_row(h, id, it->second);
    if (j != NOSLOT) { h->rb_dead[j] = 1; ++h->rb_n_dead; }  // already copied into the new graph: dead there too
  } else {
    idx_t iid = (idx_t)id;
    faiss::IDSelectorArray sel(1, &iid);
    size_t removed = h->ivf->remove_ids(sel);
    if (removed != 1) return fail(h, BK_E_INTERNAL, "remove_ids removed " + std::to_string(removed) + " rows, expected 1");
    if (it->second.at[0] != NOSLOT) h->free_slots.push_back(it->second.at[0]);
  }
  h->live.erase(it);
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t id, const float* vector) {
  (void)id; (void)vector;
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  return fail(h, BK_E_UNSUPPORTED, "no native update: the driver removes and adds");
}

static int search_rows(bk_index* h, const float* query, uint32_t k, double effort, const uint32_t* tag, uint64_t* out_ids, float* out_distances,
                       uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!query || !out_ids || !out_distances || !out_n || k == 0) return fail(h, BK_E_ARG, "bad argument");
  if (std::isnan(effort)) return fail(h, BK_E_ARG, "effort is NaN");
  if (!finite_vec(query, h->dim)) return fail(h, BK_E_ARG, "query has a NaN or infinite component");
  *out_n = 0;
  h->scratch.resize(h->dim);
  if (!prepare(h, query, h->scratch.data())) return fail(h, BK_E_ARG, "zero vector under cosine");
  if (!h->built) return BK_OK;
  set_omp(1);
  std::shared_lock<std::shared_mutex> lk(h->mu);
  const size_t kk = uses_store(h) ? std::max<size_t>(k, h->prm.rerank_k) : k;
  std::vector<float> D(kk);
  std::vector<idx_t> I(kk);
  if (is_hnsw(h)) {
    int ef = effort <= 0 ? 128 : (int)std::min(effort, 1e7);
    faiss::SearchParametersHNSW sp;
    sp.efSearch = std::max<int>(ef, (int)kk);
    AliveSel sel;
    sel.dead = h->dead.data();
    sel.n = h->dead.size();
    sp.sel = &sel;
    OwnerSel owner;
    if (tag) {
      owner.tags = &h->tags;
      owner.tag = *tag;
      owner.alive = &sel;
      owner.int2ext = h->int2ext.data();
      sp.sel = &owner;
    }
    h->hnsw->search(1, h->scratch.data(), (idx_t)kk, D.data(), I.data(), &sp);
  } else {
    size_t np = effort <= 0 ? 32 : (size_t)std::min(effort, 1e9);
    np = std::max<size_t>(1, std::min(np, h->nlist_used));
    faiss::IVFSearchParameters sp;
    faiss::IVFRaBitQSearchParameters rsp;
    faiss::IVFSearchParameters* use = &sp;
    // both RaBitQ classes read these parameters; without them each uses its own default
    if (h->prm.rabitq_qb > 0 && (h->prm.kind == Kind::IVFRaBitQ || h->prm.kind == Kind::IVFRaBitQFS)) { rsp.qb = (uint8_t)h->prm.rabitq_qb; use = &rsp; }
    OwnerSel owner;
    if (tag) {
      owner.tags = &h->tags;
      owner.tag = *tag;
      use->sel = &owner;
    }
    use->nprobe = np;
    use->max_codes = 0;
    h->ivf->search(1, h->scratch.data(), (idx_t)kk, D.data(), I.data(), use);
  }
  std::vector<Cand> c;
  c.reserve(kk);
  const float scale = h->cosine ? 0.5f : 1.0f;
  for (size_t i = 0; i < kk; ++i) {
    if (I[i] < 0) continue;
    uint64_t ext;
    float dist = D[i];
    if (is_hnsw(h)) {
      if ((size_t)I[i] >= h->int2ext.size()) continue;
      ext = h->int2ext[(size_t)I[i]];
      if (uses_store(h)) dist = faiss::fvec_L2sqr(h->scratch.data(), h->store.row((size_t)I[i]), h->dim);
    } else {
      ext = (uint64_t)I[i];
      if (uses_store(h)) {
        auto it = h->live.find(ext);
        // an id FAISS returned that the adapter holds no row for: reported, not hidden, so the driver counts it
        dist = (it == h->live.end() || it->second.at[0] == NOSLOT) ? 3.0e38f
               : faiss::fvec_L2sqr(h->scratch.data(), h->store.row(it->second.at[0]), h->dim);
      }
    }
    c.push_back({dist * scale, ext});
  }
  size_t take = std::min<size_t>(k, c.size());
  std::partial_sort(c.begin(), c.begin() + take, c.end(), [](const Cand& a, const Cand& b) { return a.d < b.d; });
  for (size_t i = 0; i < take; ++i) { out_ids[i] = c[i].id; out_distances[i] = c[i].d; }
  *out_n = (uint32_t)take;
  return BK_OK;
  GUARD_END(h)
}

// ---- HNSW rebuild, in steps of about budget_us on the maintenance thread. The rows are copied and inserted into the new graph beside the searches and
// writes; a short exclusive lock per REBUILD_STEP rows records where each row went. The swap itself waits for no row work.
constexpr size_t REBUILD_STEP = 16;
// rows of one add to the new graph: FAISS searches for the links on several threads only for more than 100 rows at once (its sub-batches double
// within one add), so 16 rows would run on one thread
// One bk_maintain call may run past its budget by the add of one batch; that add holds no lock.
constexpr size_t REBUILD_BATCH = 1024;
static void rebuild_reset(bk_index* h) {
  h->rb_active = false;
  h->rb_index.reset();
  h->rb_ext.clear(); h->rb_ext.shrink_to_fit();
  h->rb_src.clear(); h->rb_src.shrink_to_fit();
  h->rb_dead.clear(); h->rb_dead.shrink_to_fit();
  h->rb_n_dead = 0;
  h->rb_store.clear();
  h->rb_next = 0;
}

struct Gathered {
  std::vector<float> rows;
  std::vector<uint8_t> codes;  // hnswrabitq: the stored codes of the rows
  std::vector<uint64_t> ext;
  std::vector<uint32_t> src;
};

// The whole code of one row as floats, which IndexRaBitQ::reconstruct does not give (it reads the sign bits only). The value of a component is
// the one FAISS's own full distance uses (compute_full_multibit_distance): centroid - f_rescale_ex / 2 * (sign, extra bits) + cb.
static void rabitq_decode_full(const faiss::IndexRaBitQ& s, size_t i, float* out) {
  const size_t d = (size_t)s.d, ex = (size_t)s.rabitq.nb_bits - 1;
  const uint8_t* sign = s.codes.data() + i * s.code_size;
  const uint8_t* extra = sign + (d + 7) / 8 + 12;  // the sign bits, then three float factors
  float rescale;
  std::memcpy(&rescale, sign + s.code_size - sizeof(float), sizeof(float));  // the last float of the code: f_rescale_ex
  const float scale = -rescale / 2, cb = -((float)(1u << ex) - 0.5f);
  size_t bit = 0;
  for (size_t j = 0; j < d; ++j) {
    uint32_t v = (sign[j / 8] >> (j % 8)) & 1u;
    v <<= ex;
    for (size_t b = 0; b < ex; ++b, ++bit) v |= ((extra[bit / 8] >> (bit % 8)) & 1u) << b;
    out[j] = s.center[j] + scale * ((float)v + cb);
  }
}

// caller holds at least the shared lock: appends the live rows lo..hi of the old index
static void rebuild_gather(bk_index* h, size_t lo, size_t hi, Gathered& g) {
  const uint32_t d = h->dim;
  std::vector<float>& buf = g.rows;
  std::vector<uint64_t>& ext = g.ext;
  std::vector<uint32_t>& src = g.src;
  std::vector<float> one(d);
  for (size_t i = lo; i < hi; ++i) {
    if (h->dead[i]) continue;
    if (uses_store(h)) { buf.insert(buf.end(), h->store.row(i), h->store.row(i) + d); }
    else if (h->prm.kind == Kind::HNSWRaBitQ) {
      const auto& s = *static_cast<const faiss::IndexRaBitQ*>(h->hnsw->storage);
      rabitq_decode_full(s, i, one.data());
      buf.insert(buf.end(), one.begin(), one.end());
    } else { h->hnsw->reconstruct((idx_t)i, one.data()); buf.insert(buf.end(), one.begin(), one.end()); }
    if (h->prm.kind == Kind::HNSWRaBitQ) {
      const auto& s = *static_cast<const faiss::IndexRaBitQ*>(h->hnsw->storage);
      g.codes.insert(g.codes.end(), s.codes.data() + i * s.code_size, s.codes.data() + (i + 1) * s.code_size);
    }
    ext.push_back(h->int2ext[i]);
    src.push_back((uint32_t)i);
  }
}

// adds gathered rows to the private new index: needs no lock
static void rebuild_apply(bk_index* h, Gathered& g) {
  const uint32_t d = h->dim;
  std::vector<float>& buf = g.rows;
  std::vector<uint64_t>& ext = g.ext;
  if (ext.empty()) return;
  const Places was(*h->rb_index, h->rb_ext, h->rb_dead);
  h->rb_index->add((idx_t)ext.size(), buf.data());
  h->reallocations += Places(*h->rb_index, h->rb_ext, h->rb_dead).moved_since(was);
  if (h->prm.kind == Kind::HNSWRaBitQ) {  // the codes encoded anew from the decoded floats give way to the stored ones: rebuilds add no error
    auto& s = *static_cast<faiss::IndexRaBitQ*>(h->rb_index->storage);
    std::memcpy(s.codes.data() + s.codes.size() - g.codes.size(), g.codes.data(), g.codes.size());
  }
  if (uses_store(h)) for (size_t r = 0; r < ext.size(); ++r) h->rb_store.append(buf.data() + r * d);
}

// caller holds the exclusive lock: the copied rows become known; one that was removed since the copy is dead in the new graph
static void rebuild_publish(bk_index* h, const Gathered& g, size_t from, size_t to) {
  for (size_t i = from; i < to; ++i) {
    const uint32_t j = (uint32_t)h->rb_ext.size();
    const void* ext_was = h->rb_ext.data();
    const void* dead_was = h->rb_dead.data();
    h->rb_ext.push_back(g.ext[i]);
    h->rb_src.push_back(g.src[i]);
    auto it = h->live.find(g.ext[i]);
    const bool alive = it != h->live.end() && it->second.at[h->side] == g.src[i];
    h->rb_dead.push_back(alive ? 0 : 1);
    h->reallocations += (h->rb_ext.data() != ext_was) + (h->rb_dead.data() != dead_was);
    if (alive) it->second.at[1 - h->side] = j; else ++h->rb_n_dead;
  }
  h->rb_rows_copied += to - from;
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
  for (uint64_t i = 0; i < n; ++i) h->tags.set(ids[i], tags[i]);
  return BK_OK;
  GUARD_END(h)
}

int bk_build_tagged_from(bk_index* h, uint64_t n, const uint64_t* ids, const uint32_t* tags, bk_rows_fn rows, void* ctx, uint64_t block) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  if (n && !tags) return fail(h, BK_E_ARG, "tags is NULL");
  GUARD_BEGIN
  if (int rc = bk_build_from(h, n, ids, rows, ctx, block); rc != BK_OK) return rc;
  for (uint64_t i = 0; i < n; ++i) h->tags.set(ids[i], tags[i]);
  return BK_OK;
  GUARD_END(h)
}

int bk_add_tagged(bk_index* h, uint64_t id, const float* vector, uint32_t tag) { return add_row(h, id, vector, tag); }

int bk_maintain(bk_index* h, uint64_t budget_us, uint32_t* did_work) {
  if (!h || !did_work) return fail(h, BK_E_ARG, "bad argument");
  GUARD_BEGIN
  *did_work = 0;
  if (!is_hnsw(h) || !h->built) return BK_OK;
  // the maintenance thread's own setting: OpenMP keeps the number of threads per calling thread, and every other call sets one before it works
  set_omp((int)h->threads);
  auto t0 = std::chrono::steady_clock::now();
  auto over = [&] { return (uint64_t)std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - t0).count() >= budget_us; };
  std::unique_ptr<CleanupTimer> timer;
  if (h->rb_active) timer.reset(new CleanupTimer(h));
  if (!h->rb_active) {
    WriterGate gate(h);
    std::unique_lock<std::shared_mutex> lk(h->mu);
    size_t total = h->hnsw->ntotal;
    if (total < 1000 || (double)h->n_dead < h->prm.rebuild_dead_frac * (double)total) return BK_OK;
    timer.reset(new CleanupTimer(h));
    if (h->prm.kind == Kind::HNSWFlat) h->rb_index.reset(new faiss::IndexHNSWFlat((int)h->dim, (int)h->prm.M, faiss::METRIC_L2));
    else if (h->prm.kind == Kind::HNSWRaBitQ) {
      auto* n = new faiss::IndexHNSWRaBitQ((int)h->dim, (int)h->prm.M, (uint8_t)h->prm.nb_bits, faiss::METRIC_L2);
      auto* os = static_cast<faiss::IndexRaBitQ*>(h->hnsw->storage);
      auto* ns = static_cast<faiss::IndexRaBitQ*>(n->storage);
      ns->center = os->center;  // the trained centroid is kept, so the copied codes mean the same
      ns->qb = os->qb;
      ns->is_trained = true;
      n->is_trained = true;
      h->rb_index.reset(n);
    } else {
      auto* n = new faiss::IndexHNSWSQ((int)h->dim, faiss::ScalarQuantizer::QT_8bit, (int)h->prm.M, faiss::METRIC_L2);
      auto* os = dynamic_cast<faiss::IndexScalarQuantizer*>(h->hnsw->storage);
      auto* ns = dynamic_cast<faiss::IndexScalarQuantizer*>(n->storage);
      ns->sq = os->sq;  // the trained ranges are kept: a rebuild is not a retrain
      ns->is_trained = true;
      n->is_trained = true;
      h->rb_index.reset(n);
    }
    h->rb_index->hnsw.efConstruction = (int)h->prm.ef_construction;
    h->rb_index->keep_max_size_level0 = h->prm.keep_max_size_level0;
    h->rb_index->use_visited_hashset = true;
    h->rb_next = 0;
    const size_t room = std::max<size_t>(total + total / 8, graph_room(h, total - h->n_dead));  // so that no array moves under the lock
    reserve_graph(*h->rb_index, room);
    h->rb_ext.reserve(room); h->rb_src.reserve(room); h->rb_dead.reserve(room);
    h->rb_active = true;
    *did_work = 1;
    return BK_OK;
  }
  Gathered g;
  bool caught_up = false;
  while (!caught_up && !over()) {
    g.rows.clear(); g.codes.clear(); g.ext.clear(); g.src.clear();
    size_t hi = h->rb_next;
    while (!caught_up && g.ext.size() < REBUILD_BATCH) {  // one short shared lock per REBUILD_STEP rows
      while (h->writers_waiting.load() > 0) std::this_thread::sleep_for(std::chrono::microseconds(100));
      std::shared_lock<std::shared_mutex> lk(h->mu);
      const size_t upto = std::min<size_t>(h->hnsw->ntotal, hi + REBUILD_STEP);
      caught_up = upto == hi;
      if (!caught_up) rebuild_gather(h, hi, upto, g);
      hi = upto;
    }
    if (hi == h->rb_next) break;
    rebuild_apply(h, g);
    for (size_t from = 0; from < g.ext.size(); from += REBUILD_STEP) {
      while (h->writers_waiting.load() > 0) std::this_thread::sleep_for(std::chrono::microseconds(100));
      std::unique_lock<std::shared_mutex> lk(h->mu);
      rebuild_publish(h, g, from, std::min(g.ext.size(), from + REBUILD_STEP));
    }
    h->rb_next = hi;
    *did_work = 1;
  }
  if (caught_up) {
    std::unique_ptr<faiss::Index> old_index;  // declared before the lock: the old graph and rows (gigabytes) are freed after it is released
    RowStore old_store;
    std::vector<uint64_t> old_ext;
    std::vector<uint8_t> old_dead;
    std::unique_lock<std::shared_mutex> lk(h->mu);
    if ((size_t)h->hnsw->ntotal != h->rb_next) return BK_OK;  // a write came in between: the next call copies it
    old_index = std::move(h->index);
    old_ext = std::move(h->int2ext);
    old_dead = std::move(h->dead);
    h->index.reset(h->rb_index.release());
    h->hnsw = static_cast<faiss::IndexHNSW*>(h->index.get());
    h->int2ext = std::move(h->rb_ext);
    h->dead = std::move(h->rb_dead);
    h->n_dead = h->rb_n_dead;
    h->side = 1 - h->side;
    if (uses_store(h)) {
      old_store = std::move(h->store);
      h->store = std::move(h->rb_store);
    }
    h->rb_store = RowStore();
    h->rb_store.dim = h->dim;
    rebuild_reset(h);
    ++h->rebuilds;
    *did_work = 1;
    // the old graph, codes and maps are freed first, and the index lock before the trim (an allocation may still wait for glibc's arena locks)
    lk.unlock();
    old_index.reset();
    old_store = RowStore();
    std::vector<uint64_t>().swap(old_ext);
    std::vector<uint8_t>().swap(old_dead);
    g = Gathered();
    trim_heap();
  }
  return BK_OK;
  GUARD_END(h)
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  if (!h || !buf || !needed) return fail(h, BK_E_ARG, "bad argument");
  GUARD_BEGIN
  std::shared_lock<std::shared_mutex> lk(h->mu);
  double bytes = (double)h->live.size() * 48.0 + (double)h->store.bytes();
  size_t code_size = 0, ntotal = h->index ? (size_t)h->index->ntotal : 0;
  if (h->ivf) {
    code_size = h->ivf->code_size;
    bytes += (double)ntotal * (code_size + 8) + (double)h->nlist_used * h->dim * 4.0;
  } else if (h->hnsw) {
    code_size = h->hnsw->storage->sa_code_size();
    bytes += (double)ntotal * code_size + (double)h->hnsw->hnsw.neighbors.size() * 4.0 + (double)ntotal * 8.0;
    bytes += (double)h->int2ext.size() * 9.0;
    if (h->rb_active) bytes += (double)h->rb_ext.size() * (code_size + 13 + (uses_store(h) ? h->dim * 4.0 : 0.0));  // rb_store itself belongs to the other thread
  }
  // the float32 rows that bk_save writes: the rerank copy of the live rows, and the float32 storage of ivfflat and hnswflat
  double saved_full = uses_store(h) ? (double)h->live.size() * h->dim * 4.0 : 0.0;
  if (h->prm.kind == Kind::IVFFlat || h->prm.kind == Kind::HNSWFlat) saved_full += (double)ntotal * h->dim * 4.0;
  char tmp[2048];
  int n = std::snprintf(tmp, sizeof tmp,
      "{\"reallocations\":%llu,\"full_cleanups\":%llu,\"full_cleanup_ms\":%llu,\"full_cleanup_cpu_ms\":%llu,\"saved_full_vector_bytes\":%.0f,\"index\":\"%s\",\"faiss\":\"%s\",\"live\":%zu,\"ntotal\":%zu,\"nlist\":%zu,\"nprobe_max\":%zu,\"code_bytes_per_row\":%zu,\"rerank_k\":%zu,"
      "\"dead_rows\":%zu,\"rebuilds\":%llu,\"rebuild_active\":%d,\"rebuild_rows_copied\":%llu,\"bytes_held\":%.0f,\"bytes_rerank_store\":%.0f,\"build_threads\":%u,"
      "\"op_threads\":1,\"blas\":\"OpenBLAS (see build-deps.sh)\"}",
      (unsigned long long)h->reallocations, (unsigned long long)h->rebuilds, (unsigned long long)(h->cleanup_us / 1000), (unsigned long long)(h->cleanup_cpu_us / 1000),
      saved_full, h->prm.kind_name.c_str(), FAISS_TAG, h->live.size(), ntotal, h->nlist_used, h->nlist_used, code_size, h->prm.rerank_k, h->n_dead,
      (unsigned long long)h->rebuilds, h->rb_active ? 1 : 0, (unsigned long long)h->rb_rows_copied, bytes, (double)h->store.bytes(), h->threads);
  *needed = (size_t)n + 1;
  if (cap < *needed) return fail(h, BK_E_ARG, "stats buffer too small");
  std::memcpy(buf, tmp, *needed);
  return BK_OK;
  GUARD_END(h)
}

// ---- persistence: <path>/index.faiss (FAISS's own file) and <path>/adapter.bin (live ids, store, HNSW row maps)
static const uint64_t META_MAGIC = 0x4246414953530002ull;
// what adapter.bin holds: the kind, and whether float32 rows are in it. A load with other params is refused, not misread.
static uint64_t layout_of(const bk_index* h) { return ((uint64_t)h->prm.kind << 1) | (uses_store(h) ? 1u : 0u); }

static void wr(std::ofstream& f, const void* p, size_t n) { f.write((const char*)p, (std::streamsize)n); if (!f) throw std::runtime_error("write failed"); }
static void rd(std::ifstream& f, void* p, size_t n) { f.read((char*)p, (std::streamsize)n); if (!f) throw std::runtime_error("read failed"); }

int bk_save(bk_index* h, const char* path) {
  if (!h || !path) return fail(h, BK_E_ARG, "bad argument");
  GUARD_BEGIN
  if (!h->built) return fail(h, BK_E_STATE, "nothing to save: the index was never built");
  struct stat st;
  if (::stat(path, &st) == 0) return fail(h, BK_E_IO, "path exists");
  if (::mkdir(path, 0777) != 0) return fail(h, BK_E_IO, "cannot create the directory");
  std::string dir = path;
  faiss::write_index(h->index.get(), (dir + "/index.faiss").c_str());
  std::ofstream f(dir + "/adapter.bin", std::ios::binary);
  uint64_t magic = META_MAGIC, nl = h->nlist_used, nlive = h->live.size(), dm = ((uint64_t)h->dim << 8) | (uint64_t)h->metric;
  const uint64_t layout = layout_of(h);
  wr(f, &magic, 8); wr(f, &layout, 8); wr(f, &dm, 8); wr(f, &nl, 8); wr(f, &nlive, 8);
  for (auto& kv : h->live) {
    uint64_t id = kv.first;
    uint32_t a = kv.second.at[h->side];
    wr(f, &id, 8); wr(f, &a, 4);
    if (uses_store(h)) {
      size_t row = a;  // IVF: slot; HNSW: internal row
      wr(f, h->store.row(row), sizeof(float) * h->dim);
    }
  }
  if (is_hnsw(h)) {
    uint64_t nt = h->int2ext.size();
    wr(f, &nt, 8);
    wr(f, h->int2ext.data(), nt * 8);
    wr(f, h->dead.data(), nt);
    // a row dead in HNSW has no store row to keep: the rerank rows are saved per live id above
  }
  f.close();
  if (!f) return fail(h, BK_E_IO, "write failed");
  return BK_OK;
  GUARD_END(h)
}

int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out) {
  if (!path || !out) return fail(nullptr, BK_E_ARG, "path or out is NULL");
  *out = nullptr;
  bk_index* hp = nullptr;
  int rc;
  { GUARD_BEGIN rc = make(dim, metric, params_json, threads, &hp); GUARD_END(nullptr) }
  if (rc != BK_OK) return rc;
  std::unique_ptr<bk_index> h(hp);
  try {
    std::string dir = path;
    std::ifstream f(dir + "/adapter.bin", std::ios::binary);
    if (!f) return fail(nullptr, BK_E_IO, "cannot open adapter.bin");
    uint64_t magic = 0, layout = 0, nl = 0, nlive = 0, dm = 0;
    rd(f, &magic, 8); rd(f, &layout, 8); rd(f, &dm, 8); rd(f, &nl, 8); rd(f, &nlive, 8);
    if (magic != META_MAGIC) return fail(nullptr, BK_E_IO, "bad adapter.bin");
    if (layout != layout_of(h.get())) return fail(nullptr, BK_E_ARG, "params.index or rerank_k (zero or not) differs from what was saved");
    if (dm != (((uint64_t)dim << 8) | (uint64_t)metric)) return fail(nullptr, BK_E_ARG, "dim or metric differs from what was saved");
    h->index.reset(faiss::read_index((dir + "/index.faiss").c_str()));
    if (h->index->d != (int)dim) { h->index.reset(); *out = nullptr; return fail(nullptr, BK_E_ARG, "dim differs from the saved index"); }
    h->nlist_used = nl;
    h->ivf = dynamic_cast<faiss::IndexIVF*>(h->index.get());
    h->hnsw = dynamic_cast<faiss::IndexHNSW*>(h->index.get());
    if (!h->ivf && !h->hnsw) return fail(nullptr, BK_E_IO, "unknown index type in the file");
    // the params must name the same kind as the file
    if ((h->hnsw != nullptr) != is_hnsw(h.get())) return fail(nullptr, BK_E_ARG, "params.index does not match the saved index");
    if (h->hnsw && h->prm.kind == Kind::HNSWRaBitQ) {
      auto* st = dynamic_cast<faiss::IndexRaBitQ*>(h->hnsw->storage);
      if (!st || st->rabitq.nb_bits != h->prm.nb_bits) return fail(nullptr, BK_E_ARG, "params.nb_bits does not match the saved index");
      if (h->prm.rabitq_qb > 0) st->qb = (uint8_t)h->prm.rabitq_qb;
    }
    if (h->hnsw && (dynamic_cast<faiss::IndexHNSWRaBitQ*>(h->hnsw) != nullptr) != (h->prm.kind == Kind::HNSWRaBitQ)) return fail(nullptr, BK_E_ARG, "params.index does not match the saved index");
    if (h->hnsw) { h->hnsw->use_visited_hashset = true; h->hnsw->hnsw.efConstruction = (int)h->prm.ef_construction; h->hnsw->keep_max_size_level0 = h->prm.keep_max_size_level0; }
    h->live.reserve(nlive + nlive / 8);
    std::vector<std::pair<uint64_t, uint32_t>> rows;
    std::vector<float> stored;
    if (uses_store(h.get())) stored.reserve(nlive * dim);
    for (uint64_t i = 0; i < nlive; ++i) {
      uint64_t id; uint32_t a;
      rd(f, &id, 8); rd(f, &a, 4);
      rows.push_back({id, a});
      if (uses_store(h.get())) { size_t o = stored.size(); stored.resize(o + dim); rd(f, stored.data() + o, sizeof(float) * dim); }
    }
    if (is_hnsw(h.get())) {
      uint64_t nt;
      rd(f, &nt, 8);
      if (nt != (uint64_t)h->hnsw->ntotal) return fail(nullptr, BK_E_IO, "adapter.bin does not match index.faiss");
      for (auto& r : rows) if (r.second >= nt) return fail(nullptr, BK_E_IO, "adapter.bin has a row outside the index");
      h->int2ext.resize(nt); h->dead.resize(nt);
      rd(f, h->int2ext.data(), nt * 8);
      rd(f, h->dead.data(), nt);
      h->n_dead = (size_t)std::count(h->dead.begin(), h->dead.end(), (uint8_t)1);
      if (uses_store(h.get())) {
        h->store.ensure(nt);
        for (uint64_t i = 0; i < nlive; ++i) std::memcpy(h->store.row(rows[i].second), stored.data() + i * dim, sizeof(float) * dim);
      }
      for (auto& r : rows) h->live.emplace(r.first, Live{{r.second, NOSLOT}});
    } else {
      if (uses_store(h.get())) {
        h->store.ensure(nlive);
        for (uint64_t i = 0; i < nlive; ++i) std::memcpy(h->store.row(i), stored.data() + i * dim, sizeof(float) * dim);
        h->nslots = (uint32_t)nlive;
        for (uint64_t i = 0; i < nlive; ++i) h->live.emplace(rows[i].first, Live{{(uint32_t)i, NOSLOT}});  // slots are renumbered in file order
      } else {
        for (auto& r : rows) h->live.emplace(r.first, Live{{NOSLOT, NOSLOT}});
      }
    }
    h->built = true;
    *out = h.release();
    return BK_OK;
  } catch (const std::exception& e) {
    return fail(nullptr, BK_E_IO, std::string("faiss load: ") + e.what());
  } catch (...) {
    return fail(nullptr, BK_E_IO, "faiss load: unknown exception");
  }
}

const char* bk_last_error(bk_index* h) { return h ? h->err.c_str() : tls_error.c_str(); }

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
