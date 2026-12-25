/* An adapter with known costs (tests/driver_measures.rs): exact cosine search over a copy of the rows, a CPU burn of a set length in each
 * search and each maintenance step, one step of maintenance owed for each removed row, a file of its own that it maps, and an effort below
 * which half of every answer is missing. Built with -DBORROWS it says that it borrows the vectors. Not a candidate. */
#include <fcntl.h>
#include <math.h>
#include <pthread.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/mman.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>

#include "../include/bakeoff.h"

#ifndef DIM
#define DIM 8
#define CAP 100000
#else
#define CAP 6000
#endif

struct bk_index {
    pthread_mutex_t mu;
    float v[CAP][DIM];
    unsigned char live[CAP];
    long born[CAP], writes;
    long search_us, maint_us, need_effort, fade_writes, pending, cleanups, pool_search;
    long maint_sleep_us, busy_search_us, flush_us;
    long spike_mib, idle_poll_us;
    int maintaining; /* a maintenance call is running */
    char err[64];
};

static double thread_s(void) {
    struct timespec t;
    clock_gettime(CLOCK_THREAD_CPUTIME_ID, &t);
    return (double)t.tv_sec + 1e-9 * (double)t.tv_nsec;
}
static void burn(long us) {
    double until = thread_s() + 1e-6 * (double)us;
    while (thread_s() < until) {
    }
}
static void nap(long us) {
    struct timespec t = {us / 1000000, (us % 1000000) * 1000};
    nanosleep(&t, NULL);
}
static void* burn_on_a_thread(void* us) {
    burn(*(long*)us);
    return NULL;
}
static long param(const char* json, const char* key) {
    char k[64];
    snprintf(k, sizeof k, "\"%s\":", key);
    const char* p = json ? strstr(json, k) : NULL;
    return p ? strtol(p + strlen(k), NULL, 10) : 0;
}

