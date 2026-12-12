package ai.humem.tiervec;

import org.junit.jupiter.api.BeforeAll;
import org.junit.jupiter.api.condition.DisabledOnOs;
import org.junit.jupiter.api.condition.OS;

/**
 * The tests of {@link TierCorruptionTest} with tiers that open their segments mapped (#27). Not run on Windows: they delete segment files
 * right after an open, while a file can still be mapped, and that was not checked there. {@link MappedVectorsTest} runs there.
 */
@DisabledOnOs(
        value = OS.WINDOWS,
        disabledReason = "these tests change files that can still be mapped, which was not checked on Windows")
class MappedTierCorruptionTest extends TierCorruptionTest {
    @BeforeAll
    static void useTheMappedReader() {
        TestReaders.storage = TieredIndex.VectorStorage.MAPPED;
    }
}
