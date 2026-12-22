// Intel Scalable Vector Search (SVS) behind the C interface of bakeoff.h (humemai/tiervec#752). C++ adapter over SVS's header-only C++ API at the
// release in PIN (Apache-2.0); the sources are fetched by fetch.sh and never copied here.
//
// Two builds of this one file (see the Makefile), because "maintain_concurrent" is one static fact per library file:
//   libbk_svs.so        the concurrent index, svs::ConcurrentDynamicVamana (include/svs/concurrent/README.md of the pinned release): search, add_points,
//                       delete_points and consolidate may run on different threads together; compact() takes everything exclusive. maintain_concurrent true.
//   libbk_svs_plain.so  the plain svs::DynamicVamana (single writer, no search beside a write). maintain_concurrent false: the driver calls bk_maintain
//                       after a write on its own thread and the time counts in that write.
//
// Index: DynamicVamana (a Vamana graph, the "DiskANN-style" graph of SVS) on float32 or float16 vectors, or (plain build only) on int8 scalar-quantized vectors
// (the library's open scalar quantizer, one scale and bias for the whole set, fixed from the first rows; the concurrent index's graph build does not compile with it). `params` {"repr":"full"|"f16"|"sq8","R":64,"L_build":200,"alpha":<library default>,"consolidate_at":0.02,"compact_at":0}.
// Deletes: delete_points marks a slot Deleted (soft: the node stays in the graph as a stepping stone and a search never returns it); consolidate()
// unlinks the deleted nodes and turns their slots into Empty; add_points(reuse_empty=true) fills Empty slots; compact() shrinks the storage (exclusive,
// off by default: with reuse the storage stays about as large as the live rows plus the deletes waiting for a consolidate). bk_maintain runs consolidate
// when the deletes waiting reach `consolidate_at` of the live rows, and compact when the Empty slots reach `compact_at` (0: never).
// No update in the library (the driver removes and adds). No filter of removed ids here: the library does not return a Deleted slot.
// Cosine: SVS has inner product and L2; the adapter stores unit vectors, uses inner product and returns 1 - dot (the library picks alpha 0.95 for it).
// SIMD: SVS dispatches its distance kernels at run time between AVX2 and AVX-512 objects (multi-arch/x86/avx2.cpp, avx512.cpp, compiled by the
// Makefile); the rest is built with -march=native (as the library's own CMake does), so build on the host that runs it.
// LVQ and LeanVec (closed binary for Intel CPUs) are not in this file: nothing of the AGPL source of older releases is used.
#include <algorithm>
#include <atomic>
#include <cmath>
#include <cstdint>
#include <chrono>
#include <cstring>
#include <functional>
#include <fstream>
#include <map>
#include <memory>
#include <mutex>
#include <string>
#include <thread>
#include <unordered_set>
#include <vector>

#include <sys/stat.h>
#include <unistd.h>

#include "../../include/bakeoff.h"

#ifndef SVS_ADAPTER_CLOSED
#define SVS_ADAPTER_CLOSED 0
#endif
#ifndef SVS_ADAPTER_PLAIN
#define SVS_ADAPTER_PLAIN 0
#endif
#ifndef SVS_COMMIT
#define SVS_COMMIT "unknown"
#endif

#include "svs/concurrent/blocked_data.h"
#if SVS_ADAPTER_CLOSED
#include "svs/concurrent/extensions/lvq.h"
#include "svs/extensions/vamana/lvq.h"
#endif
#include "svs/core/data.h"
#include "svs/extensions/vamana/scalar.h"
#include "svs/lib/float16.h"
#include "svs/orchestrators/concurrent_dynamic_vamana.h"
#include "svs/orchestrators/dynamic_vamana.h"
#include "svs/quantization/scalar/scalar.h"


namespace cc = svs::index::vamana::concurrent;

