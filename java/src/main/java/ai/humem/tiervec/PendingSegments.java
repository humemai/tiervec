package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Path;
import java.util.HashMap;
import java.util.Map;
import java.util.TreeSet;

/**
 * The segment ids of this process that are taken and that no manifest has to name yet, per directory: a segment file that a tier wrote when it
 * built the segment and that waits for a checkpoint (#327), and the files that a checkpoint is writing. {@link Manifest#gc} keeps them, so the
 * checkpoint or the open of another tier of this process neither deletes such a file nor writes another one under its id. Other processes are
 * kept out of the directory by {@link DirectoryLock}. Nothing is saved: after the process has ended, the next open removes the files.
 */
final class PendingSegments {

    private PendingSegments() {}

    /** by the real path of the directory; guarded by the monitor of the class */
    private static final Map<Path, TreeSet<Long>> HELD = new HashMap<>();

    /** the key of a directory */
    static Path key(Path dir) {
        try {
            return dir.toRealPath();
        } catch (IOException gone) {
            return dir.toAbsolutePath().normalize();
        }
    }

    /**
     * Takes a segment id of {@code dir}: at least {@code floor}, above every segment file in the directory and above every id taken there.
     * The caller releases it when a manifest names the file, or after it has deleted the file or given it up.
     */
    static synchronized long reserve(Path dir, long floor) throws IOException {
        Path key = key(dir);
        long id = Math.max(floor, Manifest.highestOnDisk(dir)[1] + 1);
        TreeSet<Long> held = HELD.get(key);
        if (held != null) id = Math.max(id, held.last() + 1);
        HELD.computeIfAbsent(key, k -> new TreeSet<>()).add(id);
        return id;
    }

    static synchronized void release(Path key, long id) {
        TreeSet<Long> held = HELD.get(key);
        if (held != null && held.remove(id) && held.isEmpty()) HELD.remove(key);
    }

    static synchronized boolean holds(Path key, long id) {
        TreeSet<Long> held = HELD.get(key);
        return held != null && held.contains(id);
    }
}
