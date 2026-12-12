package ai.humem.tiervec;

import static org.junit.jupiter.api.Assertions.assertEquals;
import static org.junit.jupiter.api.Assertions.assertNotNull;
import static org.junit.jupiter.api.Assertions.assertNull;
import static org.junit.jupiter.api.Assertions.assertTrue;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.List;
import java.util.Map;
import java.util.TreeSet;
import java.util.stream.Stream;
import org.junit.jupiter.api.AfterEach;
import org.junit.jupiter.api.Test;
import org.junit.jupiter.api.io.TempDir;

/**
 * Step 0 of the ArcadeDB integration (issue #78, docs/ARCADEDB-INTEGRATION.md, risk 2): a host whose records go back in time while the index
 * directory stays where it was (a restore, a point-in-time recovery, a snapshot install). The host's records are the truth. Discarding the
 * directory gives exactly the host's live set. Keeping it loses the live records whose delete the library had persisted, which is why an adapter
 * has to discard the directory on every rewind: an epoch stored inside the host's data cannot see a rewind, because it is rewound too.
 */
class RewindingHostTest {
    static final int DIM = 16;
    static final Metric METRIC = Metric.L2;
    static final long EPOCH = 7;
    static final long[] DELETED = {5, 17, 100};

    @TempDir
    Path dir;

    private final List<TieredIndex> opened = new ArrayList<>();

    @AfterEach
    void closeAll() {
        for (TieredIndex t : opened) t.close();
    }

    private TieredIndex open(RecordSource h) {
        TieredIndex t = TieredIndex.open(dir, DIM, METRIC, FakeHost.cfg(), h);
        opened.add(t);
        return t;
    }

    /** the host's rewind point (200 records), then more writes, three deletes among them, that the library applies, compacts and checkpoints; then the host goes back */
    private FakeHost rewound() throws IOException {
        FakeHost h = new FakeHost(DIM, 21, EPOCH);
        h.commit(200);
        h.flush();
        int mark = h.mark();
        TieredIndex t = open(h);
        assertNotNull(t.openFallbackCause(), "an empty directory gives a cold index");
        t.sealNow();
        t.checkpoint(dir);
        FakeHost.Txn later = h.commit(30, DELETED); // ids 201 to 230, and three deletes
        h.flush();
        t.apply(FakeHost.batch(later));
        t.sealNow();
        t.mergeNow();
        assertTrue(t.awaitIdle(60_000));
        t.checkpoint(dir); // the deletes are persisted: no segment holds the three rows any more
        t.close();
        opened.remove(t);
        h.rewindTo(mark);
        h.commit(30); // ids 201 to 230 again, for other vectors
        h.flush();
        assertEquals(230, h.live().size());
        return h;
    }

    /** the live ids of the host that the tier does not return with the host's vector */
    private static TreeSet<Long> lost(TieredIndex t, FakeHost h) {
        TreeSet<Long> out = new TreeSet<>();
        for (Map.Entry<Long, float[]> e : h.live().entrySet()) {
            final long target = e.getKey();
            Hit[] r = t.search(e.getValue(), 1, id -> id == target);
            if (r.length != 1 || Math.abs(r[0].score() - TierT.score(METRIC, e.getValue(), e.getValue())) > 1e-3f)
                out.add(target);
        }
        return out;
    }

    private void discardDirectory() throws IOException {
        try (Stream<Path> s = Files.walk(dir)) {
            for (Path p : s.sorted((a, b) -> b.compareTo(a)).toList()) {
                if (!p.equals(dir)) Files.delete(p);
            }
        }
    }

    @Test
    void discardingTheDirectoryGivesTheHostsLiveSet() throws IOException {
        FakeHost h = rewound();
        discardDirectory();
        TieredIndex u = open(h);
        assertNotNull(u.openFallbackCause(), "an empty directory gives a cold index, built from the host's records");
        FakeHost.assertMatches(u, h, METRIC, "after the rewind, directory discarded");
        assertEquals(new TreeSet<Long>(), lost(u, h));
    }

    @Test
    void keepingTheDirectoryLosesTheRecordsWhoseDeleteWasPersisted() throws IOException {
        FakeHost h = rewound();
        TieredIndex u = open(
                withRecoveredMax(h, 200)); // the maximum the host found at the rewind, before it minted the new records
        assertNull(u.openFallbackCause(), "the epoch is the same: nothing tells the library that the host went back");
        TreeSet<Long> want = new TreeSet<>();
        for (long id : DELETED) want.add(id);
        assertEquals(
                want,
                lost(u, h),
                "the three records are live in the host and never found: the loss that the adapter must prevent");
        assertEquals(227, u.size());
        // the rows above the recovered maximum are dropped and replayed, so the reused ids hold the host's new vectors
        // and nothing else is wrong
        for (long id = 201; id <= 230; id++) assertTrue(!lost(u, h).contains(id));
    }

    /** the adapter's check of a hit: the host loads the record behind the id and compares its vector with the one the index scored */
    private static int staleHits(TieredIndex t, FakeHost h) {
        int stale = 0;
        Map<Long, float[]> live = h.live();
        for (long id = 201; id <= 230; id++) {
            float[] q = live.get(id);
            for (Hit hit : t.search(q, 10, null)) {
                float[] rec = live.get(hit.id());
                if (rec == null || Math.abs(hit.score() - TierT.score(METRIC, q, rec)) > 1e-3f) stale++;
            }
        }
        return stale;
    }

    /** the same record source, with another recovered maximum: a host error that the library cannot see */
    private static RecordSource withRecoveredMax(FakeHost h, long max) {
        return new RecordSource() {
            public long epoch() {
                return h.epoch();
            }

            public long recoveredMax() {
                return max;
            }

            public boolean isLive(long id) {
                return h.isLive(id);
            }

            public Iterable<TieredIndex.IdVector> liveAbove(long id) {
                return h.liveAbove(id);
            }

            public Iterable<TieredIndex.IdVector> allLive() {
                return h.allLive();
            }
        };
    }

    @Test
    void aHitWhoseRecordIdWasReusedIsCaughtByTheHostsCheckOfTheRecord() throws IOException {
        FakeHost h = rewound();
        // the host passes the maximum it holds now (230, it minted before it opened the index): the persisted rows
        // under the reused ids stay,
        // and the adapter's check of the record behind a hit sees them
        TieredIndex bad = open(h);
        assertTrue(staleHits(bad, h) > 0, "ids 201 to 230 return the vectors of the lost timeline");
        bad.close();
        opened.remove(bad);
        // the maximum found at the rewind: the library drops those rows before it reports ready, and no hit is stale
        TieredIndex ok = open(withRecoveredMax(h, 200));
        assertEquals(0, staleHits(ok, h));
    }
}
