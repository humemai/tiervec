/*
 * A brute-force adapter that is wrong on purpose, for tests/broken_adapter.rs (humemai/tiervec#800). It claims "search_beside_write" and
 * holds a mutex around its rows, so that alone it is correct; params.fault breaks it, and only while a search is in flight, which is what
 * a library does that is not safe beside writes:
 *   "deleted"   a row removed while a search runs stays searchable
 *   "lost_new"  a row added while a search runs is never found
 * "slow_writes" is no fault of the results: every write takes 4 ms, more than the schedule of the test gives it. "locking_writes": the
 * same 4 ms with the mutex held, so that searches queue up behind the writes.
 * Not an adapter to copy: it checks no arguments, has no cosine, and no save.
 */
#include <pthread.h>
#include <stdatomic.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

#include "../include/bakeoff.h"

typedef struct {
  uint64_t id;
  float* v;
  int live, searchable;
} row;

struct bk_index {
  uint32_t dim;
  int fault_deleted, fault_lost, slow_writes, locking_writes;
  atomic_int searching;
  pthread_mutex_t mu;
  row* rows;
  size_t n, cap;
};

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }

const char* bk_capabilities(void) {
  return "{\"name\":\"broken\",\"version\":\"0\",\"commit\":\"\",\"license\":\"Apache-2.0\",\"language\":\"c\",\"metrics\":[\"l2\"],"
         "\"code_widths\":[32],\"rerank\":\"none\",\"vectors\":\"ram\",\"borrows_vectors\":false,\"native_update\":false,\"native_delete\":true,"
         "\"delete_note\":\"test\",\"filters\":false,\"search_beside_write\":true,\"maintain\":false,\"maintain_concurrent\":false,"
         "\"persist\":false,\"effort_name\":\"none\",\"effort_grid\":[1],\"effort_auto\":false,\"abi\":1}";
}

int bk_open(uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out) {
  (void)threads;
  if (metric != BK_METRIC_L2) return BK_E_ARG;
  bk_index* h = calloc(1, sizeof *h);
  h->dim = dim;
  h->fault_deleted = params && strstr(params, "\"fault\":\"deleted\"");
  h->fault_lost = params && strstr(params, "\"fault\":\"lost_new\"");
  h->slow_writes = params && strstr(params, "\"fault\":\"slow_writes\"");
  h->locking_writes = params && strstr(params, "\"fault\":\"locking_writes\"");
  pthread_mutex_init(&h->mu, NULL);
  *out = h;
  return BK_OK;
}

static row* find(bk_index* h, uint64_t id) {
  for (size_t i = 0; i < h->n; ++i)
    if (h->rows[i].live && h->rows[i].id == id) return &h->rows[i];
  return NULL;
}

static void append(bk_index* h, uint64_t id, const float* v, int searchable) {
  if (h->n == h->cap) {
    h->cap = h->cap * 2 + 1024;
    h->rows = realloc(h->rows, h->cap * sizeof *h->rows);
  }
  row* r = &h->rows[h->n++];
  r->id = id;
  r->v = malloc(h->dim * sizeof(float));
  memcpy(r->v, v, h->dim * sizeof(float));
  r->live = 1;
  r->searchable = searchable;
}

int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors) {
  pthread_mutex_lock(&h->mu);
  for (uint64_t i = 0; i < n; ++i) append(h, ids[i], vectors + i * h->dim, 1);
  pthread_mutex_unlock(&h->mu);
  return BK_OK;
}

int bk_add(bk_index* h, uint64_t id, const float* vector) {
  if (h->slow_writes) usleep(4000);
  int lost = h->fault_lost && atomic_load(&h->searching) > 0;
  pthread_mutex_lock(&h->mu);
  if (h->locking_writes) usleep(4000);
  int rc = BK_OK;
  if (find(h, id)) rc = BK_E_EXISTS;
  else append(h, id, vector, !lost);
  pthread_mutex_unlock(&h->mu);
  return rc;
}

int bk_update(bk_index* h, uint64_t id, const float* vector) {
  (void)h, (void)id, (void)vector;
  return BK_E_UNSUPPORTED;
}

int bk_remove(bk_index* h, uint64_t id) {
  if (h->slow_writes) usleep(4000);
  int ghost = h->fault_deleted && atomic_load(&h->searching) > 0;
  pthread_mutex_lock(&h->mu);
  if (h->locking_writes) usleep(4000);
  row* r = find(h, id);
  if (r) {
    r->live = 0;
    r->searchable = r->searchable && ghost;
  }
  pthread_mutex_unlock(&h->mu);
  return r ? BK_OK : BK_E_NOT_FOUND;
}

int bk_search(bk_index* h, const float* q, uint32_t k, double effort, uint64_t* out_ids, float* out_d, uint32_t* out_n) {
  (void)effort;
  atomic_fetch_add(&h->searching, 1);
  usleep(2000); /* a search that takes a while, so that writes run beside it */
  pthread_mutex_lock(&h->mu);
  uint32_t n = 0;
  for (size_t i = 0; i < h->n; ++i) {
    if (!h->rows[i].searchable) continue;
    float d = 0;
    for (uint32_t j = 0; j < h->dim; ++j) d += (q[j] - h->rows[i].v[j]) * (q[j] - h->rows[i].v[j]);
    if (n == k && d >= out_d[n - 1]) continue;
    uint32_t at = n < k ? n++ : n - 1;
    for (; at > 0 && out_d[at - 1] > d; --at) out_d[at] = out_d[at - 1], out_ids[at] = out_ids[at - 1];
    out_d[at] = d;
    out_ids[at] = h->rows[i].id;
  }
  pthread_mutex_unlock(&h->mu);
  atomic_fetch_sub(&h->searching, 1);
  *out_n = n;
  return BK_OK;
}

int bk_maintain(bk_index* h, uint64_t budget_us, uint32_t* did_work) {
  (void)h, (void)budget_us;
  *did_work = 0;
  return BK_OK;
}

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
  (void)h;
  if (needed) *needed = 3;
  if (cap < 3) return BK_E_ARG;
  memcpy(buf, "{}", 3);
  return BK_OK;
}

int bk_load(const char* path, uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out) {
  (void)path, (void)dim, (void)metric, (void)params, (void)threads, (void)out;
  return BK_E_UNSUPPORTED;
}
int bk_save(bk_index* h, const char* path) {
  (void)h, (void)path;
  return BK_E_UNSUPPORTED;
}
const char* bk_last_error(bk_index* h) {
  (void)h;
  return "";
}
int bk_close(bk_index* h) {
  if (!h) return BK_OK;
  for (size_t i = 0; i < h->n; ++i) free(h->rows[i].v);
  free(h->rows);
  free(h);
  return BK_OK;
}
