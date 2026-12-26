# jvm-bridge: the C half of a JVM adapter

One file, `bridge.c`, exports the whole `bk_*` interface of [`../../include/bakeoff.h`](../../include/bakeoff.h) and forwards each call over JNI to one static method of a Java **shim** class. An adapter for a Java library is this file compiled with a few macros, plus the shim. Nothing in `bridge.c` knows about Lucene, JVector or any other library, so a JVector adapter reuses it unchanged (`adapters/jvector` with its own shim and `caps.json`).

## What the bridge does

- **One JVM per process**, started on the first `bk_open` or `bk_load` (a JVM cannot be created again after it was destroyed; two handles are two objects in the one JVM). `libjvm.so` is loaded with `dlopen` from `$<PREFIX>_JAVA_HOME`, else `$JAVA_HOME`, else the default compiled in (`-DBK_DEFAULT_JAVA_HOME`).
- **JVM options**, fixed for the run, taken from the first open: `-Xms` equal to `-Xmx` (`params.heap_mb`, default 4096), one collector (`params.gc`: `g1` default, or `parallel`), `-XX:ActiveProcessorCount` equal to the `threads` of the first open, `--add-modules=jdk.incubator.vector` (the Panama vector kernels), `--enable-native-access=ALL-UNNAMED`, `-Xrs` (the JVM leaves SIGINT, SIGTERM and SIGHUP to the driver), and `-Djava.class.path` with every `*.jar` in the directory `jars/` beside the adapter `.so` (found with `dladdr`; `$<PREFIX>_CLASSPATH` overrides). `$<PREFIX>_JVM_OPTS` (space separated) replaces the heap, processor and collector options. The shim writes the options actually used (`ManagementFactory.getRuntimeMXBean().getInputArguments()`) into its `bk_stats`.
- **Threads**: every calling thread is attached once and detached when it ends. A Java exception that escapes a shim method is cleared and becomes `BK_E_INTERNAL`, its text in `bk_last_error`. NULL handles, NULL pointers, `k = 0`, NaN effort, `dim = 0`, an unknown metric and an id of 2^63 or more are `BK_E_ARG` in C and never reach Java.
- **No copies at this boundary**: the caller's vectors, ids, queries and result arrays are wrapped with `NewDirectByteBuffer` (native byte order, 4-byte aligned floats). `bk_build` passes rows in chunks of 4,096, so no buffer nears the 2 GiB limit of a Java `ByteBuffer`.
- **Capabilities** are a static C string from `caps.json` (the Makefile makes `build/caps.h` from it), so `bk_capabilities` needs no JVM and the JVM options can still come from the first `bk_open`.

## Macros

| Macro | Meaning |
| --- | --- |
| `BK_SHIM_CLASS` | JNI name of the shim class, with slashes (`humemai/bakeoff/lucene/BkLucene`) |
| `BK_ENV_PREFIX` | prefix of the environment variables (`"BK_LUCENE"` gives `BK_LUCENE_JAVA_HOME`, `BK_LUCENE_JVM_OPTS`, `BK_LUCENE_CLASSPATH`) |
| `BK_DEFAULT_JAVA_HOME` | the JDK when no environment variable names one |
| `BK_CAPS_HEADER` | a header that defines `static const char BK_CAPS[]` |

## The contract of the shim (static methods, all `public static`)

| Method | Returns |
| --- | --- |
| `String lastError(long h)` | the text of the last error of that handle |
| `int open(int dim, int metric, String params, int threads, long[] out, String[] err)` | `BK_OK` with the handle in `out[0]`, or a negative code with the text in `err[0]` |
| `int load(String path, int dim, int metric, String params, int threads, long[] out, String[] err)` | the same, from what `save` wrote |
| `int buildBegin(long h, long n)`, `int buildChunk(long h, int count, ByteBuffer ids, ByteBuffer vectors)`, `int buildEnd(long h)` | `BK_OK` or a negative code; `buildBegin` gives `BK_E_STATE` on a non-empty index |
| `int add(long h, long id, ByteBuffer v)`, `int update(...)`, `int remove(long h, long id)` | `BK_OK` or a negative code |
| `int search(long h, ByteBuffer q, int k, double effort, ByteBuffer outIds, ByteBuffer outDist)` | the number of rows written (0 or more), or a negative code |
| `int maintain(long h, long budgetUs)` | 1 if it did work, 0 if not, or a negative code |
| `String stats(long h)` | one JSON object |
| `int save(long h, String path)`, `int close(long h)` | `BK_OK` or a negative code |

The shim keeps its own table from `long` to index object. Parsing of `params` and every check of a vector (finite, nonzero under cosine) are the shim's job.

## Build

An adapter folder has a `Makefile` that compiles `bridge.c` with the macros into `build/lib<name>.so`, and the shim into `build/jars/<name>.jar` next to the library jars. See `adapters/lucene/Makefile`. The JDK is needed to build (`jni.h`, `javac`) and to run.
