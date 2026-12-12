package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertFalse;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.util.Random;
import org.junit.jupiter.api.Test;

/** A rebuild must settle the retrain trigger: when k-means leaves the lists skewed, adding one vector must not start another rebuild. */
class IvfRetrainSettlesTest {
    static final int DIM = 64;

    private static IvfIndex.Params params(int trainAt) {
        IvfIndex.Params p = new IvfIndex.Params();
        p.trainAt = trainAt;
        p.nlist = 20; // lists of about 100 vectors, above the 64 a list needs before skew counts
        p.skewRatio =
                1.2; // below what k-means gives on clustered data, as 8 is below what it gives on high-dimensional data
        p.minAddsForDrift = Integer.MAX_VALUE; // the drift trigger stays out of this test
        p.growthRatio = 100;
        return p;
    }

    @Test
    void skewLeftByTheBuildDoesNotRetrainAgain() {
        int n = 2000;
        float[][] a = IvfT.clustered(n + 50, DIM, 20, 1.0, 1, 2, 0f);
        IvfIndex ix = new IvfIndex(DIM, Metric.COSINE, params(n));
        for (int i = 0; i < n; i++) ix.add(i, a[i]);
        assertTrue(ix.isTrained());
        assertTrue(
                ix.listSkew() > 1.2 * 1.5, "the test needs k-means to leave skew above the bar, got " + ix.listSkew());
        assertFalse(ix.needsRetrain(), "right after the build, skew " + ix.listSkew());
        int built = ix.rebuildCount();
        for (int i = 0; i < 50; i++) {
            ix.add(n + i, a[n + i]);
            ix.retrainIfNeeded();
        }
        assertEquals(built, ix.rebuildCount(), "rebuilds while adding 50 vectors");
    }

    @Test
    void skewWorseThanTheBuildStillRetrains() {
        int n = 2000;
        float[][] a = IvfT.clustered(n, DIM, 20, 1.0, 1, 2, 0f);
        IvfIndex ix = new IvfIndex(DIM, Metric.COSINE, params(n));
        for (int i = 0; i < n; i++) ix.add(i, a[i]);
        assertFalse(ix.needsRetrain());
        Random r = new Random(7);
        for (int i = 0; i < 2500; i++) {
            float[] v = a[0].clone();
            for (int j = 0; j < DIM; j++) v[j] += (float) (r.nextGaussian() * 0.01);
            ix.add(n + i, v);
        }
        assertTrue(ix.needsRetrain(), "one list took 2500 more vectors, skew " + ix.listSkew());
    }
}
