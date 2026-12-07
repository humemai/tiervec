## i8rc1n-sift128_d1536_d768_d256

    started 2026-11-24T12:54:15+00:00
    host benchmark-host
    kernel Linux 7.0.0-43-generic x86_64
    provider native (expected NativeVectorizationProvider)
    Cpus_allowed_list 0,2
    HUMEM_HOST_LANE compare1
    HUMEM_HOST_CPUS 0,2
    model name	: 12th Gen Intel(R) Core(TM) i9-12900HK
    governor powersave
    no_turbo 1
    jdk openjdk version "25.0.4.1.1" 2026-08-18 OpenJDK Runtime Environment GraalVM CE 25.4.4.1.1+1.1 (build 25.0.4.1.1+1-jvmci-25.4-b23) OpenJDK 64-Bit Server VM GraalVM CE 25.4.4.1.1+1.1 (build 25.0.4.1.1+1-jvmci-25.4-b23, mixed mode, sharing) 
    jvector jar sha256 16d609b5eec7864bf5d984c0e03d0e3ba1ec0d77c159b46d9bb4400e0b898528 (<study-dir>/jars/jvector-4.1.0-rc.1.jar) 

### dbpedia-openai3-1536-100000 (i8rc1n-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.607 [0.597, 0.618] (11 clean pairs); A/A Z/A 1.000 [0.987, 1.012] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report NativeVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.607 [0.597, 0.618] | 11 | 1.000 [0.987, 1.012] | 12 | 0.920 [0.906, 0.950] | 10 |
| latency p95 | 0.590 [0.568, 0.598] | 11 | 0.998 [0.967, 1.018] | 12 | 0.951 [0.924, 0.976] | 10 |
| latency p99 | 0.566 [0.554, 0.588] | 11 | 0.990 [0.963, 1.007] | 12 | 0.970 [0.927, 0.986] | 10 |
| throughput, 1 thread | 0.609 [0.593, 0.612] | 12 | 1.001 [0.986, 1.011] | 12 | 0.929 [0.916, 0.938] | 11 |
| throughput, 2 threads | 0.533 [0.521, 0.541] | 12 | 0.999 [0.986, 1.015] | 12 | 0.943 [0.916, 0.966] | 12 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.968 | 0.968 | 614.4 | 13.6 | 1327 | 148.02 | 50, 0 | 0.9664 |
| jv-INT8 | 50 | 0 | 0.9603 | 0.9603 | 153.6 | 167.2 | 1493 | 84.34 | 50, 0 | 0.9593 |

vectorization provider in prep: jv-FP32: NativeVectorizationProvider, jv-INT8: NativeVectorizationProvider

### dbpedia-openai3-256-100000 (i8rc1n-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.559 [0.552, 0.579] (12 clean pairs); A/A Z/A 0.995 [0.985, 1.003] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report NativeVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.559 [0.552, 0.579] | 12 | 0.995 [0.985, 1.003] | 12 | 1.000 [0.987, 1.008] | 11 |
| latency p95 | 0.544 [0.537, 0.568] | 12 | 0.991 [0.984, 1.003] | 12 | 1.023 [1.008, 1.043] | 11 |
| latency p99 | 0.544 [0.532, 0.565] | 12 | 0.992 [0.975, 1.006] | 12 | 0.993 [0.977, 1.025] | 11 |
| throughput, 1 thread | 0.556 [0.551, 0.603] | 11 | 1.002 [0.993, 1.015] | 11 | 1.015 [1.009, 1.023] | 10 |
| throughput, 2 threads | 0.623 [0.603, 0.646] | 12 | 1.003 [0.987, 1.014] | 12 | 1.013 [0.951, 1.056] | 10 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.9595 | 0.9595 | 102.4 | 13.6 | 392 | 62.15 | 50, 0 | 0.9577 |
| jv-INT8 | 50 | 5 | 0.9603 | 0.9489 | 25.6 | 39.2 | 520 | 32.45 | 20, 5 | 0.9579 |

vectorization provider in prep: jv-FP32: NativeVectorizationProvider, jv-INT8: NativeVectorizationProvider

### dbpedia-openai3-768-100000 (i8rc1n-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.605 [0.602, 0.609] (12 clean pairs); A/A Z/A 1.002 [0.987, 1.006] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report NativeVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.605 [0.602, 0.609] | 12 | 1.002 [0.987, 1.006] | 12 | 0.753 [0.746, 0.756] | 15 |
| latency p95 | 0.575 [0.563, 0.579] | 12 | 0.994 [0.967, 1.017] | 12 | 0.760 [0.754, 0.766] | 15 |
| latency p99 | 0.557 [0.544, 0.563] | 12 | 0.985 [0.963, 1.016] | 12 | 0.730 [0.713, 0.749] | 15 |
| throughput, 1 thread | 0.600 [0.595, 0.605] | 12 | 1.000 [0.997, 1.006] | 12 | 0.752 [0.746, 0.756] | 15 |
| throughput, 2 threads | 0.566 [0.532, 0.586] | 12 | 0.999 [0.948, 1.008] | 12 | 0.772 [0.764, 0.783] | 10 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.9669 | 0.9669 | 307.2 | 13.6 | 891 | 97.08 | 50, 0 | 0.9699 |
| jv-INT8 | 50 | 0 | 0.962 | 0.962 | 76.8 | 90.4 | 914 | 57.64 | 50, 0 | 0.9619 |

vectorization provider in prep: jv-FP32: NativeVectorizationProvider, jv-INT8: NativeVectorizationProvider

### sift128-100000 (i8rc1n-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.533 [0.526, 0.544] (12 clean pairs); A/A Z/A 0.999 [0.987, 1.007] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report NativeVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.533 [0.526, 0.544] | 12 | 0.999 [0.987, 1.007] | 12 | 0.767 [0.760, 0.773] | 12 |
| latency p95 | 0.574 [0.563, 0.591] | 12 | 1.002 [0.985, 1.006] | 12 | 0.855 [0.845, 0.864] | 12 |
| latency p99 | 0.586 [0.570, 0.610] | 12 | 1.001 [0.983, 1.009] | 12 | 0.915 [0.896, 0.929] | 12 |
| throughput, 1 thread | 0.525 [0.522, 0.535] | 12 | 1.004 [0.993, 1.017] | 12 | 0.772 [0.762, 0.775] | 12 |
| throughput, 2 threads | 0.550 [0.547, 0.575] | 12 | 0.999 [0.994, 1.005] | 12 | 0.835 [0.799, 0.846] | 12 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.99 | 0.99 | 51.2 | 13.6 | 287 | 29.81 | 50, 0 | 0.9906 |
| jv-INT8 | 50 | 0 | 0.9903 | 0.9903 | 12.8 | 26.4 | 356 | 18.23 | 50, 0 | 0.9799 |

vectorization provider in prep: jv-FP32: NativeVectorizationProvider, jv-INT8: NativeVectorizationProvider

