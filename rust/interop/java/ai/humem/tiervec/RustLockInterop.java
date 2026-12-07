package ai.humem.tiervec;

import java.io.IOException;
import java.nio.file.Files;
import java.nio.file.Path;

/**
 * The Java half of the cross-language lock test of the Rust pilot (issue #254). It takes the lock of an index directory with the library's own
 * {@code DirectoryLock}, the claim that {@code checkpoint} and {@code open} take, and the Rust test {@code rust/tests/lock_interop.rs} starts it as
 * a child process in both directions. It is not part of the library and Maven does not compile it; {@code rust/README.md} says how to run both
 * halves. It sits in the package of the library because {@code DirectoryLock} is package-private.
 *
 * <p>{@code hold DIR}: takes the lock, prints {@code HELD}, and keeps the lock until its standard input ends. A refused lock prints
 * {@code REFUSED} and exits with 3.
 * <p>{@code try DIR}: tries once and exits at once. It prints {@code ACQUIRED} and exits with 0 when it got the lock, and prints {@code REFUSED}
 * and exits with 3 when another process holds it.
 */
public final class RustLockInterop {
    private RustLockInterop() {}

    public static void main(String[] args) throws IOException {
        if (args.length != 2 || !(args[0].equals("hold") || args[0].equals("try"))) {
            System.err.println("use: RustLockInterop hold DIR | try DIR");
            System.exit(2);
        }
        Path dir = Path.of(args[1]);
        if (!Files.isDirectory(dir)) {
            System.err.println("not a directory: " + dir);
            System.exit(2);
        }
        try (DirectoryLock lock = DirectoryLock.acquire(dir)) {
            System.out.println("ACQUIRED");
            if (args[0].equals("hold")) {
                System.out.println("HELD");
                System.out.flush();
                // the parent closes our standard input when the lock is to go
                while (System.in.read() >= 0) {
                    // nothing: the bytes are not used
                }
            }
        } catch (DirectoryLockedException e) {
            System.out.println("REFUSED");
            System.exit(3);
        }
    }
}
