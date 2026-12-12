package ai.humem.tiervec;

import java.util.concurrent.Executor;

/**
 * What a host that runs many indexes in one JVM gives each of them: the threads, the permission to build, the memory budget, and a place
 * for the statistics. A tier that is made with a host environment creates no thread, pool, or timer of its own: seals, merges, and the
 * parallel part of a build run as tasks of {@link #executor()}, and a seal, a merge, or a rebuild starts only with a permit of
 * {@link #acquireBuild}. The tier without one ({@link #standalone()}) keeps its own worker thread and build threads and is never refused.
 *
 * <p>Who triggers the work. After {@code add}, {@code delete}, and {@code apply} the tier looks whether a seal or a merge is due and submits
 * a task. What becomes due without a write (a seal by age, a retry after a refusal) needs a call: the tier asks {@link #schedule}, and a host
 * that has no timer there calls {@link TieredIndex#maintain()} from its own.
 *
 * <p>Two builds at once. When the tail fills during a long background merge, a thread of that merge seals it, inside the merge's task. The tier
 * then asks for a {@code SEAL} permit while it holds the {@code MERGE} permit. A host that refuses it keeps one build at a time, and writers
 * wait for the merge.
 *
 * <p>Every method is called by the library on the thread that needs the answer, sometimes while it holds a lock of the index: a method must
 * not block and must not call into the index. An executor may run a task on the calling thread. The parallel part of a build never waits for
 * a task that has not started, so an executor with one thread is enough. A writer that waits for room in the tail ({@code add} at the hard
 * tail limit, {@code awaitCapacity}) needs the executor to run the seal, so a host does not call these from the only thread of the executor. An executor that runs tasks on the calling thread makes the room on the thread of
 * {@code awaitCapacity}: it starts no step after the deadline, but a step that started finishes. {@code awaitIdle} runs no maintenance on its own thread: it waits
 * for the work that the writes, the host's timer ({@link #schedule}) and {@code maintain()} start.
 *
 * <p>Exact scans of a search (issue #321). When a search without a {@link SearchContext} has the exact scan to run in two or more segments (a filter
 * that allows a small share, see {@code filterScanBelow}, or a filter with a small count), the calling thread and tasks of this executor run the scans
 * together, one segment per claim. The caller waits only for scans that a task has claimed, so an executor with one thread, one that is busy, or one
 * that refuses the task gives the scans of the calling thread alone. The answer is the same whatever the number of threads. The allowed-id predicate is
 * then called from more than one thread at the same time, so it must be safe for that.
 */
public interface HostEnv {

    /** what a permit is asked for */
    enum BuildKind {
        SEAL,
        MERGE,
        REBUILD
    }

    /** the permission to run one build; the library closes it when the build has ended, whether it worked or not */
    interface Permit extends AutoCloseable {
        @Override
        void close();
    }

    /**
     * @return the executor that runs the tasks of the tier. An executor that accepts a task must run it. To refuse a task it must throw from
     *     {@code execute} (for example {@link java.util.concurrent.RejectedExecutionException}): the tier then frees its claim, reports
     *     {@code Health.FAILED} and tries again at the next write or timer tick. A task that is accepted and then dropped without running keeps
     *     the claim for good, so no later task is submitted and the background work stops (a {@code Runnable} has no drop hook, and the tier has
     *     no watchdog). A host that shuts down its executor while tasks are queued must close the index first.
     */
    Executor executor();

    /**
     * Asks to run one build. The estimate is arithmetic over the number of rows, the dimension, and the graph parameters: the graph being built
     * and its sealed copy, one block of 1,024 graph slots, and for a rebuild the vectors that it reads. The live peaks measured in results/13
     * stayed at or below it. A build that writes segment files counts a sealed copy without fp32 vectors, one segment under construction, and
     * the heap part of the segments finished before it; such a rebuild counts the input of one segment and asks again, after it closed the
     * permit, before each later segment. The live peaks of that layout are not measured. A change of the layout of a segment, which builds no
     * graph, asks for a {@code MERGE} permit with the bytes of the new codes or of the new vector array. The collector needs free heap above the live bytes: under G1 a host leaves about 1.75 times the estimate free
     * (issue 13).
     *
     * @param kind what is to be built
     * @param estimatedPeakBytes the memory that the build is expected to need at its peak, on top of what the index holds
     * @return a permit, or null to refuse: a background build is then asked for again later, and a call that builds on its own thread
     *         ({@code sealNow}, {@code mergeNow}, {@code rebuildFrom}) throws {@link BuildRefusedException}
     */
    Permit acquireBuild(BuildKind kind, long estimatedPeakBytes);

    /**
     * The heap bytes that this index should stay below, read at each decision (heap only: the native memory of the JVM comes on top of the maximum
     * heap, see "Memory budget and layout" in docs/DESIGN.md). It is the one setting that a host needs: under
     * {@link TieredIndex.VectorStorage#AUTO} the tier picks its layout and its segment size from it (see {@link TieredIndex}, "Memory budget").
     * It counts for this index alone; the tier also counts what the other tiers of the process leave of the maximum heap. A merge is deferred while {@code bytesHeld()} plus its
     * estimate is above it, a seal beside a running merge starts only when {@code bytesHeld()} plus both estimates fit, and a seal starts at a smaller tail so that the tail takes at most about an eighth of it. Without
     * {@code maxSegmentRows} it also sets the size limit of a segment (see {@link TieredIndex}, "Segment size"). It cannot shrink what
     * the rows themselves need in the smallest layout: under {@code AUTO} a rebuild or a merge that cannot fit is refused.
     *
     * @return the budget in bytes; {@link Long#MAX_VALUE} (the default) means none
     */
    default long memoryBudgetBytes() {
        return Long.MAX_VALUE;
    }

    /** @return a sink that the tier binds when it is made ({@link TieredIndex#bindMetrics}), or null (the default) for none */
    default MetricSink metrics() {
        return null;
    }

    /**
     * Runs a task of the tier after a delay, for a retry or a seal by age. The task is short: it submits work to the executor.
     *
     * <p>The task calls {@code maintain()}, which submits to {@link #executor()}. With an executor that runs tasks on the calling thread, the
     * maintenance then runs on the thread of the timer, which can wait for a lock of the index (a checkpoint) and run a build. A host whose timer thread
     * is shared with callbacks that must not wait pairs it with an executor that runs tasks on other threads.
     *
     * @param task the task
     * @param delayNanos how long to wait, in nanoseconds
     * @return true when the task was scheduled; false (the default) when the host has no timer for it
     */
    default boolean schedule(Runnable task, long delayNanos) {
        return false;
    }

    /** @return the environment of a tier that runs on its own: its own threads, no refusal, no budget */
    static HostEnv standalone() {
        return StandaloneEnv.INSTANCE;
    }
}