uint32_t bk_abi_version(void) { return BK_ABI_VERSION; }
const char* bk_capabilities(void) {
    return "{\"name\":\"fake\",\"version\":\"0\",\"commit\":\"\",\"license\":\"Apache-2.0\",\"language\":\"c\",\"metrics\":[\"cosine\"],"
           "\"code_widths\":[32],\"rerank\":\"fp32 in ram\",\"vectors\":\"ram\","
#ifdef BORROWS
           "\"borrows_vectors\":true,"
#else
           "\"borrows_vectors\":false,"
#endif
           "\"native_update\":true,\"native_delete\":true,\"delete_note\":\"\",\"filters\":false,\"maintain\":true,\"maintain_concurrent\":true,"
#ifdef OWN_THREADS
           "\"search_threads_own\":true,"
#endif
           "\"persist\":false,\"effort_name\":\"e\",\"effort_grid\":[10,20,40,80,160,320],\"effort_auto\":false,\"abi\":1}";
}
int bk_open(uint32_t dim, int metric, const char* json, uint32_t threads, bk_index** out) {
    (void)threads;
    if (dim != DIM || metric != BK_METRIC_COSINE) return BK_E_ARG;
    bk_index* h = calloc(1, sizeof *h);
    if (!h) return BK_E_INTERNAL;
    pthread_mutex_init(&h->mu, NULL);
    h->search_us = param(json, "search_us");
    h->pool_search = param(json, "pool_search");
    h->maint_us = param(json, "maint_us");
    h->need_effort = param(json, "need_effort");
    h->fade_writes = param(json, "fade_writes");
    h->maint_sleep_us = param(json, "maint_sleep_us");
    h->busy_search_us = param(json, "busy_search_us");
    h->flush_us = param(json, "flush_us");
    h->spike_mib = param(json, "spike_mib");
    h->idle_poll_us = param(json, "idle_poll_us");
    long live = param(json, "live_mib"); /* a file of the library's in the folder it is given for temporary files */
    const char* tmp = getenv("TMPDIR");
    if (live > 0 && tmp) {
        char path[4096];
        static char block[1 << 20];
        memset(block, 1, sizeof block);
        snprintf(path, sizeof path, "%s/live.bin", tmp);
        FILE* f = fopen(path, "wb");
        if (!f) return BK_E_IO;
        for (long i = 0; i < live; i++)
            if (fwrite(block, 1, sizeof block, f) != sizeof block) return BK_E_IO;
        fclose(f);
    }
    long mib = param(json, "map_mib");
    const char* p = json ? strstr(json, "\"map_path\":\"") : NULL;
    if (p && mib > 0) {
        char path[4096];
        p += strlen("\"map_path\":\"");
        snprintf(path, sizeof path, "%.*s", (int)strcspn(p, "\""), p);
        int fd = open(path, O_RDWR | O_CREAT, 0600);
        size_t len = (size_t)mib << 20;
        if (fd < 0 || ftruncate(fd, (off_t)len) != 0) return BK_E_IO;
        volatile char* m = mmap(NULL, len, PROT_READ, MAP_SHARED, fd, 0);
        if (m == MAP_FAILED) return BK_E_IO;
        for (size_t i = 0; i < len; i += 4096) (void)m[i];
        close(fd); /* the mapping stays until the process ends */
    }
    *out = h;
    return BK_OK;
}
static int put(bk_index* h, uint64_t id, const float* v, long born) {
    if (id >= CAP) return BK_E_FULL;
    double n = 0;
    for (int i = 0; i < DIM; i++) n += (double)v[i] * v[i];
    for (int i = 0; i < DIM; i++) h->v[id][i] = (float)(v[i] / sqrt(n));
    h->live[id] = 1;
    h->born[id] = born;
    return BK_OK;
}
int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* v) {
    for (uint64_t i = 0; i < n; i++)
        if (put(h, ids[i], v + i * DIM, -1) != BK_OK) return BK_E_FULL;
    if (h->spike_mib) { /* a peak of the build that is over before a sampler looks */
        size_t len = (size_t)h->spike_mib << 20;
        char* m = mmap(NULL, len, PROT_READ | PROT_WRITE, MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
        if (m == MAP_FAILED) return BK_E_INTERNAL;
        memset(m, 1, len);
        nap(2000);
        munmap(m, len);
    }
    nap(h->flush_us); /* a flush to disk after the rows are searchable */
    return BK_OK;
}
/* the rows a block at a time, the last row first, as an adapter that takes a sample spread over all rows does */
int bk_build_from(bk_index* h, uint64_t n, const uint64_t* ids, bk_rows_fn rows, void* ctx, uint64_t block) {
    if (n && !rows(ctx, n - 1, 1)) return BK_E_IO;
    for (uint64_t at = 0; at < n; at += block) {
        uint64_t count = n - at < block ? n - at : block;
        const float* v = rows(ctx, at, count);
        if (!v) return BK_E_IO;
        if (bk_build(h, count, ids + at, v) != BK_OK) return BK_E_FULL;
    }
    return BK_OK;
}
int bk_add(bk_index* h, uint64_t id, const float* v) {
    pthread_mutex_lock(&h->mu);
    int rc = put(h, id, v, ++h->writes);
    pthread_mutex_unlock(&h->mu);
    return rc;
}
int bk_update(bk_index* h, uint64_t id, const float* v) {
    pthread_mutex_lock(&h->mu);
    int rc = put(h, id, v, ++h->writes);
    if (!h->idle_poll_us) h->pending++;
    pthread_mutex_unlock(&h->mu);
    return rc;
}
int bk_remove(bk_index* h, uint64_t id) {
    pthread_mutex_lock(&h->mu);
    h->writes++;
    h->live[id] = 0;
    if (!h->idle_poll_us) h->pending++;
    pthread_mutex_unlock(&h->mu);
    return BK_OK;
}
int bk_search(bk_index* h, const float* q, uint32_t k, double effort, uint64_t* ids, float* dist, uint32_t* n) {
    if (h->pool_search) { /* the search's work is on another thread than the caller's */
        pthread_t t;
        if (pthread_create(&t, NULL, burn_on_a_thread, &h->search_us) != 0) return BK_E_INTERNAL;
        pthread_join(t, NULL);
    } else {
        burn(h->search_us);
    }
    /* a search beside a maintenance call is slower: the call is taking the machine */
    if (__atomic_load_n(&h->maintaining, __ATOMIC_SEQ_CST)) nap(h->busy_search_us);
    double best[16];
    uint32_t have = 0;
    if (k > 16) return BK_E_ARG;
    for (long id = 0; id < CAP; id++) {
        if (!h->live[id] || (h->fade_writes && h->born[id] >= 0 && h->writes - h->born[id] > h->fade_writes)) continue;
        double s = 0;
        for (int i = 0; i < DIM; i++) s += (double)q[i] * h->v[id][i];
        if (have == k && s <= best[k - 1]) continue;
        uint32_t at = have < k ? have++ : k - 1;
        while (at > 0 && best[at - 1] < s) {
            best[at] = best[at - 1];
            ids[at] = ids[at - 1];
            at--;
        }
        best[at] = s;
        ids[at] = (uint64_t)id;
    }
    if ((long)effort < h->need_effort) have /= 2;
    for (uint32_t i = 0; i < have; i++) dist[i] = 0;
    *n = have;
    return BK_OK;
}
int bk_maintain(bk_index* h, uint64_t budget_us, uint32_t* did_work) {
    (void)budget_us;
    if (h->idle_poll_us) { /* a poll that costs and does nothing */
        burn(h->idle_poll_us);
        *did_work = 0;
        return BK_OK;
    }
    pthread_mutex_lock(&h->mu);
    int owes = h->pending > 0;
    pthread_mutex_unlock(&h->mu);
    if (owes) {
        __atomic_store_n(&h->maintaining, 1, __ATOMIC_SEQ_CST);
        nap(h->maint_sleep_us);
        burn(h->maint_us);
        __atomic_store_n(&h->maintaining, 0, __ATOMIC_SEQ_CST);
        pthread_mutex_lock(&h->mu);
        if (--h->pending == 0) h->cleanups++;
        pthread_mutex_unlock(&h->mu);
    }
    *did_work = (uint32_t)owes;
    return BK_OK;
}
int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed) {
    char s[192];
    pthread_mutex_lock(&h->mu);
    int len = snprintf(s, sizeof s, "{\"pending\":%ld,\"full_cleanups\":%ld,\"dead_rows\":%ld", h->pending, h->cleanups, h->pending);
    if (h->flush_us) len += snprintf(s + len, sizeof s - (size_t)len, ",\"build_flush_ms\":%ld", h->flush_us / 1000);
    len += snprintf(s + len, sizeof s - (size_t)len, "}");
    pthread_mutex_unlock(&h->mu);
    *needed = (size_t)len + 1;
    if (cap < *needed) return BK_E_ARG;
    memcpy(buf, s, *needed);
    return BK_OK;
}
int bk_save(bk_index* h, const char* path) {
    (void)h, (void)path;
    return BK_E_UNSUPPORTED;
}
int bk_load(const char* path, uint32_t dim, int metric, const char* json, uint32_t threads, bk_index** out) {
    (void)path, (void)dim, (void)metric, (void)json, (void)threads, (void)out;
    return BK_E_UNSUPPORTED;
}
const char* bk_last_error(bk_index* h) { return h ? h->err : ""; }
int bk_close(bk_index* h) {
    if (h) {
        pthread_mutex_destroy(&h->mu);
        free(h);
    }
    return BK_OK;
}
