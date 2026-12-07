## i8rc1p-sift128_d1536_d768_d256

    started 2026-11-24T16:13:03+00:00
    host benchmark-host
    kernel Linux 7.0.0-43-generic x86_64
    provider panama (expected PanamaVectorizationProvider)
    Cpus_allowed_list 0,2
    HUMEM_HOST_LANE compare1
    HUMEM_HOST_CPUS 0,2
    model name	: 12th Gen Intel(R) Core(TM) i9-12900HK
    governor powersave
    no_turbo 1
    jdk openjdk version "25.0.4.1.1" 2026-08-18 OpenJDK Runtime Environment GraalVM CE 25.4.4.1.1+1.1 (build 25.0.4.1.1+1-jvmci-25.4-b23) OpenJDK 64-Bit Server VM GraalVM CE 25.4.4.1.1+1.1 (build 25.0.4.1.1+1-jvmci-25.4-b23, mixed mode, sharing) 
    jvector jar sha256 16d609b5eec7864bf5d984c0e03d0e3ba1ec0d77c159b46d9bb4400e0b898528 (<study-dir>/jars/jvector-4.1.0-rc.1.jar) 

### dbpedia-openai3-1536-100000 (i8rc1p-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.955 [0.947, 0.961] (12 clean pairs); A/A Z/A 1.001 [0.994, 1.017] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report PanamaVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.955 [0.947, 0.961] | 12 | 1.001 [0.994, 1.017] | 12 | 0.920 [0.906, 0.950] | 10 |
| latency p95 | 0.943 [0.933, 0.951] | 12 | 1.003 [0.992, 1.026] | 12 | 0.951 [0.924, 0.976] | 10 |
| latency p99 | 0.928 [0.899, 0.950] | 12 | 1.012 [0.996, 1.036] | 12 | 0.970 [0.927, 0.986] | 10 |
| throughput, 1 thread | 0.882 [0.879, 0.911] | 12 | 1.001 [0.991, 1.035] | 12 | 0.929 [0.916, 0.938] | 11 |
| throughput, 2 threads | 0.872 [0.859, 0.907] | 12 | 0.998 [0.957, 1.005] | 12 | 0.943 [0.916, 0.966] | 12 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.9673 | 0.9673 | 614.4 | 13.6 | 1363 | 151.76 | 50, 0 | 0.9664 |
| jv-INT8 | 50 | 0 | 0.9609 | 0.9609 | 153.6 | 167.2 | 1985 | 140.72 | 50, 0 | 0.9593 |

vectorization provider in prep: jv-FP32: PanamaVectorizationProvider, jv-INT8: PanamaVectorizationProvider

### dbpedia-openai3-256-100000 (i8rc1p-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.897 [0.892, 0.903] (12 clean pairs); A/A Z/A 1.000 [0.996, 1.006] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report PanamaVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.897 [0.892, 0.903] | 12 | 1.000 [0.996, 1.006] | 12 | 1.000 [0.987, 1.008] | 11 |
| latency p95 | 0.915 [0.911, 0.917] | 12 | 0.999 [0.997, 1.007] | 12 | 1.023 [1.008, 1.043] | 11 |
| latency p99 | 0.910 [0.900, 0.916] | 12 | 1.001 [0.996, 1.006] | 12 | 0.993 [0.977, 1.025] | 11 |
| throughput, 1 thread | 0.891 [0.877, 0.896] | 12 | 1.000 [0.998, 1.003] | 12 | 1.015 [1.009, 1.023] | 10 |
| throughput, 2 threads | 1.023 [0.988, 1.052] | 12 | 1.011 [0.936, 1.045] | 12 | 1.013 [0.951, 1.056] | 10 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.9578 | 0.9578 | 102.4 | 13.6 | 409 | 49.12 | 50, 0 | 0.9577 |
| jv-INT8 | 50 | 5 | 0.9589 | 0.9475 | 25.6 | 39.2 | 540 | 40.69 | 20, 5 | 0.9579 |

