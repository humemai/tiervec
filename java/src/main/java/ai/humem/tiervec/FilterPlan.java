package ai.humem.tiervec;

import java.util.function.IntPredicate;
import java.util.function.IntToLongFunction;
import java.util.function.LongPredicate;

/**
 * Plan of a filtered graph search: walk the graph, or scan the allowed ids exactly from the start.
 * A filtered walk that passes its visit budget is followed by the exact scan, which then runs on top of what the walk has spent. So is any
 * walk that ends with fewer than {@code k} hits while it may not have seen every row.
 * When the allowed share is small, the scan alone is cheaper and exact. The share is estimated from a fixed-size sample of the id slots, so
 * the cost of the estimate does not grow with the index (SAMPLE predicate calls) and the host does not have to count its allowed ids.
 */
final class FilterPlan {

    /** predicate calls spent on the estimate; an index with fewer id slots is sampled completely */
    static final int SAMPLE = 256;
    /**
     * The default scan-first threshold ({@code filterScanBelow}) of {@link GraphIndex}, {@link SealedGraph} and {@link TieredIndex}. It passed
     * a timed study against 0 on sealed graphs and a tier of sealed segments (issue #12, results/12/below), and with {@link #walkFirst} a
     * check against 0 in both ports that also covers filters that allow exactly the rows nearest the query (issue #298, results/298w); 0 turns
     * the plan off.
     */
    static final double DEFAULT_BELOW = 0.02;
    private static final double PHI = 0.6180339887498949;
    /**
     * Walk first (issue #298), on by default. With a threshold above 0, a filtered search of a {@link SealedGraph} (also a segment of a
     * {@link TieredIndex}) walks first, and takes the sample (and the scan when the sample says so) only when the walk has asked the filter
     * more than {@link #WALK_FIRST} times {@code ef} and has not ended. Its hits are those of the walk at 0 whenever the scan does not answer.
     * Off, the sample comes before the walk, the plan of results/12/below, results/280 and results/298: only the benches and tests turn it
     * off, to compare. {@link GraphIndex} keeps that plan either way.
     */
    static volatile boolean walkFirst = true;
    /** the filter calls per {@code ef} that a walk first may spend before it takes the sample; the choice is explained in results/298w/README.md */
    static final int WALK_FIRST = 5;

    private FilterPlan() {}

    static void check(double below) {
        if (!(below >= 0 && below <= 1)) throw new IllegalArgumentException("filterScanBelow must be in [0, 1], got " + below);
    }

    /**
     * True when the filter says that it allows at most {@code ef} ids ({@link SizedIdFilter}): the caller scans exactly and does not walk. A
     * count of 0 is true as well, so that a wrong count never changes which ids a search may return.
     */
    static boolean smallByHint(LongPredicate allow, int ef) {
        if (!(allow instanceof SizedIdFilter sized)) return false;
        long count = sized.allowedCount();
        return count >= 0 && count <= ef;
    }

    /**
     * True when the sampled live slots pass the filter at a share of at most {@code below}: the caller scans exactly.
     * The slots are spread over [0, slots) with a golden-ratio sequence, so the sample is the same for every query and does not line up
     * with a regular pattern of ids. When no sampled slot is live the answer is false (the walk handles an empty index).
     */
    static boolean scanFirst(double below, int slots, IntPredicate live, IntToLongFunction idOf, LongPredicate allow) {
        return allow != null && scanFirst(below, slots, live, o -> allow.test(idOf.applyAsLong(o)));
    }

    /** the same for a caller that decides by the slot whether it passes */
    static boolean scanFirst(double below, int slots, IntPredicate live, IntPredicate passes) {
        if (below <= 0 || slots <= 0) return false;
        int m = Math.min(SAMPLE, slots);
        int seen = 0,
            pass = 0;
        for (int j = 0; j < m; j++) {
            int o = m == slots ? j : Math.min(slots - 1, (int) ((((j + 0.5) * PHI) % 1.0) * slots));
            if (!live.test(o)) continue;
            seen++;
            if (passes.test(o)) pass++;
        }
        return seen > 0 && pass <= below * seen;
    }
}
