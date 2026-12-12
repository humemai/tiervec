package ai.humem.tiervec;

import java.util.Arrays;
import java.util.IdentityHashMap;
import java.util.Locale;
import java.util.Map;

/**
 * The allowed set of a filtered search of the agent-memory benchmark (docs/AGENT-MEMORY-BENCHMARK.md, issue #159): which of the live rows
 * a search may return. It is a function of the filter, the query, and the live rows alone, so every arm gets the same set. The set has
 * {@code max(1, round(share * live))} rows. {@code RANDOM} takes the rows with the smallest hash of salt and id. {@code NEAR} takes whole
 * clusters, the one of the query first and then outward by the cosine of the centres, and {@code FAR} takes them the other way round; the
 * cluster that the share cuts gives its rows with the smallest hashes. The cluster of a row or a query is the nearest centre of the
 * generated data.
 */
record RowFilter(Rows rows, double share, long salt) {
    /** which rows are allowed first; the ordinal is the byte in the runbook file */
    enum Rows {
        RANDOM,
        NEAR,
        FAR;

        String key() {
            return name().toLowerCase(Locale.ROOT);
        }
    }

    /** the allowed shares of the benchmark; with the kinds of rows they are the cells that filtered searches are counted in */
    private static final double[] SHARES = {0.5, 0.1, 0.01, 0.001};

    static final int CELLS = Rows.values().length * SHARES.length;

    RowFilter {
        if (rows == null || !(share > 0 && share <= 1))
            throw new IllegalArgumentException("bad filter: rows " + rows + ", share " + share);
    }

    /** the filter of a cell, 0 to {@code CELLS - 1} */
    static RowFilter cell(int cell, long salt) {
        return new RowFilter(Rows.values()[cell / SHARES.length], SHARES[cell % SHARES.length], salt);
    }

    /** the cell of this filter; a share that is not one of the benchmark's has none */
    int cell() {
        for (int i = 0; i < SHARES.length; i++) if (SHARES[i] == share) return rows.ordinal() * SHARES.length + i;
        throw new IllegalStateException("the share " + share + " is not one of the benchmark's");
    }

    /** the salt of the {@code n}-th filtered search of a collection */
    static long salt(long seed, int collection, long n) {
        return Bench.mix(Bench.mix(Bench.mix(seed) + collection) + n);
    }

    /** the salt of the filtered searches of one query of a checkpoint; the shares of one kind therefore give nested sets */
    static long checkpointSalt(long seed, int collection, int checkpoint, int query) {
        return salt(seed, collection, -1 - (((long) checkpoint << 32) | query));
    }

    /** the allowed rows among {@code live} rows */
    int count(int live) {
        return (int) Math.min(live, Math.max(1, Math.round(share * live)));
    }

    /** the clusters of one collection: its centres, and the nearest one of every row that was asked for */
    static final class Clusters {
        private final float[][] centres;
        private final Map<float[], Integer> rows = new IdentityHashMap<>();

        Clusters(float[][] centres) {
            this.centres = centres;
        }

        private int of(float[] row) {
            return rows.computeIfAbsent(row, v -> GraphShape.cluster(v, centres));
        }

        /** by cluster, its place when the clusters are taken from the one of the query outward, or with {@code farFirst} the other way round */
        private int[] places(float[] q, boolean farFirst) {
            float[] own = centres[GraphShape.cluster(q, centres)];
            double[] like = new double[centres.length];
            for (int c = 0; c < like.length; c++) like[c] = LiveRows.cosine(own, centres[c]);
            int[] places = new int[like.length];
            for (int c = 0; c < like.length; c++) {
                int before = 0;
                for (int o = 0; o < like.length; o++) if (like[o] > like[c] || like[o] == like[c] && o < c) before++;
                places[c] = farFirst ? like.length - 1 - before : before;
            }
            return places;
        }
    }

    /** the allowed ids of a search for {@code q} over these rows, in increasing order */
    long[] allowed(LiveRows live, float[] q, Clusters clusters) {
        long[] ids = live.ids();
        int n = count(ids.length);
        if (n == 0) return new long[0];
        int[] place = new int[ids.length];
        int[] size = new int[rows == Rows.RANDOM ? 1 : clusters.centres.length];
        int[] places = rows == Rows.RANDOM ? null : clusters.places(q, rows == Rows.FAR);
        for (int i = 0; i < ids.length; i++) {
            if (places != null) place[i] = places[clusters.of(live.vector(ids[i]))];
            size[place[i]]++;
        }
        int cut = 0, whole = 0; // the places before cut are taken whole
        while (whole + size[cut] < n) whole += size[cut++];
        long[] hashes = new long[size[cut]];
        for (int i = 0, h = 0; i < ids.length; i++) if (place[i] == cut) hashes[h++] = hash(ids[i]);
        Arrays.sort(hashes);
        long last = hashes[
                n - whole - 1]; // the hashes of different ids differ, so this takes exactly the rows that are missing
        long[] allowed = new long[n];
        for (int i = 0, a = 0; i < ids.length; i++)
            if (place[i] < cut || place[i] == cut && hash(ids[i]) <= last) allowed[a++] = ids[i];
        return allowed;
    }

    private long hash(long id) {
        return Bench.mix(salt + id);
    }
}
