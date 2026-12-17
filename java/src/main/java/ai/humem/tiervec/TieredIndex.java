package ai.humem.tiervec;

import java.io.IOException;
import java.io.UncheckedIOException;
import java.lang.invoke.MethodHandles;
import java.lang.invoke.VarHandle;
import java.lang.ref.WeakReference;
import java.nio.file.DirectoryNotEmptyException;
import java.nio.file.FileSystems;
import java.nio.file.Files;
import java.nio.file.NoSuchFileException;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.Collections;
import java.util.Comparator;
import java.util.EnumSet;
import java.util.HashMap;
import java.util.HashSet;
import java.util.Iterator;
import java.util.LinkedHashMap;
import java.util.List;
import java.util.Map;
import java.util.Objects;
import java.util.Set;
import java.util.TreeMap;
import java.util.concurrent.CancellationException;
import java.util.concurrent.CountDownLatch;
import java.util.concurrent.ExecutionException;
import java.util.concurrent.FutureTask;
import java.util.concurrent.Semaphore;
import java.util.concurrent.TimeUnit;
import java.util.concurrent.TimeoutException;
import java.util.concurrent.atomic.AtomicBoolean;
import java.util.concurrent.atomic.AtomicInteger;
import java.util.concurrent.atomic.AtomicLong;
import java.util.concurrent.atomic.AtomicLongArray;
import java.util.concurrent.atomic.AtomicReference;
import java.util.concurrent.atomic.LongAdder;
import java.util.concurrent.locks.LockSupport;
import java.util.concurrent.locks.ReentrantLock;
import java.util.function.Consumer;
import java.util.function.IntPredicate;
import java.util.function.LongConsumer;
import java.util.function.LongPredicate;
import java.util.function.LongSupplier;
import java.util.function.Supplier;

/**
 * Tiered vector index for agent memory: a bounded exact TAIL in front of immutable graph SEGMENTS (an LSM-style layout: writes go to
 * the tail, a seal turns the tail into a segment, merges keep the number of segments small).
 *
 * <p>Source of truth. The vectors in the records are the truth; the segments (graphs) and the marks on their hidden rows are DERIVED
 * data. After a crash the engine would re-read its records and call {@link #rebuildFrom(Iterable)}: everything (tail, segments, marks)
 * is reconstructed from raw vectors and nothing else. In the same way a segment or the whole tier can always be thrown away and rebuilt
 * from the tail plus the records, so the code never has to make the derived state durable. Porting to LSM_VECTOR: the tail is the
 * engine's delta list (its exact scan stays), a segment is one sealed graph file written beside the records, the hidden rows follow
 * from the record versions, and the seal/merge worker is the engine's background rebuild with a bounded queue.
 *
 * <p>Writes. {@link #add} puts the vector into the active tail (a {@link FlatIndex}, exact fp32 or SQ8), which holds it once: a search
 * scans it there, and a seal and a checkpoint read it back from its slot (as the index holds it, so normalized under COSINE). It is visible to the next search by any thread before add returns.
 * {@link #delete} removes it from the tails and hides every segment copy at once.
 *
 * <p>Search = exact scan of the tail(s) merged with the approximate search of every segment, minus hidden ids, best score first,
 * the allow-list applied in both. A search reads one version of the tier when it starts and answers from that version only: it holds every
 * write that had returned by then and none that returns later, however long the search runs, and it never waits for a write. Duplicate ids
 * are resolved newest source first: active tail, frozen tail, then segments. {@link Freshness#SEALED_ONLY} skips the tails: it may lag
 * (a vector added or replaced since the last seal is not in it, a replaced id is absent until its new version is sealed), and it never
 * returns an id deleted before it started, a vector replaced before then, or an id that was never added. Below {@code smallLimit} live
 * vectors no graph is ever built and every search is an exact scan, which removes the rebuild on the query path of the engine today.
 *
 * <p>Deadline and cancellation. The search overloads that take a {@link SearchContext} poll it at the start, before each tail and each segment, at a bounded
 * interval inside them, and throw {@link SearchCancelledException} when it says stop.
 *
 * <p>Seal. When the active tail reaches {@code tailLimit} vectors (or its first vector is older than {@code tailAgeMs}) and the
 * index holds at least {@code smallLimit} vectors, the worker thread (1) freezes the tail under the write lock (a new empty tail
 * takes over writes, the view now names a frozen tail and an active tail), (2) builds a GraphIndex from the frozen contents and
 * seals it, outside any lock, while searches and writes continue (searches scan both tails), (3) publishes the segment by one
 * volatile write of an immutable view that drops the frozen tail. A vector is always in the frozen tail, the segment, or both for an
 * instant, and the dedupe resolves the overlap, so it is never missing. A search that started before the swap finishes on the old
 * view, which still holds everything it needs.
 *
 * <p>Seal beside a merge. A merge can take far longer than the tail takes to fill. While a background merge builds, its build threads look at the
 * tail between their inserts, and when the active tail holds half of the hard tail limit (see Bounds), one of them stops inserting, seals the
 * tail by itself (the three steps above, one thread), and goes on with the merge, so writers do not wait for the merge to end. The segment is
 * not an input of that merge. One such seal runs at a time, new ones start only while the earlier ones of this merge have sealed fewer rows
 * than the merge rebuilds, and the merge does not leave its build before the last one has ended. A seal that fails there does not fail the merge. {@link #mergeNow} and the
 * rebuilds do not do this.
 *
 * <p>Fold. A segment that was sealed beside a merge is marked. When neither the ratio, the count, nor the dead rule picks a merge and two or
 * more marked segments are there, the next merge takes all of them, so what a long merge left behind is one segment soon after it. Under the
 * size-ratio trigger the fold leaves the largest segment alone, as the count rule does. The merged segment is not marked. The mark is not
 * saved: after {@code open} these segments are like any other.
 *
 * <p>Delete and replace. Versions come from one counter under the write lock. A replace or a delete marks every visible copy of the id
 * in the segments as hidden, with the version at which it was hidden; a mark is set once and never removed. A copy in the frozen tail
 * that a seal is building into a segment gets its mark when the seal publishes the segment. Searches pass over marked rows inside the
 * beam, so a deleted vector never appears, with no wait for a merge. Each segment counts its marked rows ({@code dead}); a segment with
 * none is searched with the plain allow-list.
 *
 * <p>Merge. When the segment count exceeds {@code maxSegments}, or one segment is {@code deadFraction} dead, the worker rebuilds the
 * smallest segments (or the dead one) into ONE segment from their valid vectors only, throttled to {@code mergeRatePerSec} inserts
 * per second so the cores that serve queries are not starved, copies the marks that were set while it ran onto the new segment, and
 * swaps it in atomically. A search that still runs on an older view keeps the segments that view names, with their marks.
 *
 * <p>Memory budget. The one setting that a host needs: {@link HostEnv#memoryBudgetBytes}, the heap that this tier should stay within. A
 * tier takes the smaller of it and what the maximum heap of the JVM leaves after the other tiers of the process; without a budget of the
 * host that second figure is the budget. Every other setting is optional.
 *
 * <p>Layout (under {@link VectorStorage#AUTO}, the default). A segment is held as fp32 on the heap, or compact: SQ8 codes on the heap and
 * fp32 mapped from its segment file (with {@code graph.sq8} the first layout has codes too). The tier takes one layout for all its segments:
 * compact when its rows in fp32 on the heap, plus 7/4 of the build estimate of one segment of at most 100,000 of them, do not fit in the
 * budget, and fp32 again only when that sum fits in three quarters of it. A tier without a directory (before its first {@link #checkpoint}
 * or {@code open}) cannot map and stays in fp32 on the heap. A segment in the other layout is changed without a graph rebuild and without a
 * reopen: the maintenance takes one at a time, the smallest first, under a {@code MERGE} permit; its hidden rows move with it, and a search
 * that runs keeps the old one. {@code open} reads every segment in the layout that it chooses and makes the codes that a file lacks. When
 * the file of a compact segment cannot be written and the segment fits on the heap, it is kept there, the failure is counted and in
 * {@link #lastError}, and the change is tried again later.
 *
 * <p>A budget that is too small. When even the smallest layout (compact, or fp32 on the heap without a directory) does not fit, a rebuild
 * (the one inside {@code open} too) and {@link #mergeNow} throw {@link BuildRefusedException} with the bytes that are needed, and a
 * background merge is deferred with that exception in {@link #lastError}. Nothing is dropped: writes, seals (a seal frees memory), searches,
 * checkpoints, and the reading of a directory are never refused for memory. With {@code HEAP} or {@code MAPPED} nothing is refused by the
 * tier itself.
 *
 * <p>Segment size. A segment keeps its vectors in one array, so it holds at most about 2^31 floats: 2,796,202 rows at 768 dimensions
 * ({@code graph.M} bounds it too, which matters only below 2 * M dimensions). The limit in rows that the tier builds to needs no setting. It
 * follows the memory that the held data leaves free in the budget: it is the largest segment whose build estimate, times 1.75, fits in the
 * budget minus what the segments and tail rows of this tier hold (a rebuild also subtracts the vectors that it reads), or whose estimate is
 * at most an eighth of the budget when that is larger; at least 100,000 rows, and never more than a segment can hold. The estimate is that
 * of the layout the build uses (a compact or {@code MAPPED} build holds one fp32 copy less), and it is computed for each seal, merge, and
 * rebuild (for each part of such a rebuild, which never grows). {@code maxSegmentRows} above 0 replaces
 * it. No seal, merge, or rebuild builds a larger segment than the limit it computed: where its rows do not fit in one, it builds several, in arrival
 * order, each full but the last, and publishes them in one swap. While the live rows of all segments fit in one segment, the merge rules
 * are as described here. Once they do not, a merge takes only inputs whose live rows fit in one segment; the size-ratio trigger is off;
 * and the count rule counts and takes only the segments that are at most half full, so the segment count can stay above
 * {@code maxSegments} (once no merge is due, by at most about twice the live rows divided by the limit) and a segment that is more than half full is rewritten
 * only by the dead rule, the fold, or {@link #mergeNow}. A segment above the limit (built when more memory was free, or read by
 * {@code open}) stays as it is until it has hidden rows and the dead rule or {@link #mergeNow} takes it.
 *
 * <p>Size-ratio trigger ({@code mergeTriggerRatio} X, default 0.10; 0 = off: merges are then picked by the count rule alone). The segment with the most live rows is the BIG one. When the live rows of all the other
 * segments together exceed X times the live rows of the big one, ALL segments are merged into one (the small ones go into the big one). Otherwise, when the count exceeds {@code maxSegments} and
 * maxSegments is at least 2, the count rule picks among the SMALL segments only (the big one is never a candidate), so the small segments merge among themselves and the big one is rewritten only by the
 * ratio rule; with maxSegments 1 the count rule includes the big one (a merge at every seal). With a large maxSegments the small segments pile up until the ratio fires. A merge into the big segment
 * rewrites (1 + X) * rows(big) rows per X * rows(big) inserts, about (1 + X) / X vectors per insert, on top of the small-segment merges.
 *
 * <p>Bounds. One worker thread, one task at a time (seal or merge, a lock named work; a seal beside a merge is part of the merge's task), a cap on segments
 * that a long merge can exceed until the next one, no allocation proportional
 * to n on the query path (per query: the hit lists and a hash table of size about twice the hits). Back pressure: when the active tail
 * holds {@code hardTailFactor * max(tailLimit, smallLimit)} vectors, writers wait (bounded, 10 s) for the worker.
 *
 * <p>Versions. Every added row and every delete takes the next number of one counter, under the write lock. After a write, or after all
 * the writes of a batch, the writer publishes a new view with one volatile write: the segment list, the tails with the slots that they had
 * then, and the version. Rows added later lie beyond those slot counts, and a row hidden later keeps a mark above the version, so what a
 * view shows never changes. No version is tracked or released: a view lives while a search holds it, and the garbage collector frees it
 * and what only it names (a frozen tail after its seal, the inputs of a merge).
 *
 * <p>Batches. {@link #apply} applies the adds and then the deletes of one host transaction under one hold of the write lock and publishes
 * them as one version, so a search sees all of the batch or none of it, and a batch never delays a search. {@link #awaitCapacity} is the
 * separate back pressure pre-check: {@code apply} never waits for the worker.
 *
 * <p>Thread safety: add and delete take the write lock {@code mu} (short: one flat add, a few binary searches), and apply takes it once
 * for the whole batch; searches take no lock, wait for nothing, and write nothing that other searches read (each does one volatile read of
 * the view). {@link #rebuildFrom} and {@link #sealNow} and {@link #mergeNow} take the work lock.
 *
 * <p>Persistence (first cut). A tier can be written to a directory with {@link #checkpoint} and read back with {@link #open}: segment files,
 * one generation file per checkpoint (the manifest, then a tombstone section with the rows that a delete or a replace has hidden, then a tail
 * section with the rows that no segment holds yet), see docs/SEGMENT-FORMAT.md. Only a checkpoint publishes: a write between two checkpoints is in memory only, and a segment file
 * that a {@code MAPPED} tier writes at a build is named by no manifest until the next checkpoint. The records stay the
 * truth; when {@code open} cannot read the directory, the host rebuilds from its records as above.
 *
 * <p>Epoch and replay (docs/ID-EPOCH-AND-REPLAY.md). The host names its numbering of ids with an epoch. A rebuild with an epoch
 * ({@link #rebuildFrom(Supplier, long)}) keeps the writes that arrive during the build and applies them after the swap, skipping adds at or below the
 * snapshot position. A checkpoint stores the epoch and the largest id that the segments or the tail hold (the high-water id) in the manifest. {@link #open(Path, int,
 * Metric, Config, RecordSource)} discards persisted state of another epoch, drops held ids above the id the host recovered (durably), hides ids that
 * the host no longer holds, and replays the host's live records above the high-water id.
 *
 * <p>Host contract (docs/PROVIDER-CONTRACT.md). {@link Config#toMap}, {@link Config#fromMap} and {@link Config#fingerprint} give the text form
 * of the settings, {@link #reconfigure} changes the search-time knobs of an open index, {@link #contractVersion} and {@link #capabilities} say
 * what exists, {@link #metrics}, {@link #bindMetrics} and {@link #health} report, and the exceptions for the state of an index extend
 * {@link TiervecException}. After {@link #close} the calls that read or change vectors or files throw {@link ClosedException}.
 */
public final class TieredIndex implements VecIndex {

    /**
     * How the background maintenance is doing. OK: the last seal and the last merge, if any, worked. DEGRADED: a seal or a merge has failed
     * 3 times in a row; it is retried, {@link TieredIndex#lastError} holds the failure, and writes and searches go on (the tail grows while seals
     * fail). FAILED: the maintenance cannot run any more, so nothing is sealed or merged until the index is rebuilt in a new object.
     */
    public enum Health {
        OK,
        DEGRADED,
        FAILED
    }

    /**
     * The fingerprint of an index definition, see {@link Config#fingerprint}.
     * @param text the canonical text, {@code key=value} parts joined by {@code ;}, that names every data-affecting setting
     * @param sha256 the SHA-256 of that text in UTF-8, 64 hex digits
     */
    public record Fingerprint(String text, String sha256) {}

    /** FRESH (default): tails included, read-your-writes. SEALED_ONLY: segments only, may lag. */
    public enum Freshness {
        FRESH,
        SEALED_ONLY
    }

    /**
     * How a merge that takes the largest segment builds its result. REBUILD (default): a new graph over the valid vectors of all inputs.
     * INSERT: a copy of the graph of the largest segment, without its hidden rows, into which the valid vectors of the other inputs are
     * inserted; the cost of the graph work then follows what changed and not the size of the largest segment. A merge rebuilds in both modes
     * when it does not take the largest segment, when it takes one segment only, or when the hidden share of the largest segment is above
     * {@code deadFraction}. The graph of repeated INSERT merges is not the graph that a rebuild makes. In a study at 100,000 rows (issue 16)
     * with 10% added per generation, the inserting merges took less time, and in both of its cells with deletes the searches after ten
     * generations were slower than after rebuilds, so REBUILD stays the default.
     *
     * <p>INSERT does about half the merge work, and its graph gets denser over the merges. In issue 283 (1,000,000 generated and 100,000
     * DBpedia rows, 20% churn per generation, 10 merges, one run each) its 10 merges computed 0.56 and 0.43 times the distances of REBUILD.
     * Each merge refilled most layer-0 lists to 32, and self searches at ef 10 lost more rows than after rebuilds; most of those rows were
     * found at ef 100, and the mean recall@10 of the queries at ef 10 did not drop. Two repairs that keep the refilled lists shorter lost
     * more rows, so INSERT stays as it is. Figures: results/283/README.md.
     */
    public enum MergeMode {
        REBUILD,
        INSERT
    }

    /**
     * Where a segment keeps its fp32 vectors, and whether the library chooses. HEAP: in a heap array. MAPPED: in its segment file, which is
     * mapped read-only; each distance copies its row into a scratch array of the searching thread first. The graph, the ids and the SQ8 codes
     * are heap arrays with both, and the checks of {@code open} are the same, the checksum of every section included. With the same
     * {@code graph.sq8} the hits and scores of the two are the same.
     *
     * <p>AUTO (default): the library chooses the storage and the codes from the rows, the dimension, and the memory budget, see "Layout" in
     * the description of the class. HEAP and MAPPED are the host's own choice: codes then follow {@code graph.sq8}.
     *
     * <p>MAPPED saves heap and costs time: distances on mapped rows were measured slower than on the heap, and so were searches that walk fp32
     * vectors in most runs (docs/BENCHMARKS.md, "The cost of a row copy"). It covers the segments that {@code open} reads, and, once the tier
     * has a directory (from {@code open}, or from a first {@link #checkpoint}, of an empty tier too), the segments that seals, merges, and
     * rebuilds build: each one is written to a segment file there as soon as its graph is built, flushed, checked, and mapped, before the
     * next one is built, and the next {@code checkpoint} into that directory names the file instead of writing it again. A file that no
     * manifest named is deleted when a merge or a rebuild retires its segment, when the tier moves to another directory, and at
     * {@code close}; after a process kill the next open removes it. A write that fails fails the build, which is tried again like any
     * failed build. Without a directory, or in one that cannot be written, the tier builds on the heap; a segment that is on the heap stays
     * there until a later {@code open}. A rebuild of such a tier reads one segment of records at a time and does not hold its input.
     * {@code bytesHeld} leaves the mapped vectors out; the operating system's page
     * cache holds the pages that are in use. A mapping lasts until the garbage collector releases it, also after {@code close}, and the
     * library never unmaps: until then Windows can refuse to delete a retired segment file (which then stays for a later checkpoint or
     * open), and a deleted file can keep its disk space. Nothing may change the files while they are mapped: damage after the open is not detected, and a
     * file that is cut short or cannot be read can end a search with an {@code InternalError} or end the JVM. Details:
     * docs/SEGMENT-FORMAT.md, "Mapped vectors".
     */
    public enum VectorStorage {
        HEAP,
        MAPPED,
        AUTO
    }

    /**
     * Result of a search with its meta (what the facets report as exact/patched/lag).
     * @param exact true when the answer equals brute force: the tail scan was exact, and no segment was searched or every segment was
     *              scanned because of the count of a {@link SizedIdFilter}
     * @param tailScanned live tail vectors scanned (0 for SEALED_ONLY)
     * @param segments number of segments searched
     */
    public record SearchResult(Hit[] hits, boolean exact, int tailScanned, int segments) {}

    /** one raw vector with its id, the unit {@link #rebuildFrom} reads (the engine would stream its records) */
    public record IdVector(long id, float[] v) {}

    /** the records a rebuild reads and the highest id they cover (see {@link #rebuildFrom(Supplier, long)}) */
    public record Snapshot(long position, Iterable<IdVector> records) {}

    /**
     * The changes of one committed host transaction: adds first (in list order, a later add of an id replaces an earlier one), then deletes.
     * An update is an add of a new id plus a delete of the old id. The lists are copied at construction.
     */
    public record Batch(List<IdVector> adds, List<Long> deletes) {
        public Batch {
            adds = List.copyOf(adds);
            deletes = List.copyOf(deletes);
        }
    }

