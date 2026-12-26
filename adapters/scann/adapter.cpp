// ScaNN's C++ core behind the C interface of bakeoff.h. Apache-2.0 library (google-research/scann), pinned in PIN, built by
// the Makefile from the fetched source with Bazel (not vendored). No Python and no TensorFlow: the adapter links `ScannInterface`
// (scann/scann_ops/cc/scann.h), the C++ class under the released Python package, and calls the same mutator that package's `upsert` and `delete`
// call (scann/scann_ops/cc/scann_npy.cc).
//
// Index. The library's own autopilot configuration (scann/utils/single_machine_autopilot.cc) with `incremental_mode: ONLINE_INCREMENTAL`: a k-means
// partition tree, 4-bit asymmetric hashing of the residuals in blocks of 2 dimensions, and an exact reordering of the candidates on float32
// (params "reorder": "float32" default, "bfloat16", "int8"). Autopilot picks the number of partitions from the number of rows, and uses exact
// brute force below a size bound (about 8,400 rows at 768 dimensions). Params "incremental": "online_incremental" (default), "online", "none";
// "leaves": N replaces autopilot by a fixed tree of N partitions (for tests at small sizes).
//
// Effort is `leaves_to_search` (partitions searched). The number of candidates that are reordered is autopilot's (317 for k = 10); params
// "reorder_k" overrides it. effort <= 0 is the library's default.
//
// Metrics. Cosine: unit vectors and the library's dot product distance (autopilot then uses anisotropic quantization); distance = 1 - dot.
// L2: the library's squared L2.
//
// Add, update and delete are the library's own and take effect at once. A delete moves the last row into the freed position (as the library's
// Python wrapper does in its docid table), so the adapter keeps the two id tables and no filter of its own. After every write the adapter calls
// the mutator's IncrementalMaintenance(), as the library's Python wrapper does: it re-assigns, splits and shrinks partitions on the calling
// thread, and when it asks for a full retrain (the collection became too small for a tree) the adapter runs RetrainAndReindex. So there is no
// work for bk_maintain, and the cost of maintenance is in the latency of the write that triggered it.
//
// Training happens in bk_build (`add_before_build` false). The dataset is moved into the library, not copied. Threads: `threads` for training and
// for the pool of the mutator; a search runs on the calling thread.
#include <algorithm>
#include <cmath>
#include <cstdint>
#include <cstdlib>
#include <cstring>
#include <fstream>
#include <memory>
#include <string>
#include <tuple>
#include <unordered_map>
#include <unordered_set>
#include <vector>

#include <malloc.h>
#include <sys/stat.h>
#include <unistd.h>

#include "google/protobuf/text_format.h"
#include "scann/data_format/datapoint.h"
#include "scann/data_format/dataset.h"
#include "scann/scann_ops/cc/scann.h"
#include "scann/utils/threads.h"

#include "bakeoff.h"
#include "cpu.h"

#ifndef SCANN_COMMIT
#define SCANN_COMMIT "unknown"
#endif

namespace {

using research_scann::DatapointIndex;
using research_scann::DatapointPtr;
using research_scann::DenseDataset;
using research_scann::ScannConfig;
using research_scann::ScannInterface;
using research_scann::SingleMachineFactoryOptions;
using Mutator = research_scann::SingleMachineSearcherBase<float>::Mutator;

thread_local std::string tls_error;

struct Params {
  std::string reorder = "float32", incremental = "online_incremental";
  size_t leaves = 0, reorder_k = 0;
  double reserve = 1.25;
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
      if (*p == '\\') return false;  // no key or value of ours needs an escape
      if (out) out->push_back(*p);
      ++p;
    }
    return p < end && *p++ == '"';
  }
  bool parse(Params* out) {
    if (!eat('{')) return false;
    if (eat('}')) { ws(); return p == end; }
    for (;;) {
      std::string key, text;
      if (!str(&key) || !eat(':')) return false;
      ws();
      bool is_num = false;
      double v = 0;
      if (p < end && *p == '"') {
        if (!str(&text)) return false;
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
      if (key == "reorder") {
        if (text != "float32" && text != "bfloat16" && text != "int8") return false;
        out->reorder = text;
      } else if (key == "incremental") {
        if (text != "online_incremental" && text != "online" && text != "none") return false;
        out->incremental = text;
      } else if (key == "leaves" || key == "reorder_k") {
        if (!is_num || !(v >= 0 && v <= 1e9)) return false;
        (key == "leaves" ? out->leaves : out->reorder_k) = (size_t)v;
      } else if (key == "reserve") {
        if (!is_num || !(v >= 0 && v <= 4)) return false;
        out->reserve = v;
      }
      if (eat(',')) continue;
      if (eat('}')) { ws(); return p == end; }
      return false;
    }
  }
};

