# Third-party code and ideas

Rule (the user, 2026-11-07): jvector, Lucene and hnswlib sources (Apache-2.0 or MIT) may be read for reference and small pieces adapted, with an attribution comment at the top of the file and a line here. Never copy GPL or unlicensed code. One line per adapted piece: library, version, license, which file or idea.

| Part | Library, version | License | File or idea |
|---|---|---|---|
| flat | none | n/a | `src/flat` was written from general knowledge (scan, bounded heap, symmetric int8, sign-bit codes, open-addressing map); nothing was read from or adapted out of jvector, Lucene or hnswlib |
| ivf | none | n/a | `src/ivf` was written from the published algorithms (Sivic and Zisserman inverted file, the IVF part of Jegou et al. IVFADC, Lloyd k-means with k-means++ seeding); it reuses the flat tier kernels, TopK and LongIntMap of this repo; nothing was read from or adapted out of FAISS, Lance, Milvus, jvector or Lucene |