    /**
     * Parameters. tailLimit: seal when the active tail has this many vectors (default 2000). tailAgeMs: also seal when the oldest tail
     * vector is older than this (0 = never by age). smallLimit: below this many live vectors never build a graph (default 1000).
     * maxSegments: merge when exceeded (default 2). mergeFan: smallest segments merged at once (default 2). deadFraction: compact a
     * segment when this share of it is hidden (default 0.3). mergeRatePerSec: merge builder insert rate cap, 0 = unlimited.
     * hardTailFactor: back pressure threshold. tailQuant: NONE (exact fp32) or SQ8. graph: segment graph parameters (efSearch is the
     * search beam). buildThreads: threads of one seal or merge build. splitBeam (default true; false = the
     * full beam in every segment): when true and more than one segment is searched, segment s gets the beam max(k, ceil(ef * rows(s) / rows of
     * all searched segments)) instead of ef, except for a segment that walks on SQ8 codes: it takes the full ef (issue #321). tailQuant is the tail kernel: NONE scans fp32, SQ8 scans int8 codes (FlatIndex default kernel
     * F8X4) and reranks the best 5 * k candidates in fp32. mergeTriggerRatio (default 0.10; 0 = off): the size-ratio merge trigger. When it is above 0 and
     * the live rows of all segments except the largest exceed mergeTriggerRatio times the live rows of the largest, the worker merges ALL segments into one (the small ones go into the big one); otherwise
     * the count rule (maxSegments, mergeFan) applies to the small segments only (the largest is not a candidate) when maxSegments is at least 2, and to all segments when it is 1 (merge at every seal).
     * mergeMode (default REBUILD): how a merge that takes the largest segment builds its result; INSERT does about half the merge work
     * and leaves a denser graph, see {@link MergeMode}. vectorStorage (default AUTO; a constructor without the component means HEAP): see
     * {@link VectorStorage}. maxSegmentRows (default 0 = automatic, from the dimension, the graph parameters, and
     * the memory budget): an optional override of the most rows of a segment that a seal, a merge, or a rebuild builds; a value above what a
     * segment can hold counts as that. It is a policy setting and not part of the fingerprint, see "Segment size" in the description of the
     * class.
     */
    public record Config(
        int tailLimit,
        long tailAgeMs,
        int smallLimit,
        int maxSegments,
        int mergeFan,
        double deadFraction,
        int mergeRatePerSec,
        int hardTailFactor,
        Quant tailQuant,
        GraphIndex.Params graph,
        int buildThreads,
        boolean splitBeam,
        double mergeTriggerRatio,
        MergeMode mergeMode,
        VectorStorage vectorStorage,
        int maxSegmentRows,
        int compactEfSearch
    ) {
        /** the beam of a segment that walks on SQ8 codes when a search names none: see {@link #compactEfSearch} */
        public static final int DEFAULT_COMPACT_EF_SEARCH = 70;

        /** the 16-component form without compactEfSearch: it is {@link #DEFAULT_COMPACT_EF_SEARCH} */
        public Config(
            int tailLimit,
            long tailAgeMs,
            int smallLimit,
            int maxSegments,
            int mergeFan,
            double deadFraction,
            int mergeRatePerSec,
            int hardTailFactor,
            Quant tailQuant,
            GraphIndex.Params graph,
            int buildThreads,
            boolean splitBeam,
            double mergeTriggerRatio,
            MergeMode mergeMode,
            VectorStorage vectorStorage,
            int maxSegmentRows
        ) {
            this(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                DEFAULT_COMPACT_EF_SEARCH
            );
        }

        /** the 15-component form without maxSegmentRows: it is 0 (automatic) */
        public Config(
            int tailLimit,
            long tailAgeMs,
            int smallLimit,
            int maxSegments,
            int mergeFan,
            double deadFraction,
            int mergeRatePerSec,
            int hardTailFactor,
            Quant tailQuant,
            GraphIndex.Params graph,
            int buildThreads,
            boolean splitBeam,
            double mergeTriggerRatio,
            MergeMode mergeMode,
            VectorStorage vectorStorage
        ) {
            this(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                0
            );
        }

        /** the 14-component form without vectorStorage: it is HEAP */
        public Config(
            int tailLimit,
            long tailAgeMs,
            int smallLimit,
            int maxSegments,
            int mergeFan,
            double deadFraction,
            int mergeRatePerSec,
            int hardTailFactor,
            Quant tailQuant,
            GraphIndex.Params graph,
            int buildThreads,
            boolean splitBeam,
            double mergeTriggerRatio,
            MergeMode mergeMode
        ) {
            this(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                VectorStorage.HEAP
            );
        }

        /** the 13-component form without mergeMode: it is REBUILD */
        public Config(
            int tailLimit,
            long tailAgeMs,
            int smallLimit,
            int maxSegments,
            int mergeFan,
            double deadFraction,
            int mergeRatePerSec,
            int hardTailFactor,
            Quant tailQuant,
            GraphIndex.Params graph,
            int buildThreads,
            boolean splitBeam,
            double mergeTriggerRatio
        ) {
            this(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                MergeMode.REBUILD
            );
        }

        /** the 12-component form without mergeTriggerRatio: it is 0 (off) */
        public Config(
            int tailLimit,
            long tailAgeMs,
            int smallLimit,
            int maxSegments,
            int mergeFan,
            double deadFraction,
            int mergeRatePerSec,
            int hardTailFactor,
            Quant tailQuant,
            GraphIndex.Params graph,
            int buildThreads,
            boolean splitBeam
        ) {
            this(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                0.0
            );
        }

        /** the 11-component form without splitBeam and mergeTriggerRatio: splitBeam is false and mergeTriggerRatio is 0 (off) */
        public Config(
            int tailLimit,
            long tailAgeMs,
            int smallLimit,
            int maxSegments,
            int mergeFan,
            double deadFraction,
            int mergeRatePerSec,
            int hardTailFactor,
            Quant tailQuant,
            GraphIndex.Params graph,
            int buildThreads
        ) {
            this(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                false,
                0.0
            );
        }

        public Config {
            Objects.requireNonNull(mergeMode, "mergeMode");
            Objects.requireNonNull(vectorStorage, "vectorStorage");
            if (
                tailLimit < 1 ||
                smallLimit < 0 ||
                maxSegments < 1 ||
                mergeFan < 2 ||
                hardTailFactor < 2 ||
                buildThreads < 1 ||
                !(mergeTriggerRatio >= 0.0) ||
                Double.isInfinite(mergeTriggerRatio) ||
                maxSegmentRows < 0 ||
                compactEfSearch < 0
            ) throw new IllegalArgumentException("bad config");
            if (tailQuant == Quant.BINARY) throw new IllegalArgumentException("tail quant must be NONE or SQ8");
        }

        /**
         * The settings that a tier takes when a host names none: the library chooses the storage and the codes ({@link VectorStorage#AUTO})
         * and the segment size ({@code maxSegmentRows} 0) from the memory budget.
         */
        public static Config defaults() {
            return new Config(
                2000,
                60_000L,
                1000,
                2,
                2,
                0.3,
                50_000,
                4,
                Quant.NONE,
                GraphIndex.Params.defaults(),
                Math.max(1, Math.min(4, Runtime.getRuntime().availableProcessors() - 1)),
                true,
                0.10,
                MergeMode.REBUILD,
                VectorStorage.AUTO
            );
        }

        public Config withTail(int tailLimit, int smallLimit) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withMaxSegments(int m) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                m,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withTailQuant(Quant q) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                q,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withGraph(GraphIndex.Params p) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                p,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withBuildThreads(int t) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                t,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withMergeRate(int perSec) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                perSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withMergeFan(int f) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                f,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withSplitBeam(boolean sb) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                sb,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        public Config withMergeTriggerRatio(double r) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                r,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        /** this configuration with another way to build a merge that takes the largest segment (see {@link MergeMode}) */
        public Config withMergeMode(MergeMode mode) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mode,
                vectorStorage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        /** this configuration with another place for the vectors of the segments that {@code open} reads (see {@link VectorStorage}) */
        public Config withVectorStorage(VectorStorage storage) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                storage,
                maxSegmentRows,
                compactEfSearch
            );
        }

        /**
         * this configuration with another beam for the segments that walk on SQ8 codes (the compact layout) when a search names none. A heap segment
         * walks with {@code graph.efSearch}. The tier rescores the best {@code compactEfSearch} candidates of all compact segments in fp32.
         */
        public Config withCompactEfSearch(int ef) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                maxSegmentRows,
                ef
            );
        }

        /** this configuration with another size limit of a segment in rows, 0 for the automatic one (see {@link TieredIndex}, "Segment size") */
        public Config withMaxSegmentRows(int rows) {
            return new Config(
                tailLimit,
                tailAgeMs,
                smallLimit,
                maxSegments,
                mergeFan,
                deadFraction,
                mergeRatePerSec,
                hardTailFactor,
                tailQuant,
                graph,
                buildThreads,
                splitBeam,
                mergeTriggerRatio,
                mergeMode,
                vectorStorage,
                rows,
                compactEfSearch
            );
        }

        /**
         * This configuration as text, for a host that stores its index definitions as text: one entry per component and per graph parameter
         * ({@code graph.M} and so on), all of them present, in a fixed order. The keys are listed in docs/DESIGN.md, "Tier configuration".
         * {@link #fromMap} of the result equals this configuration. The dimension and the metric are not part of a configuration.
         *
         * @return an unmodifiable map
         */
        public Map<String, String> toMap() {
            return ConfigMap.write(this);
        }

        /**
         * The configuration of a map, for the moment an index is created: a key that the map does not have takes the default of this version
         * of the library, and an unknown key or a value that cannot be used is refused.
         *
         * @param map keys and values as {@link #toMap} writes them; an empty map gives the defaults
         * @return the configuration
         * @throws IllegalArgumentException naming the key, when a key is unknown or a value cannot be used
         */
        public static Config fromMap(Map<String, String> map) {
            return ConfigMap.read(map, null);
        }

        /**
         * {@link #fromMap} for the moment a stored definition is loaded: an unknown key, which a newer version of the library may have written, is
         * reported and ignored, so that a downgrade can open the index. A value that cannot be used is refused as {@code fromMap} refuses it.
         *
         * @param map the stored keys and values
         * @param warning receives one message per ignored key, which names the key
         * @return the configuration
         * @throws IllegalArgumentException naming the key, when a value of a known key cannot be used
         */
        public static Config fromStoredMap(Map<String, String> map, Consumer<String> warning) {
            return ConfigMap.read(map, Objects.requireNonNull(warning, "warning"));
        }

        /**
         * The fingerprint of an index with this configuration. It covers what decides the data of the graphs and their files: the dimension, the
         * metric, the id width, {@code graph.M}, {@code graph.efConstruction}, {@code graph.alpha}, {@code graph.sq8} and the layer 0 layout. It
         * does not cover the search-time knobs, the tail settings (a persisted tail holds the vectors as the host passed them, so they change
         * nothing in a directory), the seal and merge policy, or {@code graph.seed}.
         * A host stores it with its index definition and compares it before it opens the persisted state. {@link TieredIndex#open} itself checks
         * less: the dimension and the metric always, {@code M} and {@code efConstruction} only when the configuration holds another value than
         * the library's default, and not {@code sq8}, which each segment file records; the files do not record {@code alpha}.
         *
         * @param dim the dimension of the index
         * @param metric the metric of the index
         * @return the fingerprint
         */
        public Fingerprint fingerprint(int dim, Metric metric) {
            return ConfigMap.fingerprint(this, dim, metric);
        }
    }

    /** counters for the report. floorEntries counts the rows of the segments that a delete or a replace has hidden and that no merge has
     *  left out yet. mergedVectors counts the rows that merges put into a graph: with {@link MergeMode#INSERT} the inserted rows only, not those of a copied graph.
     *  segmentSizes: rows of each segment, oldest first, hidden copies included; its length is segments. adds (calls of add), mergeWriteAmp (mergedVectors / adds, 0 when adds is 0),
     *  totalWriteAmp ((sealedVectors + mergedVectors) / adds), maxSealMillis and maxMergeMillis (the longest single seal or merge).
     *  The task log, one slot per finished seal or merge in finish order: taskKinds (1 seal, 2 merge), taskStartNs and taskEndNs (System.nanoTime() values; end is the instant after the swap),
     *  taskRows (rows built); taskDropped counts tasks that did not fit the 4096 slots.
     *  bigMerges and bigMergedVectors count the merges that rewrote the segment with the most live rows at pick time (a forced mergeNow included) and the rows they built; both are parts of merges and mergedVectors */
    public record Stats(
        long seals,
        long merges,
        int tailSize,
        int segments,
        long bytesHeld,
        long sealMillis,
        long mergeMillis,
        int floorEntries,
        long failures,
        int live,
        long backpressureWaits,
        long sealedVectors,
        long mergedVectors,
        int[] segmentSizes,
        long adds,
        double mergeWriteAmp,
        double totalWriteAmp,
        long maxSealMillis,
        long maxMergeMillis,
        int[] taskKinds,
        long[] taskStartNs,
        long[] taskEndNs,
        int[] taskRows,
        long taskDropped,
        long bigMerges,
        long bigMergedVectors
    ) {}

    /** one accepted write, kept for the rebuild that is running: the adds with the tier's own copies of their vectors, then the deletes */
    private record Change(long[] addIds, float[][] addVecs, long[] deletes) {}

    private static final Hit[] NONE = new Hit[0];
    private static final int FLAT_RERANK = 5; // the default of FlatIndex for SQ8
    private static final long RESTORED = -1; // the mark of a row that open reads as hidden: below every version, so hidden at all of them

    // ---- state ----

    /** an id whose copies below the version {@code ver} are hidden */
    private record Mark(long id, long ver) {}

    /**
     * a bounded tail: one flat index, which a search scans and a seal, a checkpoint, and a rebuild read back, so a vector is held once. Mutated
     * only under mu, and every change carries its version, so that the flat index can be searched as of an earlier one
     * ({@link FlatIndex#searchAt}).
     */
    private static final class Tail {

        final FlatIndex flat;
        volatile long firstNs;
        /** the rows that were hidden while this tail was frozen, which a seal marks on the segment it built from the tail; guarded by mu */
        final List<Mark> late = new ArrayList<>();

        Tail(int dim, Metric metric, Quant q) {
            flat = new FlatIndex(dim, metric, q);
        }

        void put(long id, float[] v, long ver) {
            if (flat.size() == 0) firstNs = System.nanoTime();
            flat.add(id, v, ver);
        }

        /** {@link #put} of a vector that this tail held before (as {@link TailFile.Rows#vecs} of a tail file of this version has it), so it is not normalized again */
        void putHeld(long id, float[] held, long ver) {
            if (flat.size() == 0) firstNs = System.nanoTime();
            flat.addHeld(id, held, ver);
        }

        /** the live rows */
        int size() {
            return flat.size();
        }

        boolean contains(long id) {
            return flat.contains(id);
        }

        void remove(long id, long ver) {
            flat.delete(id, ver);
        }

        /** removes a row of a frozen tail, and remembers it for the seal that is building a segment from this tail */
        void hide(long id, long ver) {
            remove(id, ver);
            late.add(new Mark(id, ver));
        }
    }

    private static final class Segment {

        private static final VarHandle HIDDEN_AT = MethodHandles.arrayElementVarHandle(long[].class);

        final SealedGraph g;
        final int n;
        final long[] ids; // sorted
        final long[] vers; // aligned with ids
        volatile int dead; // rows that are hidden; written under mu, after the mark of the row
        /** hiddenAt[row]: the version at which the row was hidden, 0 while it is visible; null until the first row is hidden. A mark is set once. */
        private volatile long[] hiddenAt;
        private int[] order; // the hidden rows in the order in which they were hidden, the first dead of them; guarded by mu
        private volatile long firstHidden = Long.MAX_VALUE,
            lastHidden = Long.MIN_VALUE; // the smallest and the largest mark; written under mu
        volatile long fileId = -1; // id of the segment file a manifest names for this segment (seg-<id>.tvs), -1 when it has none; written under the work lock
        Spill spill; // the file written when this segment was built, until a checkpoint names it or it is deleted; guarded by the work lock
        boolean sealedBeside; // sealed beside a merge, so a later merge folds it with the others (see pickMerge); set before the segment is published, never saved

        Segment(SealedGraph g, long[] idsIn, long[] versIn) {
            this.g = g;
            this.n = idsIn.length;
            Integer[] ord = new Integer[n];
            for (int i = 0; i < n; i++) ord[i] = i;
            Arrays.sort(ord, (a, b) -> Long.compare(idsIn[a], idsIn[b]));
            ids = new long[n];
            vers = new long[n];
            for (int i = 0; i < n; i++) {
                ids[i] = idsIn[ord[i]];
                vers[i] = versIn[ord[i]];
            }
        }

        /** a segment read from a file: the id order comes with the graph (no sort) and versByRow is aligned with the graph's rows */
        Segment(SealedGraph g, long[] versByRow) {
            this.g = g;
            this.n = g.n;
            this.ids = g.sortedIds;
            this.vers = new long[n];
            for (int i = 0; i < n; i++) vers[i] = versByRow[g.sortedRows[i]];
        }

        /** a segment with the rows of {@code from} over another storage of the same graph, with no row hidden */
        private Segment(Segment from, SealedGraph g) {
            this.g = g;
            this.n = from.n;
            this.ids = from.ids;
            this.vers = from.vers;
        }

        /** under mu: this segment over another layout of the same graph, with its hidden rows and its mark of a seal beside a merge */
        Segment moved(SealedGraph other) {
            Segment r = new Segment(this, other);
            long[] h = hiddenAt;
            if (h != null) r.hiddenAt = h.clone();
            if (order != null) r.order = order.clone();
            r.firstHidden = firstHidden;
            r.lastHidden = lastHidden;
            r.dead = dead;
            r.sealedBeside = sealedBeside;
            return r;
        }

        boolean mapped() {
            return g.vectors instanceof SealedVectors.Mapped;
        }

        /** the version of each row of the graph, in row order (the order a segment file stores them in) */
        long[] versByRow() {
            long[] r = new long[n];
            for (int row = 0; row < n; row++) r[row] = vers[Arrays.binarySearch(ids, g.ids[row])];
            return r;
        }

        int indexOf(long id) {
            int i = Arrays.binarySearch(ids, id);
            return i >= 0 ? i : -1;
        }

        /** the row of an id in the graph, or -1 */
        int rowOf(long id) {
            int i = indexOf(id);
            return i >= 0 ? g.sortedRows[i] : -1;
        }

        boolean isHidden(int row) {
            long[] h = hiddenAt;
            return h != null && (long) HIDDEN_AT.getOpaque(h, row) != 0L;
        }

        /**
         * The rows that a search as of version {@code at} may return, or null when it may return every row. A row is visible at a version
         * when it has no mark, or a mark above that version. The caller holds a view of that version, so it sees every mark up to it; a
         * later mark, which it may or may not see, changes nothing.
         */
        IntPredicate rowsAt(long at) {
            if (dead == 0 || firstHidden > at) return null;
            long[] h = hiddenAt;
            return row -> {
                long mark = (long) HIDDEN_AT.getOpaque(h, row);
                return mark == 0L || mark > at;
            };
        }

        /** whether every row was hidden at version {@code at} */
        boolean goneAt(long at) {
            return dead >= n && lastHidden <= at;
        }

        /** under mu, or before the segment is shared: hides a row at a version, which is not 0; a row that is hidden already keeps its mark */
        void hide(int row, long ver) {
            long[] h = hiddenAt;
            if (h == null) hiddenAt = h = new long[n];
            if (h[row] != 0L) return;
            HIDDEN_AT.setOpaque(h, row, ver);
            if (ver < firstHidden) firstHidden = ver;
            if (ver > lastHidden) lastHidden = ver;
            int d = dead;
            if (order == null) order = new int[Math.min(n, 8)];
            else if (d == order.length) order = Arrays.copyOf(order, (int) Math.min(n, 2L * d));
            order[d] = row;
            dead = d + 1;
        }

        /** under mu: hides the copy of an id that is older than {@code ver}, when this segment holds one */
        void hideOlder(long id, long ver) {
            int i = indexOf(id);
            if (i >= 0 && vers[i] < ver) hide(g.sortedRows[i], ver);
        }

        /** under mu: the row that was hidden as number {@code i}, 0 &lt;= i &lt; dead */
        int hiddenRow(int i) {
            return order[i];
        }

        /** under mu: the version at which a hidden row was hidden */
        long hiddenVersion(int row) {
            return hiddenAt[row];
        }

        long bytes() {
            long b = g.bytesHeld() + 16L * n + 64;
            if (hiddenAt != null) b += 16 + 8L * n;
            int[] o = order; // read without the lock: a number for a report
            if (o != null) b += 16 + 4L * o.length;
            return b;
        }
    }

    /** a segment file that this tier wrote and that no manifest names: its directory (the key of {@link PendingSegments}), name and id */
    private static final class Spill {

        final Path key, file;
        final long id;
        Manifest.Entry entry; // set when the file is written and flushed
        boolean building = true; // the build that writes it has not handed over the segment yet, and deletes it itself; guarded by spills

        Spill(Path key, Path file, long id) {
            this.key = key;
            this.file = file;
            this.id = id;
        }
    }

    /** the points of a build that writes segment files, for the crash and fault tests */
    enum SpillStep {
        /** a segment file is written and flushed, not mapped yet */
        WRITTEN,
        /** the file is mapped; the segment is in no view yet */
        MAPPED,
        /** the swap of a merge or a rebuild is published; the files of the segments that it retired are not deleted yet */
        SWAPPED
    }

    /** a test seam in the builds that write segment files; one that throws fails the build at that point ({@link SpillStep#SWAPPED} aside) */
    interface SpillHook {
        void at(SpillStep step, Path file) throws IOException;
    }

    /**
     * Immutable: one version of the tier. Every write publishes a new one with one volatile write, and a search reads one and answers from
     * it alone. The segments and the tails are shared between versions and go on changing; what they gain after {@code at} is not part of
     * this version: rows past the slot counts of the tails, and marks above {@code at}. Nothing that this version holds is taken away:
     * slots are never reused, marks are never removed, and a seal or a merge builds new segments and leaves the old ones as they are.
     */
    private static final class View {

        final Segment[] segs;
        final Tail frozen; // being sealed, or null
        final Tail active;
        final long at; // the version: every write up to it is in this view, and no later one
        final int activeSlots, activeRows, frozenSlots, frozenRows; // the slots written and the live rows of the tails at this version

        /** under mu, or before the tier is shared: these parts as they are now, which hold every write up to the version {@code at} */
        View(Segment[] segs, Tail frozen, Tail active, long at) {
            this.segs = segs;
            this.frozen = frozen;
            this.active = active;
            this.at = at;
            this.activeSlots = active.flat.slotsUsed();
            this.activeRows = active.size();
            this.frozenSlots = frozen == null ? 0 : frozen.flat.slotsUsed();
            this.frozenRows = frozen == null ? 0 : frozen.size();
        }
    }

    /** row order of a build: by arrival (version). Arrival order keeps rows that were written together next to each other in memory, which
     *  is what a graph built in one pass over the dataset has; a hash order costs cache misses on every query. */
    private static int[] orderByVersion(long[] vers, int n) {
        int[] ord = new int[n];
        if (n < 1 << 24) {
            long[] key = new long[n];
            for (int i = 0; i < n; i++) key[i] = (vers[i] << 24) | i;
            Arrays.sort(key);
            for (int i = 0; i < n; i++) ord[i] = (int) (key[i] & 0xFFFFFF);
        } else {
            Integer[] o = new Integer[n];
            for (int i = 0; i < n; i++) o[i] = i;
            Arrays.sort(o, (a, b) -> Long.compare(vers[a], vers[b]));
            for (int i = 0; i < n; i++) ord[i] = o[i];
        }
        return ord;
    }

    private static long[] permute(long[] a, int[] ord) {
        long[] r = new long[ord.length];
        for (int i = 0; i < ord.length; i++) r[i] = a[ord[i]];
        return r;
    }

    private interface VecSource {
        float[] vec(int i);
    }

    private final int dim;
    private final Metric metric;
    private volatile Config cfg; // replaced only by reconfigure, under mu, and only in its search-time knobs
    private final HostEnv env;
    private final boolean hosted; // the host runs the tasks and grants the builds; there is no worker thread
    /** hosted only: a maintenance task is with the executor or running */
    /** the number of the submission whose task is queued or running, 0 when none: only that submission frees it */
    private final AtomicLong queued = new AtomicLong();
    private final AtomicLong queuedSeq = new AtomicLong();
    /** a timer task for work that a cut task left is armed (at most one): see {@link #maintenanceTask} */
    private final AtomicLong cutTimer = new AtomicLong(); // the number of that timer task, 0 when none: only the task with this number frees it
    private final AtomicLong cutSeq = new AtomicLong();
    private static final long CUT_RETRY_NS = 1_000_000L;
    private volatile boolean rejected; // hosted only: the executor refused the last task
    /** per {@link HostEnv.BuildKind}: the System.nanoTime() before which a refused or failed background build is not tried again, or {@link #NOW} */
    private final AtomicLongArray retryAt = new AtomicLongArray(new long[] { NOW, NOW, NOW });
    private final long[] backoff = new long[3];
    private final AtomicLong deferrals = new AtomicLong();
    private volatile long ageAskedFor = NOW; // hosted only: Tail.firstNs of the tail for which the host's timer was last asked to look again
    private static final long NOW = Long.MIN_VALUE,
        FIRST_BACKOFF = 50_000_000L,
        MAX_BACKOFF = 5_000_000_000L;
    private static final int MIN_TAIL = 64; // a memory budget does not shrink the seal threshold below this
    private static final int LEAST_AUTOMATIC_ROWS = 100_000; // a memory budget does not shrink the automatic segment limit below this
    private final ReentrantLock mu = new ReentrantLock();
    /**
     * One seal, merge, rebuild or checkpoint at a time. Fair: the worker takes it again right after each task while more is due, and
     * under steady writes a lock that lets a newcomer pass a waiting thread can keep a caller of {@code sealNow}, {@code mergeNow} or
     * {@code checkpoint} out for as long as the writes go on (issue #144).
     */
    private final ReentrantLock work = new ReentrantLock(true);
    private volatile View view;
    private volatile double filterScanBelow = FilterPlan.DEFAULT_BELOW;

    /**
     * Filtered searches: the scan-first threshold of each segment, default 0.02 (see FilterPlan and {@link SealedGraph#filterScanBelow(double)}).
     * A segment is walked first; a walk that has asked the filter more than 5 times {@code ef} and has not ended takes a sample of 256 rows,
     * and when the sampled share is at most this fraction the segment is scanned exactly, otherwise the walk goes on (issue #298,
     * results/298w). The scan asks the filter about every live row of the segment. 0 = off: the segment is walked, and scanned when the walk
     * passes its visit budget. The tails are always scanned exactly. Takes effect for the next search.
     */
    public void filterScanBelow(double fraction) {
        FilterPlan.check(fraction);
        filterScanBelow = fraction;
    }

    public double filterScanBelow() {
        return filterScanBelow;
    }

    private long counter; // the versions: every row and every delete takes the next one; guarded by mu
    private final AtomicInteger live = new AtomicInteger();
    private final Semaphore wake = new Semaphore(0);
    private volatile boolean closed;
    private volatile int activity; // 0 idle, 1 sealing, 2 merging
    private volatile Throwable lastError;
    private Path persistedDir; // the directory of the last checkpoint or open, guarded by mu
    private Path homeDir; // the directory of this tier: where flush, clear, drop and verify work; the last checkpoint or open, or the directory of an open that rebuilt; guarded by mu
    private volatile Path spillDir; // not HEAP: where a build writes its segment files, null while the tier has no writable directory; written under mu
    /** AUTO only: the System.nanoTime() before which a refused or failed change of layout is not tried again, or {@link #NOW} */
    private volatile long relayoutAt = NOW;
    private long relayoutBackoff; // guarded by the work lock
    private volatile int relayoutFailStreak;
    /** what this tier reports to {@link HeapShare}; the rest is guarded by mu */
    private final HeapShare.Part share = HeapShare.part(this);
    private Segment[] sharedSegs;
    private long sharedSegBytes;
    private static final long SHARE_STEP = 16L << 10;
    /** the files of {@link #spillDir} (or of an earlier one) that no manifest names and that this tier still has to name or delete; its own monitor */
    private final Set<Spill> spills = new HashSet<>();
    private volatile SpillHook spillHook;
    private DirectoryLock dirLock; // the claim on the directory that this tier uses, null before it uses one and after close; guarded by mu
    private Manifest persistedManifest; // the generation that directory holds, guarded by mu
    private byte[] persistedBytes; // its manifest file as this tier read or wrote it, null when unknown; guarded by mu
    private boolean persistedFlushed; // guarded by mu: this tier has flushed that generation itself (false for one that an open read)
    private volatile Throwable fallbackCause; // why open fell back to a rebuild, null when the segments were read from files
    /** the host's id epoch: set by a rebuild with an epoch, by open with a record source, and read back from a manifest; {@link Manifest#NONE} when none was ever given */
    private volatile long epoch = Manifest.NONE;
    /** the changes that arrived while a snapshot rebuild runs, in arrival order, or null when none runs; guarded by mu (see {@link #rebuildFrom(Supplier, long)}) */
    private ArrayList<Change> capture;
    private volatile Runnable hookBeforePublish;
    private volatile Runnable hookAfterPublish;
    private volatile Runnable hookInBatch;
    private volatile Runnable hookInMerge;
    /** the inserts of one build thread of a background merge between two looks at the tail (a power of two), and the longest rate-limit pause between two */
    private static final int LOOK_EVERY = 64;
    private static final long LOOK_PAUSE_NANOS = 10_000_000L;
    private final AtomicLong seals = new AtomicLong(),
        merges = new AtomicLong(),
        sealNanos = new AtomicLong(),
        mergeNanos = new AtomicLong();
    private final AtomicLong failures = new AtomicLong(),
        backpressure = new AtomicLong(),
        sealedVectors = new AtomicLong(),
        mergedVectors = new AtomicLong();
    private final AtomicLong maxSealNanos = new AtomicLong(),
        maxMergeNanos = new AtomicLong();
    /** the fp32 rows that searches read from the segments (issue #329, #326); a LongAdder, because searches run on many threads */
    private final LongAdder fp32Rows = new LongAdder();
    private final LongAdder scanJobsOnHelpers = new LongAdder(); // exact scans of a search that a task of the host's executor ran (issue #321)
    private final LongAdder searchesWithParallelScan = new LongAdder(); // searches that had two or more exact scans to run together (issue #321)
    /** screen switch of issue #326, on by default: {@code -Dai.humem.tiervec.sharedRescore=false} gives the rescoring of every segment's own candidates */
    private static final boolean SHARED_RESCORE = !"false".equals(System.getProperty("ai.humem.tiervec.sharedRescore"));
    private final AtomicLong bigMerges = new AtomicLong(),
        bigMergedVectors = new AtomicLong(); // merges that rewrote the largest segment, and the rows they built
    private volatile long addsCount; // add() calls; incremented under mu
    private final Thread worker;
    /** background seals and merges that failed in a row, per kind; a success of that kind resets it (see {@link Health}) */
    private volatile int sealFailStreak, mergeFailStreak;
    private static final int DEGRADED_AFTER = 3;
    /** the counters of a bound {@link MetricSink}, in the order of {@link #COUNTERS}, or null */
    private volatile LongConsumer[] sinkCounters;
    private static final String[] COUNTERS = {
        "tiervec.seals",
        "tiervec.merges",
        "tiervec.failures",
        "tiervec.backpressureWaits",
        "tiervec.sealedVectors",
        "tiervec.mergedVectors",
        "tiervec.bigMerges",
        "tiervec.bigMergedVectors",
        "tiervec.deferredBuilds"
    };
    private static final int C_SEALS = 0,
        C_MERGES = 1,
        C_FAILURES = 2,
        C_BACKPRESSURE = 3,
        C_SEALED = 4,
        C_MERGED = 5,
        C_BIG = 6,
        C_BIG_MERGED = 7,
        C_DEFERRED = 8;
    private static final ContractVersion CONTRACT = new ContractVersion(1, 0);

    // task log: the seal and merge intervals as System.nanoTime() stamps, so a benchmark can compare them with its own timestamps. doSeal and doMerge always run
    // under the work lock (the worker loop, sealNow, mergeNow), or, for a seal beside a merge, inside the merge's hold of it, one at a time and ended before the merge
    // logs itself, so there is one writer at a time; stats() reads the slots below taskCount, which is written after the slot (volatile). The interval of a seal
    // beside a merge lies inside the interval of that merge.
    private static final int TASK_LOG_CAP = 4096;
    // the arrays start empty and double as tasks finish, so a tier pays for the slots that it uses (issue #227); a reader takes taskCount first, and the arrays it reads
    // after that are at least that long
    private volatile int[] taskKind = new int[0],
        taskRows = new int[0];
    private volatile long[] taskStart = new long[0],
        taskEnd = new long[0];
    private volatile int taskCount;
    private final AtomicLong taskDropped = new AtomicLong();
    /** seal builds are throttled to this many inserts per second (0 = unthrottled); a benchmark knob set by setSealRatePerSec, not a Config component */
    private volatile int sealRate;

    /** one finished task (kind 1 seal, 2 merge) into the log; the caller is the one writer of the moment (see above) */
    private void logTask(int kind, long startNs, long endNs, int rows) {
        int i = taskCount;
        if (i >= TASK_LOG_CAP) {
            taskDropped.incrementAndGet();
            return;
        }
        if (i == taskKind.length) {
            int slots = Math.min(TASK_LOG_CAP, Math.max(8, 2 * i));
            taskKind = Arrays.copyOf(taskKind, slots);
            taskRows = Arrays.copyOf(taskRows, slots);
            taskStart = Arrays.copyOf(taskStart, slots);
            taskEnd = Arrays.copyOf(taskEnd, slots);
        }
        taskKind[i] = kind;
        taskStart[i] = startNs;
        taskEnd[i] = endNs;
        taskRows[i] = rows;
        taskCount = i + 1;
    }

    public int sealRatePerSec() {
        return sealRate;
    }

    public void setSealRatePerSec(int perSec) {
        sealRate = Math.max(0, perSec);
    }

    public TieredIndex(int dim, Metric metric) {
        this(dim, metric, Config.defaults());
    }

    public TieredIndex(int dim, Metric metric, Config cfg) {
        this(dim, metric, cfg, HostEnv.standalone());
    }

    /**
     * A tier that runs on the threads, the build permits and the memory budget of a host, see {@link HostEnv}. With
     * {@link HostEnv#standalone()} it is the tier that {@link #TieredIndex(int, Metric, Config)} makes.
     */
    public TieredIndex(int dim, Metric metric, Config cfg, HostEnv env) {
        if (dim < 1) throw new IllegalArgumentException("dim");
        this.dim = dim;
        this.metric = metric;
        this.cfg = cfg;
        this.env = Objects.requireNonNull(env, "env");
        this.hosted = !(env instanceof StandaloneEnv);
        this.view = new View(new Segment[0], null, new Tail(dim, metric, cfg.tailQuant()), 0L);
        if (hosted) {
            this.worker = null;
        } else {
            this.worker = new Thread(this::workerLoop, "tiered-worker");
            this.worker.setDaemon(true);
            this.worker.start();
        }
        MetricSink sink = env.metrics();
        if (sink != null) bindMetrics(sink);
    }

    @Override
    public int dim() {
        return dim;
    }

    @Override
    public Metric metric() {
        return metric;
    }

    @Override
    public int size() {
        return live.get();
    }

    public Config config() {
        return cfg;
    }

    /**
     * Changes search-time knobs of this index while it runs: {@code graph.efSearch}, the beam of a search that names none, {@code compactEfSearch}, the same for the segments that walk on SQ8 codes, and {@code splitBeam}.
     * They take effect for the searches that start after the call, and {@link #config} shows them. Every other key is refused: a data-affecting
     * key describes graphs that exist already, and the settings of the tail and of the maintenance are fixed for the life of the object.
     * Either all changes are made or none. {@link #filterScanBelow(double)} is the other knob that changes at run time.
     *
     * @param changes keys and values as {@link Config#toMap} writes them; a key whose value does not change is accepted
     * @throws IllegalArgumentException naming the key, when a key is unknown, cannot change or has a value that cannot be used
     * @throws ClosedException when the index is closed
     */
    public void reconfigure(Map<String, String> changes) {
        mu.lock();
        try {
            checkOpen();
            Map<String, String> now = cfg.toMap();
            Config next = cfg;
            for (Map.Entry<String, String> e : new TreeMap<>(changes).entrySet()) {
                String k = e.getKey();
                if (!now.containsKey(k)) throw new IllegalArgumentException("unknown configuration key '" + k + "'");
                if (!now.get(k).equals(e.getValue())) next = ConfigMap.reconfigured(next, k, e.getValue());
            }
            cfg = next; // one write, after every change was accepted
        } finally {
            mu.unlock();
        }
    }

    /** the version of the contract between a host and this library, see {@link ContractVersion} */
    public static ContractVersion contractVersion() {
        return CONTRACT;
    }

    /** what this library can do, an unmodifiable set; see {@link Capability} for what each means and for what the tier does not offer */
    public static Set<Capability> capabilities() {
        return Collections.unmodifiableSet(EnumSet.allOf(Capability.class));
    }

    /** how the background maintenance is doing, see {@link Health}; a closed index keeps the state it had apart from FAILED */
    public Health health() {
        if (!closed && (hosted ? rejected : !worker.isAlive())) return Health.FAILED;
        return sealFailStreak >= DEGRADED_AFTER || mergeFailStreak >= DEGRADED_AFTER || relayoutFailStreak >= DEGRADED_AFTER ? Health.DEGRADED : Health.OK;
    }

    /**
     * The statistics as names and numbers, for a host that forwards them to its own metrics: counters since the object was made, and gauges.
     * The names start with {@code tiervec.} and are listed in docs/DESIGN.md, "Statistics". A later version may add names. A write
     * amplification is in thousandths, and {@code tiervec.health} is 0 for OK, 1 for DEGRADED and 2 for FAILED.
     *
     * @return an unmodifiable map in a fixed order
     */
    public Map<String, Long> metrics() {
        Map<String, Long> m = new LinkedHashMap<>();
        long[] counted = {
            seals.get(),
            merges.get(),
            failures.get(),
            backpressure.get(),
            sealedVectors.get(),
            mergedVectors.get(),
            bigMerges.get(),
            bigMergedVectors.get(),
            deferrals.get()
        };
        for (int i = 0; i < counted.length; i++) m.put(COUNTERS[i], counted[i]);
        for (Map.Entry<String, LongSupplier> g : gauges().entrySet()) m.put(g.getKey(), g.getValue().getAsLong());
        return Collections.unmodifiableMap(m);
    }

    /**
     * Pushes the statistics to a sink: it receives every gauge once, to read when it wants, and from now on each increment of the counters
     * (the names of {@link #metrics} that the sink is asked a counter for). Increments from before this call are not repeated. A second call
     * replaces the sink for the counters.
     *
     * @param sink the receiver
     */
    public void bindMetrics(MetricSink sink) {
        Objects.requireNonNull(sink, "sink");
        LongConsumer[] c = new LongConsumer[COUNTERS.length];
        for (int i = 0; i < c.length; i++) c[i] = Objects.requireNonNull(sink.counter(COUNTERS[i]), COUNTERS[i]);
        for (Map.Entry<String, LongSupplier> g : gauges().entrySet()) sink.gauge(g.getKey(), g.getValue());
        sinkCounters = c;
    }

    private Map<String, LongSupplier> gauges() {
        Map<String, LongSupplier> g = new LinkedHashMap<>();
        g.put("tiervec.adds", () -> addsCount);
        g.put("tiervec.live", live::get);
        g.put("tiervec.tailSize", this::pendingTail);
        g.put("tiervec.segments", () -> view.segs.length);
        g.put("tiervec.bytesHeld", this::bytesHeld);
        g.put("tiervec.floorEntries", () -> hiddenRows(view.segs));
        g.put("tiervec.sealMillis", () -> sealNanos.get() / 1_000_000L);
        g.put("tiervec.mergeMillis", () -> mergeNanos.get() / 1_000_000L);
        g.put("tiervec.maxSealMillis", () -> maxSealNanos.get() / 1_000_000L);
        g.put("tiervec.maxMergeMillis", () -> maxMergeNanos.get() / 1_000_000L);
        g.put("tiervec.mergeWriteAmpThousandths", () -> thousandths(mergedVectors.get()));
        g.put("tiervec.totalWriteAmpThousandths", () -> thousandths(sealedVectors.get() + mergedVectors.get()));
        g.put("tiervec.health", () -> health().ordinal());
        g.put("tiervec.segmentsMapped", () -> Arrays.stream(view.segs).filter(Segment::mapped).count());
        g.put("tiervec.segmentsSq8", () ->
            Arrays.stream(view.segs)
                .filter(s -> s.g.codes != null)
                .count()
        );
        g.put("tiervec.segmentRowLimit", this::segmentRowCap);
        g.put("tiervec.tailLimit", this::effectiveTailLimit);
        g.put("tiervec.fp32RowsRead", fp32Rows::sum);
        g.put("tiervec.scanJobsOnHelpers", scanJobsOnHelpers::sum);
        g.put("tiervec.searchesWithParallelScan", searchesWithParallelScan::sum);
        return g;
    }

    private long thousandths(long rows) {
        long a = addsCount;
        return a > 0 ? (rows * 1000L) / a : 0L;
    }

    /** adds to a counter and passes the increment to the bound sink; a sink that throws does not disturb the index */
    private void count(AtomicLong counter, int index, long n) {
        counter.addAndGet(n);
        LongConsumer[] c = sinkCounters;
        if (c != null && n > 0) {
            try {
                c[index].accept(n);
            } catch (RuntimeException hostMetrics) {
                // the number is still in metrics() and stats()
            }
        }
    }

    private void checkOpen() {
        if (closed) throw new ClosedException("the index is closed");
    }

    /** 0 idle, 1 a seal is running, 2 a merge is running, with or without a seal beside it (for per-phase latency reports) */
    public int activity() {
        return activity;
    }

    public Throwable lastError() {
        return lastError;
    }

    /** whether the worker thread of a standalone tier runs; false for a tier with a host environment, which has none */
    public boolean workerAlive() {
        return worker != null && worker.isAlive();
    }

    /** test hook: ends the maintenance worker while the tier stays open, which {@link #health} reports as FAILED */
    void interruptWorker() {
        worker.interrupt();
    }

    // ---- the host environment ----

    /**
     * For a tier with a host environment: submits a maintenance task to the executor when a seal or a merge is due (a seal by age included)
     * and no refused or failed build is still waiting for its retry. The tier calls it itself after every write; a host calls it from its
     * timer when {@link HostEnv#schedule} has none. A standalone tier ignores the call.
     */
    public void maintain() {
        if (!hosted || closed) return;
        askForAgeSeal();
        if (due()) submit();
    }

    /**
     * What the host's timer keeps for this tier until it runs. It holds the tier weakly: a task that held it strongly kept a closed tier, and
     * its tail, alive until the timer ran the task, up to {@code tailAgeMs} (a minute by default) later, so that thousands of closed small
     * tiers stayed on the heap (issue #331, gate 1). The host cannot cancel a task ({@link HostEnv#schedule}), so the task must not pin the tier.
     */
    private static final class MaintainTask implements Runnable {

        private final WeakReference<TieredIndex> tier;

        private final long cutToken; // not 0: the cut retry that owns TieredIndex.cutTimer

        MaintainTask(TieredIndex t) {
            this(t, 0L);
        }

        MaintainTask(TieredIndex t, long cutToken) {
            tier = new WeakReference<>(t);
            this.cutToken = cutToken;
        }

        @Override
        public void run() {
            TieredIndex t = tier.get();
            if (t == null) return;
            if (cutToken != 0L) t.cutTimer.compareAndSet(cutToken, 0L); // an older callback or another kind of timer task leaves a newer token alone
            t.maintain();
        }
    }

    /** asks the host's timer, once per tail, to look again when the active tail is older than {@code tailAgeMs} */
    private void askForAgeSeal() {
        long age = cfg.tailAgeMs();
        Tail t = view.active;
        if (age <= 0 || t.size() == 0) return;
        long first = t.firstNs;
        if (first == ageAskedFor) return;
        ageAskedFor = first; // the value, not the tail: a sealed tail must not stay reachable
        long left = age * 1_000_000L - (System.nanoTime() - first);
        if (left > 0) env.schedule(new MaintainTask(this), left + 1_000_000L); // a tail that is old already is due now
    }

    private boolean due() {
        return (
            (ready(HostEnv.BuildKind.SEAL) && sealDue()) ||
            (relayoutReady() && relayoutNext() != null) ||
            (ready(HostEnv.BuildKind.MERGE) && pickMerge(view.segs, false, segmentRowCap()) != null)
        );
    }

    private void submit() {
        if (work.isHeldByCurrentThread()) return; // inside a build of this thread (a same-thread executor): the work is looked at again later
        long claim = queuedSeq.incrementAndGet();
        if (!queued.compareAndSet(0L, claim)) return; // the task that is queued or running looks again when it ends
        try {
            env.executor().execute(() -> maintenanceTask(claim));
            rejected = false;
        } catch (RuntimeException refused) {
            queued.compareAndSet(claim, 0L); // an inline task has freed its claim already, and another submitter may hold a new one: that one stays

            rejected = true;
            lastError = refused;
            count(failures, C_FAILURES, 1);
        }
    }

    /**
     * While a thread waits with a deadline ({@link #awaitIdle}, {@link #awaitCapacity}), a task that the host's executor runs on that thread starts no
     * step after this moment (on the {@link System#nanoTime()} clock), so that the wait is not stretched by the work it asked for. Null: no limit.
     */
    private static final ThreadLocal<Long> INLINE_UNTIL = new ThreadLocal<>();

    private static boolean inlineLimitPassed() {
        Long until = INLINE_UNTIL.get();
        return until != null && System.nanoTime() - until >= 0L;
    }

    /**
     * takes {@code work} for a thread that waits with a deadline: false when the deadline passes first. A thread that is interrupted keeps its flag and
     * takes the lock only when it is free at once, like {@code work.lock()} before, which ignores the interrupt: the seal that a writer needs still runs.
     */
    private boolean lockUntil(long until) {
        try {
            return work.tryLock(Math.max(0L, until - System.nanoTime()), TimeUnit.NANOSECONDS);
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
            return work.tryLock();
        }
    }

    /** arms the one timer task for work that a cut task left: false when one is armed already or the host has no timer */
    private boolean armCutTimer() {
        long token = cutSeq.incrementAndGet();
        if (!cutTimer.compareAndSet(0L, token)) return false;
        boolean accepted = false;
        try {
            accepted = env.schedule(new MaintainTask(this, token), CUT_RETRY_NS);
        } catch (RuntimeException broken) {
            // a timer that throws is a failure of the host: recorded, and the token is free for the next cut
            lastError = broken;
            count(failures, C_FAILURES, 1);
        } finally {
            if (!accepted) cutTimer.compareAndSet(token, 0L);
        }
        return accepted;
    }

    private void maintenanceTask(long claim) {
        boolean cut = false;
        try {
            while (!closed) {
                if (inlineLimitPassed()) {
                    cut = true; // run inline by a thread that waits with a deadline: the next write or the host's timer takes it up
                    break;
                }
                boolean did;
                Long until = INLINE_UNTIL.get();
                if (until == null) {
                    work.lock();
                } else if (!lockUntil(until)) {
                    // another thread holds work past the deadline of this waiter
                    cut = true;
                    break;
                }
                try {
                    if (until != null && inlineLimitPassed()) {
                        // the lock came after the deadline: no step starts
                        cut = true;
                        break;
                    }
                    did = !closed && runOne();
                } finally {
                    work.unlock();
                }
                if (!did) break;
            }
        } catch (Throwable t) {
            if (!closed) {
                lastError = t;
                count(failures, C_FAILURES, 1);
            }
        } finally {
            queued.compareAndSet(claim, 0L);
        }
        if (closed || !due()) return;
        if (!cut) submit();
        // what became due after the last look, while the task still held its place
        else armCutTimer();
        // A task that a waiting thread cut at its deadline gives the work (also a request that a write coalesced while the task held its
        // place) to the host's timer, which runs it on its own thread. A host without a timer returns false: the next write or maintain() takes it up.
    }

    /** under the work lock: one background seal, change of layout, or merge, when one is due and not waiting for a retry; true when it ran */
    private boolean runOne() {
        if (sealDue() && ready(HostEnv.BuildKind.SEAL)) {
            boolean ran = false;
            try {
                boolean did = doSeal(false, false);
                ran = true;
                return did;
            } finally {
                if (!ran && !closed) {
                    sealFailStreak++;
                    if (hosted) retryLater(HostEnv.BuildKind.SEAL);
                }
            }
        }
        if (relayoutReady() && relayoutNext() != null) {
            // before a merge: a tier that turns compact frees the memory that a merge needs
            boolean ran = false;
            try {
                boolean did = relayout();
                ran = true;
                return did;
            } finally {
                if (!ran && !closed) {
                    relayoutFailStreak++;
                    relayoutLater();
                }
            }
        }
        if (ready(HostEnv.BuildKind.MERGE) && pickMerge(view.segs, false, segmentRowCap()) != null) {
            boolean ran = false;
            try {
                boolean did = doMerge(false);
                ran = true;
                return did;
            } finally {
                if (!ran && !closed) {
                    mergeFailStreak++;
                    if (hosted) retryLater(HostEnv.BuildKind.MERGE);
                }
            }
        }
        return false;
    }

    private boolean ready(HostEnv.BuildKind kind) {
        long at = retryAt.get(kind.ordinal());
        return at == NOW || System.nanoTime() - at >= 0;
    }

    /** a background build of this kind waits before its next try, twice as long as the last time, up to five seconds */
    private void retryLater(HostEnv.BuildKind kind) {
        int k = kind.ordinal();
        long wait = Math.min(MAX_BACKOFF, Math.max(FIRST_BACKOFF, backoff[k] * 2));
        backoff[k] = wait;
        retryAt.set(k, System.nanoTime() + wait);
        env.schedule(new MaintainTask(this), wait); // a host without a timer returns false: the next write or maintain() tries again
    }

    /** the permit for a build of {@code rows} rows, or null when the host refused it, and then a background build waits before its next try */
    private HostEnv.Permit permit(HostEnv.BuildKind kind, long rows, Layout how) {
        HostEnv.Permit p = env.acquireBuild(kind, permitBytes(rows, how));
        if (p == null) {
            count(deferrals, C_DEFERRED, 1);
            retryLater(kind);
        } else {
            retryAt.set(kind.ordinal(), NOW);
        }
        return p;
    }

    /** under the work lock: a build of this kind ended well, so the next refusal or failure starts at the first back-off again */
    private boolean built(HostEnv.BuildKind kind, boolean done) {
        backoff[kind.ordinal()] = 0; // not on a granted permit: a build that fails every time keeps backing off
        return done;
    }

    /**
     * An estimate of the memory that a seal or a merge of {@code rows} rows needs at its peak, on top of what the tier holds, in the layout
     * that a build would take now ({@link Layout#buildBytes}). It is arithmetic. The live peaks measured in results/13 stay at or below it
     * (BuildEstimateTest); G1 needs free heap above it (issue 13). No rows, no build: 0. The live peaks of a build that writes segment files,
     * which holds one fp32 copy less, are not measured.
     */
    long estimatedBuildBytes(long rows) {
        return estimate(rows, layout());
    }

    private long estimate(long rows, Layout how) {
        return how.buildBytes(rows, dim, cfg.graph().M());
    }

    /**
     * what a permit asks for, for a seal or a merge of {@code rows} rows. A build that writes segment files holds one segment under
     * construction and, until the swap, the heap part (codes, links, ids) of the ones finished before it
     */
    long permitBytes(long rows) {
        return permitBytes(rows, layout());
    }

    /**
     * whether a merge beside a running merge fits the budget: what is held, the running merge in the layout it started in, and this build; no
     * budget fits
     */
    boolean besideMergeFits(long held, long budget, long parentRows, Layout parentHow, long inputRows, Layout how) {
        return budget == Long.MAX_VALUE || held + permitBytes(parentRows, parentHow) + permitBytes(inputRows, how) <= budget;
    }

    long permitBytes(long rows, Layout how) {
        if (!how.mapped() || rows <= 0) return estimate(rows, how);
        long part = Math.min(rows, segmentRowCap(how, 0L));
        return estimate(part, how) + (rows - part) * how.rowBytes(dim, cfg.graph().M());
    }

    /** the estimate of a rebuild: {@link #estimatedBuildBytes} plus the vectors that {@code rebuildFrom} reads and holds, 4 * dim bytes per row */
    long estimatedRebuildBytes(long rows) {
        return rows <= 0 ? 0L : estimatedBuildBytes(rows) + 4L * dim * rows;
    }

    // ---- the budget and the layout (#325) ----

    /** the heap that this tier should stay within: the budget of its host, or what the heap of the JVM leaves after the other tiers, the smaller */
    long memoryRoom() {
        return roomBeside(env, Math.max(0L, HeapShare.total() - share.bytes()));
    }

    /** the budget of the host, or what the maximum heap of the JVM leaves beside {@code others} bytes of other tiers, the smaller */
    private static long roomBeside(HostEnv env, long others) {
        return Math.min(env.memoryBudgetBytes(), Math.max(0L, Runtime.getRuntime().maxMemory() - others));
    }

    private boolean automatic() {
        return cfg.vectorStorage() == VectorStorage.AUTO && !cfg.graph().sq8Only(); // codes-only rows have one layout (#562)
    }

    /**
     * whether a merge or a rebuild is checked against the memory room: every index under AUTO, the codes-only mode too. It has one layout and so no
     * choice to make, but it holds the same rows and the same fp32 input, and the budget refusal is not a choice of layout (#562)
     */
    private boolean budgeted() {
        return cfg.vectorStorage() == VectorStorage.AUTO;
    }

    /** the first layout of AUTO: fp32 on the heap, with codes only when the configuration asks for them */
    private Layout onHeap() {
        return onHeap(cfg);
    }

    private static Layout onHeap(Config cfg) {
        return Layout.onHeap(cfg.graph());
    }

    /**
     * whether a tier of {@code rows} rows takes more than half of {@code room} in fp32 on the heap (rows, and one more build with its free heap), which is
     * when AUTO goes compact; one that is compact now comes back only when it takes three quarters of that half or less. Half, not all of it: the heap
     * that the release gates hold at the published sizes is the compact layout's, and a tier that fills the room with fp32 has no heap left for its
     * searches and its page cache (issue #321: 7,414,023 rows at 1,536 dimensions fill 97 per cent of 48 GiB in fp32 and held 47.7 GB against 21.5)
     */
    static boolean wantsCompact(Config cfg, int dim, long rows, long otherPrecisionRows, long room, boolean compactNow) {
        int part = cfg.maxSegmentRows() == 0 ? LEAST_AUTOMATIC_ROWS : Math.min(cfg.maxSegmentRows(), LEAST_AUTOMATIC_ROWS);
        int m = cfg.graph().M();
        Layout heap = onHeap(cfg);
        // compact must retain less vector heap than the heap layout, else it only costs a rewrite (an fp16 copy is never mapped, so SQ8 codes beside it
        // grow the heap); under fp16 the rows that record fp32 can still be mapped
        GraphIndex.Params g = cfg.graph();
        boolean relieves = Layout.compact(g).rowBytes(dim, m) < heap.rowBytes(dim, m);
        if (!relieves && g.fp16() && otherPrecisionRows > 0) {
            relieves = Layout.compact(g.withFp16(false)).rowBytes(dim, m) < new Layout(g.sq8(), false, false).rowBytes(dim, m);
        }
        if (!relieves) return false;
        // a resident segment is priced at the precision that it records: fp32 rows under fp16 take 4 bytes an element, fp16 rows under fp32 take 2
        long wider = (cfg.graph().fp16() ? 1L : -1L) * otherPrecisionRows * 2L * dim;
        long half = room / 2;
        return heap.tierBytes(rows, part, dim, m) + wider > (compactNow ? (half / 4) * 3 : half);
    }

    /** the rows of the segments whose recorded precision is not the configured one: fp32 under fp16, or fp16 under fp32 */
    private long otherPrecisionRows(Segment[] segs) {
        long rows = 0;
        for (Segment s : segs) if (s.g.params.fp16() != cfg.graph().fp16()) rows += s.n;
        return rows;
    }

    private static long rowsOf(View v) {
        long rows = v.active.size() + (v.frozen == null ? 0 : v.frozen.size());
        for (Segment s : v.segs) rows += s.n;
        return rows;
    }

    /** whether a segment is in the compact layout now, for the hysteresis of {@link #wantsCompact}: one that a change back to the heap would change */
    private boolean anyCompact(Segment[] segs) {
        for (Segment s : segs) if (inOtherLayout(s, false)) return true;
        return false;
    }

    /** the layout of a build that starts now */
    private Layout layout() {
        if (!automatic()) return new Layout(cfg.graph().sq8(), spillDir != null, cfg.graph().fp16(), cfg.graph().sq8Only());
        if (spillDir == null) return onHeap(); // nothing can be mapped without a directory
        View v = view;
        return wantsCompact(cfg, dim, rowsOf(v), otherPrecisionRows(v.segs), memoryRoom(), anyCompact(v.segs)) ? Layout.compact(cfg.graph()) : onHeap();
    }

    /** AUTO: the segment that is not in the layout of the tier and is changed next, the smallest of them, or null */
    private Segment relayoutNext() {
        if (!automatic()) return null;
        View v = view;
        if (v.segs.length == 0) return null;
        boolean compact = wantsCompact(cfg, dim, rowsOf(v), otherPrecisionRows(v.segs), memoryRoom(), anyCompact(v.segs));
        if (compact && spillDir == null) return null;
        Segment next = null;
        for (Segment s : v.segs) {
            if (inOtherLayout(s, compact) && (next == null || s.n < next.n)) next = s;
        }
        return next;
    }

    /**
     * whether a conversion to the compact layout ({@code compact}) or back would change {@code s}. A compact conversion makes the vectors mapped
     * from the file; the fp16 copy is never mapped, so there it makes the codes (the file is written either way, #568): a segment with fp16 is
     * compact when it has codes, and goes back to the heap form only when the configuration has none. The rule is chosen by the precision that the
     * segment records, not by the configuration: a segment of fp32 from before is mapped when compact whatever the configuration says now.
     */
    private boolean inOtherLayout(Segment s, boolean compact) {
        if (!s.g.params.fp16()) return compact ? !s.mapped() : s.mapped();
        return !compact && s.g.codes != null && !cfg.graph().sq8(); // the codes beside an fp16 copy only grow the heap, so none are added
    }

    private boolean relayoutReady() {
        long at = relayoutAt;
        return at == NOW || System.nanoTime() - at >= 0;
    }

    /** a change of layout waits before its next try, twice as long as the last time, up to five seconds */
    private void relayoutLater() {
        relayoutBackoff = Math.min(MAX_BACKOFF, Math.max(FIRST_BACKOFF, relayoutBackoff * 2));
        relayoutAt = System.nanoTime() + relayoutBackoff;
        env.schedule(new MaintainTask(this), relayoutBackoff);
    }

    /** under the work lock: changes the layout of one segment and swaps it in, without a graph build; false when none is due or the host refuses */
    private boolean relayout() {
        Segment s = relayoutNext();
        if (s == null) return false;
        boolean compact = !s.g.params.fp16() && !s.mapped();
        // the new codes of a compact segment, or the vectors (and codes) of one that comes back to the heap
        long bytes = (long) s.n * (compact ? dim + 12L : onHeap().graphVectorBytes(dim));
        HostEnv.Permit granted = env.acquireBuild(HostEnv.BuildKind.MERGE, bytes);
        if (granted == null) {
            count(deferrals, C_DEFERRED, 1);
            relayoutLater();
            return false;
        }
        try (granted) {
            Segment next = compact ? compacted(s) : uncompacted(s);
            boolean swapped = false;
            try {
                mu.lock();
                try {
                    View v = view;
                    Segment[] ns = v.segs.clone();
                    int at = Arrays.asList(ns).indexOf(s); // the work lock is held, so no seal, merge, or rebuild has taken it away
                    Segment moved = s.moved(next.g); // with the rows that were hidden up to now
                    moved.spill = next.spill;
                    moved.fileId = next.fileId;
                    ns[at] = moved;
                    publish(ns, v.frozen, v.active);
                    swapped = true;
                } finally {
                    mu.unlock();
                }
            } finally {
                if (!swapped && compact) discardFiles(List.of(next));
            }
            if (compact) retire(List.of(s)); // a file that no manifest named; a search that still reads the old segment reads the heap
            relayoutBackoff = 0;
            relayoutAt = NOW;
            relayoutFailStreak = 0;
            return true;
        }
    }

    /** under the work lock: a segment in the compact layout, over a segment file written now; its hidden rows are not in it */
    private Segment compacted(Segment s) {
        Path dir = spillDir;
        try {
            return writeAndMap(dir, s, s.g.as(s.g.vectors, true));
        } catch (IOException e) {
            throw new UncheckedIOException("the segment file of a change of layout could not be written to " + dir, e);
        }
    }

    /** under the work lock: a compact segment with its vectors back on the heap; it keeps the file that holds it */
    private Segment uncompacted(Segment s) {
        Segment r = new Segment(s, s.g.as(s.g.heapCopy(), cfg.graph().sq8()));
        r.spill = s.spill;
        r.fileId = s.fileId;
        return r;
    }

    /**
     * the heap that the rows need in the smallest layout there is (compact, or without a directory fp32 on the heap), and one build of at
     * most {@code part} rows beside them; {@code tailRows} are in the tail, which holds each vector once
     */
    private long smallestBytes(long segmentRows, long tailRows, long part) {
        Layout small = spillDir != null ? Layout.compact(cfg.graph()) : onHeap();
        return segmentRows * small.rowBytes(dim, cfg.graph().M()) + tailRows * tailRowBytes() + estimate(Math.min(part, segmentRowCap(small, 0L)), small);
    }

    private BuildRefusedException tooSmall(String build, long needed, long room) {
        return new BuildRefusedException(
            "the memory budget is too small for " +
                build +
                ": even in the smallest layout it needs about " +
                needed +
                " bytes, and " +
                room +
                " are available (the smaller of the host's budget and what the heap leaves after the other tiers)." +
                " Raise the budget or the heap" +
                (spillDir == null ? ", or checkpoint into a directory so that fp32 vectors can be mapped" : "")
        );
    }

    /** the seal threshold in force: {@code tailLimit}, or less when the memory budget of the host is small (about an eighth of it for the tail) */
    int effectiveTailLimit() {
        int limit = cfg.tailLimit();
        if (!hosted) return limit;
        long budget = env.memoryBudgetBytes();
        if (budget == Long.MAX_VALUE) return limit;
        long perRow = tailRowBytes();
        return (int) Math.max(Math.min(MIN_TAIL, limit), Math.min(limit, budget / 8 / perRow));
    }

    private int hardTail() {
        return (int) Math.min(Integer.MAX_VALUE / 2, (long) cfg.hardTailFactor() * Math.max(effectiveTailLimit(), cfg.smallLimit()));
    }

    /** the most rows of a segment that a build which starts now may have, see "Segment size" in the description of the class */
    int segmentRowCap() {
        return segmentRowCap(layout(), 0L);
    }

    /** {@link #segmentRowCap()} for a build in a layout whose caller holds {@code besideBytes} that the tier does not count */
    private int segmentRowCap(Layout how, long besideBytes) {
        int set = cfg.maxSegmentRows();
        if (set != 0) return Math.min(set, GraphIndex.maxSealedRows(dim, cfg.graph().M(), cfg.graph().outsideDraws() > 0));
        return automaticRowCap(memoryRoom(), heldBytesForLimit() + besideBytes, how);
    }

    /**
     * the automatic limit: the largest number of rows whose build estimate is at most four sevenths (1 / 1.75) of what
     * {@code heldBytes} leaves of {@code budgetBytes}, or at most an eighth of the budget when that is more; at least
     * {@link #LEAST_AUTOMATIC_ROWS}, and never more than a segment can hold
     */
    int automaticRowCap(long budgetBytes, long heldBytes) {
        return automaticRowCap(budgetBytes, heldBytes, layout());
    }

    private int automaticRowCap(long budgetBytes, long heldBytes, Layout how) {
        long forBuild = Math.max(budgetBytes / 8, (Math.max(0L, budgetBytes - heldBytes) / 7) * 4);
        long rows = Math.max(0L, forBuild - how.buildBlockBytes(dim)) / how.buildBytesPerRow(dim, cfg.graph().M());
        return (int) Math.min(GraphIndex.maxSealedRows(dim, cfg.graph().M(), cfg.graph().outsideDraws() > 0), Math.max(LEAST_AUTOMATIC_ROWS, rows));
    }

    /** what the segments and the tail rows hold on the heap, by arithmetic and without a lock (a pick of a merge asks often) */
    /** the heap of one tail row: its vector, and the id, the version, the live bit and the id map around it (slots that are not yet written are not counted) */
    private long tailRowBytes() {
        return 4L * dim + 64L;
    }

    private long heldBytesForLimit() {
        View v = view;
        long tailRows = v.active.size() + (v.frozen == null ? 0 : v.frozen.size());
        long b = tailRows * tailRowBytes();
        for (Segment s : v.segs) b += s.bytes();
        return b;
    }

    /** after a write, outside any lock: wakes the worker when the tail is full, or lets a hosted tier look for work */
    private void afterWrite(boolean tailFull) {
        if (hosted) maintain();
        else if (tailFull && wake.availablePermits() == 0) wake.release();
    }

    public int segmentCount() {
        return view.segs.length;
    }

    /** vectors in the tails (active plus frozen): what a SEALED_ONLY search does not see */
    public int pendingTail() {
        View v = view;
        return v.active.size() + (v.frozen != null ? v.frozen.size() : 0);
    }

    /** test hooks: run on the sealing thread after the segment is built and before it is published, and right after the swap */
    public void setSealHooks(Runnable beforePublish, Runnable afterPublish) {
        hookBeforePublish = beforePublish;
        hookAfterPublish = afterPublish;
    }

    /**
     * test hook: runs on a thread of a background merge build each time that thread is about to look whether to seal the tail beside the merge
     * (between its inserts, in its rate-limit pauses, and before the merged graph is sealed)
     */
    void setSpillHook(SpillHook hook) {
        spillHook = hook;
    }

    /** for tests: per segment, oldest first, whether its fp32 vectors are read from a mapped file */
    boolean[] segmentsMapped() {
        Segment[] segs = view.segs;
        boolean[] r = new boolean[segs.length];
        for (int i = 0; i < r.length; i++) r[i] = segs[i].g.vectors instanceof SealedVectors.Mapped;
        return r;
    }

    /** for tests: the rows of the segments that were sealed beside a merge (or merged beside one), oldest first */
    int[] sealedBesideSizes() {
        List<Integer> r = new ArrayList<>();
        for (Segment s : view.segs) if (s.sealedBeside) r.add(s.n - s.dead);
        return r.stream().mapToInt(Integer::intValue).toArray();
    }

    void setMergeHook(Runnable atEachLook) {
        hookInMerge = atEachLook;
    }

    /** test hook: runs inside {@link #apply}, under the write lock, after the adds of a batch and before its deletes */
    void setBatchHook(Runnable betweenAddsAndDeletes) {
        hookInBatch = betweenAddsAndDeletes;
    }

    // ---- writes ----

    /** under mu: whether a segment of the view holds a visible copy of id */
    private static boolean visibleInSegments(View v, long id) {
        for (Segment s : v.segs) {
            int row = s.rowOf(id);
            if (row >= 0 && !s.isHidden(row)) return true;
        }
        return false;
    }

    /** under mu: hides every visible copy of id in the segments of the view, at the version {@code ver}; true when there was one */
    private static boolean hideInSegments(View v, long id, long ver) {
        boolean was = false;
        for (Segment s : v.segs) {
            int row = s.rowOf(id);
            if (row >= 0 && !s.isHidden(row)) {
                s.hide(row, ver);
                was = true;
            }
        }
        return was;
    }

    private static int hiddenRows(Segment[] segs) {
        int d = 0;
        for (Segment s : segs) d += s.dead;
        return d;
    }

    @Override
    public void add(long id, float[] v) {
        if (v.length != dim) throw new IllegalArgumentException("dim " + v.length + " != " + dim);
        float[] copy = v.clone();
        awaitBackpressure();
        boolean wakeUp;
        mu.lock();
        try {
            checkOpen();
            wakeUp = addLocked(view, id, copy);
            publish();
            if (capture != null) capture.add(new Change(new long[] { id }, new float[][] { copy }, new long[0]));
        } finally {
            mu.unlock();
        }
        afterWrite(wakeUp);
    }

    /**
     * under mu: the one place the current view is replaced. The new view holds every write up to the version counter, so the caller has
     * finished the writes that took those versions.
     */
    private void publish(Segment[] segs, Tail frozen, Tail active) {
        View v = new View(segs, frozen, active, counter);
        view = v;
        reportHeld(v);
    }

    /** under mu: tells {@link HeapShare} what this tier holds, when its segments are others or its tail has grown or shrunk by a step */
    private void reportHeld(View v) {
        if (closed) return;
        boolean changed = v.segs != sharedSegs;
        if (changed) {
            long b = 0;
            for (Segment s : v.segs) b += s.bytes();
            sharedSegs = v.segs;
            sharedSegBytes = b;
        }
        long held = sharedSegBytes + (v.activeRows + (long) v.frozenRows) * (8L * dim + 128L);
        if (changed || Math.abs(held - share.bytes()) >= SHARE_STEP) share.report(held);
    }

    /** under mu: lets the searches that start from now on see the writes since the last view, all of them at once */
    private void publish() {
        View v = view;
        publish(v.segs, v.frozen, v.active);
    }

    /**
     * under mu: the body of add (copy is the tier's own copy of the vector) on the parts of {@code vw}; no search sees it before the
     * caller publishes. True when the active tail has reached tailLimit.
     */
    private boolean addLocked(View vw, long id, float[] copy) {
        long ver = ++counter;
        addsCount++;
        boolean inActive = vw.active.contains(id);
        boolean inFrozen = vw.frozen != null && vw.frozen.contains(id);
        vw.active.put(id, copy, ver); // 1. the new version of the id, in a new slot of the active tail
        boolean inSegment = hideInSegments(vw, id, ver); // 2. an add hides every older copy in the segments
        if (inFrozen) vw.frozen.hide(id, ver); // 3. the old frozen copy goes
        if (!(inActive || inFrozen || inSegment)) live.incrementAndGet();
        return vw.active.size() >= effectiveTailLimit();
    }

    @Override
    public boolean delete(long id) {
        boolean was;
        mu.lock();
        try {
            checkOpen();
            was = deleteLocked(view, id);
            if (was) publish();
            if (capture != null) capture.add(new Change(new long[0], new float[0][], new long[] { id }));
        } finally {
            mu.unlock();
        }
        afterWrite(false);
        return was;
    }

    /** under mu: the body of delete on the parts of {@code vw}; no search sees it before the caller publishes. True when the id was live. */
    private boolean deleteLocked(View vw, long id) {
        boolean inActive = vw.active.contains(id);
        boolean inFrozen = vw.frozen != null && vw.frozen.contains(id);
        if (!(inActive || inFrozen || visibleInSegments(vw, id))) return false;
        long ver = ++counter;
        if (inActive) vw.active.remove(id, ver);
        if (inFrozen) vw.frozen.hide(id, ver);
        hideInSegments(vw, id, ver); // a delete hides every copy in the segments
        live.decrementAndGet();
        return true;
    }

    /**
     * Applies the changes of one committed transaction so that a search sees all of them or none of them: the adds first (in list order), then the deletes.
     * After the call returns, a search that starts later sees the adds and not the deletes. Applying the same batch again changes nothing visible, because an
     * add of a held id replaces it with the same vector and a delete of an absent id changes nothing (the host guarantees that an id denotes one vector).
     *
     * <p>The call takes the write lock once for the whole batch. It never waits for the worker (a seal or a merge that is running), and it does not look at
     * the hard tail limit: a batch may take the tail above it, and the host asks {@link #awaitCapacity} before the call when it wants back pressure. A vector
     * of a wrong dimension throws {@link IllegalArgumentException} before anything is applied.
     *
     * <p>How it is atomic. Every change takes a version, and nothing that a search reads shows a change before it is published: new rows
     * lie beyond the slot counts of the view that the search holds, and new marks are above its version. The call publishes one view after
     * all of its changes, with one volatile write. A search that read an older view answers without the batch, and one that reads the new
     * view sees all of it. So a batch never delays a search, and a search never scans again, however fast the batches follow each other.
     * {@link #add} and {@link #delete} publish the same way, one write at a time.
     */
    public void apply(Batch batch) {
        int na = batch.adds().size();
        float[][] copies = new float[na][];
        for (int i = 0; i < na; i++) {
            float[] v = batch.adds().get(i).v();
            if (v.length != dim) throw new IllegalArgumentException("dim " + v.length + " != " + dim);
            copies[i] = v.clone();
        }
        boolean wakeUp;
        mu.lock();
        try {
            checkOpen();
            View vw = view;
            try {
                for (int i = 0; i < na; i++) addLocked(vw, batch.adds().get(i).id(), copies[i]);
                Runnable between = hookInBatch;
                if (between != null) between.run();
                for (long id : batch.deletes()) deleteLocked(vw, id);
                if (capture != null) {
                    long[] addIds = new long[na];
                    for (int i = 0; i < na; i++) addIds[i] = batch.adds().get(i).id();
                    long[] delIds = new long[batch.deletes().size()];
                    for (int i = 0; i < delIds.length; i++) delIds[i] = batch.deletes().get(i);
                    capture.add(new Change(addIds, copies, delIds));
                }
            } finally {
                publish(); // one write after every change of the batch: from here on a search sees all of it
            }
            wakeUp = view.active.size() >= effectiveTailLimit();
        } finally {
            mu.unlock();
        }
        afterWrite(wakeUp);
    }

    /**
     * Back pressure as a pre-check for {@link #apply}. When the active tail holds {@code hardTailFactor * max(tailLimit, smallLimit)} vectors or more, waits
     * (it wakes the worker and parks) until the tail has room, and returns {@code false} when the deadline passes first, when the tier is closed, or when the
     * worker is dead. Returns {@code true} at once when there is room. The deadline is on the {@link System#nanoTime()} clock. A call that is waiting returns
     * {@code true} as soon as a seal or a delete makes room. A host whose executor runs tasks on the calling thread makes the room on this thread (nobody
     * else does): no step starts after the deadline, but a step that started finishes, so the call can return later than the deadline by that step. {@link #apply} never calls it; {@link #add} calls it with a deadline 10 s away and adds anyway.
     */
    public boolean awaitCapacity(long deadlineNanos) {
        while (view.active.size() >= hardTail()) {
            if (closed || (!hosted && !worker.isAlive()) || deadlineNanos - System.nanoTime() <= 0L) return false;
            count(backpressure, C_BACKPRESSURE, 1);
            Long outer = INLINE_UNTIL.get();
            INLINE_UNTIL.set(deadlineNanos); // a host may run the seal on this thread, and then nobody else makes the room: no step starts after the deadline
            try {
                afterWrite(true);
            } finally {
                if (outer == null) INLINE_UNTIL.remove();
                else INLINE_UNTIL.set(outer);
            }
            LockSupport.parkNanos(200_000L);
        }
        return true;
    }

    private void awaitBackpressure() {
        awaitCapacity(System.nanoTime() + 10_000_000_000L);
    }

    // ---- search ----

    @Override
    public Hit[] search(float[] q, int k, LongPredicate allow) {
        return search(q, k, allow, Freshness.FRESH).hits();
    }

    /**
     * {@link #search(float[], int, LongPredicate)} that stops when {@code context} says so.
     *
     * @param q the query vector
     * @param k the most hits to return
     * @param allow the ids that may be returned, or null for no filter
     * @param context polled during the search (see {@link SearchContext}), or null for none
     * @return the hits, best first
     * @throws SearchCancelledException when the context expired before the search was done
     */
    public Hit[] search(float[] q, int k, LongPredicate allow, SearchContext context) {
        return search(q, k, allow, Freshness.FRESH, context).hits();
    }

    public SearchResult search(float[] q, int k, LongPredicate allow, Freshness freshness) {
        Config c = cfg;
        return searchImpl(q, k, allow, freshness, c.graph().efSearch(), c.compactEfSearch(), null);
    }

    /**
     * {@link #search(float[], int, LongPredicate, Freshness)} that stops when {@code context} says so.
     *
     * @param q the query vector
     * @param k the most hits to return
     * @param allow the ids that may be returned, or null for no filter
     * @param freshness whether the tails are searched
     * @param context polled during the search (see {@link SearchContext}), or null for none
     * @return the hits with their meta data
     * @throws SearchCancelledException when the context expired before the search was done
     */
    public SearchResult search(float[] q, int k, LongPredicate allow, Freshness freshness, SearchContext context) {
        Config c = cfg;
        return searchImpl(q, k, allow, freshness, c.graph().efSearch(), c.compactEfSearch(), context);
    }

    /** FRESH search with an explicit beam width for the segments (the harness sweeps ef through this overload) */
    public Hit[] search(float[] q, int k, LongPredicate allow, int ef) {
        return searchImpl(q, k, allow, Freshness.FRESH, ef, ef, null).hits();
    }

    /**
     * {@link #search(float[], int, LongPredicate, int)} that stops when {@code context} says so.
     *
     * @param q the query vector
     * @param k the most hits to return
     * @param allow the ids that may be returned, or null for no filter
     * @param ef the beam width of a segment search
     * @param context polled during the search (see {@link SearchContext}), or null for none
     * @return the hits, best first
     * @throws SearchCancelledException when the context expired before the search was done
     */
    public Hit[] search(float[] q, int k, LongPredicate allow, int ef, SearchContext context) {
        return searchImpl(q, k, allow, Freshness.FRESH, ef, ef, context).hits();
    }

    private SearchResult searchImpl(float[] q, int k, LongPredicate allow, Freshness freshness, int efSearch, int efCompact, SearchContext context) {
        checkOpen();
        if (q.length != dim) throw new IllegalArgumentException("dim " + q.length + " != " + dim);
        if (k <= 0) return new SearchResult(NONE, true, 0, 0);
        Poll poll = context == null ? null : new Poll(context);
        if (poll != null) poll.now();
        View vw = view; // the version that this search answers from, whatever is written while it scans
        try {
            return searchView(vw, q, k, allow, freshness, efSearch, efCompact, poll);
        } catch (SearchCancelledException stopped) {
            // a context that throws an exception of its own gets it back unchanged: only the one of the poll can carry hits
            if (poll != null && stopped == poll.thrown && context.partialWanted()) stopped.keep(mergeTopK(poll.lists, poll.done, k));
            throw stopped;
        }
    }

    private SearchResult searchView(View vw, float[] q, int k, LongPredicate allow, Freshness freshness, int efSearch, int efCompact, Poll poll) {
        Segment[] segs = vw.segs;
        Hit[][] lists = new Hit[2 + segs.length][];
        int li = 0;
        int tailScanned = 0;
        if (poll != null) {
            // what a stop leaves behind for a partial result: a list is counted only when its source was read to the end
            poll.lists = lists;
            poll.done = 0;
        }
        if (freshness == Freshness.FRESH) {
            // a tail that was empty at this version costs nothing: no scan, no list, no merge work
            if (vw.activeRows > 0) {
                if (poll != null) poll.now();
                tailScanned += vw.activeRows;
                Hit[] h = vw.active.flat.searchAt(q, k, allow, poll, vw.activeSlots, vw.activeRows, vw.at);
                if (h.length > 0) lists[li++] = h;
                if (poll != null) poll.done = li;
            }
            if (vw.frozenRows > 0) {
                if (poll != null) poll.now();
                tailScanned += vw.frozenRows;
                Hit[] h = vw.frozen.flat.searchAt(q, k, allow, poll, vw.frozenSlots, vw.frozenRows, vw.at);
                if (h.length > 0) lists[li++] = h;
                if (poll != null) poll.done = li;
            }
        }
        int searched = 0;
        double scanBelow = filterScanBelow;
        int ef = Math.max(k, efSearch);
        int efC = Math.max(k, efCompact); // the beam of a segment that walks on codes, and the fp32 rows that the tier rescores for them
        boolean small = FilterPlan.smallByHint(allow, ef);
        long sizeSum = 0; // splitBeam only: rows of the segments that will be searched; 0 (the default) keeps the full beam ef in every segment
        if (cfg.splitBeam() && segs.length > 1) {
            for (Segment t : segs) if (t.n > 0 && !t.goneAt(vw.at)) sizeSum += t.n;
        }
        // issue #326: the segments that walk on SQ8 codes hand over their candidates by code distance, and the tier rescores the best ef of all of
        // them in fp32, once, instead of every segment rescoring its own ef. A list slot is kept for such a segment so that the order of the lists
        // (newest first) does not change.
        SealedGraph.Found[] pending = null;
        int[] pendingSlot = null;
        int np = 0,
            reads = 0;
        boolean codesScanned = false;
        // issue #321, option A: a hosted tier without a context runs the exact scans that the plans of its segments chose together, as tasks of the
        // host's executor, and the calling thread takes scans too. The walks and the plans stay on the calling thread, in the order below, and every
        // scan fills the list slot (and the place among the candidates to rescore) that the same scan would have filled on the calling thread, so the
        // answer is the one of a search that scans the segments one after the other. A context makes the search sequential: its poll is one thread's.
        final boolean later = hosted && poll == null && segs.length > 1;
        ScanJob[] jobs = null;
        int nj = 0;
        for (int i = segs.length - 1; i >= 0; i--) {
            // newest segment first
            Segment s = segs[i];
            if (s.n == 0 || s.goneAt(vw.at)) continue;
            IntPredicate rows = s.rowsAt(vw.at);
            int efS = sizeSum > 0 ? Math.max(k, (int) ((ef * (long) s.n + sizeSum - 1) / sizeSum)) : ef; // ceil(ef * rows(s) / sizeSum), at least k
            if (poll != null) poll.now();
            if (SHARED_RESCORE && s.g.walksOnCodes()) {
                // issue #321: a segment that walks on codes walks with the whole ef, whatever splitBeam says. The fp32 rows read are the best ef of all the
                // segments (above), whatever the beams are, so a split beam saves only code distances, and costs recall: at 1,536 dimensions and 1,000,000
                // rows in 6 segments, ef 20 in each segment gave recall 0.92 where ef 100 in each gives 0.98 or more
                SealedGraph.Found f = small
                    ? later
                        ? SealedGraph.Found.pending(s.g)
                        : s.g.scanFound(q, k, allow, rows, poll)
                    : later
                      ? s.g.searchFoundLater(q, k, allow, rows, efC, scanBelow, true)
                      : s.g.searchFound(q, k, allow, rows, efC, scanBelow, poll);
                if (!(small && f.scanPending)) reads += (int) s.g.lastFp32Rows(); // a scan that is still to run counts its own rows; a walk before it counts here
                codesScanned |= small && SealedGraph.SCAN_ON_CODES;
                if (f.scanPending) {
                    if (jobs == null) jobs = new ScanJob[segs.length];
                    if (pending == null) {
                        pending = new SealedGraph.Found[segs.length];
                        pendingSlot = new int[segs.length];
                    }
                    jobs[nj++] = new ScanJob(s, rows, true, li, np);
                    pending[np] = f;
                    pendingSlot[np++] = li;
                    lists[li++] = NONE;
                } else if (f.exact != null) {
                    if (f.exact.length > 0) lists[li++] = f.exact;
                } else {
                    if (pending == null) {
                        pending = new SealedGraph.Found[segs.length];
                        pendingSlot = new int[segs.length];
                    }
                    pending[np] = f;
                    pendingSlot[np++] = li;
                    lists[li++] = NONE;
                }
            } else if (later) {
                SealedGraph.Found f = small ? SealedGraph.Found.pending(s.g) : s.g.searchFoundLater(q, k, allow, rows, efS, scanBelow, false);
                if (!small) reads += (int) s.g.lastFp32Rows();
                if (f.scanPending) {
                    if (jobs == null) jobs = new ScanJob[segs.length];
                    jobs[nj++] = new ScanJob(s, rows, false, li, -1);
                    lists[li++] = NONE;
                } else {
                    if (f.exact.length > 0) lists[li++] = f.exact;
                }
            } else {
                Hit[] h = small ? s.g.scan(q, k, allow, rows, poll) : s.g.search(q, k, allow, rows, efS, scanBelow, poll);
                reads += (int) s.g.lastFp32Rows();
                codesScanned |= small && SealedGraph.SCAN_ON_CODES && s.g.walksOnCodes() && h.length > 0;
                if (h.length > 0) lists[li++] = h;
            }
            if (poll != null) poll.done = li;
            searched++;
        }
        if (nj > 0) {
            runScans(jobs, nj, q, k, allow);
            boolean dropped = false;
            for (int j = 0; j < nj; j++) {
                ScanJob job = jobs[j];
                reads += (int) job.fp32;
                if (job.shared) {
                    if (job.result.exact != null) {
                        // the scan answered in fp32 (a graph without codes), so nothing is left to rescore for it
                        lists[job.slot] = job.result.exact.length > 0 ? job.result.exact : null;
                        pending[job.pend] = null;
                    } else pending[job.pend] = job.result;
                } else {
                    codesScanned |= small && SealedGraph.SCAN_ON_CODES && job.seg.g.walksOnCodes() && job.hits.length > 0;
                    lists[job.slot] = job.hits.length > 0 ? job.hits : null;
                }
                dropped |= lists[job.slot] == null;
            }
            // the slots of scans that found nothing are taken out, and the candidates of the others stay in the order of the segments
            if (dropped) {
                int w = 0;
                int[] moved = new int[li];
                for (int r = 0; r < li; r++) {
                    moved[r] = w;
                    if (lists[r] != null) lists[w++] = lists[r];
                }
                for (int r = w; r < li; r++) lists[r] = null;
                li = w;
                for (int j = 0; j < np; j++) if (pending[j] != null) pendingSlot[j] = moved[pendingSlot[j]];
            }
            int w = 0;
            for (int j = 0; j < np; j++) {
                if (pending[j] == null) continue;
                pending[w] = pending[j];
                pendingSlot[w++] = pendingSlot[j];
            }
            np = w;
        }
        if (np > 0) {
            int total = 0;
            for (int j = 0; j < np; j++) total += pending[j].rows.length;
            int keep = Math.min(total, efC);
            long[] keys = new long[total];
            int c = 0;
            for (int j = 0; j < np; j++) {
                float[] d = pending[j].d;
                for (int x = 0; x < d.length; x++) {
                    int b = Float.floatToIntBits(d[x]);
                    b ^= (b >> 31) & 0x7fffffff; // an order of the bits that follows the order of the floats
                    keys[c++] = ((long) b << 32) | ((((long) j << 20) | x) & 0xffffffffL);
                }
            }
            Arrays.sort(keys);
            int[][] pick = new int[np][];
            int[] cnt = new int[np];
            for (int j = 0; j < np; j++) pick[j] = new int[pending[j].rows.length];
            for (int x = 0; x < keep; x++) {
                int code = (int) keys[x];
                int j = code >>> 20,
                    at = code & 0xfffff;
                pick[j][cnt[j]++] = pending[j].rows[at];
            }
            for (int j = 0; j < np; j++) {
                if (cnt[j] == 0) continue;
                Hit[] h = pending[j].g.rescore(q, pick[j], cnt[j], poll);
                reads += (int) pending[j].g.lastFp32Rows();
                lists[pendingSlot[j]] = h;
            }
        }
        fp32Rows.add(reads);
        boolean exact = (searched == 0 || small) && !codesScanned && (cfg.tailQuant() == Quant.NONE || (long) FLAT_RERANK * k >= tailScanned);
        return new SearchResult(mergeTopK(lists, li, k), exact, tailScanned, searched);
    }

    /** one exact scan of a segment that a search has left for {@link #runScans}; the result fields are written by the thread that runs it */
    private static final class ScanJob {

        final Segment seg;
        final IntPredicate rows;
        final boolean shared;
        final int slot, pend;
        SealedGraph.Found result;
        Hit[] hits;
        long fp32;

        ScanJob(Segment seg, IntPredicate rows, boolean shared, int slot, int pend) {
            this.seg = seg;
            this.rows = rows;
            this.shared = shared;
            this.slot = slot;
            this.pend = pend;
        }

        void run(float[] q, int k, LongPredicate allow) {
            if (shared) result = seg.g.scanFound(q, k, allow, rows, null);
            else hits = seg.g.scan(q, k, allow, rows, null);
            fp32 = seg.g.lastFp32Rows();
        }
    }

    /**
     * Runs the scans of one search (issue #321, option A). The largest segments are claimed first. The calling thread claims scans too, and a task of
     * the host's executor claims one after the other; the caller waits only for scans that a task has claimed, so an executor with one thread, or
     * with no free thread, gives the sequential search. The answer of a scan does not depend on the thread that runs it.
     */
    private void runScans(ScanJob[] jobs, int nj, float[] q, int k, LongPredicate allow) {
        if (nj == 1) {
            jobs[0].run(q, k, allow);
            return;
        }
        searchesWithParallelScan.increment();
        final ScanJob[] order = Arrays.copyOf(jobs, nj);
        Arrays.sort(order, (a, b) -> Integer.compare(b.seg.n, a.seg.n));
        final AtomicInteger next = new AtomicInteger();
        final CountDownLatch done = new CountDownLatch(nj);
        final AtomicReference<Throwable> err = new AtomicReference<>();
        final Thread caller = Thread.currentThread();
        Runnable claim = () -> {
            for (int j = next.getAndIncrement(); j < nj; j = next.getAndIncrement()) {
                try {
                    if (err.get() == null) order[j].run(q, k, allow);
                    if (Thread.currentThread() != caller) scanJobsOnHelpers.increment();
                } catch (Throwable e) {
                    err.compareAndSet(null, e);
                } finally {
                    done.countDown();
                }
            }
        };
        for (int t = 1; t < nj; t++) {
            try {
                env.executor().execute(claim);
            } catch (RuntimeException refused) {
                break; // the calling thread claims what no helper takes
            }
        }
        claim.run();
        boolean interrupted = false;
        while (true) {
            try {
                done.await();
                break;
            } catch (InterruptedException e) {
                interrupted = true; // the scans in other threads read this search's arguments: wait for them
            }
        }
        if (interrupted) Thread.currentThread().interrupt();
        Throwable t = err.get();
        if (t instanceof RuntimeException e) throw e;
        if (t instanceof Error e) throw e;
        if (t != null) throw new IllegalStateException(t);
    }

    private static final Comparator<Hit> BEST_FIRST = (a, b) -> {
        int c = Float.compare(b.score(), a.score());
        return c != 0 ? c : Long.compare(a.id(), b.id());
    };

    /** lists are in newest-source-first order, each sorted best first; the first copy of an id wins; result best first, at most k */
    private static Hit[] mergeTopK(Hit[][] lists, int nl, int k) {
        int total = 0;
        for (int i = 0; i < nl; i++) total += lists[i].length;
        if (total == 0 || nl == 0) return NONE;
        if (nl == 1) return lists[0].length <= k ? lists[0] : Arrays.copyOf(lists[0], k);
        int cap = 8;
        while (cap < total * 2) cap <<= 1;
        int mask = cap - 1;
        long[] keys = new long[cap];
        boolean[] used = new boolean[cap];
        Hit[] out = new Hit[total];
        int n = 0;
        for (int i = 0; i < nl; i++) {
            for (Hit h : lists[i]) {
                int slot = (int) ((h.id() * 0x9E3779B97F4A7C15L) >>> 40) & mask;
                boolean dup = false;
                while (used[slot]) {
                    if (keys[slot] == h.id()) {
                        dup = true;
                        break;
                    }
                    slot = (slot + 1) & mask;
                }
                if (dup) continue;
                used[slot] = true;
                keys[slot] = h.id();
                out[n++] = h;
            }
        }
        Arrays.sort(out, 0, n, BEST_FIRST);
        return Arrays.copyOf(out, Math.min(k, n));
    }

    // ---- worker: seal and merge, one at a time ----

    private void workerLoop() {
        while (!closed) {
            try {
                wake.tryAcquire(50, TimeUnit.MILLISECONDS);
                wake.drainPermits();
                while (!closed) {
                    boolean did = false;
                    work.lock();
                    try {
                        if (closed) break;
                        did = runOne();
                    } finally {
                        work.unlock();
                    }
                    if (!did) break;
                }
            } catch (InterruptedException e) {
                return;
            } catch (Throwable t) {
                if (closed) return;
                lastError = t;
                count(failures, C_FAILURES, 1);
                LockSupport.parkNanos(200_000_000L); // do not spin on a failing task
            }
        }
    }

    private boolean sealDue() {
        View vw = view;
        if (vw.frozen != null) return true; // a failed seal is retried
        int n = vw.active.size();
        if (n == 0 || live.get() < cfg.smallLimit()) return false;
        if (n >= effectiveTailLimit()) return true;
        long age = cfg.tailAgeMs();
        return age > 0 && System.nanoTime() - vw.active.firstNs > age * 1_000_000L;
    }

    /**
     * the segments one merge would consume, or null when none is due; force: every segment that has hidden rows or fewer rows than the limit,
     * or null when their merge would neither drop a row nor leave fewer segments. cap is the size limit ({@link #segmentRowCap}). The live
     * rows that a background merge takes fit in one segment, except for a lone segment above the limit that the dead rule takes ("Segment
     * size" in the description of the class)
     */
    private List<Segment> pickMerge(Segment[] segs, boolean force, int cap) {
        int ns = segs.length;
        if (ns == 0) return null;
        if (force) {
            List<Segment> rest = new ArrayList<>(ns);
            long rows = 0;
            boolean drops = false;
            for (Segment s : segs) {
                if (s.dead == 0 && s.n >= cap) continue; // nothing to drop, and no room for more rows
                rest.add(s);
                drops |= s.dead > 0;
                rows += s.n - s.dead;
            }
            return drops || (rows + cap - 1) / cap < rest.size() ? rest : null;
        }
        long liveRows = 0;
        for (Segment s : segs) liveRows += s.n - s.dead;
        boolean fits = liveRows <= cap; // every segment together fits in one: the size limit changes no rule
        // the size-ratio trigger; mergeTriggerRatio 0 (the default) skips this block, and cand below is segs itself, so the count rule sees every segment
        if (fits && cfg.mergeTriggerRatio() > 0.0 && ns >= 2) {
            int big = largestIndex(segs);
            long bigLive = segs[big].n - segs[big].dead,
                smallLive = 0;
            for (int i = 0; i < ns; i++) if (i != big) smallLive += segs[i].n - segs[i].dead;
            if ((double) smallLive > cfg.mergeTriggerRatio() * (double) bigLive) return new ArrayList<>(Arrays.asList(segs));
        }
        // the count rule; when not everything fits in one segment, a segment that is more than half full neither counts nor is taken
        Segment[] cand = fits ? countCandidates(segs) : atMostHalfFull(segs, cap);
        int count = fits ? ns : cand.length;
        if (count > cfg.maxSegments()) {
            Segment[] byLive = cand.clone();
            Arrays.sort(byLive, (a, b) -> Integer.compare(a.n - a.dead, b.n - b.dead));
            int k = Math.max(2, Math.max(count - cfg.maxSegments() + 1, Math.min(cfg.mergeFan(), cand.length)));
            k = Math.min(k, cand.length);
            List<Segment> smallest = Arrays.asList(byLive).subList(0, k);
            return new ArrayList<>(smallest.subList(0, fitting(smallest, cap))); // two segments that are at most half full always fit
        }
        Segment best = null;
        double bestFrac = 0;
        for (Segment s : segs) {
            if (s.n > 0 && s.dead > 0) {
                double f = (double) s.dead / s.n;
                if (f >= cfg.deadFraction() && f > bestFrac) {
                    bestFrac = f;
                    best = s;
                }
            }
        }
        if (best != null) {
            List<Segment> one = new ArrayList<>();
            one.add(best);
            return one;
        }
        // the fold: when no rule above picks anything, the segments that were sealed beside a merge (see SealBeside) are merged into one. A
        // merged segment carries no such mark, so the fold builds a row once more at most.
        List<Segment> fold = new ArrayList<>();
        for (Segment s : fits ? countCandidates(segs) : segs) if (s.sealedBeside) fold.add(s);
        if (!fits) {
            // the smallest of them that fit in one segment
            fold.sort((a, b) -> Integer.compare(a.n - a.dead, b.n - b.dead));
            fold = new ArrayList<>(fold.subList(0, fitting(fold, cap)));
        }
        return fold.size() >= 2 ? fold : null;
    }

    /** the segments whose live rows are at most half of the size limit, in their order */
    private static Segment[] atMostHalfFull(Segment[] segs, int cap) {
        List<Segment> r = new ArrayList<>(segs.length);
        for (Segment s : segs) if (s.n - s.dead <= cap / 2) r.add(s);
        return r.toArray(new Segment[0]);
    }

    /** how many of these segments, from the first one on, have live rows that fit in one segment together */
    private static int fitting(List<Segment> segs, int cap) {
        long rows = 0;
        int i = 0;
        for (; i < segs.size(); i++) {
            rows += segs.get(i).n - segs.get(i).dead;
            if (rows > cap) break;
        }
        return i;
    }

    /**
     * the segments that the count rule and the fold may take: all of them, but under the size-ratio trigger with maxSegments of 2 or more not
     * the largest, which only that trigger rewrites (the dead rule aside)
     */
    private Segment[] countCandidates(Segment[] segs) {
        if (cfg.mergeTriggerRatio() <= 0.0 || cfg.maxSegments() < 2 || segs.length < 2) return segs;
        int big = largestIndex(segs);
        Segment[] cand = new Segment[segs.length - 1];
        for (int i = 0, j = 0; i < segs.length; i++) if (i != big) cand[j++] = segs[i];
        return cand;
    }

    /** index of the segment with the most live rows (n - dead); ties go to the oldest (lowest index) */
    private static int largestIndex(Segment[] segs) {
        int best = 0;
        for (int i = 1; i < segs.length; i++) if (segs[i].n - segs[i].dead > segs[best].n - segs[best].dead) best = i;
        return best;
    }

    /**
     * under the work lock: a seal when there is something to seal and the host permits the build; ignoreSmall is the call of {@link #sealNow},
     * besideMerge the seal that a thread of a running merge does (see {@link SealBeside}, whose turn the caller holds)
     */
    private boolean doSeal(boolean ignoreSmall, boolean besideMerge) {
        View v = view;
        Tail tail = v.frozen != null ? v.frozen : v.active;
        if (v.frozen == null && (tail.size() == 0 || (!ignoreSmall && live.get() < cfg.smallLimit()))) return false;
        Layout how = layout();
        HostEnv.Permit granted = permit(HostEnv.BuildKind.SEAL, tail.size(), how);
        if (granted == null) {
            if (ignoreSmall) throw new BuildRefusedException("the host refused the build of a seal");
            return false;
        }
        try (granted) {
            return built(HostEnv.BuildKind.SEAL, seal(ignoreSmall, besideMerge, how));
        }
    }

    private boolean seal(boolean ignoreSmall, boolean besideMerge, Layout how) {
        long t0 = System.nanoTime();
        if (!besideMerge) activity = 1; // beside a merge the activity stays that of the merge
        try {
            Tail frozen;
            long[] ids;
            FlatIndex.Rows rows;
            int n;
            mu.lock();
            try {
                View v = view;
                if (v.frozen == null) {
                    if (v.active.size() == 0) return false;
                    if (!ignoreSmall && live.get() < cfg.smallLimit()) return false;
                    publish(v.segs, v.active, new Tail(dim, metric, cfg.tailQuant()));
                    frozen = v.active;
                } else {
                    frozen = v.frozen;
                }
                n = frozen.size();
                rows = frozen.flat.rows(); // the rows as they are now, read back from the slots; the vectors are copied one at a time by the build
                if (rows.size() != n) throw new IllegalStateException("frozen tail changed under the lock");
                ids = rows.ids;
            } finally {
                mu.unlock();
            }
            if (n == 0) {
                mu.lock();
                try {
                    View v = view;
                    publish(v.segs, null, v.active);
                } finally {
                    mu.unlock();
                }
                return true;
            }
            final int[] ord = orderByVersion(rows.vers, n);
            final long[] vers = permute(rows.vers, ord);
            ids = permute(ids, ord);
            // beside a merge the seal runs on the thread that the merge lends it, and takes no other. A tail that holds more rows than a
            // segment may becomes several segments, which one swap publishes
            List<Segment> sealedSegs = buildSegments(
                ids,
                vers,
                n,
                segmentRowCap(how, 0L),
                how,
                j -> rows.vector(ord[j]),
                false,
                false,
                besideMerge ? 1 : cfg.buildThreads(),
                null
            );
            boolean swapped = false;
            try {
                for (Segment seg : sealedSegs) seg.sealedBeside = besideMerge;
                Runnable before = hookBeforePublish;
                if (before != null) before.run();
                mu.lock();
                try {
                    View v = view;
                    for (Segment seg : sealedSegs) {
                        for (Mark m : frozen.late) seg.hideOlder(m.id(), m.ver()); // the rows that were hidden while the build ran
                    }
                    Segment[] ns = Arrays.copyOf(v.segs, v.segs.length + sealedSegs.size());
                    for (int i = 0; i < sealedSegs.size(); i++) ns[v.segs.length + i] = sealedSegs.get(i);
                    publish(ns, null, v.active); // the atomic swap
                    swapped = true;
                } finally {
                    mu.unlock();
                }
            } finally {
                if (!swapped) discardFiles(sealedSegs);
            }
            Runnable after = hookAfterPublish;
            if (after != null) after.run();
            sealFailStreak = 0;
            count(seals, C_SEALS, 1);
            count(sealedVectors, C_SEALED, n);
            final long sealEnd = System.nanoTime();
            final long sealDt = sealEnd - t0;
            logTask(1, t0, sealEnd, n);
            sealNanos.addAndGet(sealDt);
            maxSealNanos.accumulateAndGet(sealDt, Math::max);
            return true;
        } finally {
            if (!besideMerge) activity = 0;
        }
    }

    /**
     * under the work lock: a merge when one is due and the host permits the build. A background merge also waits while the bytes held plus the
     * estimate are above the memory budget; force is the call of {@link #mergeNow}.
     */
    private boolean doMerge(boolean force) {
        Layout how = layout();
        List<Segment> due = pickMerge(view.segs, force, segmentRowCap(how, 0L));
        if (due == null || due.isEmpty()) return false;
        long rows = 0;
        for (Segment s : due) rows += s.n;
        if (budgeted()) {
            View v = view;
            long tail = v.active.size() + (v.frozen == null ? 0 : v.frozen.size());
            long needed = smallestBytes(rowsOf(v) - tail, tail, rows),
                room = memoryRoom();
            if (needed > room) {
                BuildRefusedException refused = tooSmall("a merge of " + rows + " rows", needed, room);
                if (force) throw refused;
                lastError = refused;
                count(deferrals, C_DEFERRED, 1);
                retryLater(HostEnv.BuildKind.MERGE);
                return false;
            }
        }
        if (!force && hosted) {
            long budget = env.memoryBudgetBytes();
            if (budget != Long.MAX_VALUE && bytesHeld() + permitBytes(rows, how) > budget) {
                count(deferrals, C_DEFERRED, 1);
                retryLater(HostEnv.BuildKind.MERGE);
                return false;
            }
        }
        HostEnv.Permit granted = permit(HostEnv.BuildKind.MERGE, rows, how);
        if (granted == null) {
            if (force) throw new BuildRefusedException("the host refused the build of a merge");
            return false;
        }
        try (granted) {
            return built(HostEnv.BuildKind.MERGE, merge(force, how));
        }
    }

    private boolean merge(boolean force, Layout how) {
        return merge(force, how, null);
    }

    /**
     * a merge; {@code besidePick} is null for an ordinary one, which picks by the rules. A merge beside a merge (see {@link SealBeside#look})
     * takes the segments it is given, runs on the thread of the running merge (one build thread, no seals of its own beside it), keeps the
     * activity of the running merge, and marks its result as sealed beside, so that the fold takes it later.
     */
    private boolean merge(boolean force, Layout how, List<Segment> besidePick) {
        long t0 = System.nanoTime();
        View v0 = view;
        final boolean nested = besidePick != null;
        final int cap = segmentRowCap(how, 0L); // one limit for the pick and the build, so that what was picked to fit in one segment ends in one
        List<Segment> picked = nested ? besidePick : pickMerge(v0.segs, force, cap);
        if (picked == null || picked.isEmpty()) return false;
        final Segment largest = v0.segs[largestIndex(v0.segs)];
        final boolean intoLargest = picked.contains(largest); // this merge rewrites the largest segment
        if (!nested) activity = 2;
        try {
            int total = 0;
            for (Segment s : picked) total += s.g.n;
            final SealBeside beside = force || nested ? null : new SealBeside(total, how, picked); // a call of mergeNow builds and does nothing else
            long[] ids = new long[total];
            long[] vers = new long[total];
            Segment[] srcSeg = new Segment[total];
            int[] srcRow = new int[total];
            int m = 0;
            // how many rows each input had hidden when the reading began: those are seen below, the later ones are carried over at the swap
            final int[] seenDead = new int[picked.size()];
            long liveRows = 0; // an upper bound of the rows that the reading below takes: a hidden row stays hidden
            mu.lock();
            try {
                for (int i = 0; i < seenDead.length; i++) {
                    seenDead[i] = picked.get(i).dead;
                    liveRows += picked.get(i).n - seenDead[i];
                }
            } finally {
                mu.unlock();
            }
            // MergeMode.INSERT: the graph of the largest segment is copied and the rest inserted, unless too much of it is hidden, or the
            // result may not fit in one segment
            final boolean insert =
                !nested &&
                cfg.mergeMode() == MergeMode.INSERT &&
                intoLargest &&
                picked.size() > 1 &&
                largest.dead <= cfg.deadFraction() * largest.n &&
                liveRows <= cap &&
                sameGraph(largest.g.params, cfg.graph());
            final boolean[] kept = insert ? new boolean[largest.g.n] : null; // the rows of the copied graph that stay in it
            for (Segment s : picked) {
                for (int r = 0; r < s.g.n; r++) {
                    if (s.isHidden(r)) continue; // hidden copy: dropped here
                    long id = s.g.ids[r];
                    long ver = s.vers[s.indexOf(id)];
                    ids[m] = id;
                    vers[m] = ver;
                    srcSeg[m] = s;
                    srcRow[m] = r;
                    if (insert && s == largest) kept[r] = true;
                    m++;
                }
            }
            List<Segment> merged = List.of(); // empty when no row is left; several when the rows do not fit in one segment
            int built = m; // the rows that this merge put into a graph
            if (m > 0) {
                int[] ord = orderByVersion(Arrays.copyOf(vers, m), m);
                final Segment[] fss = new Segment[m];
                final int[] frr = new int[m];
                for (int i = 0; i < m; i++) {
                    fss[i] = srcSeg[ord[i]];
                    frr[i] = srcRow[ord[i]];
                }
                final long[] mi = permute(Arrays.copyOf(ids, m), ord);
                final long[] mv = permute(Arrays.copyOf(vers, m), ord);
                final VecSource rows = j -> fss[j].g.rawVector(frr[j]);
                try {
                    if (insert) {
                        GraphIndex gi = GraphIndex.fromSealed(
                            largest.g.as(largest.g.vectors, how.sq8()),
                            largest.g.params
                                .withOutsideDraws(cfg.graph().outsideDraws())
                                .withSq8(how.sq8())
                                .withFp16(cfg.graph().fp16())
                                .withSq8Only(cfg.graph().sq8Only())
                        );
                        for (int r = 0; r < kept.length; r++) {
                            if (!kept[r]) gi.delete(largest.g.ids[r]); // before the inserts: another input may hold the newer vector of the id
                        }
                        final long[] others = new long[m];
                        final int[] at = new int[m];
                        int no = 0;
                        for (int i = 0; i < m; i++) {
                            if (fss[i] != largest) {
                                others[no] = mi[i];
                                at[no++] = i;
                            }
                        }
                        insertAll(gi, others, no, j -> rows.vec(at[j]), true, true, cfg.buildThreads(), beside);
                        if (beside != null) beside.look(); // sealing the merged graph does not look at the tail
                        built = no;
                        SealedGraph sg = how.mapped() ? gi.sealView() : gi.seal(); // seal repairs the neighbor lists that pointed at deleted rows
                        gi = null; // the builder is not held while the file is written
                        merged = List.of(finish(sg, mi, mv, how));
                    } else {
                        merged = buildSegments(mi, mv, m, cap, how, rows, true, true, nested ? 1 : cfg.buildThreads(), beside);
                    }
                } finally {
                    if (beside != null) beside.end(); // no seal beside this merge runs or starts after this line
                }
            }
            boolean swapped = false;
            try {
                mu.lock();
                try {
                    View v = view;
                    List<Segment> keep = new ArrayList<>();
                    for (Segment s : v.segs) if (!picked.contains(s)) keep.add(s);
                    for (Segment s : merged) {
                        carryOver(picked, seenDead, s); // the rows that were hidden while the merge ran
                        s.sealedBeside = nested;
                        keep.add(s);
                    }
                    Segment[] ns = keep.toArray(new Segment[0]);
                    publish(ns, v.frozen, v.active); // the atomic swap
                    swapped = true;
                } finally {
                    mu.unlock();
                }
            } finally {
                if (!swapped) discardFiles(merged);
            }
            retire(picked);
            mergeFailStreak = 0;
            count(merges, C_MERGES, 1);
            count(mergedVectors, C_MERGED, built);
            if (intoLargest) {
                count(bigMerges, C_BIG, 1);
                count(bigMergedVectors, C_BIG_MERGED, built);
            }
            final long mergeEnd = System.nanoTime();
            final long mergeDt = mergeEnd - t0;
            logTask(2, t0, mergeEnd, built);
            mergeNanos.addAndGet(mergeDt);
            maxMergeNanos.accumulateAndGet(mergeDt, Math::max);
            return true;
        } finally {
            if (!nested) activity = 0;
        }
    }

    /** whether a graph that was built with {@code built} can be copied and grown for {@code now}: the same shape (the codes can be remade) */
    private static boolean sameGraph(GraphIndex.Params built, GraphIndex.Params now) {
        return built.M() == now.M() && built.efConstruction() == now.efConstruction() && built.alpha() == now.alpha();
    }

    /**
     * under mu: hides in the merged segment the copies of the rows that were hidden in an input after the merge counted them, because the
     * merge may have read them as visible. Marks never go away, so input {@code i} has them from position {@code seenDead[i]} on.
     */
    private static void carryOver(List<Segment> inputs, int[] seenDead, Segment merged) {
        for (int i = 0; i < seenDead.length; i++) {
            Segment s = inputs.get(i);
            for (int j = seenDead[i]; j < s.dead; j++) {
                int row = s.hiddenRow(j);
                merged.hideOlder(s.g.ids[row], s.hiddenVersion(row));
            }
        }
    }

    /**
     * The seals that run beside one background merge. The merge holds the work lock for as long as it builds, so without them the tail could
     * not be sealed before the merge ends, and writers would wait at the hard tail limit. A thread of the merge build calls {@link #look}
     * between its inserts; when the active tail holds half of that limit, the thread seals it by itself and then goes on with the merge, so the tier
     * uses no thread and no executor task that the merge does not use anyway. These seals belong to the merge's hold of the work lock: the merge
     * calls {@link #end}, which waits for one that runs and forbids new ones, before it leaves its build, however it leaves it.
     */
    private final class SealBeside {

        /** a merge beside a running merge builds at most this many times the hard tail limit in rows; a segment above half of that is not taken */
        private static final int BESIDE_FACTOR = 4;

        private final ReentrantLock turn = new ReentrantLock(); // one seal at a time, so there is at most one frozen tail
        private final long mergeRows; // new seals start only while the ones before have sealed fewer rows than this
        private long sealed; // rows sealed beside this merge; guarded by turn
        private boolean over; // the merge has left its build, or a seal beside it failed; guarded by turn

        private final List<Segment> inputs; // the inputs of the running merge, which a merge beside it never takes

        private final Layout parentHow; // the layout that the running merge was started in, which prices it for as long as it runs

        SealBeside(long mergeRows, Layout parentHow, List<Segment> inputs) {
            this.mergeRows = mergeRows;
            this.parentHow = parentHow;
            this.inputs = inputs;
        }

        /**
         * After a seal beside the merge: the count rule on the small segments that earlier seals left (marked, not an input of the running
         * merge, at most half of {@code BESIDE_FACTOR} times the hard tail limit in live rows, so two of them always fit in the limit). While more than {@code maxSegments} of them are there,
         * the {@code mergeFan} smallest are merged on this thread, as long as their rows together stay within that size. Runs under the turn.
         * A failure ends the seals and merges beside this merge and leaves the segments as they are.
         */
        private void mergeSmall() {
            long limit = BESIDE_FACTOR * (long) hardTail();
            long allowance = limit; // the rows that this turn may still build: the turn does one merge's worth of work in all, then goes back to sealing
            while (!over && !closed) {
                Layout how = layout();
                long room = Math.min(limit, segmentRowCap(how, 0L)); // what one merge may build: the size limit of a segment as well
                List<Segment> small = new ArrayList<>();
                for (Segment s : view.segs) if (s.sealedBeside && !inputs.contains(s) && s.n - s.dead <= room / 2) small.add(s);
                if (small.size() <= cfg.maxSegments()) return;
                small.sort((a, b) -> Integer.compare(a.n - a.dead, b.n - b.dead));
                int k = Math.min(small.size(), Math.max(2, Math.min(cfg.mergeFan(), small.size())));
                List<Segment> take = new ArrayList<>(small.subList(0, k));
                while (take.size() > 2 && liveOf(take) > room) take.remove(take.size() - 1);
                long rows = liveOf(take); // the rows that count against the allowance
                if (take.size() < 2 || rows > room || rows > allowance) return;
                if (!ready(HostEnv.BuildKind.MERGE)) return;
                long physical = 0; // the rows that the build holds arrays for, hidden ones included, as doMerge prices them
                for (Segment s : take) physical += s.n;
                if (hosted && !besideMergeFits(bytesHeld(), env.memoryBudgetBytes(), mergeRows, parentHow, physical, how)) return; // deferred, as a merge is
                HostEnv.Permit granted = permit(HostEnv.BuildKind.MERGE, physical, how);
                if (granted == null) return;
                allowance -= rows;
                try (granted) {
                    if (!merge(false, how, take)) return;
                } catch (Throwable e) {
                    over = true;
                    if (!closed) {
                        lastError = e;
                        count(failures, C_FAILURES, 1);
                    }
                    return;
                }
            }
        }

        private long liveOf(List<Segment> segs) {
            long r = 0;
            for (Segment s : segs) r += s.n - s.dead;
            return r;
        }

        /**
         * Seals the tail on the calling thread when that is due. A thread that finds another one sealing goes on at once.
         *
         * @return the nanoseconds that the seal took, 0 when the thread did not seal
         */
        long look() {
            Runnable hook = hookInMerge;
            if (hook != null) hook.run();
            if (!tailHalfFull() || !turn.tryLock()) return 0L;
            try {
                // the tail is looked at again: another thread may have sealed it between the first look and the turn
                if (over || closed || sealed >= mergeRows || !tailHalfFull() || !ready(HostEnv.BuildKind.SEAL) || !fitsBudget()) return 0L;
                long t0 = System.nanoTime(),
                    before = sealedVectors.get();
                try {
                    if (!doSeal(false, true)) return 0L; // refused: the permit has set the time of the next try
                } catch (Throwable e) {
                    // the merge goes on; the frozen tail stays searchable, and a later seal takes it
                    over = true;
                    if (!closed) {
                        lastError = e;
                        count(failures, C_FAILURES, 1);
                        sealFailStreak++;
                        if (hosted) retryLater(HostEnv.BuildKind.SEAL);
                    }
                }
                sealed += sealedVectors.get() - before;
                mergeSmall();
                return System.nanoTime() - t0;
            } finally {
                turn.unlock();
            }
        }

        private boolean tailHalfFull() {
            return view.active.size() >= hardTail() / 2;
        }

        /** the memory budget of a host covers what is held, the merge that runs, and the seal beside it */
        private boolean fitsBudget() {
            if (!hosted) return true;
            long budget = env.memoryBudgetBytes();
            if (budget == Long.MAX_VALUE) return true;
            View v = view;
            Tail next = v.frozen != null ? v.frozen : v.active;
            return bytesHeld() + permitBytes(mergeRows, parentHow) + estimatedBuildBytes(next.size()) <= budget;
        }

        /** waits for a seal that runs beside the merge and lets no other start */
        void end() {
            turn.lock();
            try {
                over = true;
            } finally {
                turn.unlock();
            }
        }
    }

    /**
     * build the segments of n rows (ids[i], src.vec(i), at version vers[i]) in a layout: one segment per {@code cap} rows in their order, the
     * last one with what is left; a build that writes segment files writes and maps each one before it builds the next, and leaves no file
     * behind when it throws; throttle, stored and beside: see {@link #insertAll}
     */
    private List<Segment> buildSegments(
        long[] ids,
        long[] vers,
        int n,
        int cap,
        Layout how,
        VecSource src,
        boolean throttle,
        boolean stored,
        int threads,
        SealBeside beside
    ) {
        List<Segment> segs = new ArrayList<>(1);
        boolean done = false;
        try {
            for (int lo = 0; lo < n; ) {
                final int from = lo,
                    len = Math.min(cap, n - lo);
                long[] part = len == n ? ids : Arrays.copyOfRange(ids, from, from + len);
                // no local holds the graph: an interpreted frame would keep the builder's vectors of this part while the next one is built
                segs.add(
                    finish(
                        build(part, len, how, j -> src.vec(from + j), throttle, stored, threads, beside),
                        part,
                        Arrays.copyOfRange(vers, from, from + len),
                        how
                    )
                );
                lo += len;
            }
            done = true;
            return segs;
        } finally {
            if (!done) discardFiles(segs);
        }
    }

    /**
     * under the work lock: the segment of a graph that was just built from the rows (ids[i], vers[i]). A mapped layout writes it to a segment
     * file under an id of its own, flushes it, and maps its vectors; the graph then reads them from the file ({@code g} came from
     * {@link GraphIndex#sealView}). A failure deletes the file and fails the build, except under AUTO when the segment fits on the heap: then
     * it is kept there, and a later change of layout writes it.
     */
    private Segment finish(SealedGraph g, long[] ids, long[] vers, Layout how) {
        if (g.n != ids.length) throw new IllegalStateException("built rows " + g.n + " != " + ids.length);
        Segment s = new Segment(g, ids, vers);
        Path dir = spillDir;
        if (!how.mapped()) return s;
        try {
            return writeAndMap(dir, s, g);
        } catch (IOException e) {
            UncheckedIOException failed = new UncheckedIOException("the segment file of a build could not be written to " + dir, e);
            if (!automatic() || closed || heldBytesForLimit() + g.n * onHeap().rowBytes(dim, cfg.graph().M()) > memoryRoom()) throw failed;
            Segment kept = new Segment(g.as(g.heapCopy(), cfg.graph().sq8()), ids, vers);
            lastError = failed;
            count(failures, C_FAILURES, 1);
            relayoutFailStreak++;
            relayoutLater();
            return kept;
        }
    }

    /** under the work lock: the segment {@code s} in the graph {@code g} of its rows, written to a file in {@code dir}, flushed, and mapped */
    private Segment writeAndMap(Path dir, Segment s, SealedGraph g) throws IOException {
        Spill sp = null;
        boolean done = false;
        // a claim of its own: the process keeps the directory until the file is written, even if close stops waiting for this build
        try (DirectoryLock claim = DirectoryLock.acquire(dir)) {
            synchronized (spills) {
                if (closed) throw new ClosedException("the index was closed during a build");
                long id = PendingSegments.reserve(dir, 1L);
                sp = new Spill(PendingSegments.key(dir), dir.resolve(Manifest.segName(id)), id);
                spills.add(sp);
            }
            SegmentInfo si = SegmentWriter.write(g, s.versByRow(), sp.file);
            sp.entry = new Manifest.Entry(sp.id, si.n(), si.fileLength(), si.headerCrc(), si.verMin(), si.verMax());
            spillAt(SpillStep.WRITTEN, sp.file);
            // the fp16 copy is never mapped: the file is written and kept for the manifest, and the segment keeps its heap arrays (#568)
            Segment mapped = new Segment(s, g.params.fp16() ? g : g.withVectors(SegmentReader.mapVectors(sp.file, si)));
            mapped.spill = sp;
            spillAt(SpillStep.MAPPED, sp.file);
            synchronized (spills) {
                if (closed) throw new ClosedException("the index was closed during a build");
                sp.building = false; // from here on close deletes it, unless a checkpoint has named it
            }
            done = true;
            return mapped;
        } finally {
            if (!done && sp != null) discard(sp);
        }
    }

    private void spillAt(SpillStep step, Path file) throws IOException {
        SpillHook h = spillHook;
        if (h != null) h.at(step, file);
    }

    /** deletes a file that no manifest was offered and gives up its id; nothing for one that this tier no longer holds */
    private void discard(Spill sp) {
        synchronized (spills) {
            if (!spills.remove(sp)) return;
            try {
                Files.deleteIfExists(sp.file);
            } catch (IOException e) {
                // Windows can refuse to delete a mapped file: it stays, and the cleanup of a later checkpoint or open removes it
            }
            PendingSegments.release(sp.key, sp.id);
        }
    }

    /** under the work lock: deletes the files of segments that no manifest was offered, because their build failed or a swap retired them */
    private void discardFiles(List<Segment> segs) {
        for (Segment s : segs) {
            if (s.spill != null) {
                discard(s.spill);
                s.spill = null;
            }
        }
    }

    /** under the work lock, after a swap that took these segments out of the view: a search that still reads one reads its mapping */
    private void retire(List<Segment> gone) {
        try {
            spillAt(SpillStep.SWAPPED, spillDir);
        } catch (IOException ignored) {
            // the swap is published: nothing is left to fail
        }
        discardFiles(gone);
    }

    /**
     * build and seal a graph over n rows (ids[i], src.vec(i)) with the codes of a layout, for a mapped one as a view over the builder's vectors
     * ({@link GraphIndex#sealView}); throttle, stored and beside: see {@link #insertAll}
     */
    private SealedGraph build(long[] ids, int n, Layout how, VecSource src, boolean throttle, boolean stored, int threads, SealBeside beside) {
        GraphIndex gi = new GraphIndex(dim, metric, cfg.graph().withSq8(how.sq8()));
        insertAll(gi, ids, n, src, throttle, stored, threads, beside);
        if (beside != null) beside.look(); // sealing the merged graph does not look at the tail
        return how.mapped() ? gi.sealView() : gi.seal();
    }

    /**
     * insert n rows (ids[i], src.vec(i)) into a graph with up to {@code threads} build threads; throttle: apply the merge rate cap; stored: the rows come from sealed segments, so they are unit length already and are not normalized again (GraphIndex#addStored); beside: the
     * seals that these threads run between their inserts, or null
     */
    private void insertAll(GraphIndex gi, long[] ids, int n, VecSource src, boolean throttle, boolean stored, int threads, SealBeside beside) {
        int th = Math.max(1, Math.min(threads, n / 256 + 1));
        int rate = throttle ? cfg.mergeRatePerSec() : sealRate; // sealRate is 0 (unthrottled) unless a benchmark sets it
        if (th == 1) {
            addRange(gi, ids, src, 0, n, rate, stored, beside);
        } else if (hosted) {
            // th ranges, claimed one by one by the calling thread and by helper tasks of the host's executor. The caller waits only for ranges
            // that a helper has claimed, so a helper that never starts (an executor with one thread) cannot stop the build.
            final int per = (n + th - 1) / th;
            final int perRate = rate > 0 ? Math.max(1, rate / th) : 0;
            final int ranges = th;
            final AtomicInteger next = new AtomicInteger();
            final CountDownLatch done = new CountDownLatch(ranges);
            final AtomicReference<Throwable> err = new AtomicReference<>();
            Runnable claim = () -> {
                for (int t = next.getAndIncrement(); t < ranges; t = next.getAndIncrement()) {
                    try {
                        if (err.get() == null) addRange(gi, ids, src, Math.min(n, t * per), Math.min(n, (t + 1) * per), perRate, stored, beside);
                    } catch (Throwable e) {
                        err.compareAndSet(null, e);
                    } finally {
                        done.countDown();
                    }
                }
            };
            for (int t = 1; t < ranges; t++) {
                try {
                    env.executor().execute(claim);
                } catch (RuntimeException refused) {
                    break; // the calling thread claims what no helper takes
                }
            }
            claim.run();
            try {
                done.await();
            } catch (InterruptedException e) {
                throw new IllegalStateException(e);
            }
            if (err.get() instanceof ClosedException c) throw c;
            if (err.get() != null) throw new IllegalStateException(err.get());
        } else {
            final int per = (n + th - 1) / th;
            final int perRate = rate > 0 ? Math.max(1, rate / th) : 0;
            final Throwable[] err = new Throwable[1];
            Thread[] ts = new Thread[th];
            for (int t = 0; t < th; t++) {
                final int lo = Math.min(n, t * per);
                final int hi = Math.min(n, lo + per);
                ts[t] = new Thread(() -> {
                    try {
                        addRange(gi, ids, src, lo, hi, perRate, stored, beside);
                    } catch (Throwable e) {
                        err[0] = e;
                    }
                }, "tiered-build-" + t);
                ts[t].start();
            }
            for (Thread t : ts) {
                try {
                    t.join();
                } catch (InterruptedException e) {
                    throw new IllegalStateException(e);
                }
            }
            if (err[0] instanceof ClosedException c) throw c;
            if (err[0] != null) throw new IllegalStateException(err[0]);
        }
    }

    private void addRange(GraphIndex gi, long[] ids, VecSource src, int lo, int hi, int rate, boolean stored, SealBeside beside) {
        long t0 = System.nanoTime();
        for (int i = lo; i < hi; i++) {
            if (closed) throw new ClosedException("the index was closed during a build");
            // the time of a seal beside the merge does not count toward the pace, so the merge does not hurry afterwards
            if (beside != null && ((i - lo) & (LOOK_EVERY - 1)) == 0) t0 += beside.look();
            if (stored) gi.addStored(ids[i], src.vec(i));
            else gi.add(ids[i], src.vec(i));
            if (rate > 0 && ((i - lo) & 127) == 127) {
                long due = t0 + ((long) (i - lo + 1) * 1_000_000_000L) / rate;
                for (long left = due - System.nanoTime(); left > 0; left = due - System.nanoTime()) {
                    if (beside == null) {
                        LockSupport.parkNanos(left);
                        break;
                    }
                    LockSupport.parkNanos(Math.min(left, LOOK_PAUSE_NANOS)); // a slow merge rate does not keep the tail waiting
                    long took = beside.look();
                    t0 += took;
                    due += took;
                    if (closed || Thread.currentThread().isInterrupted()) break;
                }
            }
        }
    }

    // ---- control for tests and reports ----

    /** seal the active tail now, on the calling thread, even below smallLimit; waits for a running worker task first */
    public void sealNow() {
        work.lock();
        try {
            checkOpen();
            doSeal(true, false);
        } finally {
            work.unlock();
        }
    }

    /**
     * merge every segment into one (or compact the lone one when it has hidden copies), on the calling thread. When the live rows do not fit
     * in one segment (see "Segment size" in the description of the class), they go into as few segments as can hold them; a segment that has
     * no hidden copy and the limit or more rows stays as it is, and nothing is built when that would neither drop a copy nor leave fewer
     * segments. The result is published in one swap
     */
    public void mergeNow() {
        work.lock();
        try {
            checkOpen();
            doMerge(true);
        } finally {
            work.unlock();
        }
    }

    /**
     * waits until no seal, change of layout, or merge is due or running (for a quiet writer); false on timeout. False also when the worker of a standalone tier has ended by itself (health is FAILED); a tier whose worker was stopped by close is idle when nothing is due. Searches that are running do not delay it.
     * The wait runs no maintenance on its own thread, even for a host whose executor runs tasks on the calling thread: the work comes from the writes,
     * the host's timer or the worker, and the deadline stands.
     */
    public boolean awaitIdle(long timeoutMs) {
        long end = System.nanoTime() + timeoutMs * 1_000_000L;
        while (System.nanoTime() < end) {
            if (!hosted && !closed && !worker.isAlive()) return false; // the worker ended by itself: nothing will do the work that is due (health is FAILED)
            if (!sealDue() && relayoutNext() == null && pickMerge(view.segs, false, segmentRowCap()) == null && work.tryLock()) {
                work.unlock();
                if (!sealDue() && relayoutNext() == null && pickMerge(view.segs, false, segmentRowCap()) == null) return true;
            }
            if (closed || (!hosted && !worker.isAlive())) return false;
            Long outer = INLINE_UNTIL.get();
            INLINE_UNTIL.set(System.nanoTime()); // a host may run the task on this thread: not at all here
            try {
                maintain(); // a standalone tier ignores it
            } finally {
                if (outer == null) INLINE_UNTIL.remove();
                else INLINE_UNTIL.set(outer);
            }
            LockSupport.parkNanos(2_000_000L);
        }
        return false;
    }

    /**
     * Rebuild everything from raw vectors, as the engine would after a crash (records are the truth): tail, segments and marks are
     * replaced. n below smallLimit: the vectors go to the exact tail; otherwise one segment is built from all of them, or several when n is
     * above the size limit of a segment. Writers wait for
     * the duration; searches keep using the old state until the new one is published. A {@code MAPPED} tier with a directory reads, builds,
     * and writes one segment at a time and keeps no input vector ({@link VectorStorage}). A search that started before answers from the old
     * state, which it keeps as long as it runs. A later duplicate id replaces an earlier one. This form keeps the epoch as it is; a host
     * that writes while the rebuild runs uses {@link #rebuildFrom(Supplier, long)}.
     */
    public void rebuildFrom(Iterable<IdVector> src) {
        work.lock();
        mu.lock();
        try {
            checkOpen();
            Built built = buildFrom(src);
            List<Segment> old = Arrays.asList(view.segs);
            boolean swapped = false;
            try {
                View next = prepare(built);
                publish(next.segs, null, next.active);
                swapped = true;
            } finally {
                if (!swapped) discardFiles(built.segs());
            }
            retire(old);
        } finally {
            mu.unlock();
            work.unlock();
        }
    }

    /**
     * Rebuild while the host keeps writing (docs/ID-EPOCH-AND-REPLAY.md, "Rebuild while the host keeps writing"). The library starts to record every
     * {@link #add}, {@link #delete} and {@link #apply} it accepts, and only then asks {@code source} for the {@link Snapshot}: the records and the snapshot
     * position, the highest id that the records cover. The build runs without the write lock, so writes and searches go on against the old state,
     * which serves them until the swap. At the swap, under one hold of the write lock, the recorded writes are applied to the rebuilt state in arrival
     * order, the adds whose id is at or below the snapshot position excepted (the snapshot already holds them), then the rebuilt state is published
     * with {@code epoch}, as one version (a search sees the old state or the whole new one, and never waits), and recording stops. A write that
     * arrives after that goes to the new state directly. So a write is either in the snapshot or recorded, and a recorded one is applied once: none is lost, none twice (adding
     * a held id again would change nothing visible anyway).
     *
     * <p>The host must take the snapshot inside {@code source}, and serialize that with its own calls of {@code apply} (for instance with the monitor
     * that it holds around commit and apply): a write that it applied before the library started to record, and that the snapshot does not cover,
     * would be lost. The supplier runs on the calling thread while the library holds its work lock (a seal, a merge and a checkpoint wait for it) and
     * not the write lock. When {@code source} or the build throws, nothing changes. A seal or a merge does not run during the build, so the old tail
     * grows, and {@link #add} waits for back pressure as usual; {@link #apply} never waits. The catch-up at the swap takes time proportional to the
     * number of writes that were recorded.
     *
     * @param epoch the epoch of the host's numbering of ids from now on; it is not {@link Manifest#NONE}
     */
    public void rebuildFrom(Supplier<Snapshot> source, long epoch) {
        checkEpoch(epoch);
        work.lock();
        try {
            mu.lock();
            try {
                checkOpen();
                capture = new ArrayList<>();
            } finally {
                mu.unlock();
            }
            boolean swapped = false;
            try {
                Snapshot snap = source.get();
                Built built = buildFrom(snap.records());
                List<Segment> old = List.of();
                mu.lock();
                try {
                    old = Arrays.asList(view.segs);
                    View next = prepare(built); // the rebuilt state, which no search sees yet
                    try {
                        this.epoch = epoch;
                        for (Change c : capture) replay(next, c, snap.position());
                    } finally {
                        publish(next.segs, null, next.active); // one write: a search sees the old state, or this one with every recorded write
                        swapped = true;
                    }
                } finally {
                    capture = null;
                    mu.unlock();
                    if (swapped) retire(old);
                    else discardFiles(built.segs());
                }
            } finally {
                if (!swapped) {
                    mu.lock();
                    try {
                        capture = null;
                    } finally {
                        mu.unlock();
                    }
                }
            }
        } finally {
            work.unlock();
        }
        afterWrite(view.active.size() >= effectiveTailLimit());
    }

    /** {@link #rebuildFrom(Supplier, long)} for a host that hands over its records and the snapshot position, and that holds back its own writes from the moment it took the position until this call has started */
    public void rebuildFrom(Iterable<IdVector> src, long epoch, long snapshotPosition) {
        rebuildFrom(() -> new Snapshot(snapshotPosition, src), epoch);
    }

    /** the id epoch of the tier: the one the last rebuild with an epoch, or open with a record source, gave it, or the one a manifest carried; {@link Manifest#NONE} when it never had one */
    public long epoch() {
        return epoch;
    }

    private static void checkEpoch(long epoch) {
        if (epoch == Manifest.NONE) throw new IllegalArgumentException("epoch " + epoch + " is the value that stands for no epoch");
    }

    /**
     * what a rebuild made of its records. Enough rows for a graph: {@code segs}, built (see {@link #buildSegments}). Else no segment, and
     * the rows in {@code ids} and {@code vecs}. A tier that writes segment files has given the rows of {@code segs} their versions already
     * ({@code versioned}) and keeps no input; otherwise {@code graphs} wait for {@link #prepare}, which gives the versions
     */
    private record Built(long[] ids, float[][] vecs, List<Segment> segs, boolean versioned) {}

    /**
     * reads the records and builds the segments; takes no lock of its own (a caller holds the work lock; a tier that writes segment files
     * takes the write lock for the versions of each part)
     */
    private Built buildFrom(Iterable<IdVector> src) {
        if (spillDir != null) return buildWritingFiles(src);
        LinkedHashMap<Long, float[]> m = new LinkedHashMap<>();
        for (IdVector iv : src) {
            if (iv.v().length != dim) throw new IllegalArgumentException("dim " + iv.v().length + " != " + dim);
            m.put(iv.id(), iv.v());
        }
        int n = m.size();
        long[] ids = new long[n];
        final float[][] vecs = new float[n][];
        int i = 0;
        for (Map.Entry<Long, float[]> e : m.entrySet()) {
            ids[i] = e.getKey();
            vecs[i] = e.getValue();
            i++;
        }
        List<Segment> segs = List.of();
        if (n >= cfg.smallLimit() && n > 0) {
            Layout how = layout(); // without a directory: on the heap
            if (budgeted()) {
                // the old state is held until the swap, beside the input and the new segments
                long needed = bytesHeld() + 4L * dim * n + smallestBytes(n, 0, n),
                    room = memoryRoom();
                if (needed > room) throw tooSmall("a rebuild of " + n + " rows", needed, room);
            }
            HostEnv.Permit granted = env.acquireBuild(HostEnv.BuildKind.REBUILD, estimate(n, how) + 4L * dim * n);
            if (granted == null) throw new BuildRefusedException("the host refused a rebuild of " + n + " rows");
            try (granted) {
                // the versions are 0 until prepare, which makes the segments that are published
                segs = buildSegments(ids, new long[n], n, segmentRowCap(how, 4L * dim * n), how, j -> vecs[j].clone(), false, false, cfg.buildThreads(), null);
            }
        }
        return new Built(ids, vecs, segs, false);
    }

    /** the most rows of one part of a rebuild that reads a part at a time: the segment limit with that part of the input held beside it */
    private int rebuildRowCap(Layout how, long finishedBytes) {
        int alone = segmentRowCap(how, finishedBytes);
        return segmentRowCap(how, finishedBytes + 4L * dim * alone);
    }

    /** the layout of a part of a rebuild after which {@code rows} rows are built: AUTO counts them beside the state that is held until the swap */
    private Layout rebuildLayout(long rows) {
        if (!automatic()) return layout();
        return wantsCompact(cfg, dim, rows, 0L, Math.max(0L, memoryRoom() - bytesHeld()), false) ? Layout.compact(cfg.graph()) : onHeap();
    }

    /**
     * {@link #buildFrom} for a tier with a directory that may map: it reads one segment of records at a time, builds it (writing and mapping
     * it when its layout is mapped), and drops the vectors before it reads on, so what it holds does not grow with the fp32 size of the
     * input. An id that comes again in the same part replaces the earlier vector; one that comes again in a later part hides the earlier row.
     * It holds one permit at a time and asks again before each later part, with what the finished parts hold. When AUTO turns compact on the
     * way, the finished parts turn compact too, before the next one is built.
     */
    private Built buildWritingFiles(Iterable<IdVector> src) {
        List<Segment> segs = new ArrayList<>();
        HostEnv.Permit granted = null;
        boolean done = false;
        try {
            Iterator<IdVector> it = src.iterator();
            LinkedHashMap<Long, float[]> m = new LinkedHashMap<>();
            int cap = rebuildRowCap(rebuildLayout(0), 0L);
            // the first part decides between the exact tail and graphs, so it holds smallLimit rows at least, also when the limit is lower
            int want = Math.max(cap, Math.max(1, cfg.smallLimit()));
            long rows = 0;
            while (true) {
                while (m.size() < want && it.hasNext()) {
                    IdVector iv = it.next();
                    if (iv.v().length != dim) throw new IllegalArgumentException("dim " + iv.v().length + " != " + dim);
                    m.put(iv.id(), iv.v());
                }
                int n = m.size();
                if (n == 0) break;
                long[] ids = new long[n];
                float[][] vecs = new float[n][];
                int i = 0;
                for (Map.Entry<Long, float[]> e : m.entrySet()) {
                    ids[i] = e.getKey();
                    vecs[i++] = e.getValue();
                }
                m = new LinkedHashMap<>();
                if (segs.isEmpty() && n < cfg.smallLimit()) return new Built(ids, vecs, List.of(), false); // the source ended below it
                rows += n;
                Layout how = rebuildLayout(rows);
                if (how.mapped()) {
                    for (int j = 0; j < segs.size(); j++) {
                        Segment heap = segs.get(j);
                        if (!automatic() || !inOtherLayout(heap, true)) continue;
                        Segment next;
                        try {
                            next = compacted(heap);
                        } catch (UncheckedIOException failed) {
                            // the part stays on the heap; the maintenance changes it after the swap
                            lastError = failed;
                            count(failures, C_FAILURES, 1);
                            break;
                        }
                        mu.lock();
                        try {
                            Segment moved = heap.moved(next.g);
                            moved.spill = next.spill;
                            segs.set(j, moved);
                        } finally {
                            mu.unlock();
                        }
                    }
                }
                long held = 0;
                for (Segment s : segs) held += s.bytes();
                if (budgeted()) {
                    long needed = bytesHeld() + held + 4L * dim * n + smallestBytes(n, 0, n),
                        room = memoryRoom();
                    if (needed > room) throw tooSmall("a rebuild that has read " + rows + " rows", needed, room);
                }
                // one segment under construction, the input that was read for it, and the segments finished before it
                if (granted != null) {
                    granted.close();
                    granted = null;
                }
                granted = env.acquireBuild(HostEnv.BuildKind.REBUILD, estimate(Math.min(n, cap), how) + 4L * dim * n + held);
                if (granted == null) throw new BuildRefusedException("the host refused a rebuild with parts of " + Math.min(n, cap) + " rows");
                long[] vers = new long[n];
                mu.lock();
                try {
                    for (int j = 0; j < n; j++) vers[j] = ++counter; // below the versions that the replay of the writes made meanwhile takes
                } finally {
                    mu.unlock();
                }
                for (Segment part : buildSegments(ids, vers, n, cap, how, j -> vecs[j], false, false, cfg.buildThreads(), null)) {
                    for (Segment earlier : segs) {
                        for (int r = 0; r < part.n; r++) earlier.hideOlder(part.ids[r], part.vers[r]);
                    }
                    segs.add(part);
                }
                Arrays.fill(vecs, null); // nothing keeps the input while the next part is read
                if (!it.hasNext()) break;
                held = 0;
                for (Segment s : segs) held += s.bytes();
                cap = Math.min(cap, rebuildRowCap(how, held)); // the finished parts leave less memory free
                want = cap;
            }
            done = true;
            return new Built(null, null, segs, true);
        } finally {
            if (granted != null) granted.close();
            if (!done) discardFiles(segs);
        }
    }

    /** under mu and the work lock: the state of a rebuild as a view that is not published, and the live count of that state */
    private View prepare(Built b) {
        Tail nt = new Tail(dim, metric, cfg.tailQuant());
        Segment[] segs = b.segs().toArray(new Segment[0]);
        int n = 0;
        if (segs.length == 0) {
            n = b.ids() == null ? 0 : b.ids().length;
            for (int j = 0; j < n; j++) nt.put(b.ids()[j], b.vecs()[j], ++counter);
        } else {
            for (int i = 0; i < segs.length; i++) {
                if (!b.versioned()) {
                    // the parts cover the rows in order; each row takes the next version
                    long[] vers = new long[segs[i].n];
                    for (int j = 0; j < vers.length; j++) vers[j] = ++counter;
                    segs[i] = new Segment(segs[i].g, Arrays.copyOfRange(b.ids(), n, n + vers.length), vers);
                }
                n += segs[i].n;
            }
            for (Segment s : segs) n -= s.dead; // ids that came again in a later part
        }
        live.set(n);
        return new View(segs, null, nt, counter);
    }

    /** under mu: one write that arrived during a rebuild, applied to the rebuilt state; an add at or below the snapshot position is in the snapshot already */
    private void replay(View next, Change c, long position) {
        for (int i = 0; i < c.addIds().length; i++) {
            if (c.addIds()[i] > position) addLocked(next, c.addIds()[i], c.addVecs()[i]);
        }
        for (long id : c.deletes()) deleteLocked(next, id);
    }

    // ---- persistence: segments, their hidden rows, and the tail ----

    /**
     * Records the tier in a directory as a generation: one file per segment (a segment that the last checkpoint or open of this tier put in
     * this directory is not written again, as long as the newest manifest there is byte for byte the one that call read or wrote; after another
     * tier of this process has published there, every segment is written again under a new id), and one generation file that holds the manifest, a tombstone section that marks the rows that a delete or a replace has hidden, and a tail section with the
     * rows that no segment holds yet (none when the tail is empty), in the publish order of {@link Manifest#publish}: two flushes. A file that
     * a build of a {@code MAPPED} tier wrote into this directory ({@link VectorStorage}) is named as it is, written again when it is gone, and
     * refused with a {@link SegmentFormat.CorruptException} when it is not what was written. A process
     * kill at any point leaves the previous generation or this one, never a mixture. Files that the new generation no longer names are deleted
     * afterwards. Hidden rows stay in their segment files until a merge rewrites the segment.
     *
     * <p>When the tier has nothing to record, no new generation is written: {@code dir} is the directory of the last checkpoint or open of this
     * tier, no change has been made since that the generation there lacks, and its newest generation file (manifest, tombstone section and tail section) is
     * read back and hold exactly what this call would write. The call then flushes that generation and its directory if this tier has not done
     * so (the case after an {@link #open}), deletes the files that the generation does not name, and returns. When anything differs, or a file
     * cannot be read, a new generation is written; so it is after a publish or a flush in that directory has failed in this process, until
     * a publish there has succeeded.
     *
     * <p>No segment is built: the tail is written as it is, every checkpoint that writes a generation writes the whole tail again, and the next
     * {@link #open} puts it back into the tail. It refuses a directory that holds files of a newer format, with a {@link SegmentFormat.UnsupportedException}, and
     * changes nothing there. Writers and the seal and merge worker wait while it runs; searches do not. The manifest records the epoch of the
     * tier and, inside an epoch, the largest id that the segments or the tail hold.
     *
     * <p>One process owns a directory at a time. The call locks the file {@code LOCK} in it and throws {@link DirectoryLockedException}, having
     * changed nothing, when another process holds that lock. The tier keeps the lock until {@link #close}, or until a checkpoint into another
     * directory has succeeded; the tiers of one process share it, and their checkpoints and opens of one directory run one at a time.
     */
    public void checkpoint(Path dir) throws IOException {
        checkpoint(dir, FaultHook.NONE);
    }

    /**
     * Makes the tier durable in its own directory, the one of its last {@link #checkpoint} or {@link #open} (or the one that an {@code open}
     * that fell back to a rebuild was given): it is {@code checkpoint(thatDirectory)}, so it writes a generation (the generation file, the segment
     * files) when anything changed since, flushes what this tier has not flushed, and returns when the
     * generation is durable. A call that finds nothing to record writes nothing, so a second call in a row is harmless. A tier that has never
     * had a directory is memory only: the call does nothing. The same rule as for {@code checkpoint} holds: a host calls it only for
     * transactions that its own log has made durable.
     *
     * @throws ClosedException when the tier is closed
     */
    public void flush() throws IOException {
        Path dir;
        mu.lock();
        try {
            checkOpen();
            dir = homeDir;
        } finally {
            mu.unlock();
        }
        if (dir != null) checkpoint(dir);
    }

    /**
     * Removes all data of the tier and keeps the tier: every vector, segment and tail row is gone from memory (the tier is empty, with the same
     * configuration and epoch), and every file that the library wrote in its directory (manifests, segment, tombstone and tail files) is deleted. The
     * directory, its lock file, and files of other names stay, and the tier keeps its claim on the directory, so the next {@link #checkpoint}
     * or {@link #flush} writes a first generation again. A directory that holds no manifest is what {@code open} reports as
     * {@link NoSuchFileException}, so a host that restarts after a {@code clear} builds cold. A second call finds nothing to delete.
     *
     * @throws ClosedException when the tier is closed
     */
    public void clear() throws IOException {
        work.lock();
        mu.lock();
        try {
            checkOpen();
            Path dir = homeDir;
            if (dir != null && Files.isDirectory(dir)) {
                DirectoryLock claim = DirectoryLock.acquire(dir);
                boolean kept = false;
                claim.enter();
                try {
                    Manifest.deleteAll(dir); // the files first: a stop after this leaves a cold directory, and not a manifest that names empty state
                    persistedManifest = null;
                    persistedBytes = null;
                    persistedFlushed = false;
                    kept = keep(claim);
                } finally {
                    claim.leave();
                    if (!kept) claim.close();
                }
            }
            rebuildFrom(List.<IdVector>of()); // the work lock is reentrant: empty tail, no segment, spill files of the old segments discarded
        } finally {
            mu.unlock();
            work.unlock();
        }
    }

    /**
     * Ends the index for good: {@link #close()}, then every file that the library wrote in its directory is deleted, then the lock file, and the
     * directory when nothing else is in it. Nothing of the tier stays in memory that a later call could read: every call that reads or changes it
     * throws {@link ClosedException}. Safe to call twice and on a tier that never had a directory. The host calls it when it deletes the index, with
     * no other process using the directory (the lock file is deleted at the end, and another process that locks the directory in that moment
     * would lock a file that is gone).
     */
    public void drop() throws IOException {
        Path dir;
        mu.lock();
        try {
            dir = homeDir;
        } finally {
            mu.unlock();
        }
        close();
        if (dir == null) return;
        if (Files.isDirectory(dir)) {
            DirectoryLock claim = DirectoryLock.acquire(dir);
            claim.enter();
            try {
                Manifest.deleteAll(dir);
            } finally {
                claim.leave();
                claim.close();
            }
            Files.deleteIfExists(dir.resolve(DirectoryLock.FILE));
            try {
                Files.deleteIfExists(dir);
            } catch (DirectoryNotEmptyException other) {
                // the host's own files are there: they stay
            }
        }
        mu.lock();
        try {
            homeDir = null;
        } finally {
            mu.unlock();
        }
    }

    /**
     * The problems of the files of this tier's directory, as text, an empty list when there are none. It checks what {@link #open} checks, all
     * of it (the manifest, every section of every segment file against its CRC, the tombstone file, the tail file), and changes nothing. A generation
     * that is damaged but older than a valid one is a problem too. A damaged, truncated, forged, newer or missing file is a line and never an
     * exception. A tier with no directory, or one that has written nothing there yet, has no files and no problems. It reads every byte of the files, so
     * it costs a read of the index, and it takes the lock of the directory, so a {@link #checkpoint} of the same directory waits for it.
     *
     * @throws ClosedException when the tier is closed
     */
    public List<String> verify() {
        Path dir;
        boolean written;
        mu.lock();
        try {
            checkOpen();
            dir = homeDir;
            written = persistedManifest != null;
        } finally {
            mu.unlock();
        }
        if (dir == null) return List.of();
        try {
            if (!written && !Manifest.hasManifest(dir)) return List.of();
        } catch (IOException | RuntimeException e) {
            return List.of("cannot read " + dir + ": " + e);
        }
        return verify(dir);
    }

    /** {@link #verify()} for a directory without a tier: the problems of the files in {@code dir}, an empty list when {@link #open} would read it */
    public static List<String> verify(Path dir) {
        DirectoryLock claim = null;
        try {
            claim = DirectoryLock.acquireIfPresent(dir);
            if (claim != null) claim.enter();
            return Manifest.verify(dir);
        } catch (IOException | RuntimeException e) {
            return List.of("cannot read " + dir + ": " + e);
        } finally {
            if (claim != null) {
                claim.leave();
                claim.close();
            }
        }
    }

    /** {@link #checkpoint(Path)} with a hook between the publish steps, for the crash tests */
    void checkpoint(Path dir, FaultHook hook) throws IOException {
        publishCheckpoint(dir, hook);
        if (relayoutNext() != null) afterWrite(true); // the first directory of a tier may let it change its layout
    }

    private void publishCheckpoint(Path dir, FaultHook hook) throws IOException {
        work.lock();
        mu.lock();
        try {
            checkOpen();
            View v = view;
            long[][] hidden = hiddenBitmaps(v.segs);
            TailFile.Rows tail = tailRows(v);
            if (!Manifest.hasManifest(dir)) SegmentFormat.createDirectoriesDurably(dir); // a first generation is not lost with its directory
            publishGeneration(dir, v, hidden, tail, hook);
        } finally {
            mu.unlock();
            work.unlock();
        }
    }

    /**
     * under mu and the work lock: the part of a checkpoint that reads and writes an existing directory, under the lock of that directory, which
     * the tier keeps when the generation was published
     */
    private void publishGeneration(Path dir, View v, long[][] hidden, TailFile.Rows tail, FaultHook hook) throws IOException {
        DirectoryLock claim = DirectoryLock.acquire(dir);
        boolean kept = false;
        claim.enter();
        try {
            // the files of the last generation of this tier are its own only while no other tier of this process has published here since (#247)
            Manifest cur = dir.equals(persistedDir) && Manifest.isNewest(dir, persistedBytes) ? persistedManifest : null;
            if (cur != null && records(cur, v) && Manifest.holds(dir, cur, hidden, tail)) {
                // nothing to record (#226): the live generation of the directory is the state of the tier
                if (!persistedFlushed) {
                    Manifest.flush(dir, cur); // an open read it: the process that wrote it may have been killed before its last flush
                    persistedFlushed = true;
                }
                Manifest.gc(dir, cur);
                homeDir = dir;
                kept = keep(claim);
                return;
            }
            if (cur == null) {
                try {
                    Manifest.readLatest(dir); // throws when the directory holds a format this version does not understand: it is not overwritten
                } catch (SegmentFormat.CorruptException damaged) {
                    // damaged files are replaced by the new generation and deleted by the cleanup below
                }
            }
            long[] hi = Manifest.highestOnDisk(dir);
            long gen = Math.max(hi[0], cur != null ? cur.generation() : 0L) + 1;
            long nextSeg = Math.max(hi[1] + 1, cur != null ? cur.nextSegId() : 1L);
            Manifest.checkBodyCap(gen, v.segs.length); // before any segment file is written: a refusal leaves nothing behind (#618)
            Path key = PendingSegments.key(dir);
            List<Manifest.Entry> entries = new ArrayList<>();
            long[] fileIds = new long[v.segs.length];
            List<Long> written = new ArrayList<>(); // the ids that this call took for the files it wrote
            List<Segment> offered = new ArrayList<>(); // the segments whose file, written by their build, this publish names
            boolean publishing = false,
                published = false;
            Manifest done;
            try {
                for (int i = 0; i < v.segs.length; i++) {
                    Segment s = v.segs[i];
                    Manifest.Entry reuse = null;
                    if (cur != null && s.fileId >= 0) {
                        for (Manifest.Entry e : cur.entries()) {
                            if (e.segId() == s.fileId) reuse = e;
                        }
                    }
                    if (reuse == null && s.spill != null && s.spill.key.equals(key) && stillThere(s.spill)) {
                        reuse = s.spill.entry; // the file that the build wrote
                        offered.add(s);
                    }
                    if (reuse == null) {
                        long id = PendingSegments.reserve(dir, nextSeg);
                        written.add(id);
                        SegmentInfo si = SegmentWriter.write(s.g, s.versByRow(), dir.resolve(Manifest.segName(id)));
                        reuse = new Manifest.Entry(id, si.n(), si.fileLength(), si.headerCrc(), si.verMin(), si.verMax());
                    }
                    entries.add(reuse);
                    fileIds[i] = reuse.segId();
                    nextSeg = Math.max(nextSeg, reuse.segId() + 1);
                }
                GraphIndex.Params gp = cfg.graph();
                Manifest.Fingerprint fp = new Manifest.Fingerprint(dim, metric, gp.M(), gp.efConstruction(), gp.sq8(), gp.sq8Only());
                long hw = persistedHighWater(v);
                Manifest m = new Manifest(gen, epoch, hw, counter, nextSeg, fp, entries, 0L, 0L, 0, 0L, 0L, 0, Manifest.FORMAT_MAJOR);
                publishing = true;
                done = Manifest.publish(dir, m, hidden, tail, hook, cur != null && persistedFlushed); // the generation replaced is this tier's own, flushed and the newest
                published = true;
            } finally {
                for (long id : written) PendingSegments.release(key, id); // named now, or left for the next cleanup
                if (publishing && !published) {
                    // a cut publish may have left a manifest that names these files, and a failed flush may have lost one: the tier neither
                    // deletes them nor names them again, and the next checkpoint writes those segments from their vectors
                    for (Segment s : offered) giveUp(s);
                }
            }
            for (int i = 0; i < v.segs.length; i++) {
                Segment s = v.segs[i];
                s.fileId = fileIds[i];
                if (s.spill == null) continue;
                if (s.spill.key.equals(key) && s.spill.id == fileIds[i]) giveUp(s);
                // named
                else discardFiles(List.of(s)); // written into a directory that the tier now leaves, or found missing
            }
            if (cfg.vectorStorage() != VectorStorage.HEAP && !cfg.graph().sq8Only()) spillDir = writableOrNull(dir); // codes-only rows stay on the heap (#562)
            homeDir = dir;
            persistedDir = dir;
            persistedManifest = done;
            persistedBytes = done.encode(Manifest.FORMAT_MAJOR, Manifest.FORMAT_MINOR); // what the publish wrote
            persistedFlushed = true; // the publish flushed every file it named and the directory
            Manifest.gc(dir, done, true); // the publish flushed the directory after its rename (#226)
            kept = keep(claim);
        } finally {
            claim.leave();
            if (!kept) claim.close();
        }
    }

    /** under the work lock: this tier no longer holds the file of a segment, which stays on disk */
    private void giveUp(Segment s) {
        synchronized (spills) {
            if (spills.remove(s.spill)) PendingSegments.release(s.spill.key, s.spill.id);
        }
        s.spill = null;
    }

    /**
     * whether the file that a build wrote can be named: false when it is gone, so that it is written again from the mapping
     *
     * @throws SegmentFormat.CorruptException when the file is there and is not the one that was written
     */
    private static boolean stillThere(Spill sp) throws IOException {
        SegmentInfo si;
        try {
            si = SegmentReader.inspect(sp.file);
        } catch (NoSuchFileException gone) {
            return false;
        }
        Manifest.Entry e = sp.entry;
        if (si.n() != e.n() || si.fileLength() != e.fileLength() || si.headerCrc() != e.headerCrc() || si.verMin() != e.verMin() || si.verMax() != e.verMax()) {
            throw new SegmentFormat.CorruptException("segment file " + sp.file.getFileName() + " changed after the tier wrote it", "MANIFEST");
        }
        return true;
    }

    /** a directory that a build can write segment files into and map them from, else null */
    private static Path writableOrNull(Path dir) {
        return dir.getFileSystem() == FileSystems.getDefault() && Files.isWritable(dir) ? dir : null;
    }

    /** under mu: makes {@code claim} the directory that the tier holds, and says whether it did; a closed tier holds no directory */
    private boolean keep(DirectoryLock claim) {
        if (closed) return false;
        if (dirLock != null) dirLock.close();
        dirLock = claim;
        return true;
    }

    /** under mu: the high-water id that a manifest of this view records; it means something only inside an epoch */
    private long persistedHighWater(View v) {
        return epoch == Manifest.NONE ? Manifest.NONE : highWater(v);
    }

    /**
     * under mu and the work lock: true when everything that a manifest of this view would say, generation numbers aside, is what {@code m}
     * says: the version counter, the epoch, the same segment files in the same order, the fingerprint and the high-water id. The hidden rows
     * and the tail are compared with the files ({@link Manifest#holds}).
     */
    private boolean records(Manifest m, View v) {
        if (m.versionCounter() != counter || m.epoch() != epoch || m.entries().size() != v.segs.length) return false;
        for (int i = 0; i < v.segs.length; i++) {
            if (v.segs[i].fileId != m.entries().get(i).segId()) return false; // -1 for a segment that has no file yet
        }
        GraphIndex.Params gp = cfg.graph();
        return (
            m.fingerprint().equals(new Manifest.Fingerprint(dim, metric, gp.M(), gp.efConstruction(), gp.sq8(), gp.sq8Only())) &&
            m.hwm() == persistedHighWater(v)
        );
    }

    /** a tier takes the claim that an open made on its directory; when a checkpoint inside that open has given it one already, the spare is closed */
    private void hold(DirectoryLock claim) {
        if (claim == null) return;
        mu.lock();
        try {
            if (dirLock == null) dirLock = claim;
            else claim.close();
        } finally {
            mu.unlock();
        }
    }

    /**
     * Opens the tier that {@link #checkpoint} wrote. Takes the newest manifest that validates, checks its fingerprint against the
     * configuration, reads every segment with every section checksummed, the tombstone file and the tail file, deletes files that the manifest
     * does not name, and restores the version counter, the marks of the hidden rows, and the tail, so that the rows that were hidden at the checkpoint stay
     * hidden and the rows that were in the tail are in the tail again. The dimension and the metric come from the manifest. A restored tail is
     * on the heap, and the seal rules apply to it from this call on (the age of the tail counts from the open). A directory written before the
     * tail was persisted (manifest major 1) opens too. Any failure throws: {@link CorruptStateException} for damage (its cause is the
     * {@link SegmentFormat.CorruptException}), {@link SegmentFormat.UnsupportedException} for a newer format, {@link SegmentFormat.MismatchException} when the files
     * belong to another index definition, {@link NoSuchFileException} when the directory has no manifest. A caller that holds the
     * records falls back to {@link #rebuildFrom}, or uses the overload with a rebuild source that does it. A null config means the defaults.
     * {@link Config#vectorStorage()} says whether the vectors of the segments are copied into the heap or stay in the mapped files.
     *
     * <p>The directory is locked before it is read ({@link DirectoryLockedException} when another process holds it), and the returned tier keeps
     * the lock until {@link #close}, or until a checkpoint into another directory has succeeded. A failed open releases it. This holds for every
     * overload of {@code open}.
     */
    public static TieredIndex open(Path dir, Config cfg) throws IOException {
        return open(dir, cfg, HostEnv.standalone());
    }

    /** {@link #open(Path, Config)} for a tier that runs on a host environment ({@link #TieredIndex(int, Metric, Config, HostEnv)}) */
    public static TieredIndex open(Path dir, Config cfg, HostEnv env) throws IOException {
        Config c = cfg != null ? cfg : Config.defaults();
        DirectoryLock claim = DirectoryLock.acquireIfPresent(dir);
        boolean kept = false;
        if (claim != null) claim.enter();
        try {
            Manifest m = Manifest.readLatest(dir);
            if (m == null) throw new NoSuchFileException(dir.toString(), null, "no manifest in the directory");
            TieredIndex t = restore(dir, m, m.fingerprint().dim(), m.fingerprint().metric(), c, env);
            t.hold(claim);
            kept = true;
            t.maintain();
            return t;
        } catch (SegmentFormat.CorruptException damaged) {
            throw new CorruptStateException(damaged.getMessage(), damaged);
        } finally {
            if (claim != null) claim.leave();
            if (!kept && claim != null) claim.close();
        }
    }

    /**
     * Like {@link #open(Path, Config)} for a caller that knows the index definition and holds the records: on any failure to read the
     * directory (damage, a newer format, another fingerprint, no manifest) it builds the tier from {@code rebuildSource} with
     * {@link #rebuildFrom}, which is always correct and costs a build. The directory is not touched in that case; the next
     * {@link #checkpoint} replaces what is in it, except when the cause is a {@link SegmentFormat.UnsupportedException}: a checkpoint refuses
     * to overwrite files of a newer format. {@link #openFallbackCause()} tells which failure it was.
     */
    public static TieredIndex open(Path dir, int dim, Metric metric, Config cfg, Supplier<? extends Iterable<IdVector>> rebuildSource) {
        return open(dir, dim, metric, cfg, rebuildSource, HostEnv.standalone());
    }

    /** {@link #open(Path, int, Metric, Config, Supplier)} for a tier that runs on a host environment */
    public static TieredIndex open(Path dir, int dim, Metric metric, Config cfg, Supplier<? extends Iterable<IdVector>> rebuildSource, HostEnv env) {
        Config c = cfg != null ? cfg : Config.defaults();
        DirectoryLock claim = null;
        boolean kept = false;
        try {
            Throwable cause;
            try {
                claim = DirectoryLock.acquireIfPresent(dir);
                if (claim != null) claim.enter();
                Manifest m = Manifest.readLatest(dir);
                if (m != null) {
                    TieredIndex t = restore(dir, m, dim, metric, c, env);
                    t.hold(claim);
                    kept = true;
                    t.maintain();
                    return t;
                }
                cause = new NoSuchFileException(dir.toString(), null, "no manifest in the directory");
            } catch (IOException e) {
                cause = e;
            }
            TieredIndex t = new TieredIndex(dim, metric, c, env);
            try {
                t.writeInto(dir, claim, cause);
                t.rebuildFrom(rebuildSource.get());
            } catch (RuntimeException e) {
                t.close();
                throw e;
            }
            t.fallbackCause = cause;
            t.hold(claim);
            kept = true;
            return t;
        } finally {
            if (claim != null) claim.leave();
            if (!kept && claim != null) claim.close();
        }
    }

    /**
     * Opens the persisted tier and reconciles it with the host's records (docs/ID-EPOCH-AND-REPLAY.md, the replay protocol). The newest valid manifest is
     * read. When there is none, when it is damaged or in another format, when its fingerprint is not this index's, or when its epoch is not the epoch
     * of {@code host}, the persisted state is discarded as a whole and the tier is built from {@code host.allLive()} with {@code host}'s epoch (a cold
     * index); the directory is left as it was, and the next {@link #checkpoint} replaces its contents (except after a
     * {@link SegmentFormat.UnsupportedException}, which it throws again); {@link #openFallbackCause()} tells which case it was.
     * Otherwise the segments and the tail are read and then: (1) every held id above {@code host.recoveredMax()} is dropped (the host forgot the commit that
     * wrote it, and may mint the id again), and when any row was dropped a new generation with the lowered high-water id is published before this method
     * returns, so that a dropped row never comes back in a later generation (the segments are rebuilt first when one of them holds a dropped row; if
     * either step fails, the tier goes cold);
     * (2) every other held id for which {@code host.isLive} says no is hidden, or removed from the tail (in memory: the files are not rewritten by this
     * call; an open of the same generation asks again, and the next {@link #checkpoint} records it);
     * (3) every live record of the host above the high-water id of the generation (of its segments and its tail) is added to the tail, in increasing id
     * order, in batches. The tier is ready when the call returns.
     */
    public static TieredIndex open(Path dir, int dim, Metric metric, Config cfg, RecordSource host) {
        return open(dir, dim, metric, cfg, host, HostEnv.standalone());
    }

    /**
     * {@link #open(Path, int, Metric, Config, RecordSource)} for a tier that runs on a host environment. A refused permit for the build of a cold
     * index, or for the rebuild that drops ids above the recovered maximum, makes the call throw {@link BuildRefusedException}.
     */
    public static TieredIndex open(Path dir, int dim, Metric metric, Config cfg, RecordSource host, HostEnv env) {
        Config c = cfg != null ? cfg : Config.defaults();
        final long hostEpoch = host.epoch();
        checkEpoch(hostEpoch);
        DirectoryLock claim = null;
        boolean kept = false;
        try {
            Throwable cause;
            try {
                claim = DirectoryLock.acquireIfPresent(dir);
                if (claim != null) claim.enter();
                Manifest m = Manifest.readLatest(dir);
                if (m == null) {
                    cause = new NoSuchFileException(dir.toString(), null, "no manifest in the directory");
                } else if (m.epoch() != hostEpoch) {
                    cause = new SegmentFormat.MismatchException(
                        "the persisted state belongs to epoch " +
                            (m.epoch() == Manifest.NONE ? "none" : Long.toString(m.epoch())) +
                            ", the host is at epoch " +
                            hostEpoch
                    );
                } else {
                    TieredIndex t = restore(dir, m, dim, metric, c, env);
                    try {
                        t.reconcile(dir, host, m.hwm());
                        t.hold(claim);
                        kept = true;
                        t.maintain();
                        return t;
                    } catch (IOException e) {
                        t.close();
                        cause = e;
                    } catch (RuntimeException e) {
                        t.close();
                        throw e;
                    }
                }
            } catch (IOException e) {
                cause = e;
            }
            TieredIndex t = new TieredIndex(dim, metric, c, env);
            try {
                t.writeInto(dir, claim, cause);
                t.rebuildFrom(host.allLive());
                t.epoch = hostEpoch;
            } catch (RuntimeException e) {
                t.close();
                throw e;
            }
            t.fallbackCause = cause;
            t.hold(claim);
            kept = true;
            return t;
        } finally {
            if (claim != null) claim.leave();
            if (!kept && claim != null) claim.close();
        }
    }

    /**
     * Starts {@link #open(Path, int, Metric, Config, RecordSource, HostEnv)} as a task of {@code env.executor()} and returns at once with a
     * handle, so that the query thread of the host is never the one that builds a cold index. The task reads the directory and reconciles it
     * with the records, and when it has to build (a cold index) it asks {@code env} for a {@code REBUILD} permit like any other build, so the
     * host's limit on concurrent builds holds; a refusal ends the task with a {@link BuildRefusedException}. With {@link HostEnv#standalone()}
     * the task runs on a thread of its own. The directory lock is taken by the task, not by this call.
     *
     * @return the handle; {@link Opening#awaitReady} waits for the tier
     */
    public static Opening openAsync(Path dir, int dim, Metric metric, Config cfg, RecordSource host, HostEnv env) {
        Opening o = new Opening(() -> open(dir, dim, metric, cfg, host, env));
        env.executor().execute(o.task);
        return o;
    }

    /**
     * An index that is being opened by {@link #openAsync}: the host's {@code awaitReady(deadline)} for a cold index. The tier exists only
     * when it is ready, so a search can never see a half built index.
     */
    public static final class Opening {

        private final FutureTask<TieredIndex> task;
        private volatile boolean cancelled;

        private Opening(java.util.concurrent.Callable<TieredIndex> open) {
            this.task = new FutureTask<>(() -> {
                TieredIndex t = open.call();
                if (cancelled) {
                    t.close();
                    throw new CancellationException("the opening was cancelled");
                }
                return t;
            });
        }

        /**
         * Waits until the tier is ready or the deadline passes, on the {@link System#nanoTime()} clock, like {@link TieredIndex#awaitCapacity}.
         * A deadline in the past asks without waiting.
         *
         * @return true when the tier is ready ({@link #index()} returns it), false when the deadline passed first; the build goes on
         * @throws InterruptedException when the calling thread is interrupted while it waits
         * @throws RuntimeException the failure of the open, for instance {@link BuildRefusedException}, {@link SegmentFormat.MismatchException}
         *         (as it is thrown by {@code open}); {@link CancellationException} after {@link #cancel}
         */
        public boolean awaitReady(long deadlineNanos) throws InterruptedException {
            try {
                task.get(Math.max(0L, deadlineNanos - System.nanoTime()), TimeUnit.NANOSECONDS);
                return true;
            } catch (TimeoutException late) {
                return false;
            } catch (ExecutionException failed) {
                throw rethrow(failed.getCause());
            }
        }

        /** whether the tier is ready, without waiting; false after a failure or a cancel */
        public boolean isReady() {
            return task.isDone() && !task.isCancelled() && !failed();
        }

        private boolean failed() {
            try {
                task.get();
                return false;
            } catch (ExecutionException | InterruptedException | CancellationException e) {
                return true;
            }
        }

        /**
         * @return the ready tier; the caller owns it and closes it
         * @throws IllegalStateException when it is not ready yet
         */
        public TieredIndex index() {
            if (!task.isDone()) throw new IllegalStateException("the index is not ready: call awaitReady first");
            try {
                return task.get();
            } catch (ExecutionException failed) {
                throw rethrow(failed.getCause());
            } catch (InterruptedException e) {
                Thread.currentThread().interrupt();
                throw new IllegalStateException(e);
            }
        }

        /**
         * Builds on the calling thread, for a caller that asks for it (a test, a tool, a host with no spare thread): when the executor has not
         * started the task, it runs here, and else this waits for it. Returns the ready tier.
         */
        public TieredIndex buildHere() throws InterruptedException {
            task.run(); // does nothing when the executor started it
            try {
                return task.get();
            } catch (ExecutionException failed) {
                throw rethrow(failed.getCause());
            }
        }

        /**
         * Gives up: a task that has not started never runs, and a tier that a running task completes is closed. Does nothing after the tier is
         * ready (the caller owns it then).
         */
        public void cancel() {
            cancelled = true;
            task.cancel(false);
        }

        private static RuntimeException rethrow(Throwable cause) {
            if (cause instanceof RuntimeException r) throw r;
            if (cause instanceof Error e) throw e;
            return new IllegalStateException(cause);
        }
    }

    /**
     * A tier that {@code open} rebuilds because it could not read {@code dir} writes its segment files there too, beside what is there,
     * except when the directory holds a newer format, which is left alone. {@code claim} is the open's claim, null when there is no
     * directory.
     */
    private void writeInto(Path dir, DirectoryLock claim, Throwable cause) {
        homeDir = dir; // the tier is not shared yet
        if (claim != null && cfg.vectorStorage() != VectorStorage.HEAP && !cfg.graph().sq8Only() && !(cause instanceof SegmentFormat.UnsupportedException)) {
            spillDir = writableOrNull(dir);
        }
    }

    /** why {@link #open(Path, int, Metric, Config, Supplier)} rebuilt instead of reading files, or null when the segments came from files */
    public Throwable openFallbackCause() {
        return fallbackCause;
    }

    /** the largest id that any of the segments holds (hidden copies included), {@link Manifest#NONE} when they hold no row */
    private static long highWater(Segment[] segs) {
        long hw = Manifest.NONE;
        for (Segment s : segs) {
            if (s.n > 0) hw = Math.max(hw, s.ids[s.n - 1]);
        }
        return hw;
    }

    /** the largest id that the view holds, in a segment (hidden copies included) or in a tail, {@link Manifest#NONE} when it holds no row */
    private static long highWater(View v) {
        long hw = highWater(v.segs);
        for (long id : tailIds(v)) hw = Math.max(hw, id);
        return hw;
    }

    /** the ids that the tails of a view hold, the frozen one included */
    private static long[] tailIds(View v) {
        long[] a = v.active.flat.liveIds();
        if (v.frozen == null) return a;
        long[] f = v.frozen.flat.liveIds();
        long[] all = Arrays.copyOf(a, a.length + f.length);
        System.arraycopy(f, 0, all, a.length, f.length);
        return all;
    }

    /**
     * under mu: the rows of the tails of a view, the active one and a frozen one that a failed seal left behind (an id is in one of them at
     * most), in the order of their versions, which is the order in which they arrived. The vectors are copies read back from the slots.
     */
    private static TailFile.Rows tailRows(View v) {
        FlatIndex.Rows a = v.active.flat.rows();
        FlatIndex.Rows f = v.frozen == null ? null : v.frozen.flat.rows();
        int na = a.size();
        int n = na + (f == null ? 0 : f.size());
        if (n == 0) return TailFile.Rows.NONE;
        long[] ids = new long[n];
        long[] vers = new long[n];
        float[][] vecs = new float[n][];
        for (int i = 0; i < n; i++) {
            FlatIndex.Rows r = i < na ? a : f;
            int k = i < na ? i : i - na;
            ids[i] = r.ids[k];
            vers[i] = r.vers[k];
            vecs[i] = r.vector(k);
        }
        int[] ord = orderByVersion(vers, n);
        float[][] sorted = new float[n][];
        for (int i = 0; i < n; i++) sorted[i] = vecs[ord[i]];
        return new TailFile.Rows(permute(ids, ord), permute(vers, ord), sorted);
    }

    /** steps 5 to 7 of the replay protocol on a tier that {@link #restore} just made and that no other thread holds: see {@link #open(Path, int, Metric, Config, RecordSource)} */
    private void reconcile(Path dir, RecordSource host, long persistedHighWater) throws IOException {
        final long recovered = host.recoveredMax();
        boolean dropped = false;
        long above = persistedHighWater; // the high-water id of the manifest, not of the rows in memory: the worker may already have compacted hidden rows away
        work.lock(); // the worker neither seals nor merges while the held ids are looked at and the drop is published
        try {
            // the tail first: a row only ever moves from the tail into a segment, so a row that is not seen here is seen in the segments
            for (long id : tailIds(view)) {
                if (id > recovered) {
                    delete(id);
                    dropped = true;
                } else if (!host.isLive(id)) {
                    delete(id);
                }
            }
            for (Segment s : view.segs) {
                for (int i = 0; i < s.n; i++) {
                    long id = s.ids[i];
                    if (id > recovered) {
                        // a hidden row counts too: it must not stay in a segment under an id that the host may mint again
                        delete(id);
                        dropped = true;
                    } else if (!s.isHidden(s.g.sortedRows[i]) && !host.isLive(id)) {
                        delete(id);
                    }
                }
            }
            if (dropped) {
                // a segment that holds a dropped row is rebuilt: the row (and the rows the host deleted) is not copied into the new segment.
                // A drop from the tail alone builds nothing
                try {
                    if (highWater(view.segs) > recovered) mergeNow();
                } catch (UncheckedIOException e) {
                    throw e.getCause(); // a mapped tier could not write the rebuilt segment: the open goes cold, as for a failed checkpoint
                }
                checkpoint(dir); // the drop is durable before the index is ready; the high-water id of the new generation is the largest id that is left
                above = highWater(view);
            }
        } finally {
            work.unlock();
        }
        List<IdVector> chunk = new ArrayList<>();
        for (IdVector iv : host.liveAbove(above)) {
            chunk.add(iv);
            if (chunk.size() == 1024) {
                apply(new Batch(chunk, List.of()));
                chunk.clear();
            }
        }
        if (!chunk.isEmpty()) apply(new Batch(chunk, List.of()));
    }

    private static TieredIndex restore(Path dir, Manifest m, int dim, Metric metric, Config cfg, HostEnv env) throws IOException {
        Manifest.Fingerprint fp = m.fingerprint();
        GraphIndex.Params gp = cfg.graph();
        // each segment file records its own graph parameters and codes, so a directory opens whatever the codes are. M and efConstruction refuse it
        // only when the configuration asks for a value of its own: a library whose default changed opens what an older default built (#325)
        GraphIndex.Params standard = GraphIndex.Params.defaults();
        if (
            fp.dim() != dim ||
            fp.metric() != metric ||
            (fp.M() != gp.M() && gp.M() != standard.M()) ||
            (fp.efConstruction() != gp.efConstruction() && gp.efConstruction() != standard.efConstruction())
        ) {
            throw new SegmentFormat.MismatchException(
                "the persisted segments were built for " +
                    fp +
                    ", not for dim " +
                    dim +
                    " " +
                    metric +
                    " M " +
                    gp.M() +
                    " efConstruction " +
                    gp.efConstruction()
            );
        }
        // the manifest records the mode, so a checkpoint with no sealed segment (only a tail) is refused too; the fp32 copy cannot be brought back from the codes
        if (fp.sq8Only() != gp.sq8Only()) {
            throw new SegmentFormat.MismatchException(
                "the checkpoint was made with graph.sq8Only " +
                    fp.sq8Only() +
                    ", and this configuration has " +
                    gp.sq8Only() +
                    "; the mode is set when the index is created, so open it with the stored setting or rebuild the index"
            );
        }
        List<Segment> segs = new ArrayList<>();
        long[][] hidden = Manifest.readTombstones(dir, m);
        // the rows of the tail, with their checksum compared before any of them is used
        TailFile.Rows tail = m.tailRows() == 0 ? TailFile.Rows.NONE : Manifest.readTail(dir, m);
        Map<Long, Long> hiddenBelow = new HashMap<>(); // per id with a marked row: the smallest version above every marked copy
        long total = 0;
        long hiddenTotal = 0;
        long maxVer = 0;
        // AUTO: the layout that the rows of the directory need in the room that is free now
        boolean automatic = cfg.vectorStorage() == VectorStorage.AUTO && !gp.sq8Only();
        long rows = tail.size();
        for (Manifest.Entry e : m.entries()) rows += e.n();
        long other = 0; // rows of segments that record a precision other than the configured one: priced at their own
        if (automatic) {
            for (Manifest.Entry e : m.entries()) {
                if (
                    SegmentReader.inspect(dir.resolve(Manifest.segName(e.segId())))
                        .params()
                        .fp16() != cfg.graph().fp16()
                ) other += e.n();
            }
        }
        boolean compact = automatic && wantsCompact(cfg, dim, rows, other, roomBeside(env, HeapShare.total()), false);
        VectorStorage storage = !automatic ? cfg.vectorStorage() : compact ? VectorStorage.MAPPED : VectorStorage.HEAP;
        for (Manifest.Entry e : m.entries()) {
            SegmentReader.Loaded l = SegmentReader.readFull(dir.resolve(Manifest.segName(e.segId())), true, storage);
            SegmentInfo si = l.info();
            if (l.vers() == null) throw new SegmentFormat.CorruptException("segment " + e.segId() + " has no version section", "VERS");
            if (si.n() != e.n() || si.fileLength() != e.fileLength() || si.headerCrc() != e.headerCrc()) {
                throw new SegmentFormat.CorruptException("segment " + e.segId() + " changed since the manifest was read", "MANIFEST");
            }
            SealedGraph g = l.graph();
            if (g.params.sq8Only() != gp.sq8Only()) {
                // the fp32 copy cannot be brought back from the codes, and a codes-only index is made on purpose: the mode is set when the index is created
                throw new SegmentFormat.MismatchException(
                    "segment " +
                        e.segId() +
                        " is " +
                        (g.params.sq8Only() ? "codes-only" : "not codes-only") +
                        ", and graph.sq8Only is " +
                        gp.sq8Only() +
                        " in this configuration; the mode is set when the index is created"
                );
            }
            if (automatic) g = g.as(g.vectors, (compact && !g.params.fp16()) || gp.sq8()); // codes are made when the file lacks them, and dropped when not wanted
            Segment s = new Segment(g, l.vers());
            s.fileId = e.segId();
            long[] bits = hidden[segs.size()];
            for (int row = 0; row < s.n; row++) {
                if ((bits[row >>> 6] & (1L << row)) != 0L) {
                    hiddenBelow.merge(s.g.ids[row], l.vers()[row] + 1, Math::max);
                    s.hide(row, RESTORED);
                }
            }
            hiddenTotal += s.dead;
            segs.add(s);
            total += s.n;
            maxVer = Math.max(maxVer, si.verMax());
        }
        if (maxVer > m.versionCounter()) throw new SegmentFormat.CorruptException(
            "a segment holds version " + maxVer + " above the manifest's counter " + m.versionCounter(),
            "MANIFEST"
        );
        checkHidden(segs, hidden, hiddenBelow);
        checkTail(segs, hidden, tail, m);
        int live = Math.toIntExact(total - hiddenTotal + tail.size());
        Manifest.gc(dir, m); // orphans: files of a crashed publish, older generations
        TieredIndex t = new TieredIndex(dim, metric, cfg, env);
        t.work.lock();
        t.mu.lock();
        try {
            // the rows of the tail go back into the tail, in the order in which they arrived and with their versions
            for (int i = 0; i < tail.size(); i++) {
                if (tail.held()) t.view.active.putHeld(tail.ids()[i], tail.vecs()[i], tail.vers()[i]);
                else t.view.active.put(tail.ids()[i], tail.vecs()[i], tail.vers()[i]);
            }
            t.counter = m.versionCounter();
            t.publish(segs.toArray(new Segment[0]), null, t.view.active);
            t.epoch = m.epoch();
            t.live.set(live);
            t.persistedDir = dir;
            t.homeDir = dir;
            t.persistedManifest = m;
            t.persistedBytes = Manifest.bytesOf(dir, m);
            if (cfg.vectorStorage() != VectorStorage.HEAP && !cfg.graph().sq8Only()) t.spillDir = writableOrNull(dir);
        } finally {
            t.mu.unlock();
            t.work.unlock();
        }
        return t;
    }

    /** under mu: for each segment the bitmap of its hidden rows, in the layout of a tombstone file */
    private static long[][] hiddenBitmaps(Segment[] segs) {
        long[][] bits = new long[segs.length][];
        for (int i = 0; i < segs.length; i++) {
            Segment s = segs[i];
            bits[i] = new long[(s.n + 63) >>> 6];
            for (int j = 0; j < s.dead; j++) {
                int row = s.hiddenRow(j);
                bits[i][row >>> 6] |= 1L << row;
            }
        }
        return bits;
    }

    /**
     * A tier hides only older copies of an id: a row that the tombstone file leaves visible is newer than every marked row of its id. A file
     * that says otherwise was not written by a tier and is refused.
     */
    private static void checkHidden(List<Segment> segs, long[][] hidden, Map<Long, Long> hiddenBelow) throws SegmentFormat.CorruptException {
        for (Map.Entry<Long, Long> e : hiddenBelow.entrySet()) {
            for (int i = 0; i < segs.size(); i++) {
                Segment s = segs.get(i);
                int ix = s.indexOf(e.getKey());
                if (ix < 0 || s.vers[ix] >= e.getValue()) continue;
                int row = s.g.sortedRows[ix];
                if ((hidden[i][row >>> 6] & (1L << row)) == 0L) {
                    throw new SegmentFormat.CorruptException(
                        "the tombstone file hides a newer copy of id " + e.getKey() + " and leaves an older one visible",
                        "TOMBSTONES"
                    );
                }
            }
        }
    }

    /**
     * A tail row is the only visible copy of its id and the newest one: the tail holds an id once, every copy of that id in a segment is
     * older and marked in the tombstone file, and inside an epoch no id is above the high-water id. A tail that says otherwise was not written
     * by a tier and is refused.
     */
    private static void checkTail(List<Segment> segs, long[][] hidden, TailFile.Rows tail, Manifest m) throws SegmentFormat.CorruptException {
        Set<Long> seen = new HashSet<>();
        for (int r = 0; r < tail.size(); r++) {
            long id = tail.ids()[r];
            if (!seen.add(id)) throw new SegmentFormat.CorruptException("the tail holds id " + id + " twice", "TAIL");
            if (m.epoch() != Manifest.NONE && id > m.hwm()) {
                throw new SegmentFormat.CorruptException("the tail holds id " + id + " above the high-water id " + m.hwm(), "TAIL");
            }
            for (int i = 0; i < segs.size(); i++) {
                Segment s = segs.get(i);
                int ix = s.indexOf(id);
                if (ix < 0) continue;
                int row = s.g.sortedRows[ix];
                if ((hidden[i][row >>> 6] & (1L << row)) == 0L || s.vers[ix] >= tail.vers()[r]) {
                    throw new SegmentFormat.CorruptException("a segment holds a visible or a newer copy of id " + id + ", which the tail holds", "TAIL");
                }
            }
        }
    }

    // ---- reports ----

    @Override
    public long bytesHeld() {
        View v = view;
        long b = 512 + 4 * 16 + (4L + 4 + 8 + 8) * taskKind.length; // the object and its task log
        b += tailBytes(v.active);
        if (v.frozen != null) b += tailBytes(v.frozen);
        for (Segment s : v.segs) b += s.bytes();
        return b;
    }

    private long tailBytes(Tail t) {
        return t.flat.bytesHeld();
    }

    public Stats stats() {
        View v = view;
        final long a = addsCount,
            sv = sealedVectors.get(),
            mv = mergedVectors.get();
        final int tc = taskCount; // published task slots only
        return new Stats(
            seals.get(),
            merges.get(),
            pendingTail(),
            v.segs.length,
            bytesHeld(),
            sealNanos.get() / 1_000_000L,
            mergeNanos.get() / 1_000_000L,
            hiddenRows(v.segs),
            failures.get(),
            live.get(),
            backpressure.get(),
            sealedVectors.get(),
            mergedVectors.get(),
            sizesOf(v),
            a,
            a > 0 ? (double) mv / a : 0.0,
            a > 0 ? (double) (sv + mv) / a : 0.0,
            maxSealNanos.get() / 1_000_000L,
            maxMergeNanos.get() / 1_000_000L,
            Arrays.copyOf(taskKind, tc),
            Arrays.copyOf(taskStart, tc),
            Arrays.copyOf(taskEnd, tc),
            Arrays.copyOf(taskRows, tc),
            taskDropped.get(),
            bigMerges.get(),
            bigMergedVectors.get()
        );
    }

    /** The layout of one segment: its rows, the rows hidden by deletes, whether its fp32 vectors are mapped from a file, and whether it has SQ8 codes. */
    public record SegmentLayout(int rows, int hidden, boolean mapped, boolean sq8) {}

    /** the layout of each segment of the current view, oldest first (issue #329: a gate run records which storage and codes the automatic choice made) */
    public List<SegmentLayout> segmentLayouts() {
        Segment[] segs = view.segs;
        List<SegmentLayout> out = new ArrayList<>(segs.length);
        for (Segment s : segs) out.add(new SegmentLayout(s.n, s.dead, s.mapped(), s.g.codes != null));
        return Collections.unmodifiableList(out);
    }

    /** rows of each segment of the current view, oldest first (a fresh array; the segments are immutable) */
    public int[] segmentSizes() {
        return sizesOf(view);
    }

    private static int[] sizesOf(View v) {
        int[] r = new int[v.segs.length];
        for (int i = 0; i < r.length; i++) r[i] = v.segs[i].n;
        return r;
    }

    /**
     * Closes the tier: later calls that read or change vectors or files throw {@link ClosedException}, a build that runs stops, the segment
     * files that a {@code MAPPED} tier wrote and no manifest named are deleted, and the lock of the directory is released. A standalone tier stops its worker thread. A hosted tier waits (up to 30 s) for a build that holds the work
     * lock, and a task that the executor has not started yet does nothing when it starts. A second call is harmless.
     */
    @Override
    public void close() {
        closed = true;
        try {
            if (hosted) {
                if (work.tryLock(30, TimeUnit.SECONDS)) work.unlock();
            } else {
                wake.release();
                worker.interrupt();
                worker.join(30_000L);
            }
        } catch (InterruptedException e) {
            Thread.currentThread().interrupt();
        }
        mu.lock(); // after a checkpoint that is running: it publishes under the lock of the directory
        try {
            share.drop();
            sharedSegs = null;
            List<Spill> unnamed = new ArrayList<>();
            synchronized (spills) {
                for (Spill sp : spills) if (!sp.building) unnamed.add(sp);
            }
            for (Spill sp : unnamed) discard(sp); // no manifest names them, while the directory is still this tier's
            if (dirLock != null) dirLock.close();
            dirLock = null;
        } finally {
            mu.unlock();
        }
    }
}
