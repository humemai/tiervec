/* A C program against include/tiervec.h: every family of functions, the error codes, and a filter. Built and run by the job `rust`:
 *   cc -std=c11 -Wall -Wextra -Werror -Iinclude tests/smoke.c -L../target/release -ltiervec_c -o smoke
 */
#include "tiervec.h"

#include <math.h>
#include <stdio.h>
#include <string.h>

#define CHECK(x) do { int rc_ = (x); if (rc_ != TV_OK) { fprintf(stderr, "%s:%d: %s -> %d: %s\n", __FILE__, __LINE__, #x, rc_, tv_last_error()); return 1; } } while (0)
#define EXPECT(x) do { if (!(x)) { fprintf(stderr, "%s:%d: expected %s\n", __FILE__, __LINE__, #x); return 1; } } while (0)

enum { DIM = 8, N = 600 };

static void vec(int id, float *v) {
  for (int j = 0; j < DIM; j++) v[j] = (float)sin(id * 0.37 + j * 1.3) + (float)(id % 7) * 0.01f;
}

static bool even(void *ctx, int64_t id) { (void)ctx; return id % 2 == 0; }

int main(void) {
  float v[DIM];
  int64_t ids[10];
  float scores[10];
  size_t n = 0;
  TvFilter only_even = {even, NULL};

  EXPECT(tv_api_version() == ((TV_API_VERSION_MAJOR << 16) | TV_API_VERSION_MINOR));

  /* the flat index: exact scan, filter, delete, save and load */
  TvFlat *flat = NULL;
  CHECK(tv_flat_new(DIM, TV_METRIC_L2, TV_QUANT_NONE, 0, TV_SQ8_F8X4, &flat));
  for (int id = 0; id < N; id++) { vec(id, v); CHECK(tv_flat_add(flat, id, v, DIM)); }
  EXPECT(tv_flat_size(flat) == N);
  vec(42, v);
  CHECK(tv_flat_search(flat, v, DIM, 5, NULL, ids, scores, &n));
  EXPECT(n == 5 && ids[0] == 42 && scores[0] == 0.0f);
  CHECK(tv_flat_search(flat, v, DIM, 5, &only_even, ids, scores, &n));
  EXPECT(n == 5);
  for (size_t i = 0; i < n; i++) EXPECT(ids[i] % 2 == 0);
  bool was = false;
  CHECK(tv_flat_delete(flat, 42, &was));
  EXPECT(was && tv_flat_size(flat) == N - 1);
  CHECK(tv_flat_save(flat, "smoke.flat"));
  TvFlat *again = NULL;
  CHECK(tv_flat_load("smoke.flat", &again));
  EXPECT(tv_flat_size(again) == N - 1);
  tv_flat_free(again);
  remove("smoke.flat");

  /* errors are codes and a message, never a crash */
  EXPECT(tv_flat_add(flat, 1, v, DIM + 1) == TV_ERR_ARGUMENT);
  EXPECT(strlen(tv_last_error()) > 0);
  EXPECT(tv_flat_add(NULL, 1, v, DIM) == TV_ERR_NULL);
  EXPECT(tv_flat_add(flat, 1, NULL, DIM) == TV_ERR_ARGUMENT);
  EXPECT(tv_flat_new(0, TV_METRIC_L2, TV_QUANT_NONE, 0, TV_SQ8_F8X4, &again) == TV_ERR_ARGUMENT);
  EXPECT(tv_flat_new(DIM, 9, TV_QUANT_NONE, 0, TV_SQ8_F8X4, &again) == TV_ERR_ARGUMENT);
  EXPECT(tv_flat_load("no-such-file.flat", &again) == TV_ERR_IO);
  tv_flat_free(flat);
  tv_flat_free(NULL);

  /* the IVF index trains itself at train_at */
  TvIvf *ivf = NULL;
  CHECK(tv_ivf_new(DIM, TV_METRIC_COSINE, TV_QUANT_SQ8, 0, 0, 300, 0, 1, 42, 1, &ivf));
  for (int id = 0; id < N; id++) { vec(id, v); CHECK(tv_ivf_add(ivf, id, v, DIM)); }
  EXPECT(tv_ivf_size(ivf) == N && tv_ivf_nlist(ivf) > 0);
  vec(7, v);
  CHECK(tv_ivf_search(ivf, v, DIM, 3, tv_ivf_nlist(ivf), NULL, ids, scores, &n));
  EXPECT(n == 3 && ids[0] == 7);
  CHECK(tv_ivf_retrain(ivf));
  tv_ivf_free(ivf);

  /* the tiered index: write, seal, checkpoint, close, open */
  TvTier *tier = NULL;
  CHECK(tv_tier_create(DIM, TV_METRIC_DOT, "graph.efSearch=64", &tier));
  for (int id = 0; id < N; id++) { vec(id, v); CHECK(tv_tier_add(tier, id, v, DIM)); }
  bool sealed = false;
  CHECK(tv_tier_seal_now(tier, &sealed));
  EXPECT(sealed && tv_tier_segment_count(tier) == 1 && tv_tier_len(tier) == N);
  vec(5, v);
  CHECK(tv_tier_search(tier, v, DIM, 4, 0, NULL, ids, scores, &n));
  EXPECT(n == 4);
  CHECK(tv_tier_checkpoint(tier, "smoke-index"));
  CHECK(tv_tier_close(tier));
  EXPECT(tv_tier_add(tier, 9999, v, DIM) == TV_ERR_CLOSED);
  tv_tier_free(tier);
  TvTier *reopened = NULL;
  CHECK(tv_tier_open("smoke-index", NULL, &reopened));
  EXPECT(tv_tier_len(reopened) == N);
  TvTier *second = NULL;
  EXPECT(tv_tier_open("smoke-index", NULL, &second) == TV_ERR_LOCKED);
  tv_tier_free(reopened);
  EXPECT(tv_tier_create(DIM, TV_METRIC_L2, "nonsense=1", &second) == TV_ERR_ARGUMENT);

  puts("C smoke test: ok");
  return 0;
}
