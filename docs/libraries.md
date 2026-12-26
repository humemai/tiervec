# Libraries

The version pins are in each adapter's `PIN` file or `Cargo.toml`. Settings and their sources are in `kit/settings.tsv`.

| Library | Version | Vector form | Add | Update | Delete | Clean-up |
| --- | --- | --- | --- | --- | --- | --- |
| DiskANN3 (`diskann-inmem`) | commit `b503045` | 16-bit floats | Library's insert | Delete and add | Library's in-place graph repair | Slots reused after a maintenance call |
| FAISS (HNSW) | 1.16.1 | 8-bit scalar | Library's add | Mark dead and add | No delete in FAISS HNSW: marked and filtered at search | Adapter rebuilds at a tenth dead |
| hnswlib | commit `ca42672` | float32 (only form) | Library's add | Library's in-place update | `markDelete` | A later add reuses a dead slot |
| JVector | 4.1.0-rc.2 | float32 in the graph | Library's add | Remove and add: the library has no update call | Marked | Library's `cleanup()`; writes wait for it, as the library requires |
| Lance | 15.0.0 | float32 in an HNSW index | New fragment | `merge_insert` | Deletion file | Library's compaction and index update |
| Lucene | 10.6.1 | 8-bit scalar | New documents, visible after a refresh | Library's update by id | Marked | Segment merges |
| NGT | 2.9.3 | 16-bit floats | Library's insert | Remove and add | Library's remove with repair | None needed |
| Qdrant Edge | 0.10.0 | TurboQuant 8-bit | Appendable segment | New version of the point | Marked | Library's optimizer |
| RaBitQ-Library | 0.10.1 | 8-bit RaBitQ codes | Library's add | Mark dead and add | Marked | Adapter rebuilds at a tenth dead, from the original vectors |
| ScaNN | commit `b58316b` | bfloat16 reorder over 4-bit hashing | Library's upsert | Library's upsert | Library's delete | None |
| SVS | 0.6.0 | 16-bit floats (the library's concurrent index) | Library's add | Remove and add | Marked | Library's consolidate |
| USearch | 2.26.6 | 16-bit floats | Library's add | Remove and add | Library's remove | None |
| VSAG | 1.1.0 | 8-bit scalar codes | Library's add | Library's `UpdateVector`; remove and add when it refuses because the new vector is too far from the old one | Marked, then force-removed in batches | The force remove |
| zvec | 0.9.0 | 16-bit floats | Library's upsert | Library's upsert | Delete by id | `optimize()` when a tenth of the rows were added or changed, beside searches and writes |
| FAISS exact scan (reference) | 1.16.1 | 8-bit scalar | Library's add | Remove and add | Library's remove | None |

DiskANN3's in-memory index has no save and load, so its disk cell in the tables says "none": there is nothing to measure.

The rule for the vector form: a library starts with its 8-bit form. If no search effort reaches recall .97 right after the load, it takes its next wider form (16 bit, then 32 bit). Build values stay the library's defaults. What happens to recall while the vectors change is the result, and nothing is tuned for it.

These libraries did not reach .97 in their 8-bit form, at any search effort:

| Library | Best recall@10 in 8 bits, 100,000 vectors | Form in the tables |
| --- | --- | --- |
| DiskANN3 | .964 | 16-bit floats |
| Lance | .960 | float32: its HNSW index has no 16-bit form |
| ScaNN | .959 | bfloat16 reorder |
| zvec | .951 | 16-bit floats |
| SVS | .947 | 16-bit floats |
| NGT | .922 | 16-bit floats |
| USearch | .861 | 16-bit floats |

## Reading the memory figures

"Peak memory" is what the process needed at its highest point, which is what an application has to have free. The full tables also give the memory at the end, after the C allocator has returned what was already freed. Some libraries need a word:

- **SVS** takes the memory of its graph in one block of about 530 MiB, so at 100,000 vectors half of its figure is an almost empty block. Its concurrent index, the one that can change while it is searched, also keeps a list of incoming links for each row, and by default each list takes a memory page of its own: 4 KiB a row, or 3.8 GiB at 1,000,000 vectors. The library's own memory report counts only the used part of these pages.
- **RaBitQ-Library** stores its codes only, and the rebuild reads the original vectors from the test program. They are added to its figure.
- **zvec** maps its files into memory. Part of its figure is file pages, which the system can take back when it needs memory.
- **Lucene and JVector** show the heap they were given more than what they hold.

## Not in the test, and why

- **Annoy**: no items can be added after `build` ([README](https://github.com/spotify/annoy)).
- **NMSLIB**: its manual says that only static data sets are supported, with an exception for one graph type ([manual](https://github.com/nmslib/nmslib/blob/master/manual/README.md)).
- Other indexes that cannot change after the build are left out for the same reason.
- **sqlite-vec, Chroma, and Milvus Lite**: databases or database extensions, not libraries.
- **turbovec**: codes of 2 and 4 bits only ([README](https://github.com/RyanCodrai/turbovec)).
- **Voyager**: built on hnswlib, which is in the test.