vectorization provider in prep: jv-FP32: PanamaVectorizationProvider, jv-INT8: PanamaVectorizationProvider

### dbpedia-openai3-768-100000 (i8rc1p-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.911 [0.901, 0.913] (12 clean pairs); A/A Z/A 1.005 [0.993, 1.012] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report PanamaVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.911 [0.901, 0.913] | 12 | 1.005 [0.993, 1.012] | 12 | 0.753 [0.746, 0.756] | 15 |
| latency p95 | 0.906 [0.902, 0.913] | 12 | 1.002 [0.993, 1.033] | 12 | 0.760 [0.754, 0.766] | 15 |
| latency p99 | 0.889 [0.878, 0.894] | 12 | 1.012 [0.992, 1.045] | 12 | 0.730 [0.713, 0.749] | 15 |
| throughput, 1 thread | 0.856 [0.841, 0.865] | 12 | 0.996 [0.964, 1.063] | 12 | 0.752 [0.746, 0.756] | 15 |
| throughput, 2 threads | 0.863 [0.821, 0.895] | 12 | 1.018 [0.991, 1.063] | 12 | 0.772 [0.764, 0.783] | 10 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.9673 | 0.9673 | 307.2 | 13.6 | 857 | 89.22 | 50, 0 | 0.9699 |
| jv-INT8 | 50 | 0 | 0.9594 | 0.9594 | 76.8 | 90.4 | 1111 | 81.41 | 50, 0 | 0.9619 |

vectorization provider in prep: jv-FP32: PanamaVectorizationProvider, jv-INT8: PanamaVectorizationProvider

### sift128-100000 (i8rc1p-sift128_d1536_d768_d256)

validity: ok INT8-FASTER p50 B/A 0.762 [0.760, 0.771] (12 clean pairs); A/A Z/A 0.998 [0.991, 1.004] (12 clean pairs) in [0.97, 1.03]
provider check: 117 QueryBench runs report PanamaVectorizationProvider, 0 report another

| figure | INT8 / FP32 | clean pairs | A/A (FP32 again / FP32) | clean pairs | posted run (575dcee1b, laptop) | clean pairs |
|---|---|---|---|---|---|---|
| latency p50 | 0.762 [0.760, 0.771] | 12 | 0.998 [0.991, 1.004] | 12 | 0.767 [0.760, 0.773] | 12 |
| latency p95 | 0.816 [0.811, 0.832] | 12 | 0.998 [0.988, 1.006] | 12 | 0.855 [0.845, 0.864] | 12 |
| latency p99 | 0.847 [0.842, 0.859] | 12 | 0.996 [0.989, 1.001] | 12 | 0.915 [0.896, 0.929] | 12 |
| throughput, 1 thread | 0.739 [0.733, 0.750] | 12 | 0.991 [0.981, 1.008] | 12 | 0.772 [0.762, 0.775] | 12 |
| throughput, 2 threads | 0.763 [0.742, 0.772] | 12 | 1.002 [0.985, 1.015] | 12 | 0.835 [0.799, 0.846] | 12 |

| arm | efSearch | rerank | recall@10 | recall@10 at efSearch 50, rerank 0 | stored vectors (MB) | index file (MB) | peak RSS of the query process (MB) | build (s, information) | posted run: efSearch, rerank | posted run: recall@10 |
|---|---|---|---|---|---|---|---|---|---|---|
| jv-FP32 | 50 | 0 | 0.9899 | 0.9899 | 51.2 | 13.6 | 285 | 24.43 | 50, 0 | 0.9906 |
| jv-INT8 | 50 | 0 | 0.9898 | 0.9898 | 12.8 | 26.4 | 431 | 18.07 | 50, 0 | 0.9799 |

vectorization provider in prep: jv-FP32: PanamaVectorizationProvider, jv-INT8: PanamaVectorizationProvider

