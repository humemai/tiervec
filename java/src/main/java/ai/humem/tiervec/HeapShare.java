package ai.humem.tiervec;

import java.lang.ref.PhantomReference;
import java.lang.ref.Reference;
import java.lang.ref.ReferenceQueue;
import java.util.Set;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.atomic.LongAdder;

/**
 * The heap that the tiers of this process say they hold, so that a tier sizes its segments and picks its layout from what the others leave
 * free (#325). Each tier reports its own figure when its segments change and when its tail has grown by a step; the figure of a tier that is
 * closed, or that the garbage collector has freed, leaves the sum. It starts no thread: a read removes the freed ones.
 */
final class HeapShare {

    private HeapShare() {}

    private static final LongAdder TOTAL = new LongAdder();
    private static final ReferenceQueue<Object> FREED = new ReferenceQueue<>();
    /** keeps the references reachable until they are dropped */
    private static final Set<Part> PARTS = ConcurrentHashMap.newKeySet();

    /** the part of one tier; it does not keep the tier reachable */
    static final class Part extends PhantomReference<Object> {

        private long bytes; // guarded by this
        private boolean dropped; // guarded by this

        private Part(Object owner) {
            super(owner, FREED);
        }

        synchronized long bytes() {
            return bytes;
        }

        /** the tier holds {@code now} bytes */
        synchronized void report(long now) {
            if (dropped) return;
            PARTS.add(this);
            TOTAL.add(now - bytes);
            bytes = now;
        }

        /** the tier holds nothing any more, and reports no more */
        synchronized void drop() {
            report(0L);
            dropped = true;
            PARTS.remove(this);
        }
    }

    static Part part(Object owner) {
        return new Part(owner);
    }

    /** what all tiers of the process report */
    static long total() {
        for (Reference<?> gone = FREED.poll(); gone != null; gone = FREED.poll()) ((Part) gone).drop();
        return Math.max(0L, TOTAL.sum());
    }
}
