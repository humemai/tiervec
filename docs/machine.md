# Machine

The kit reads these facts from the machine in its `build` step and writes them to `results/build/machine.json`; this page is filled from that file.

<!-- machine -->
| Fact | Value |
| --- | --- |
| CPU | Intel(R) Core(TM) Ultra 7 265 |
| logical CPUs | 20 (8 on performance cores, 12 on efficiency cores) |
| memory | 62 GiB |
| memory speed | 5600 MT/s |
| disk | SAMSUNG MZVLC1T0HFLU-00B07, 1,024 GB, solid state |
| operating system | Ubuntu 26.04.1 LTS |
| kernel | 7.0.0-48-generic |
| power | governor powersave, energy preference performance, turbo on |
| C compiler | cc (Ubuntu 15.2.0-16ubuntu1) 15.2.0 |
| C++ compiler | c++ (Ubuntu 15.2.0-16ubuntu1) 15.2.0 |
| Rust | rustc 1.100.1 (20ddd0171 2026-11-25) |
| Python | 3.15.0 |
| Java | openjdk 25.0.5 2026-10-20 LTS |

| Library | Version pin |
| --- | --- |
| hnswlib | ca426729609b3221563047ceb269cc1213e0d376 |
| usearch | a985f77553d2d58d5ef1516eafaae81480bb3c30 |
| ngt | NGT_TAG=v2.9.3 NGT_COMMIT=10b0d3039cba772755a803cdec9977e71a4550a8 |
| scann | SCANN_COMMIT=b58316bfe718ba898b4a6f332624186b17140061 BAZEL_VERSION=7.7.1 LLVM_VERSION=19.1.7 |
| lucene | LUCENE_VERSION=10.6.1 LUCENE_SOURCE_COMMIT=e9bf7d4ff571ccd9271c8c7d24943418f5c2ad52 |
| faiss | FAISS_TAG=v1.16.1 FAISS_COMMIT=44f29b1cbd60a48af764a37d2eacf3fbe3bd004f OPENBLAS_TAG=v0.3.34 OPENBLAS_COMMIT=e0166008be8e466242aa76b2ff75ce3f0fbf574a |
| qdrant | 0.10.0 76a738b6c1f8be4bd8204ff7599e2188ac9398f49b8df18c82a27cda171870d0 |
| rabitq | RABITQ_TAG=v0.10.1 RABITQ_COMMIT=68724b362c34fa9e27bab00708735a5195024845 |
| vsag | VSAG_TAG=v1.1.0 VSAG_COMMIT=e18db3eb05b645b26a122c34196bd1af58a1c778 |
| diskann3 | b5030451cabbba0bd66cc3f7155a0d99051317ce |
| lance | 15.0.0 d86d50614d9e239dac9fe84e8d1f20a7f03e1de7677464ff39da237db55cf8e8 |
| jvector | JVECTOR_VERSION=4.1.0-rc.2 JVECTOR_SOURCE_COMMIT=0761a9d0ac38568f5f66ad54698e32cf037470d7 |
| svs | svs 919925a56218da10ee4ae0cb8a2124ee96fdf3fd v0.5.1 |
| faiss-flat | FAISS_TAG=v1.16.1 FAISS_COMMIT=44f29b1cbd60a48af764a37d2eacf3fbe3bd004f OPENBLAS_TAG=v0.3.34 OPENBLAS_COMMIT=e0166008be8e466242aa76b2ff75ce3f0fbf574a |
| zvec | af852205742305ed2500ecd6c4ed9d1c1c3797cb |
<!-- /machine -->

## Which cores and how many runs side by side

| Test | CPUs of a run | Core kind | Runs at the same time | Memory limit of a run |
| --- | --- | --- | --- | --- |
| Write-heavy, 100,000 | 2 | Performance | At most 4 | 8 GiB |
| Sliding window, 100,000 | 2 | Efficiency | At most 6 | 8 GiB |
| Write-heavy, 1,000,000 | 2 | Performance | At most 4 | 20 GiB |
| Sliding window, 1,000,000 | 2 | Efficiency | At most 6 | 22 GiB |

The two kinds of runs go at the same time, on 8 performance and 12 efficiency cores. A write-heavy run and a sliding-window run never use the same cores.