namespace {

thread_local std::string tls_error;

enum class Repr { Full, F16, SQ8, Lvq8, Lvq4x4, Lvq4x8 };
const char* repr_name(Repr r) {
  switch (r) {
    case Repr::Full: return "full";
    case Repr::F16: return "f16";
    case Repr::SQ8: return "sq8";
    case Repr::Lvq8: return "lvq8";
    case Repr::Lvq4x4: return "lvq4x4";
    default: return "lvq4x8";
  }
}
int repr_bits(Repr r) { return r == Repr::Full ? 32 : r == Repr::F16 ? 16 : (r == Repr::SQ8 || r == Repr::Lvq8) ? 8 : 4; }
Repr repr_from(const std::string& n, bool* ok) {
  *ok = true;
  if (n == "full") return Repr::Full;
  if (n == "f16") return Repr::F16;
#if !SVS_ADAPTER_CLOSED
  // the concurrent index has no scalar quantizer: its graph build does not compile with it (see the README)
  if (n == "sq8" && SVS_ADAPTER_PLAIN) return Repr::SQ8;
#else
  if (n == "lvq8") return Repr::Lvq8;
  if (n == "lvq4x4") return Repr::Lvq4x4;
  if (n == "lvq4x8") return Repr::Lvq4x8;
#endif
  *ok = false;
  return Repr::Full;
}

struct Params {
  Repr repr = Repr::Full;
  size_t R = 64, L_build = 200;
  double alpha = 0;  // 0: the library's default for the metric
  double consolidate_at = 0.02, compact_at = 0;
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

bool parse_params(const char* json, Params* prm, size_t* capacity_hint) {
  std::map<std::string, std::string> kv;
  if (json && *json) {
    Json j{json, json + std::strlen(json)};
    if (!j.parse(&kv)) return false;
  }
  bool bad = false;
  double v;
  if (num(kv, "R", 4, 1024, &v, &bad)) prm->R = (size_t)v;
  if (num(kv, "L_build", 1, 100000, &v, &bad)) prm->L_build = (size_t)v;
  if (num(kv, "alpha", 0.01, 4, &v, &bad)) prm->alpha = v;
  if (num(kv, "consolidate_at", 0, 1, &v, &bad)) prm->consolidate_at = v;
  if (num(kv, "compact_at", 0, 1, &v, &bad)) prm->compact_at = v;
  if (num(kv, "capacity_hint", 0, 9e15, &v, &bad) && capacity_hint) *capacity_hint = (size_t)v;
  auto it = kv.find("repr");
  if (it != kv.end()) {
    bool ok;
    prm->repr = repr_from(it->second, &ok);
    if (!ok) bad = true;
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
  std::atomic<svs::DynamicVamana*> idx{nullptr};
  std::unique_ptr<svs::DynamicVamana> owner;
  std::atomic<size_t> live{0};
  std::atomic<size_t> pending{0};  // soft-deleted slots that a consolidate has not unlinked yet
  std::atomic<size_t> empties{0};  // Empty slots (after a consolidate), an estimate
  std::atomic<uint64_t> consolidations{0}, compactions{0};
  std::atomic<uint64_t> consolidate_us{0}, compact_us{0};
  bool touched = false;
  std::string err;
  std::vector<float> scratch;
  std::vector<float> normalized;
};

namespace {

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) h->err = msg; else tls_error = msg;
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                        \
  }                                                                                         \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("svs: ") + e.what()); } \
  catch (...) { return fail(h, BK_E_INTERNAL, "svs: unknown exception"); }

bool finite_vec(const float* v, uint32_t dim) {
  for (uint32_t i = 0; i < dim; ++i) if (!std::isfinite(v[i])) return false;
  return true;
}

bool prepare(const bk_index* h, const float* v, float* out) {
  if (!h->cosine) { std::memcpy(out, v, sizeof(float) * h->dim); return true; }
  double s = 0;
  for (uint32_t i = 0; i < h->dim; ++i) s += (double)v[i] * v[i];
  if (!(s > 0) || !std::isfinite(s)) return false;
  double inv = 1.0 / std::sqrt(s);
  for (uint32_t i = 0; i < h->dim; ++i) out[i] = (float)(v[i] * inv);
  return true;
}

svs::index::vamana::VamanaBuildParameters build_params(const bk_index* h) {
  svs::index::vamana::VamanaBuildParameters bp;  // alpha, max_candidate_pool_size and prune_to stay at the library's own defaults
  bp.graph_max_degree = h->prm.R;
  bp.window_size = h->prm.L_build;
  if (h->prm.alpha > 0) bp.alpha = (float)h->prm.alpha;
  return bp;
}