std::string upper(std::string s) {
  for (auto& c : s) c = (char)std::toupper((unsigned char)c);
  return s;
}

}  // namespace

struct bk_index {
  uint32_t dim = 0;
  int metric = 0;
  bool cosine = false;
  uint32_t threads = 1;
  Params prm;
  std::unique_ptr<ScannInterface> scann;  // null until there is a row to train on
  Mutator* mutator = nullptr;              // owned by the searcher; a retrain replaces both
  std::shared_ptr<research_scann::ThreadPool> pool;
  std::vector<uint64_t> ext;               // the library's row index -> the caller's id
  std::unordered_map<uint64_t, DatapointIndex> row;
  bool built = false, broken = false;
  uint64_t retrains = 0;
  std::string err;
  std::vector<float> scratch;
};

namespace {

int fail(bk_index* h, int code, const std::string& msg) {
  if (h) h->err = msg; else tls_error = msg;
  return code;
}

#define GUARD_BEGIN try {
#define GUARD_END(h)                                                                                      \
  }                                                                                                       \
  catch (const std::exception& e) { return fail(h, BK_E_INTERNAL, std::string("scann: ") + e.what()); }   \
  catch (...) { return fail(h, BK_E_INTERNAL, "scann: unknown exception"); }

// the vector as given to the library: unit length for cosine. Null, or why the vector is unusable.
const char* prepare(const bk_index* h, const float* v, float* out) {
  double s = 0;
  for (uint32_t i = 0; i < h->dim; ++i) {
    if (!std::isfinite(v[i])) return "a vector has a non-finite component";
    s += (double)v[i] * v[i];
  }
  if (!h->cosine) {
    std::memcpy(out, v, sizeof(float) * h->dim);
    return nullptr;
  }
  if (!(s > 0) || !std::isfinite(s)) return "a zero vector under cosine";
  const double inv = 1.0 / std::sqrt(s);
  for (uint32_t i = 0; i < h->dim; ++i) out[i] = (float)(v[i] * inv);
  return nullptr;
}

std::string config_text(const bk_index* h, size_t rows) {
  const Params& p = h->prm;
  const std::string measure = h->cosine ? "DotProductDistance" : "SquaredL2Distance";
  std::string s = "num_neighbors: 10 distance_measure { distance_measure: \"" + measure + "\" } ";
  // a fixed tree cannot be trained on fewer rows than the 16 centers of a hashing block: autopilot (brute force at this size) then
  if (p.leaves == 0 || rows < std::max<size_t>(p.leaves, 16)) {
    const std::string mode = p.incremental == "none" ? "NONE" : upper(p.incremental);
    return s + "autopilot { tree_ah { incremental_mode: " + mode + " reordering_dtype: " + upper(p.reorder) + " } }";
  }
  // a fixed tree with the hashing and reordering of autopilot
  const std::string n = std::to_string(p.leaves);
  s += "partitioning { num_children: " + n + " min_cluster_size: 10 max_clustering_iterations: 10 "
       "single_machine_center_initialization: RANDOM_INITIALIZATION partitioning_distance { distance_measure: \"SquaredL2Distance\" } "
       "query_spilling { spilling_type: FIXED_NUMBER_OF_CENTERS max_spill_centers: " + n + " } expected_sample_size: 100000 "
       "query_tokenization_distance_override { distance_measure: \"" + measure + "\" } partitioning_type: GENERIC query_tokenization_type: FLOAT ";
  if (p.incremental != "none") s += "incremental_training_config { fraction: 0.5 } ";
  s += "} hash { asymmetric_hash { quantization_distance { distance_measure: \"SquaredL2Distance\" } num_clusters_per_block: 16 "
       "max_clustering_iterations: 10 lookup_type: INT8_LUT16 expected_sample_size: 100000 projection { input_dim: " + std::to_string(h->dim) +
       " projection_type: CHUNK num_blocks: " + std::to_string(h->dim / 2) + " num_dims_per_block: 2 } ";
  if (h->cosine) s += "use_residual_quantization: true noise_shaping_threshold: 0.2 ";
  s += "} } exact_reordering { approx_num_neighbors: 317 ";
  if (p.reorder == "int8") s += "fixed_point { enabled: true } ";
  if (p.reorder == "bfloat16") s += "bfloat16 { enabled: true } ";
  return s + "}";
}

