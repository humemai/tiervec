package ai.humem.tiervec;

import java.util.function.LongPredicate;

/**
 * What a search with a context does, for the Rust test {@code java_search_contexts_give_equal_results} (issue #418, phase 6). A tier of three
 * sources (two segments and a tail) is built from fixed vectors with one build thread; for each query, filter and freshness the probe writes the
 * result of a search without a context ({@code result}: ids and score bits, {@code exact}, tail rows scanned, segments), the number of polls of
 * a search that never stops ({@code polls}), and the outcome of a search whose context stops at the Nth poll for every N up to that number
 * ({@code stop}: the status and the partial hits that a context that wants them gets). Equal numbers of polls and equal partial hits mean that
 * both builds ask the context at the same places. The arguments are the dimension, the metric, {@code sq8} or {@code plain}, and optionally
 * {@code tailsq8}: the tail then holds SQ8 codes ({@code tailQuant} SQ8), a scan of the codes with an fp32 rescore of 5 x k candidates, and a
 * second tier of 40 rows is searched with k 5 (codes) and k 10 (fp32 scan, as 5 x k reaches the rows) and its results are written ({@code small}).
 */
public final class SearchProbe {
    static long mix(long z) {
        z += 0x9E3779B97F4A7C15L;
        z = (z ^ (z >>> 30)) * 0xBF58476D1CE4E5B9L;
        z = (z ^ (z >>> 27)) * 0x94D049BB133111EBL;
        return z ^ (z >>> 31);
    }

    static float[] vec(long seed, long id, int dim) {
        long state = (seed << 32) + id;
        float[] v = new float[dim];
        for (int j = 0; j < dim; j++) {
            state = mix(state);
            v[j] = (float) ((int) (state >>> 40) - (1 << 23)) / (float) (1 << 23);
        }
        return v;
    }

    /** a context that stops at the Nth poll (1 is the first) and counts the polls */
    static final class Stopper implements SearchContext {
        final long at;
        long polls;

        Stopper(long at) {
            this.at = at;
        }

        @Override
        public boolean expired() {
            return ++polls >= at;
        }

        @Override
        public boolean partialWanted() {
            return true;
        }
    }

    static final class Sized implements SizedIdFilter {
        final java.util.Set<Long> ids;

        Sized(java.util.Set<Long> ids) {
            this.ids = ids;
        }

        @Override
        public boolean test(long id) {
            return ids.contains(id);
        }

        @Override
        public long allowedCount() {
            return ids.size();
        }
    }

    static String hits(Hit[] h) {
        StringBuilder sb = new StringBuilder();
        for (Hit x : h) sb.append(x.id()).append(':').append(Integer.toHexString(Float.floatToIntBits(x.score()))).append(',');
        return sb.toString();
    }

    public static void main(String[] a) throws Exception {
        int dim = Integer.parseInt(a[0]);
        Metric metric = Metric.valueOf(a[1]);
        boolean sq8 = a[2].equals("sq8");
        boolean tailSq8 = a.length > 3 && a[3].equals("tailsq8");
        TieredIndex.Config cfg = TieredIndex.Config.defaults().withBuildThreads(1).withTail(100_000, 0).withMaxSegments(10)
                .withMergeTriggerRatio(0) // no size-ratio merge: the worker must not change the segments between two searches
                .withGraph(GraphIndex.Params.defaults().withM(8).withEfConstruction(48).withSq8(sq8));
        if (tailSq8) cfg = cfg.withTailQuant(Quant.SQ8);
        StringBuilder sb = new StringBuilder();
        try (TieredIndex t = new TieredIndex(dim, metric, cfg)) {
            for (long id = 0; id < 4000; id++) t.add(id, vec(1, id, dim));
            t.sealNow();
            for (long id = 10_000; id < 14_000; id++) t.add(id, vec(1, id, dim));
            t.sealNow();
            t.delete(5);
            for (long id = 20_000; id < 23_000; id++) t.add(id, vec(1, id, dim));
            t.add(7, vec(2, 7, dim)); // a replace: the copy in the first segment is hidden
            java.util.Set<Long> few = new java.util.TreeSet<>();
            for (long id = 0; id < 4000; id += 400) few.add(id);
            for (long id = 20_000; id < 23_000; id += 300) few.add(id);
            LongPredicate third = id -> id % 3 == 0;
            Object[][] filters = {{"none", null}, {"third", third}, {"sized", new Sized(few)}};
            for (int qi = 0; qi < 4; qi++) {
                float[] q = vec(9, 100 + qi, dim);
                for (Object[] f : filters) {
                    LongPredicate allow = (LongPredicate) f[1];
                    for (TieredIndex.Freshness fr : TieredIndex.Freshness.values()) {
                        String key = qi + "\t" + f[0] + "\t" + fr;
                        TieredIndex.SearchResult r = t.search(q, 10, allow, fr);
                        sb.append("result\t").append(key).append('\t').append(r.exact()).append('\t').append(r.tailScanned()).append('\t')
                                .append(r.segments()).append('\t').append(hits(r.hits())).append('\n');
                        Stopper never = new Stopper(Long.MAX_VALUE);
                        t.search(q, 10, allow, fr, never);
                        sb.append("polls\t").append(key).append('\t').append(never.polls).append('\n');
                        long step = Math.max(1, never.polls / 60);
                        for (long n = 1; n <= never.polls; n += step) {
                            Stopper s = new Stopper(n);
                            String out;
                            try {
                                t.search(q, 10, allow, fr, s);
                                out = "done\t";
                            } catch (SearchCancelledException e) {
                                out = "stopped\t" + hits(e.partialHits());
                            }
                            sb.append("stop\t").append(key).append('\t').append(n).append('\t').append(out).append('\n');
                        }
                    }
                }
            }
        }
        if (tailSq8) {
            try (TieredIndex t = new TieredIndex(dim, metric, cfg)) {
                for (long id = 0; id < 40; id++) t.add(id, vec(3, id, dim));
                t.delete(3);
                t.add(8, vec(4, 8, dim));
                for (int qi = 0; qi < 3; qi++) {
                    for (int k : new int[] {5, 10}) {
                        TieredIndex.SearchResult r = t.search(vec(9, 200 + qi, dim), k, null, TieredIndex.Freshness.FRESH);
                        sb.append("small\t").append(qi).append('\t').append(k).append('\t').append(r.exact()).append('\t').append(r.tailScanned()).append('\t')
                                .append(hits(r.hits())).append('\n');
                    }
                }
            }
        }
        System.out.print(sb);
    }
}
