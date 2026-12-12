package ai.humem.tiervec;

/**
 * A build that a call had to run on its own thread was refused, so the call did nothing: the host gave no permit
 * ({@link HostEnv#acquireBuild}), or, under {@link TieredIndex.VectorStorage#AUTO}, the memory budget is too small even for the smallest
 * layout, and then the message names the bytes that are needed. A build that the library runs in the background does not throw it: it is
 * deferred and asked for again.
 */
public final class BuildRefusedException extends TiervecException {

    private static final long serialVersionUID = 1L;

    /**
     * Creates the exception.
     *
     * @param message what was refused
     */
    public BuildRefusedException(String message) {
        super(message);
    }
}
