package ai.humem.tiervec;

/**
 * Runs the unchanged read-your-writes experiment (GraphReadYourWritesExperiment.java of commit d1675fc of humemai/tiervec, the probe behind the
 * "Graph self-search recall" section of docs/STATUS.md) without JUnit's launcher: the method is package-private, so this class sits in the package.
 * Settings are the system properties of the experiment (ryw.seed, ryw.probes, ryw.modes, ryw.maxSeconds, ryw.every).
 */
public final class RywMain {
    private RywMain() {}

    public static void main(String[] args) throws Exception {
        new GraphReadYourWritesExperiment().readYourWrites();
        System.out.println("RYW MAIN DONE");
    }
}