constexpr size_t kBlockExp = 30;  // 1 GiB blocks, the library's runtime default

// run f(i) for i in [0, n) on up to t threads
template <typename F> void parallel(size_t n, uint32_t t, F f) {
  t = (uint32_t)std::max<size_t>(1, std::min<size_t>(t, n));
  std::atomic<size_t> next{0};
  std::vector<std::thread> pool;
  std::exception_ptr err;
  std::mutex m;
  auto work = [&]() {
    try {
      for (size_t i; (i = next.fetch_add(1)) < n;) f(i);
    } catch (...) { std::lock_guard<std::mutex> g(m); err = std::current_exception(); next = n; }
  };
  for (uint32_t i = 1; i < t; ++i) pool.emplace_back(work);
  work();
  for (auto& th : pool) th.join();
  if (err) std::rethrow_exception(err);
}

#if SVS_ADAPTER_CLOSED
// the LVQ datasets of the closed library: primary bits, residual bits; the packing the library's own runtime picks (Turbo 16x8 for a 4-bit primary).
// The binary holds its instantiations for the type-erased allocator handle, not for lib::Allocator (found with nm on its static library): the segmented
// storage of the concurrent index is among them.
template <size_t P, size_t R>
using LvqD = svs::quantization::lvq::LVQDataset<P, R, svs::Dynamic,
    std::conditional_t<(P == 4), svs::quantization::lvq::Turbo<16, 8>, svs::quantization::lvq::Sequential>,
    cc::SegmentedBlocked<svs::AllocatorHandle<std::byte>>>;
#endif

