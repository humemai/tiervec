Java 21.0.13.1+2-LTS, 8 float lanes. Ratios are the time divided by the time on the heap: median of the JVMs (smallest to largest).

| Rows x dim | Case | JVMs | On the heap | Heap, row copied first | Mapped file, row copied first |
| --- | --- | --- | --- | --- | --- |
| 200000 x 128 | `distance-random` | 5 | 147.340 ns per distance | 1.34 (1.33 to 1.34) | 1.37 (1.34 to 1.43) |
| 200000 x 128 | `distance-in-order` | 5 | 30.650 ns per distance | 1.28 (1.25 to 1.53) | 1.41 (1.29 to 1.79) |
| 200000 x 128 | `walk-fp32` | 5 | 0.562 ms per query | not measured | 1.08 (1.05 to 1.09) |
| 200000 x 128 | `walk-sq8` | 5 | 0.501 ms per query | not measured | 1.01 (0.99 to 1.01) |
| 200000 x 128 | `exact-scan` | 5 | 7.894 ms per query | not measured | 1.10 (1.06 to 1.14) |
| 50000 x 768 | `distance-random` | 5 | 342.450 ns per distance | 1.11 (1.10 to 1.12) | 1.18 (1.11 to 1.19) |
| 50000 x 768 | `distance-in-order` | 5 | 164.910 ns per distance | 1.67 (1.53 to 1.72) | 1.96 (1.91 to 1.99) |
| 50000 x 768 | `walk-fp32` | 5 | 1.217 ms per query | not measured | 0.92 (0.84 to 0.93) |
| 50000 x 768 | `walk-sq8` | 5 | 0.928 ms per query | not measured | 0.99 (0.98 to 1.01) |
| 50000 x 768 | `exact-scan` | 5 | 9.291 ms per query | not measured | 1.46 (1.41 to 1.57) |

Heap that stays used after the file is opened, one JVM for each reader, in MiB (1,048,576 bytes).

| Rows x dim | Vector section | Used heap, `HEAP` | Used heap, `MAPPED` | `bytesHeld`, `HEAP` | `bytesHeld`, `MAPPED` | Mapped, `MAPPED` |
| --- | --- | --- | --- | --- | --- | --- |
| 200000 x 128 | 97.7 | 153.8 | 55.8 | 149.7 | 52.1 | 97.7 |
| 50000 x 768 | 146.5 | 194.2 | 46.3 | 190.0 | 43.5 | 146.5 |

Runner: AMD EPYC 7763 64-Core Processor, 4 processors.