bool fetch_mutator(bk_index* h, std::string* why) {
  auto m = h->scann->GetMutator();
  if (!m.ok()) {
    *why = std::string(m.status().message());
    return false;
  }
  h->mutator = m.value();
  h->mutator->set_mutation_threadpool(h->pool);
  return true;
}

// trains the library on `n` prepared rows (moved in) and makes the mutator
bool train(bk_index* h, std::vector<float>&& rows, size_t n, std::string* why) {
  ScannConfig config;
  if (!google::protobuf::TextFormat::ParseFromString(config_text(h, n), &config)) {
    *why = "the configuration does not parse";
    return false;
  }
  auto dataset = std::make_shared<DenseDataset<float>>(std::move(rows), (DatapointIndex)n);
  SingleMachineFactoryOptions opts;
  opts.parallelization_pool = h->pool;
  h->scann = std::make_unique<ScannInterface>();
  const auto st = h->scann->Initialize(std::make_tuple(config, dataset, opts));
  if (!st.ok()) {
    *why = std::string(st.message());
    return false;
  }
  h->scann->SetNumThreads((int)h->threads - 1);  // the caller is the last of the `threads`: a retrain uses this pool
  return fetch_mutator(h, why);
}

// the library's maintenance, as its Python wrapper runs it after each write
bool maintain_now(bk_index* h, std::string* why) {
  auto m = h->mutator->IncrementalMaintenance();
  if (!m.ok()) {
    *why = "IncrementalMaintenance: " + std::string(m.status().message());
    return false;
  }
  if (!m.value().has_value()) return true;
  auto r = h->scann->RetrainAndReindex("");
  if (!r.ok()) {
    *why = "RetrainAndReindex: " + std::string(r.status().message());
    return false;
  }
  ++h->retrains;
  return fetch_mutator(h, why);
}

int internal(bk_index* h, const std::string& why) {
  h->broken = true;
  return fail(h, BK_E_INTERNAL, "scann: " + why);
}

int make(uint32_t dim, int metric, const char* params, uint32_t threads, std::unique_ptr<bk_index>* out) {
  if (dim == 0 || dim > 65536) return fail(nullptr, BK_E_ARG, "dim must be 1..65536");
  if (metric != BK_METRIC_L2 && metric != BK_METRIC_COSINE) return fail(nullptr, BK_E_ARG, "unknown metric");
  if (threads == 0) return fail(nullptr, BK_E_ARG, "threads must be >= 1");
  auto h = std::make_unique<bk_index>();
  h->dim = dim;
  h->metric = metric;
  h->cosine = metric == BK_METRIC_COSINE;
  h->threads = threads;
  if (params && *params) {
    Json j{params, params + std::strlen(params)};
    if (!j.parse(&h->prm)) return fail(nullptr, BK_E_ARG, "params is not a JSON object with valid values");
  }
  if (h->prm.leaves && dim % 2) return fail(nullptr, BK_E_ARG, "a fixed tree needs an even dimension");
  h->pool = research_scann::StartThreadPool("bk_scann", (ssize_t)threads - 1);
  h->scratch.resize(dim);
  *out = std::move(h);
  return BK_OK;
}

}  // namespace