// builds the index from n prepared rows (rows[i] is dim floats), ids[i]
std::unique_ptr<svs::DynamicVamana> make_index(bk_index* h, size_t n, const std::vector<size_t>& ids, const std::function<const float*(size_t)>& row) {
  const size_t d = h->dim;
  auto bp = build_params(h);
  auto dist = h->cosine ? svs::DistanceType::MIP : svs::DistanceType::L2;
  std::span<const size_t> idspan(ids.data(), ids.size());
#if SVS_ADAPTER_PLAIN
  using Alloc = svs::data::Blocked<svs::lib::Allocator<float>>;
  auto blocking = svs::data::BlockingParameters{.blocksize_bytes = svs::lib::PowerOfTwo(kBlockExp)};
  auto fill = [&](auto& data) {
    parallel(n, h->threads, [&](size_t i) { data.set_datum(i, std::span<const float>(row(i), d)); });
  };
  if (h->prm.repr == Repr::Full) {
    svs::data::SimpleData<float, svs::Dynamic, svs::data::Blocked<svs::lib::Allocator<float>>> data(n, d, svs::data::Blocked<svs::lib::Allocator<float>>(blocking));
    fill(data);
    return std::make_unique<svs::DynamicVamana>(svs::DynamicVamana::build<float>(bp, std::move(data), idspan, dist, h->threads));
  } else if (h->prm.repr == Repr::F16) {
    svs::data::SimpleData<svs::Float16, svs::Dynamic, svs::data::Blocked<svs::lib::Allocator<svs::Float16>>> data(
        n, d, svs::data::Blocked<svs::lib::Allocator<svs::Float16>>(blocking));
    fill(data);
    return std::make_unique<svs::DynamicVamana>(svs::DynamicVamana::build<float>(bp, std::move(data), idspan, dist, h->threads));
  }
  else {
    svs::data::SimpleData<float> src(n, d);
    fill(src);
    using SQ = svs::quantization::scalar::SQDataset<int8_t, svs::Dynamic, svs::data::Blocked<svs::lib::Allocator<int8_t>>>;
    auto pool = svs::threads::NativeThreadPool(h->threads);
    auto sq = SQ::compress(src.cview(), pool, svs::data::Blocked<svs::lib::Allocator<int8_t>>(blocking));
    return std::make_unique<svs::DynamicVamana>(svs::DynamicVamana::build<float>(bp, std::move(sq), idspan, dist, h->threads));
  }
  (void)sizeof(Alloc);
#else
  auto fill = [&](auto& data) {
    parallel(n, h->threads, [&](size_t i) { data.set_datum(i, std::span<const float>(row(i), d)); });
  };
  std::unique_ptr<svs::DynamicVamana> out;
  if (h->prm.repr == Repr::Full) {
    cc::SegmentedBlockedData<float> data(n, d);
    fill(data);
    out = std::make_unique<svs::DynamicVamana>(svs::ConcurrentDynamicVamana::build<float>(bp, std::move(data), idspan, dist, h->threads));
  } else if (h->prm.repr == Repr::F16) {
    cc::SegmentedBlockedData<svs::Float16> data(n, d);
    fill(data);
    out = std::make_unique<svs::DynamicVamana>(svs::ConcurrentDynamicVamana::build<float>(bp, std::move(data), idspan, dist, h->threads));
  }
#if SVS_ADAPTER_CLOSED
  else {
    // the source type that the binary has instantiations for with every LVQ form
    svs::data::SimpleData<float, svs::Dynamic, svs::HugepageAllocator<float>> src(n, d);
    fill(src);
    auto alloc = cc::SegmentedBlocked<svs::AllocatorHandle<std::byte>>(
        svs::data::BlockingParameters{.blocksize_bytes = svs::lib::PowerOfTwo(kBlockExp)}, svs::AllocatorHandle<std::byte>(svs::lib::Allocator<std::byte>{}));
    auto pool = svs::threads::NativeThreadPool(h->threads);
    auto go = [&](auto lvq) {
      out = std::make_unique<svs::DynamicVamana>(svs::ConcurrentDynamicVamana::build<float>(bp, std::move(lvq), idspan, dist, h->threads));
    };
    if (h->prm.repr == Repr::Lvq8) go(LvqD<8, 0>::compress(src, pool, 0, alloc));
    else if (h->prm.repr == Repr::Lvq4x4) go(LvqD<4, 4>::compress(src, pool, 0, alloc));
    else go(LvqD<4, 8>::compress(src, pool, 0, alloc));
  }
#endif
  // one query or one add is one task: run it on the calling thread, no pool mutex, so that a consolidate on the maintenance thread
  // does not hold searches and adds back (README.md of the concurrent index, 1b)
  out->set_threadpool(svs::threads::ThreadPoolHandle(svs::threads::SequentialThreadPool()));
  return out;
#endif
}

void publish(bk_index* h, std::unique_ptr<svs::DynamicVamana> p) {
  h->owner = std::move(p);
  h->idx.store(h->owner.get(), std::memory_order_release);
}

