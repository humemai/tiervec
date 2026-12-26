# Machine

The kit reads these facts from the machine in its `build` step and writes them to `results/build/machine.json`; this page is filled from that file.

<!-- machine -->
No results yet.
<!-- /machine -->

## Which cores and how many runs side by side

| Test | CPUs of a run | Core kind | Runs at the same time | Memory limit of a run |
| --- | --- | --- | --- | --- |
| Write, 100,000 | 2 | Performance | At most 4 | 8 GiB |
| Aging, 100,000 | 2 | Efficiency | At most 6 | 8 GiB |
| Write, 1,000,000 | 2 | Performance | At most 4 | 20 GiB |
| Aging, 1,000,000 | 2 | Efficiency | At most 6 | 22 GiB |

The two kinds of runs go at the same time, on 8 performance and 12 efficiency cores. A write run and an aging run never use the same cores.
