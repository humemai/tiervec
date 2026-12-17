| harness | case | runs | median per run | median of runs | worst p99 |
|---|---|---|---|---|---|
| corretto-25-hotspot | nanotime_pair | 3 | 29.0 ns, 29.0 ns, 29.0 ns | 29.0 ns | 67.0 ns |
| ubuntu-openjdk-25-hotspot | nanotime_pair | 1 | 29.0 ns | 29.0 ns | 66.0 ns |
| graalvm-ce-25.4.4.1.1-native-image | nanotime_pair | 3 | 29.0 ns, 29.0 ns, 28.0 ns | 29.0 ns | 31.0 ns |
| corretto-25-hotspot | empty | 3 | 13.2 ns, 13.2 ns, 13.2 ns | 13.2 ns | 19.2 ns |
| ubuntu-openjdk-25-hotspot | empty | 1 | 9.9 ns | 9.9 ns | 19.1 ns |
| graalvm-ce-25.4.4.1.1-native-image | empty | 3 | 2.37 us, 2.37 us, 2.38 us | 2.37 us | 2.87 us |
| rust-inproc | empty | 3 | 1.1 ns, 1.1 ns, 1.1 ns | 1.1 ns | 1.3 ns |
| corretto-25-hotspot | empty_addr_arg | 3 | 10.8 ns, 10.8 ns, 10.8 ns | 10.8 ns | 40.8 ns |
| ubuntu-openjdk-25-hotspot | empty_addr_arg | 1 | 10.8 ns | 10.8 ns | 41.4 ns |
| graalvm-ce-25.4.4.1.1-native-image | empty_addr_arg | 3 | 15.1 ns, 12.6 ns, 17.0 ns | 15.1 ns | 19.9 ns |
| corretto-25-hotspot | empty_critical | 3 | 87.4 ns, 87.4 ns, 87.4 ns | 87.4 ns | 129.9 ns |
| ubuntu-openjdk-25-hotspot | empty_critical | 1 | 86.4 ns | 86.4 ns | 125.7 ns |
| graalvm-ce-25.4.4.1.1-native-image | empty_critical | 3 | 2.36 us, 2.36 us, 2.37 us | 2.36 us | 2.84 us |
| corretto-25-hotspot | search_flat_sq8 | 3 | 390.54 ms, 386.46 ms, 389.00 ms | 389.00 ms | 406.12 ms |
| ubuntu-openjdk-25-hotspot | search_flat_sq8 | 1 | 388.35 ms | 388.35 ms | 390.43 ms |
| graalvm-ce-25.4.4.1.1-native-image | search_flat_sq8 | 3 | 389.42 ms, 386.06 ms, 387.44 ms | 387.44 ms | 391.70 ms |
| rust-inproc | search_flat_sq8 | 3 | 388.26 ms, 385.72 ms, 385.20 ms | 385.72 ms | 413.41 ms |
| corretto-25-hotspot | rerank_100x768 | 3 | 9.45 us, 9.55 us, 9.51 us | 9.51 us | 11.62 us |
| ubuntu-openjdk-25-hotspot | rerank_100x768 | 1 | 9.54 us | 9.54 us | 11.59 us |
| graalvm-ce-25.4.4.1.1-native-image | rerank_100x768 | 3 | 9.43 us, 9.53 us, 9.43 us | 9.43 us | 10.07 us |
| rust-inproc | rerank_100x768 | 3 | 9.35 us, 9.34 us, 9.37 us | 9.35 us | 15.85 us |

| harness | case | median of runs | in-process Rust | difference | share of the call |
|---|---|---|---|---|---|
| corretto-25-hotspot | empty | 13.2 ns | 1.1 ns | 12.1 ns | 91.6667 % |
| ubuntu-openjdk-25-hotspot | empty | 9.9 ns | 1.1 ns | 8.8 ns | 88.8889 % |
| graalvm-ce-25.4.4.1.1-native-image | empty | 2.37 us | 1.1 ns | 2.37 us | 99.9536 % |
| corretto-25-hotspot | search_flat_sq8 | 389.00 ms | 385.72 ms | 3.28 ms | 0.8445 % |
| ubuntu-openjdk-25-hotspot | search_flat_sq8 | 388.35 ms | 385.72 ms | 2.64 ms | 0.6788 % |
| graalvm-ce-25.4.4.1.1-native-image | search_flat_sq8 | 387.44 ms | 385.72 ms | 1.73 ms | 0.4453 % |
| corretto-25-hotspot | rerank_100x768 | 9.51 us | 9.35 us | 160.0 ns | 1.6817 % |
| ubuntu-openjdk-25-hotspot | rerank_100x768 | 9.54 us | 9.35 us | 182.0 ns | 1.9086 % |
| graalvm-ce-25.4.4.1.1-native-image | rerank_100x768 | 9.43 us | 9.35 us | 80.0 ns | 0.8480 % |