int make(uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out, const char* load_path) {
  if (!out) return fail(nullptr, BK_E_ARG, "out is NULL");
  *out = nullptr;
  if (dim == 0 || dim > 65536) return fail(nullptr, BK_E_ARG, "dim must be 1..65536");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  auto h = std::make_unique<bk_index>();
  h->dim = dim; h->metric = metric; h->cosine = metric == BK_METRIC_COSINE; h->threads = threads;
  size_t hint = 0;
  if (!parse_params(params, &h->prm, &hint)) return fail(nullptr, BK_E_ARG, "params: broken JSON, a value out of range, or an unknown repr");
  h->scratch.resize(dim);
  h->normalized.resize(dim);
  if (load_path) {
    std::ifstream meta(std::string(load_path) + "/meta.txt");
    std::string tag, repr;
    uint32_t sdim = 0;
    int smetric = -1;
    size_t live = 0, empt = 0;
    if (!(meta >> tag >> sdim >> smetric >> repr >> live) || tag != "bk-svs-1") return fail(nullptr, BK_E_IO, "no saved svs index at this path");
    if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
    bool rok;
    h->prm.repr = repr_from(repr, &rok);
    if (!rok) return fail(nullptr, BK_E_IO, "the saved index has a representation that this build does not have");
    (void)empt;
    std::ifstream in(std::string(load_path) + "/index.svs", std::ios::binary);
    if (!in) return fail(nullptr, BK_E_IO, "no index.svs at this path");
    auto dist = h->cosine ? svs::DistanceType::MIP : svs::DistanceType::L2;
    std::unique_ptr<svs::DynamicVamana> p;
    try {
#if SVS_ADAPTER_PLAIN
      using G = svs::graphs::SimpleGraph<uint32_t, svs::HugepageAllocator<uint32_t>>;
      // the library's stream loader of the plain index takes a distance functor, not the enum
      p = svs::DistanceDispatcher(dist)([&](auto d) -> std::unique_ptr<svs::DynamicVamana> {
      auto ld = [&]<typename D>(std::type_identity<D>) {
        return std::make_unique<svs::DynamicVamana>(svs::DynamicVamana::assemble<float>(in, svs::StreamLoader<G>{}, svs::StreamLoader<D>{}, d, threads));
      };
      if (h->prm.repr == Repr::SQ8) {
        using D = svs::quantization::scalar::SQDataset<int8_t, svs::Dynamic, svs::data::Blocked<svs::lib::Allocator<int8_t>>>;
        return ld(std::type_identity<D>{});
      } else if (h->prm.repr == Repr::F16) {
        using D = svs::data::SimpleData<svs::Float16, svs::Dynamic, svs::data::Blocked<svs::lib::Allocator<svs::Float16>>>;
        return std::make_unique<svs::DynamicVamana>(svs::DynamicVamana::assemble<float>(in, svs::StreamLoader<G>{}, svs::StreamLoader<D>{}, d, threads));
      } else {
        using D = svs::data::SimpleData<float, svs::Dynamic, svs::data::Blocked<svs::lib::Allocator<float>>>;
        return std::make_unique<svs::DynamicVamana>(svs::DynamicVamana::assemble<float>(in, svs::StreamLoader<G>{}, svs::StreamLoader<D>{}, d, threads));
      }
      });
#else
      using G = cc::graphs::SimpleBlockedGraph<uint32_t>;
#if SVS_ADAPTER_CLOSED
      // an LVQ dataset is loaded with an allocator in hand: the default handle is empty and crashes the load
      using LA = cc::SegmentedBlocked<svs::AllocatorHandle<std::byte>>;
      LA lalloc(svs::data::BlockingParameters{.blocksize_bytes = svs::lib::PowerOfTwo(kBlockExp)}, svs::AllocatorHandle<std::byte>(svs::lib::Allocator<std::byte>{}));
      auto ld = [&]<typename D>(std::type_identity<D>) {
        p = std::make_unique<svs::DynamicVamana>(svs::ConcurrentDynamicVamana::assemble<float>(in, svs::StreamLoader<G>{}, svs::StreamLoader<D, LA>{lalloc}, dist, threads));
      };
      if (h->prm.repr == Repr::Lvq8) ld(std::type_identity<LvqD<8, 0>>{});
      else if (h->prm.repr == Repr::Lvq4x4) ld(std::type_identity<LvqD<4, 4>>{});
      else if (h->prm.repr == Repr::Lvq4x8) ld(std::type_identity<LvqD<4, 8>>{});
      else
#endif
      if (h->prm.repr == Repr::F16) {
        using D = cc::SegmentedBlockedData<svs::Float16>;
        p = std::make_unique<svs::DynamicVamana>(svs::ConcurrentDynamicVamana::assemble<float>(in, svs::StreamLoader<G>{}, svs::StreamLoader<D>{}, dist, threads));
      } else {
        using D = cc::SegmentedBlockedData<float>;
        p = std::make_unique<svs::DynamicVamana>(svs::ConcurrentDynamicVamana::assemble<float>(in, svs::StreamLoader<G>{}, svs::StreamLoader<D>{}, dist, threads));
      }
      p->set_threadpool(svs::threads::ThreadPoolHandle(svs::threads::SequentialThreadPool()));
#endif
    } catch (const std::exception& e) {
      return fail(nullptr, BK_E_IO, std::string("svs load: ") + e.what());
    }
    h->live = p->size();
    publish(h.get(), std::move(p));
    h->touched = true;
  }
  *out = h.release();
  return BK_OK;
}

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
#if SVS_ADAPTER_CLOSED
  return "{\"name\":\"svs-lvq\",\"version\":\"0.5.1 (closed binary)\",\"commit\":\"" SVS_COMMIT "\",\"license\":\"Intel Simplified Software License (October 2022) for the LVQ binary and headers, Apache-2.0 for the rest\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[32,16,8,4],"
         "\"code_note\":\"repr lvq8: LVQ 8 bit; lvq4x4 and lvq4x8: LVQ 4 bit primary plus a 4 or 8 bit residual (locally adaptive scale and bias per vector). The LVQ code is a closed binary for Intel CPUs; full and f16 are the open forms\","
         "\"rerank\":\"lvq4x4 and lvq4x8: the residual level refines the 4-bit distance; lvq8 and the open forms: none\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":false,\"native_delete\":true,"
         "\"delete_note\":\"soft delete: the slot is marked Deleted and stays in the graph as a stepping stone, never returned by a search; consolidate() unlinks it (safe beside searches and writes) and the slot becomes Empty, add_points(reuse_empty) fills it; compact() shrinks the storage and stops all other work\","
         "\"filters\":true,\"maintain\":true,\"maintain_concurrent\":true,\"persist\":true,"
         "\"effort_name\":\"search_window_size\",\"effort_grid\":[10,12,15,20,25,30,40,50,60,80,100,120,150,200,250,300,400,500,800],\"effort_auto\":false,\"abi\":1}";
