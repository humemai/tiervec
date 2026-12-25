# Libraries

The version pins are in each adapter's `PIN` file or `Cargo.toml`. Settings and their sources are in `kit/settings.tsv`.

| Library | Version | Vector form | Add | Update | Delete | Clean-up |
| --- | --- | --- | --- | --- | --- | --- |
| DiskANN3 (my store around the core crate) | commit `b503045` | 8-bit scalar codes | Library's insert | Delete and add | Library's in-place graph repair | Slots reused after a maintenance call |
| FAISS (HNSW) | 1.16.1 | 8-bit scalar | Library's add | Mark dead and add | No delete in FAISS HNSW: marked and filtered at search | Adapter rebuilds at a tenth dead |
| hnswlib | commit `ca42672` | float32 (only form) | Library's add | Library's in-place update | `markDelete` | A later add reuses a dead slot |
| JVector | 4.1.0-rc.2 | float32 in the graph | Library's add | Remove and add: the library has no update call | Marked | Library's `cleanup()`; writes wait for it, as the library requires |
| Lance | 15.0.0 | float32 in an HNSW index | New fragment | `merge_insert` | Deletion file | Library's compaction and index update |
| Lucene | 10.6.1 | 8-bit scalar | New documents, visible after a refresh | Library's update by id | Marked | Segment merges |
| NGT | 2.9.3 | 16-bit floats | Library's insert | Remove and add | Library's remove with repair | None needed |
| Qdrant Edge | 0.10.0 | TurboQuant 8-bit | Appendable segment | New version of the point | Marked | Library's optimizer |
| RaBitQ-Library | 0.10.1 | 8-bit RaBitQ codes | Library's add | Mark dead and add | Marked | Adapter rebuilds at a tenth dead |
| ScaNN | commit `b58316b` | bfloat16 reorder over 4-bit hashing | Library's upsert | Library's upsert | Library's delete | None |
| SVS | 0.5.1 | 16-bit floats (the library's concurrent index) | Library's add | Remove and add | Marked | Library's consolidate |
| USearch | 2.26.6 | 16-bit floats | Library's add | Remove and add | Library's remove | None |
| VSAG | 1.1.0 | 8-bit scalar codes | Library's add | Remove and add: the library's `UpdateVector` does not repair the graph around the changed row | Marked, then force-removed in batches | The force remove |
| zvec | 0.9.0 | 16-bit floats | Library's upsert | Library's upsert | Delete by id | `optimize()` at a tenth dead, beside searches and writes |
| FAISS exact scan (reference) | 1.16.1 | 8-bit scalar | Library's add | Remove and add | Library's remove | None |

The rule for the vector form: a library starts with its 8-bit form. If no search effort reaches recall .97 right after the load, it takes its next wider form (16 bit, then 32 bit). Build values stay the library's defaults. What happens to recall while the vectors change is the result, and nothing is tuned for it.

- **NGT**: its 8-bit form does not reach the recall limit right after the load at any search effort, so it takes its 16-bit form.
- **ScaNN**: its 8-bit form does not reach the recall limit right after the load at any search effort, so it takes its bfloat16 reorder.
- **SVS**: its 8-bit form does not reach the recall limit right after the load at any search effort, so it takes its 16-bit form.
- **USearch**: its 8-bit form does not reach the recall limit right after the load at any search effort, so it takes its 16-bit form.
- **zvec**: its 8-bit form does not reach the recall limit right after the load at any search effort, so it takes its 16-bit form.
- **Lance**: its 8-bit form does not reach the recall limit right after the load at any search effort, so it takes its 32-bit form, because its HNSW index has no 16-bit one.

## Not in the test, and why

- **Annoy**: no items can be added after `build` ([README](https://github.com/spotify/annoy)).
- **NMSLIB**: its manual says that only static data sets are supported, with an exception for one graph type ([manual](https://github.com/nmslib/nmslib/blob/master/manual/README.md)).
- Other indexes that cannot change after the build are left out for the same reason.
- **sqlite-vec, Chroma, and Milvus Lite**: databases or database extensions, not libraries.
- **turbovec**: codes of 2 and 4 bits only ([README](https://github.com/RyanCodrai/turbovec)).
- **Voyager**: built on hnswlib, which is in the test.
