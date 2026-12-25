# Machine

The kit reads these facts from the machine in its `build` step and writes them to `results/build/machine.json`; this page is filled from that file.

<!-- machine -->
No results yet.
<!-- /machine -->

## Which cores and how many runs side by side

| Test | CPUs of a run | Core kind | Runs that start together | Memory limit of a run |
| --- | --- | --- | --- | --- |
| Write, 100,000 | 2 | Performance | All libraries | 8 GiB |
| Aging, 100,000 | 2 | Efficiency | All libraries | 8 GiB |
| Write, 1,000,000 | 2 | Performance | Half of the libraries | 20 GiB |
| Aging, 1,000,000 | 2 | Efficiency | Half of the libraries | 22 GiB |