#elif SVS_ADAPTER_PLAIN
  return "{\"name\":\"svs-plain\",\"version\":\"0.5.1\",\"commit\":\"" SVS_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[32,16,8],"
         "\"code_note\":\"repr full: float32; f16: float16; sq8: int8 scalar quantization with one scale and bias for all rows (fixed from the first rows). LVQ and LeanVec are a closed binary and are not in this build\","
         "\"rerank\":\"none: the graph walk and the result use the stored vectors (float32, float16 or int8 codes)\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":false,\"native_delete\":true,"
         "\"delete_note\":\"soft delete: the slot is marked Deleted and stays in the graph as a stepping stone, never returned by a search; consolidate() unlinks it and the slot becomes Empty, add_points(reuse_empty) fills it; compact() shrinks the storage\","
         "\"filters\":true,\"maintain\":true,\"maintain_concurrent\":false,\"persist\":true,"
         "\"effort_name\":\"search_window_size\",\"effort_grid\":[10,12,15,20,25,30,40,50,60,80,100,120,150,200,250,300,400,500,800],\"effort_auto\":false,\"abi\":1}";
#else
  return "{\"name\":\"svs\",\"version\":\"0.5.1\",\"commit\":\"" SVS_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[32,16],"
         "\"code_note\":\"repr full: float32; f16: float16. The concurrent index has no scalar quantizer, and LVQ and LeanVec are a closed binary that is not in this build\","
         "\"rerank\":\"none: the graph walk and the result use the stored vectors\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":false,\"native_delete\":true,"
         "\"delete_note\":\"soft delete: the slot is marked Deleted and stays in the graph as a stepping stone, never returned by a search; consolidate() unlinks it (safe beside searches and writes) and the slot becomes Empty, add_points(reuse_empty) fills it; compact() shrinks the storage and stops all other work\","
         "\"filters\":true,\"maintain\":true,\"maintain_concurrent\":true,\"persist\":true,"
         "\"effort_name\":\"search_window_size\",\"effort_grid\":[10,12,15,20,25,30,40,50,60,80,100,120,150,200,250,300,400,500,800],\"effort_auto\":false,\"abi\":1}";