extern "C" {

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
  return "{\"name\":\"scann\",\"version\":\"1.4.2+\",\"commit\":\"" SCANN_COMMIT "\",\"license\":\"Apache-2.0\",\"language\":\"c++\","
         "\"metrics\":[\"l2\",\"cosine\"],\"code_widths\":[4],\"code_note\":\"asymmetric hashing, 4 bits per 2 dimensions, in a partition tree\","
         "\"rerank\":\"float32 in ram (params reorder: bfloat16 or int8)\",\"vectors\":\"ram\",\"borrows_vectors\":false,"
         "\"native_update\":true,\"native_delete\":true,"
         "\"delete_note\":\"the row is removed at once, the last row moves into its place; partitions are reassigned, split and shrunk inline by IncrementalMaintenance after each write\","
         "\"filters\":true,\"add_before_build\":false,\"maintain\":false,\"maintain_concurrent\":false,\"persist\":true,"
         "\"effort_name\":\"leaves_to_search (partitions searched)\",\"effort_grid\":[1,2,4,8,12,16,24,32,48,64,96,128,192,256,384,512,768,1024,2048,5000],"
         "\"effort_auto\":true,\"abi\":1," BK_CPU_FEATURES_JSON "}";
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
  char tag[11] = {};
  uint32_t sdim = 0;
  int32_t smetric = -1;
  uint8_t built = 0;
  uint64_t n = 0;
  meta.read(tag, 10);
  meta.read((char*)&sdim, 4);
  meta.read((char*)&smetric, 4);
  meta.read((char*)&built, 1);
  meta.read((char*)&n, 8);
  if (!meta || std::strcmp(tag, "bk-scann-1") != 0 || n > (1ull << 32)) return fail(nullptr, BK_E_IO, "no saved ScaNN index at this path");
  if (sdim != dim || smetric != metric) return fail(nullptr, BK_E_ARG, "the saved index has another dimension or metric");
  h->ext.resize(n);
  meta.read((char*)h->ext.data(), n * 8);
  if (!meta) return fail(nullptr, BK_E_IO, "meta.bin is truncated");
  for (uint64_t i = 0; i < n; ++i) h->row[h->ext[i]] = (DatapointIndex)i;
  h->built = built != 0;
  if (n) {
    auto artifacts = ScannInterface::LoadArtifacts(std::string(path));
    if (!artifacts.ok()) return fail(nullptr, BK_E_IO, "scann load: " + std::string(artifacts.status().message()));
    std::get<2>(artifacts.value()).parallelization_pool = h->pool;
    h->scann = std::make_unique<ScannInterface>();
    const auto st = h->scann->Initialize(std::move(artifacts.value()));
    if (!st.ok()) return fail(nullptr, BK_E_IO, "scann load: " + std::string(st.message()));
    h->scann->SetNumThreads((int)h->threads - 1);  // the caller is the last of the `threads`: a retrain uses this pool
    std::string why;
    if (h->scann->n_points() != n || !fetch_mutator(h.get(), &why)) return fail(nullptr, BK_E_IO, "scann load: the files disagree " + why);
  }
  *out = h.release();
  return BK_OK;
  GUARD_END(nullptr)
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (n && (!ids || !vectors)) return fail(h, BK_E_ARG, "ids or vectors is NULL");
  if (h->scann) return fail(h, BK_E_STATE, "bk_build needs an empty index");
  std::unordered_set<uint64_t> seen;
  seen.reserve(n * 2);
  for (uint64_t i = 0; i < n; ++i)
    if (!seen.insert(ids[i]).second || ids[i] >= (1ull << 63)) return fail(h, BK_E_ARG, "duplicate or too large id in bk_build");
  std::vector<float> rows;
  rows.resize((size_t)n * h->dim);
  for (uint64_t i = 0; i < n; ++i)
    if (const char* why = prepare(h, vectors + i * h->dim, rows.data() + i * h->dim)) return fail(h, BK_E_ARG, why);
  if (n == 0) {
    h->built = true;
    return BK_OK;
  }
  std::string why;
  if (!train(h, std::move(rows), n, &why)) return internal(h, why);
  h->built = true;
  h->ext.assign(ids, ids + n);
  h->row.reserve(n + n / 4);
  for (uint64_t i = 0; i < n; ++i) h->row[ids[i]] = (DatapointIndex)i;
  if (h->prm.reserve > 1) h->mutator->Reserve((size_t)((double)n * h->prm.reserve));  // room to grow without reallocating the whole index
  std::unordered_set<uint64_t>().swap(seen);
  malloc_trim(0);  // what the training used and freed goes back to the system, once (measured: 760 MiB at 100,000 rows)
  return BK_OK;
  GUARD_END(h)
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (h->broken) return fail(h, BK_E_STATE, "the index failed earlier");
  if (!vector || id >= (1ull << 63)) return fail(h, BK_E_ARG, "vector is NULL or the id is too large");
  if (const char* why = prepare(h, vector, h->scratch.data())) return fail(h, BK_E_ARG, why);
  if (!h->built) return fail(h, BK_E_STATE, "bk_add before bk_build: the library trains on data first");
  if (h->row.count(id)) return fail(h, BK_E_EXISTS, "id is live");
  std::string why;
  if (!h->scann) {  // built with no rows: train on the first one
    if (!train(h, std::vector<float>(h->scratch), 1, &why)) return internal(h, why);
  } else {
    const DatapointPtr<float> dptr = research_scann::MakeDatapointPtr<float>(h->scratch.data(), h->dim);
    auto r = h->mutator->AddDatapoint(dptr, "", {});
    if (!r.ok()) return internal(h, std::string(r.status().message()));
    if (r.value() != h->ext.size()) return internal(h, "the library put a new row somewhere else than at the end");
  }
  h->row[id] = (DatapointIndex)h->ext.size();
  h->ext.push_back(id);
  if (!maintain_now(h, &why)) return internal(h, why);
  return BK_OK;
  GUARD_END(h)
}

