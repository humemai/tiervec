Java 25.0.5+8-LTS, 16 float lanes. Ratios are the time divided by the time on the heap: median of the JVMs (smallest to largest).

| Rows x dim | Case | JVMs | On the heap | Heap, row copied first | Mapped file, row copied first |
| --- | --- | --- | --- | --- | --- |
| 200000 x 128 | `distance-random` | 5 | 103.660 ns per distance | 1.14 (1.11 to 1.14) | 1.14 (1.12 to 1.26) |
| 200000 x 128 | `distance-in-order` | 5 | 19.990 ns per distance | 1.57 (1.54 to 2.01) | 1.60 (1.57 to 2.08) |
| 200000 x 128 | `walk-fp32` | 5 | 0.456 ms per query | not measured | 1.40 (1.36 to 1.41) |
| 200000 x 128 | `walk-sq8` | 5 | 0.390 ms per query | not measured | 1.03 (1.02 to 1.08) |
| 200000 x 128 | `exact-scan` | 5 | 5.118 ms per query | not measured | 1.54 (1.45 to 1.59) |
| 50000 x 768 | `distance-random` | 5 | 295.790 ns per distance | 1.27 (1.26 to 1.27) | 1.21 (1.21 to 1.22) |
| 50000 x 768 | `distance-in-order` | 5 | 95.430 ns per distance | 1.34 (1.25 to 1.56) | 1.43 (1.38 to 1.66) |
| 50000 x 768 | `walk-fp32` | 5 | 1.063 ms per query | not measured | 1.20 (1.15 to 1.21) |
| 50000 x 768 | `walk-sq8` | 5 | 0.606 ms per query | not measured | 1.01 (1.00 to 1.02) |
| 50000 x 768 | `exact-scan` | 5 | 4.712 ms per query | not measured | 1.37 (1.31 to 1.57) |

Heap that stays used after the file is opened, one JVM for each reader, in MiB (1,048,576 bytes).

| Rows x dim | Vector section | Used heap, `HEAP` | Used heap, `MAPPED` | `bytesHeld`, `HEAP` | `bytesHeld`, `MAPPED` | Mapped, `MAPPED` |
| --- | --- | --- | --- | --- | --- | --- |
| 200000 x 128 | 97.7 | 153.7 | 55.8 | 149.7 | 52.1 | 97.7 |
| 50000 x 768 | 146.5 | 194.2 | 46.3 | 190.0 | 43.5 | 146.5 |

Runner: AMD EPYC 9V74 80-Core Processor, 4 processors.
