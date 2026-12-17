package ai.humem.tiervec.ffm;

import java.io.IOException;
import java.io.InputStream;
import java.lang.foreign.Arena;
import java.lang.foreign.SymbolLookup;
import java.nio.file.Files;
import java.nio.file.Path;
import java.nio.file.StandardCopyOption;
import java.security.MessageDigest;
import java.util.HexFormat;
import java.util.Locale;

/**
 * Finds the native library of this platform in the class path (resource {@code /native/<platform>/<file>}), copies it once to a temp
 * folder named by its SHA-256, and opens it with {@link SymbolLookup#libraryLookup(Path, Arena)}. No dependencies; JDK 22 or newer.
 * The layout is specified in docs/ARCADEDB-INTEGRATION.md, "Packaging". The system property {@code tiervec.native.path} names a
 * library file to load instead (development and GraalVM native image, where the library sits beside the binary).
 */
public final class TiervecNative {
    private TiervecNative() {}

    /** The platform folder: {@code linux-x86_64}, {@code linux-aarch64-musl}, {@code macos-aarch64}, {@code windows-x86_64}, ... */
    public static String platform() {
        String os = System.getProperty("os.name", "").toLowerCase(Locale.ROOT);
        String arch = System.getProperty("os.arch", "").toLowerCase(Locale.ROOT);
        String cpu = switch (arch) {
            case "amd64", "x86_64" -> "x86_64";
            case "aarch64", "arm64" -> "aarch64";
            default -> throw new UnsupportedOperationException("tiervec has no native library for os.arch=" + arch);
        };
        if (os.startsWith("linux")) return "linux-" + cpu + (isMusl() ? "-musl" : "");
        if (os.startsWith("mac") || os.startsWith("darwin")) return "macos-" + cpu;
        if (os.startsWith("windows")) return "windows-" + cpu;
        throw new UnsupportedOperationException("tiervec has no native library for os.name=" + os);
    }

    /** The file name inside the platform folder. */
    public static String fileName() {
        String os = System.getProperty("os.name", "").toLowerCase(Locale.ROOT);
        if (os.startsWith("windows")) return "tiervec.dll";
        if (os.startsWith("mac") || os.startsWith("darwin")) return "libtiervec.dylib";
        return "libtiervec.so";
    }

    // musl systems have the loader /lib/ld-musl-<arch>.so.1; a glibc system (even with musl installed beside it) is told by its own loader
    private static boolean isMusl() {
        try (var files = Files.list(Path.of("/lib"))) {
            return files.anyMatch(p -> p.getFileName().toString().startsWith("ld-musl-"))
                    && !Files.exists(Path.of("/lib64/ld-linux-x86-64.so.2"))
                    && !Files.exists(Path.of("/lib/ld-linux-aarch64.so.1"));
        } catch (IOException e) {
            return false;
        }
    }

    /** Extracts (once) and opens the library. The returned lookup lives as long as the JVM. */
    public static SymbolLookup load() throws IOException {
        String override = System.getProperty("tiervec.native.path");
        if (override != null) return SymbolLookup.libraryLookup(Path.of(override), Arena.global());
        String resource = "/native/" + platform() + "/" + fileName();
        byte[] bytes;
        try (InputStream in = TiervecNative.class.getResourceAsStream(resource)) {
            if (in == null) throw new IOException("native library not in the class path: " + resource);
            bytes = in.readAllBytes();
        }
        String hash;
        try {
            hash = HexFormat.of().formatHex(MessageDigest.getInstance("SHA-256").digest(bytes)).substring(0, 16);
        } catch (java.security.NoSuchAlgorithmException e) {
            throw new IllegalStateException(e);
        }
        Path dir = Path.of(System.getProperty("java.io.tmpdir"), "tiervec-native-" + hash);
        Path target = dir.resolve(fileName());
        if (!Files.exists(target)) {
            Files.createDirectories(dir);
            Path tmp = Files.createTempFile(dir, "part", ".tmp");
            Files.write(tmp, bytes);
            Files.move(tmp, target, StandardCopyOption.ATOMIC_MOVE, StandardCopyOption.REPLACE_EXISTING);
        }
        return SymbolLookup.libraryLookup(target, Arena.global());
    }
}