int bk_update(bk_index* h, uint64_t id, const float* vector) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (h->broken) return fail(h, BK_E_STATE, "the index failed earlier");
  if (!vector) return fail(h, BK_E_ARG, "vector is NULL");
  if (const char* why = prepare(h, vector, h->scratch.data())) return fail(h, BK_E_ARG, why);
  auto it = h->row.find(id);
  if (it == h->row.end()) return fail(h, BK_E_NOT_FOUND, "id is not live");
  const DatapointPtr<float> dptr = research_scann::MakeDatapointPtr<float>(h->scratch.data(), h->dim);
  auto r = h->mutator->UpdateDatapoint(dptr, it->second, {});
  if (!r.ok()) return internal(h, std::string(r.status().message()));
  std::string why;
  if (!maintain_now(h, &why)) return internal(h, why);
  return BK_OK;
  GUARD_END(h)
}

int bk_remove(bk_index* h, uint64_t id) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (h->broken) return fail(h, BK_E_STATE, "the index failed earlier");
  auto it = h->row.find(id);
  if (it == h->row.end()) return fail(h, BK_E_NOT_FOUND, "id is not live");
  const DatapointIndex at = it->second;
  const auto st = h->mutator->RemoveDatapoint(at);
  if (!st.ok()) return internal(h, std::string(st.message()));
  h->row.erase(it);
  const uint64_t last = h->ext.back();
  h->ext.pop_back();
  if (at < h->ext.size()) {
    h->ext[at] = last;
    h->row[last] = at;
  }
  std::string why;
  if (!maintain_now(h, &why)) return internal(h, why);
  return BK_OK;
  GUARD_END(h)
}