#endif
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
  if (h->touched || h->idx.load()) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  if (n == 0) return BK_OK;
  {
    std::unordered_set<uint64_t> seen;
    seen.reserve(n * 2);
    for (uint64_t i = 0; i < n; ++i) {
      if (ids[i] >= (1ull << 63)) return fail(h, BK_E_ARG, "id must be below 2^63");
      if (!seen.insert(ids[i]).second) return fail(h, BK_E_ARG, "duplicate id in bk_build");
    }
  }
  std::atomic<int> bad{0};
  parallel(n, h->threads, [&](size_t i) {
    const float* v = vectors + i * h->dim;
    if (!finite_vec(v, h->dim)) bad = 1;
    else if (h->cosine) {
      double s = 0;
      for (uint32_t j = 0; j < h->dim; ++j) s += (double)v[j] * v[j];
      if (!(s > 0) || !std::isfinite(s)) bad = 2;
    }
  });
  if (bad == 1) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (bad == 2) return fail(h, BK_E_ARG, "a zero vector under cosine");
  std::vector<size_t> idv(ids, ids + n);
  std::unique_ptr<svs::DynamicVamana> p;
  if (h->cosine) {
    // unit copies of the rows, as one block (cosine only; L2 reads the caller's rows without a copy)
    std::vector<float> unit(n * h->dim);
    parallel(n, h->threads, [&](size_t i) { prepare(h, vectors + i * h->dim, unit.data() + i * h->dim); });
    p = make_index(h, n, idv, [&](size_t i) { return unit.data() + i * h->dim; });
  } else {
    p = make_index(h, n, idv, [&](size_t i) { return vectors + i * h->dim; });
  }
  h->live = n;
  h->touched = true;
  publish(h, std::move(p));
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (id >= (1ull << 63)) return fail(h, BK_E_ARG, "id must be below 2^63");
  if (!finite_vec(vector, h->dim)) return fail(h, BK_E_ARG, "a vector has a non-finite component");
  if (!prepare(h, vector, h->scratch.data())) return fail(h, BK_E_ARG, "a zero vector under cosine");
  svs::DynamicVamana* ix = h->idx.load(std::memory_order_acquire);
  h->touched = true;
  if (!ix) {
    std::vector<size_t> idv{(size_t)id};
    publish(h, make_index(h, 1, idv, [&](size_t) { return h->scratch.data(); }));
    h->live = 1;
    return BK_OK;
  }
  if (ix->has_id(id)) return fail(h, BK_E_EXISTS, "id is live");
  size_t e = h->empties.load();
  bool reuse = e > 0;
  size_t idv[1] = {(size_t)id};
  ix->add_points(svs::data::ConstSimpleDataView<float>(h->scratch.data(), 1, h->dim), std::span<const size_t>(idv, 1), reuse);
  if (reuse && e > 0) h->empties.compare_exchange_strong(e, e - 1);
  h->live++;
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t, const float*) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  return fail(h, BK_E_UNSUPPORTED, "svs has no in-place update; remove and add");
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  svs::DynamicVamana* ix = h->idx.load(std::memory_order_acquire);
  if (!ix || id >= (1ull << 63) || !ix->has_id(id)) return fail(h, BK_E_NOT_FOUND, "id is not live");
  size_t idv[1] = {(size_t)id};
  ix->delete_points(std::span<const size_t>(idv, 1));
  h->pending++;
  h->live--;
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
  if (!prepare(h, query, h->normalized.data())) return fail(h, BK_E_ARG, "a zero query under cosine");
  svs::DynamicVamana* ix = h->idx.load(std::memory_order_acquire);
  if (!ix || h->live.load() == 0) return BK_OK;
  size_t window = std::max<size_t>(effort >= 1e9 ? (size_t)1e9 : (size_t)effort, k);
  auto sp = ix->get_search_parameters();
  sp.buffer_config_ = svs::index::vamana::SearchBufferConfig(window);
  svs::QueryResult<size_t> r(1, k);
  ix->search(r.view(), svs::data::ConstSimpleDataView<float>(h->normalized.data(), 1, h->dim), sp);
  uint32_t n = 0;
  for (uint32_t i = 0; i < k; ++i) {
    size_t id = r.index(0, i);
    float d = r.distance(0, i);
    if (id >= (1ull << 63) || !std::isfinite(d)) continue;  // an unfilled place
    // when fewer than k rows are reachable the library fills the rest of the k places with the last row again: a row is reported once
    bool seen = false;
    for (uint32_t j = 0; j < n; ++j) seen = seen || out_ids[j] == id;
    if (seen) continue;
    out_ids[n] = id;
    out_distances[n] = h->cosine ? 1.0f - d : d;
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
  GUARD_BEGIN
  svs::DynamicVamana* ix = h->idx.load(std::memory_order_acquire);
  if (!ix) return BK_OK;
  size_t p = h->pending.load();
  size_t live = h->live.load();
  if (live > 0 && p > 0 && (double)p >= std::max(1.0, h->prm.consolidate_at * (double)live)) {
    auto t0 = std::chrono::steady_clock::now();
    ix->consolidate();  // unlinks the Deleted nodes; their slots become Empty
    h->consolidate_us += std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - t0).count();
    h->consolidations++;
    // deletes that arrived during the consolidate may or may not have been unlinked: keep them counted for the next one
    size_t cur = h->pending.load();
    while (!h->pending.compare_exchange_weak(cur, cur > p ? cur - p : 0)) {}
    h->empties += p;
    *did_work = 1;
    return BK_OK;
  }
  if (h->prm.compact_at > 0 && live > 0 && (double)h->empties.load() >= h->prm.compact_at * (double)live && h->pending.load() == 0) {
    auto t0 = std::chrono::steady_clock::now();
    ix->compact();  // exclusive: waits for running searches and holds back new ones
    h->compact_us += std::chrono::duration_cast<std::chrono::microseconds>(std::chrono::steady_clock::now() - t0).count();
    h->compactions++;
    h->empties = 0;
    *did_work = 1;
  }
  return BK_OK;
  GUARD_END(h)
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  std::string s = std::string("{\"repr\":\"") + repr_name(h->prm.repr) + "\",\"code_bits\":" + std::to_string(repr_bits(h->prm.repr)) +
                  ",\"R\":" + std::to_string(h->prm.R) + ",\"L_build\":" + std::to_string(h->prm.L_build) +
                  ",\"live\":" + std::to_string(h->live.load()) + ",\"deleted_pending\":" + std::to_string(h->pending.load()) +
                  ",\"empty_slots\":" + std::to_string(h->empties.load()) +
                  ",\"consolidations\":" + std::to_string(h->consolidations.load()) + ",\"consolidate_s\":" + std::to_string(h->consolidate_us.load() / 1e6) +
                  ",\"compactions\":" + std::to_string(h->compactions.load()) + ",\"compact_s\":" + std::to_string(h->compact_us.load() / 1e6) +
                  ",\"threads_build\":" + std::to_string(h->threads);
  svs::DynamicVamana* ix = h->idx.load(std::memory_order_acquire);
  if (ix) {
    auto b = ix->get_memory_breakdown();
    s += ",\"slots\":" + std::to_string(ix->size()) + ",\"graph_bytes\":" + std::to_string(b.graph_bytes) + ",\"data_bytes\":" + std::to_string(b.data_bytes) +
         ",\"metadata_bytes\":" + std::to_string(b.metadata_bytes) + ",\"bytes_held\":" + std::to_string(b.graph_bytes + b.data_bytes + b.metadata_bytes);
  }
  s += "}";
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
    svs::DynamicVamana* ix = h->idx.load();
    if (!ix) return fail(h, BK_E_UNSUPPORTED, "svs cannot save an index that holds no rows yet");
    if (mkdir(path, 0777) != 0) return fail(h, BK_E_IO, "cannot create the directory");
    {
      std::ofstream out(std::string(path) + "/index.svs", std::ios::binary);
      ix->save(out);  // consolidates and compacts first (the library's own save)
      if (!out) return fail(h, BK_E_IO, "cannot write index.svs");
    }
    h->pending = 0;
    h->empties = 0;
    std::ofstream meta(std::string(path) + "/meta.txt");
    meta << "bk-svs-1 " << h->dim << " " << h->metric << " " << repr_name(h->prm.repr) << " " << h->live.load() << "\n";
    if (!meta) return fail(h, BK_E_IO, "cannot write meta.txt");
    return BK_OK;
  } catch (const std::exception& e) {
    return fail(h, BK_E_IO, std::string("svs save: ") + e.what());
  } catch (...) {
    return fail(h, BK_E_IO, "svs save failed");
  }
}

const char* bk_last_error(bk_index* h) { return h ? h->err.c_str() : tls_error.c_str(); }

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
