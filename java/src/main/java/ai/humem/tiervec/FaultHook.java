package ai.humem.tiervec;

import java.io.IOException;

/**
 * A test seam in {@link Manifest#publish}: the publisher calls {@link #at} after each step of the publish order. A hook that throws stops
 * the publish at that point and leaves exactly the files a process kill after that step would leave. The publisher does no cleanup of its
 * own when it fails: {@link Manifest#gc} removes the files that the live manifest does not name, at the end of the next successful open
 * and after the next publish. A directory whose first publish was cut off before the rename has no manifest, so only a publish clears it.
 */
@Internal
public interface FaultHook {
    /** the points between the publish steps, in order */
    enum Step {
        /** the segment files are written and flushed (done by the caller before publish) */
        SEGMENTS_WRITTEN,
        /** the temporary generation file (manifest, tombstone section and tail section in one file) holds its bytes but they are not flushed yet */
        MANIFEST_TMP_WRITTEN,
        /** the temporary generation file is flushed */
        MANIFEST_TMP_SYNCED,
        /** the temporary generation file was renamed to its final name: the new generation is visible */
        MANIFEST_RENAMED,
        /** the directory is flushed after the rename */
        DIR_SYNCED_AFTER_RENAME
    }

    void at(Step step) throws IOException;

    /** no fault */
    FaultHook NONE = step -> {};
}
