package ai.humem.tiervec;

import com.arcadedb.database.Database;
import com.arcadedb.database.DatabaseFactory;
import com.arcadedb.database.Identifiable;
import com.arcadedb.graph.MutableVertex;
import com.arcadedb.index.IndexCursor;
import com.arcadedb.query.sql.executor.ResultSet;
import java.io.IOException;
import java.io.UncheckedIOException;
import java.nio.file.Files;
import java.nio.file.Path;
import java.util.ArrayList;
import java.util.Comparator;
import java.util.List;
import java.util.Map;
import java.util.Set;
import java.util.function.LongPredicate;
import java.util.stream.Stream;

/**
 * The ArcadeDB arm of the timed churn study (humemai/tiervec#632, research/632-churn): ArcadeDB's {@code LSM_VECTOR} index, the vector index
 * that ArcadeDB ships, driven through its embedded Java API and its SQL as a host application would. It is not compiled by Maven; it needs the
 * jars of the profile {@code bench-arcadedb} of the pom, and {@link MemoryArm} reaches it by reflection.
 *
 * <p>One vertex type {@code Doc} with {@code id} (unique index) and {@code embedding} (ARRAY_OF_FLOATS) under {@code CREATE INDEX ... LSM_VECTOR
 * METADATA {dimensions, similarity: 'COSINE'}}, and nothing else set: the index runs with the defaults of its documentation (beam, connections,
 * rebuild thresholds). A write is one transaction (create, update the vector of the vertex found by its id, or delete it) and is committed
 * before the call returns, so the next search sees it. A search is {@code SELECT expand(vectorNeighbors('Doc[embedding]', ?, k))} with no
 * fourth argument, so the beam is the default one. During the load (before the timed window) the writes are committed in groups of 1,000,
 * because that is how a host loads rows in bulk; the churn that follows is one transaction per write.
 *
 * <p>The database lives in a new folder under the directory of the system property {@code churn.work} (default: the temporary directory) and is
 * removed on close. It is not an in-memory database: ArcadeDB keeps its pages in files and its own caches.
 */
final class ArcadeMemoryArm implements MemoryArm {

    /** the only settings of the arm: ones that the ArcadeDB documentation lists for the index; none by default */
    private static final Set<String> SETTINGS = Set.of("maxConnections", "beamWidth", "efSearch");

    private final DatabaseFactory factory;
    private final Database db;
    private final Path dir;
    private final String efSearch;
    private boolean loading;
    private int pending;

    ArcadeMemoryArm(int dim, Map<String, String> settings) {
        for (String key : settings.keySet()) {
            if (!SETTINGS.contains(key)) throw new IllegalArgumentException("the arm arcadedb has no setting '" + key + "' (" + SETTINGS + ")");
        }
        StringBuilder meta = new StringBuilder("dimensions: " + dim + ", similarity: 'COSINE'");
        for (String key : List.of("maxConnections", "beamWidth")) {
            if (settings.containsKey(key)) meta.append(", ")
                .append(key)
                .append(": ")
                .append(Integer.parseInt(settings.get(key)));
        }
        efSearch = settings.containsKey("efSearch") ? String.valueOf(Integer.parseInt(settings.get("efSearch"))) : null;
        try {
            Path base = Path.of(System.getProperty("churn.work", System.getProperty("java.io.tmpdir")));
            Files.createDirectories(base);
            dir = Files.createTempDirectory(base, "arcadedb-arm-");
        } catch (IOException e) {
            throw new UncheckedIOException(e);
        }
        factory = new DatabaseFactory(dir.resolve("db").toString());
        db = factory.create();
        db.command("sql", "CREATE VERTEX TYPE Doc");
        db.command("sql", "CREATE PROPERTY Doc.id LONG");
        db.command("sql", "CREATE PROPERTY Doc.embedding ARRAY_OF_FLOATS");
        db.command("sql", "CREATE INDEX ON Doc (id) UNIQUE");
        db.command("sql", "CREATE INDEX ON Doc (embedding) LSM_VECTOR METADATA {" + meta + "}");
    }

    @Override
    public void beginLoad() {
        loading = true;
        pending = 0;
        db.begin();
    }

    @Override
    public void endLoad() {
        if (db.isTransactionActive()) db.commit();
        loading = false;
    }

    private void write(Runnable body) {
        if (loading) {
            body.run();
            if (++pending >= 1000) {
                db.commit();
                db.begin();
                pending = 0;
            }
        } else {
            db.transaction(body::run);
        }
    }

    private Identifiable find(long id) {
        IndexCursor c = db.lookupByKey("Doc", "id", id);
        return c.hasNext() ? c.next() : null;
    }

    @Override
    public void put(long id, float[] v) {
        write(() -> {
            Identifiable found = find(id);
            if (found != null) {
                MutableVertex m = found.asVertex().modify();
                m.set("embedding", v);
                m.save();
            } else {
                db.newVertex("Doc").set("id", id).set("embedding", v).save();
            }
        });
    }

    @Override
    public void delete(long id) {
        write(() -> {
            Identifiable found = find(id);
            if (found != null) found.asVertex().delete();
        });
    }

    @Override
    public Hit[] search(float[] q, int k, LongPredicate allow) {
        if (allow != null) throw new UnsupportedOperationException("the churn study has no filtered search");
        String sql =
            efSearch == null
                ? "SELECT expand(vectorNeighbors('Doc[embedding]', ?, ?))"
                : "SELECT expand(vectorNeighbors('Doc[embedding]', ?, ?, " + efSearch + "))";
        List<Hit> hits = new ArrayList<>(k);
        try (ResultSet rs = db.query("sql", sql, q, k)) {
            while (rs.hasNext()) {
                Number id = rs.next().getProperty("id");
                hits.add(new Hit(id.longValue(), 0f));
            }
        }
        return hits.toArray(new Hit[0]);
    }

    @Override
    public long bytesHeld() {
        return 0;
    }

    @Override
    public String about() {
        return "ArcadeDB " + com.arcadedb.Constants.getVersion() + " LSM_VECTOR cosine, defaults" + (efSearch == null ? "" : ", efSearch=" + efSearch);
    }

    @Override
    public void close() {
        try {
            if (db.isTransactionActive()) db.rollback();
            db.close();
            factory.close();
        } finally {
            try (Stream<Path> s = Files.walk(dir)) {
                s.sorted(Comparator.reverseOrder()).forEach(p -> p.toFile().delete());
            } catch (IOException e) {
                throw new UncheckedIOException(e);
            }
        }
    }
}
