/*
 * bakeoff.h: the C interface of the core bake-off (humemai/tiervec#752).
 *
 * One candidate vector index library = one shared library ("adapter") that exports the functions below and is loaded by the driver with
 * dlopen. The driver replays the update stream of #723 against it and scores it; the adapter never sees the stream, the answers or the clock.
 * ABI version 1. Plain C, no C++ types, so that Rust, C++, Java (a JVM started inside the adapter) and Go (cgo) adapters can all export it.
 *
 * ---------------------------------------------------------------------------------------------------------------------------------------
 * RULES (every one is checked by `bakeoff conformance`, see README.md)
 *
 * Handles and ownership
 *   - `bk_index` is opaque. An adapter creates it in bk_open or bk_load and destroys it in bk_close. Two handles never share state: a
 *     process may hold any number of them, also of different metrics and dimensions, and use each from its own thread. No global
 *     mutable state that the calls of one handle can reach from another.
 *   - Memory passed IN (queries, vectors, ids, path, JSON) belongs to the caller and is valid for the duration of the call only, with one
 *     exception: when the capabilities say "borrows_vectors": true, the vectors passed to bk_build and bk_add live in a block of the driver's
 *     memory that it keeps in place and unchanged until bk_close, so the adapter may keep the pointers instead of copying (a "vector in the
 *     file" index). An adapter that does not say so must copy what it keeps.
 *   - Memory passed OUT (out_ids, out_distances, the stats buffer) belongs to the caller; the adapter writes at most the capacity it was given.
 *   - Strings returned by the adapter (bk_capabilities, bk_last_error) belong to the adapter and are valid until the next call on the same
 *     handle (bk_capabilities: forever). The caller copies them.
 *
 * Errors
 *   - Every function that can fail returns an int: BK_OK (0) or a negative BK_E_* code. It never throws, panics, aborts or leaves a signal
 *     across the boundary: a C++ adapter catches every exception, a Rust adapter wraps every call in catch_unwind, a JVM adapter catches
 *     Throwable. A bad argument is BK_E_ARG, not a crash. After an error the handle is still usable and unchanged, except after
 *     BK_E_INTERNAL, where the only call that is guaranteed to work is bk_close.
 *   - bk_last_error(h) returns the text of the last error of that handle (empty when none). bk_last_error(NULL) returns the last error of
 *     bk_open or bk_load on the calling thread (those have no handle yet).
 *   - With "search_beside_write" an adapter keeps one error text per thread, the last failure on that thread, so that a failure on one
 *     thread never changes what another thread was given. bk_last_error(h) returns it when that failure was on `h`, and an empty string
 *     when the thread's last failure was on another handle (or on none). The caller reads it on the thread whose call failed, right after
 *     that call.
 *
 * Ids, vectors, metrics
 *   - An id is a caller's uint64 below 2^63 (the driver's ids are u32; a library with signed 64-bit ids needs no mapping; an id of 2^63 or more is BK_E_ARG).
 *     Ids are unique among the live rows. A vector is `dim` float32, little endian, 4-byte aligned (the driver
 *     does not promise more). Every component must be finite (no NaN, no infinity), or the call is BK_E_ARG.
 *   - Metrics: BK_METRIC_L2 (squared Euclidean distance), BK_METRIC_COSINE (1 - cosine similarity; a zero vector is BK_E_ARG).
 *     Distances are "smaller is closer", for every metric; search returns them in ascending order. The vectors of the stream are NOT unit
 *     length: an adapter for cosine normalizes itself, if the library has no cosine.
 *
 * Lifecycle and the rows
 *   - A new handle is empty. It is filled either by one bk_build (bulk, n >= 0 rows, only while the handle holds no rows and nothing has been
 *     added: otherwise BK_E_STATE), or by bk_add one row at a time, or by bk_build and then bk_add and the rest. bk_load makes a handle that
 *     holds what bk_save wrote.
 *   - bk_add of an id that is live: BK_E_EXISTS, nothing changes. bk_remove or bk_update of an id that is not live: BK_E_NOT_FOUND.
 *   - bk_update(id, vector) replaces the vector of a live id as one step. An adapter without a library update returns BK_E_UNSUPPORTED
 *     and says "native_update": false; the driver then calls bk_remove and bk_add. After bk_update returns, a search finds the new vector
 *     and never the old one.
 *   - Visibility is immediate: after bk_add or bk_update returns, a search that is called later finds the row (given enough effort), and
 *     after bk_remove returns, a search NEVER returns that id, whatever the effort, also while maintenance is running. A library that
 *     deletes lazily (a mark, a tombstone) filters in the adapter. A search may return FEWER than k rows (fewer live rows, or a graph that
 *     does not reach more); it never returns an id twice, an id that was never added, or a removed id.
 *   - Rows are immutable once added except through bk_update/bk_remove. The adapter makes no promise about the order of equal distances.
 *
 * Effort
 *   - `effort` is the one search-time knob of the library as a number: higher means more work and a higher recall, monotone. The adapter
 *     lists the values worth trying in capabilities ("effort_grid", ascending) and what the number is ("effort_name": ef, nprobe, search_L,
 *     rerank candidates). The driver chooses it after the build, the same rule for every adapter (README.md); the adapter never
 *     picks it. effort <= 0 asks the adapter's own default (capabilities "effort_auto": true) and is BK_E_ARG when it has none.
 *
 * Threads (the driver follows this exactly; "driver thread" is the one thread that runs the stream)
 *   - bk_build, bk_save, bk_close and bk_load run alone: no other call on that handle runs beside them.
 *   - bk_add, bk_update, bk_remove, bk_search, bk_stats are called one at a time, never two at once on one handle (the adapter needs no
 *     lock between them), unless the adapter claims "search_beside_write" (next rule). `run` calls them from the driver thread; `beside`
 *     and `conformance` also search from a second thread, so an adapter must not tie a handle to the thread that made it. They may use their own
 *     worker threads inside the call (at most `threads` of bk_open).
 *   - "search_beside_write": true (optional, default false): bk_search may run while ONE bk_add, bk_update or bk_remove runs on another
 *     thread, and two bk_search calls may run at once. The library must say so itself: the adapter cites the line of its documentation or
 *     code next to the capability. Without it `bakeoff beside` holds one reader-writer lock around the calls, and the wait for the lock is
 *     part of the latency. With it: a search that started after bk_remove returned never returns that id, a row is found by a search that
 *     starts after its bk_add or bk_update returned, and the adapter's own state (scratch buffers, id maps, the error text) is safe for
 *     these overlaps. bk_stats, bk_save and bk_close still run without a write beside them.
 *   - bk_maintain is called from a SECOND thread, concurrently with the calls above, only if the capabilities say "maintain_concurrent":
 *     true; the adapter must then be safe for that. With "maintain_concurrent": false the driver calls bk_maintain from the driver thread, after
 *     a write, never beside another call (its time then counts in the latency of that write). An adapter that needs no maintenance says
 *     "maintain": false and bk_maintain returns BK_OK with did_work 0.
 *   - bk_maintain(budget_us) does at most about budget_us of consolidation, compaction, merge or seal work and returns; *did_work is 1 if it
 *     did some, 0 if there was nothing to do (the driver then sleeps 1 ms before it asks again). It must not change what a search can find.
 *   - Threads the adapter starts itself (a background merger) count against `threads`, are stopped by bk_close, and are reported in bk_stats.
 *
 * Threads inside the adapter and CPU: the driver pins itself to one CPU set before it opens a handle; threads inherit it. An adapter does not
 * change the affinity of its threads and does not use more than `threads` for building. Search and updates may use any number a library needs;
 * say how many in "stats".
 *
 * Filtered search (optional symbols, humemai/tiervec#800): an adapter whose library can search only the rows of one owner exports
 * bk_build_tagged, bk_add_tagged and bk_search_filtered, all three or none, and then `bakeoff filtered` calls them; without them that
 * test asks bk_search for more rows and drops the other owners' itself, and says so in its result. A tag is a small number; a row added by
 * bk_build or bk_add has tag 0; bk_update keeps the tag of the id; an id added again after bk_remove has the tag of the new add.
 * bk_search_filtered returns only live rows whose tag is `tag` (fewer than k, or none, when the library finds no more), and bk_search
 * keeps searching all rows. The filter is the library's own (an id selector, a filter functor, a payload filter): the adapter says which
 * in a comment beside it, and never searches without a filter to drop rows afterwards. The three are called like bk_build, bk_add and
 * bk_search, never beside another call except bk_maintain. Tags need not survive bk_save and bk_load.
 *
 * Persistence: bk_save(path) writes the whole index so that bk_load(path) gives the same answers (same ids for the same queries at the same
 * effort, up to ties). `path` is a path that does not exist yet (else BK_E_IO); the adapter creates a file or a directory there. The driver sums
 * the bytes under it as "size on disk". A library that locks its directory (tiervec, Lucene) may keep `path` locked until bk_close of the handle
 * that saved: bk_load of a path is called only after that handle is closed. The handle stays usable after bk_save, and a later bk_save to
 * another path works. bk_load of a missing or damaged path is BK_E_IO. An in-memory-only library says "persist": false and returns
 * BK_E_UNSUPPORTED.
 *
 * Stats: bk_stats writes one JSON object (UTF-8, NUL terminated) into buf. Free-form keys that explain a run: bytes the adapter says it
 * holds ("bytes_held"), code width ("code_bits"), segments, graph degree, number of threads, background work done. The driver stores it
 * with each checkpoint and never interprets it. If cap is too small the call returns BK_E_ARG and sets *needed to the size required.
 * One key is read, and only when an adapter can tell: "saved_full_vector_bytes", how many of the bytes that bk_save writes for the index as it
 * is now are full-precision (16 or 32 bit) vectors. The driver asks right after a save and records it beside the size; without the key the
 * figure is "not measured". An adapter never guesses it.
 * ---------------------------------------------------------------------------------------------------------------------------------------
 */