int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  if (h->broken) return fail(h, BK_E_STATE, "the index failed earlier");
  if (!query || !out_ids || !out_distances || !out_n) return fail(h, BK_E_ARG, "NULL argument");
  if (k == 0) return fail(h, BK_E_ARG, "k must be >= 1");
  if (!std::isfinite(effort)) return fail(h, BK_E_ARG, "effort must be a number");
  if (const char* why = prepare(h, query, h->scratch.data())) return fail(h, BK_E_ARG, why);
  *out_n = 0;
  if (h->ext.empty()) return BK_OK;
  const int final_nn = (int)std::min<size_t>(k, h->ext.size());
  const int leaves = effort > 0 ? (int)std::min(effort, 1e9) : -1;
  int pre = h->prm.reorder_k ? (int)h->prm.reorder_k : -1;
  if (pre > 0) pre = std::max(pre, final_nn);
  research_scann::NNResultsVector res;
  const auto st = h->scann->Search(research_scann::MakeDatapointPtr<float>(h->scratch.data(), h->dim), &res, final_nn, pre, leaves);
  if (!st.ok()) return fail(h, BK_E_INTERNAL, "scann search: " + std::string(st.message()));
  uint32_t n = 0;
  for (const auto& r : res) {
    if (n >= k) break;
    // no filter here: a row that the library should not return has to be seen by the driver
    out_ids[n] = h->ext.at(r.first);
    out_distances[n] = h->cosine ? 1.0f + r.second : r.second;  // the library's dot product distance is -dot
    ++n;
  }
  *out_n = n;
  return BK_OK;
  GUARD_END(h)
}

int bk_maintain(bk_index* h, uint64_t, uint32_t* did_work) {
  if (!h || !did_work) return fail(h, BK_E_ARG, "bad argument");
  *did_work = 0;
  return BK_OK;
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  if (!h) return fail(nullptr, BK_E_ARG, "handle is NULL");
  GUARD_BEGIN
  size_t partitions = 0, pre = 0;
  if (h->scann) {
    const ScannConfig* c = h->scann->config();
    if (c->has_partitioning()) partitions = (size_t)c->partitioning().num_children();
    if (c->has_exact_reordering()) pre = (size_t)c->exact_reordering().approx_num_neighbors();
  }
  const uint64_t n = h->ext.size();
  // without partitions autopilot is on exact brute force, on float32 rows whatever `reorder` says
  const uint64_t full = partitions == 0 ? 4ull * h->dim : h->prm.reorder == "int8" ? h->dim : h->prm.reorder == "bfloat16" ? 2ull * h->dim : 4ull * h->dim;
  // an estimate: the reordering vectors and the 4-bit codes of the rows (autopilot keeps float32 rows also for int8 training inputs)
  const std::string s = "{\"code_bits\":4,\"live\":" + std::to_string(n) + ",\"partitions\":" + std::to_string(partitions) +
                        ",\"reorder\":\"" + h->prm.reorder + "\",\"reorder_candidates\":" + std::to_string(pre) +
                        ",\"retrains\":" + std::to_string(h->retrains) + ",\"bytes_held\":" + std::to_string(n * (full + h->dim / 4)) +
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
  GUARD_BEGIN
  if (h->broken) return fail(h, BK_E_STATE, "the index failed earlier");
  if (access(path, F_OK) == 0) return fail(h, BK_E_IO, "path exists already");
  if (mkdir(path, 0777) != 0) return fail(h, BK_E_IO, "cannot create the directory");
  const uint32_t dim = h->dim;
  const int32_t metric = h->metric;
  const uint8_t built = h->built;
  const uint64_t n = h->ext.size();
  std::ofstream meta(std::string(path) + "/meta.bin", std::ios::binary);
  meta.write("bk-scann-1", 10);
  meta.write((const char*)&dim, 4);
  meta.write((const char*)&metric, 4);
  meta.write((const char*)&built, 1);
  meta.write((const char*)&n, 8);
  meta.write((const char*)h->ext.data(), n * 8);
  if (!meta.flush()) return fail(h, BK_E_IO, "cannot write meta.bin");
  if (n) {
    auto assets = h->scann->Serialize(path, true);
    if (!assets.ok()) return fail(h, BK_E_IO, "scann save: " + std::string(assets.status().message()));
    std::string text;
    google::protobuf::TextFormat::PrintToString(assets.value(), &text);
    std::ofstream out(std::string(path) + "/scann_assets.pbtxt");
    out << text;
    if (!out.flush()) return fail(h, BK_E_IO, "cannot write scann_assets.pbtxt");
  }
  return BK_OK;
  GUARD_END(h)
}

const char* bk_last_error(bk_index* h) { return h ? h->err.c_str() : tls_error.c_str(); }

int bk_close(bk_index* h) {
  try { delete h; } catch (...) {}
  return BK_OK;
}

}  // extern "C"
