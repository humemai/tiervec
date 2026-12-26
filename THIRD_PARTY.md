# Third-party software

No third-party source is copied into this repository. The adapters fetch the libraries at the versions in their `PIN` files or `Cargo.toml` and build them.

| Software | License |
| --- | --- |
| [DiskANN](https://github.com/microsoft/DiskANN), [FAISS](https://github.com/facebookresearch/faiss) | MIT |
| [hnswlib](https://github.com/nmslib/hnswlib), [JVector](https://github.com/datastax/jvector), [Lance](https://github.com/lance-format/lance), [Lucene](https://github.com/apache/lucene), [NGT](https://github.com/NGT-labs/NGT), [Qdrant](https://github.com/qdrant/qdrant), [RaBitQ-Library](https://github.com/VectorDB-NTU/RaBitQ-Library), [ScaNN](https://github.com/google-research/google-research/tree/master/scann), [USearch](https://github.com/unum-cloud/usearch), [VSAG](https://github.com/antgroup/vsag), [zvec](https://github.com/alibaba/zvec) | Apache-2.0 |
| [Scalable Vector Search](https://github.com/intel/ScalableVectorSearch) (the open build used here) | Apache-2.0 as the adapter reports it; see the project for the terms of its optional binary parts |
| [OpenBLAS](https://github.com/OpenMathLib/OpenBLAS) | BSD-3-Clause |

The build also uses crates from crates.io (listed in the `Cargo.lock` files), each under its own license.