#ifndef BAKEOFF_H
#define BAKEOFF_H

#include <stddef.h>
#include <stdint.h>

#ifdef __cplusplus
extern "C" {
#endif

#define BK_ABI_VERSION 1u

typedef struct bk_index bk_index;

/* return codes */
#define BK_OK 0
#define BK_E_ARG (-1)         /* null or out of range argument, non-finite component, bad JSON, unknown metric, zero vector under cosine */
#define BK_E_NOT_FOUND (-2)   /* remove or update of an id that is not live */
#define BK_E_EXISTS (-3)      /* add of an id that is live */
#define BK_E_UNSUPPORTED (-4) /* the library has no such operation; see the capabilities */
#define BK_E_STATE (-5)       /* wrong moment: build on a non-empty index, call after close */
#define BK_E_IO (-6)          /* save or load failed on the file system */
#define BK_E_FULL (-7)        /* the library cannot hold more rows with these parameters */
#define BK_E_INTERNAL (-8)    /* the library failed; only bk_close is safe afterwards */

/* metrics */
#define BK_METRIC_L2 0
#define BK_METRIC_COSINE 1

/* The version of this header the adapter was built against: the driver refuses an adapter whose answer differs. */
uint32_t bk_abi_version(void);

/* Static JSON that describes the adapter. Valid forever; the same text on every call. Keys (all required unless marked optional):
 *   "name"            string   short name of the candidate, e.g. "hnswlib"
 *   "version"         string   library version or commit that the adapter was built against
 *   "commit"          string   the pinned commit of the library source ("" for a release tarball)
 *   "license"         string   SPDX id of the library
 *   "language"        string   what the library and the adapter are written in ("c++", "rust", "java via JNI")
 *   "metrics"         [string] subset of "l2", "cosine"
 *   "code_widths"     [number] bits per component of the vectors the search walks on in memory (32 = float32, 16, 8, 4, 1; PQ: bits per subquantizer in "code_note")
 *   "code_note"       string   optional, what the codes are
 *   "rerank"          string   what a result is ranked with: "codes", "fp32 in ram", "fp16 on disk", ...
 *   "vectors"         string   where the full vectors live: "ram", "disk" (read per search), "mapped" (memory-mapped file), "borrowed"
 *   "borrows_vectors" bool     the adapter keeps the pointers of bk_build/bk_add (see Ownership)
 *   "native_update"   bool     bk_update works
 *   "native_delete"   bool     bk_remove removes in the library (false: the adapter keeps a deleted set and filters)
 *   "delete_note"     string   how a delete is done and when the space is reclaimed
 *   "filters"         bool     the library can filter by id or attribute during search (not used by the driver; recorded for the survey)
 *   "add_before_build" bool    optional, default true: false for a library that must train on data first (IVF, PQ); bk_add on an index that never
 *                              had a bk_build is then BK_E_STATE (a search of such an index is still BK_OK with 0 rows). The driver always builds first.
 *   "search_beside_write" bool optional, default false: see "Threads"
 *   "background_work" bool     optional, default false: the library works on threads of its own outside the calls (Lucene's merge scheduler).
 *                              `run` then takes only its own thread's CPU out of its untimed work, and after the last operation waits
 *                              until the process is idle.
 *   "search_threads_own" bool  optional, default false: bk_search does its work on threads of the library's own, not only the calling one. Beside a
 *                              running bk_maintain `run` then takes the CPU of the process less the maintenance thread out of its untimed
 *                              searches, not its own thread's CPU. Only for a library whose bk_maintain does all its work on the calling thread.
 *   "poll_is_maintenance" bool optional, default false: a bk_maintain call with nothing to do cannot be told from the library's own maintenance.
 *                              `run` then leaves the CPU of such polls in the library's figure; else it takes it out.
 *                              A related bk_stats key: "build_flush_ms", a flush of the adapter's own to disk inside bk_build, which `run`
 *                              reports apart and takes out of the load time.
 *   "maintain"        bool     bk_maintain does anything
 *   "maintain_concurrent" bool bk_maintain may run on a second thread beside the other calls
 *   "persist"         bool     bk_save and bk_load work
 *   "effort_name"     string   what `effort` means
 *   "effort_grid"     [number] ascending values the driver tries
 *   "effort_auto"     bool     effort <= 0 means the library's own choice
 *   "abi"             number   BK_ABI_VERSION
 */
const char* bk_capabilities(void);

/* Opens an empty index. `params_json` is a JSON object (or NULL or "" for {}): the library's own settings, e.g. {"M":16,"ef_construction":200};
 * the driver adds "capacity_hint" (rows it expects to hold at most, a hint only). Unknown keys are ignored. `threads` >= 1 is the
 * number of threads for building. On success *out is the handle. */
int bk_open(uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out);

/* Opens an index from what bk_save wrote at `path`. Same arguments as bk_open. dim and metric must match what was saved, else BK_E_ARG. */
int bk_load(const char* path, uint32_t dim, int metric, const char* params_json, uint32_t threads, bk_index** out);

/* Bulk build of n rows: ids[i] is the id of the vector at vectors + i*dim. Uses up to `threads`. n = 0 is allowed and does nothing. */
int bk_build(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors);

int bk_add(bk_index* h, uint64_t id, const float* vector);
int bk_update(bk_index* h, uint64_t id, const float* vector);
int bk_remove(bk_index* h, uint64_t id);

/* Searches for the k nearest live rows. out_ids and out_distances each have room for k entries; on success *out_n (<= k) entries are
 * written, nearest first. k >= 1 else BK_E_ARG. An empty index returns BK_OK and *out_n = 0. */
int bk_search(bk_index* h, const float* query, uint32_t k, double effort, uint64_t* out_ids, float* out_distances, uint32_t* out_n);

/* Optional, all three or none: see "Filtered search" above. The arguments and errors are those of bk_build, bk_add and bk_search; `tags` has
 * one entry per row. */
int bk_build_tagged(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors, const uint32_t* tags);

int bk_add_tagged(bk_index* h, uint64_t id, const float* vector, uint32_t tag);
int bk_search_filtered(bk_index* h, const float* query, uint32_t k, double effort, uint32_t tag, uint64_t* out_ids, float* out_distances,
                       uint32_t* out_n);

/* Optional: bk_build of the same rows in the same order, the vectors read from the caller a part at a time, so that no one holds all of them
 * (`run --load-block`). `rows(ctx, first, count)` returns rows first .. first + count - 1 (count <= block), valid until the next call of it,
 * or NULL when they cannot be read (the build then fails with BK_E_INTERNAL). Only the thread inside bk_build_from calls it. The adapter does with the rows what bk_build does
 * with them, whatever rows it asks for first (a training sample spread over all n). ids has all n. */
typedef const float* (*bk_rows_fn)(void* ctx, uint64_t first, uint64_t count);
int bk_build_from(bk_index* h, uint64_t n, const uint64_t* ids, bk_rows_fn rows, void* ctx, uint64_t block);

/* Optional: bk_build_tagged and bk_build_from in one: the rows read a part at a time, one tag per row. An adapter exports it only beside the
 * three filtered functions. It may answer BK_E_UNSUPPORTED (nothing changes), and the caller then uses bk_build_tagged. */
int bk_build_tagged_from(bk_index* h, uint64_t n, const uint64_t* ids, const uint32_t* tags, bk_rows_fn rows, void* ctx, uint64_t block);

/* Optional: what n calls of bk_add would do (of bk_add_tagged when `tags` is not NULL), for ids that are not live and are all different; the
 * adapter may use up to `threads` of bk_open. Called like bk_add, never beside another call. BK_E_UNSUPPORTED: nothing was added (a wrapper
 * whose inner library has no batch add). After another error some of the rows may have been
 * added, and the only call that is guaranteed to work is bk_close. */
int bk_add_batch(bk_index* h, uint64_t n, const uint64_t* ids, const float* vectors, const uint32_t* tags);

/* Optional, all four or none: an index that lives in a folder of the caller's and is not saved as a copy (used by the database test, not by
 * the library driver).
 * bk_open_dir: like bk_open, but the index is the one in `dir`, made there when the folder holds none. bk_close leaves the folder.
 * bk_flush: everything changed before the call is on disk when it returns. It may run beside every other call except bk_close and bk_save.
 * bk_ids: the live ids as the library itself lists them: writes at most `cap` of them and sets *n to their number. No call beside it.
 * bk_vector: the vector the library holds for `id`, decoded from what it stores; `dim` floats. No call beside it. */
int bk_open_dir(const char* dir, uint32_t dim, int metric, const char* params, uint32_t threads, bk_index** out);
int bk_flush(bk_index* h);
int bk_ids(bk_index* h, uint64_t* ids, uint64_t cap, uint64_t* n);
int bk_vector(bk_index* h, uint64_t id, float* out);

/* See "Threads" above. */
int bk_maintain(bk_index* h, uint64_t budget_us, uint32_t* did_work);

int bk_stats(bk_index* h, char* buf, size_t cap, size_t* needed);

int bk_save(bk_index* h, const char* path);

const char* bk_last_error(bk_index* h);

/* Destroys the handle and stops what it started. bk_close(NULL) does nothing. Returns BK_OK. */
int bk_close(bk_index* h);

#ifdef __cplusplus
}
#endif
#endif /* BAKEOFF_H */
