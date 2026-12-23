# Walk on 1-bit records (#803)

The 1-bit walk against the 8-bit walk on the same segment, both in one process, on a shared laptop: CPU time of the search thread, `k` 10, cosine, the first rows of the Cohere Wikipedia vectors (768 dimensions) and their query file. [`rust/examples/onebit803.rs`](../../rust/examples/onebit803.rs) writes one line a round, walk and `ef`; `table.py` reads the time at equal recall off each round's curve.

| File | Rows | Dimensions | What |
|---|---|---|---|
| `wiki100k.tsv` | 100,000 | 768 | no filter, a filter that lets 50%, 10% and 1% pass, 20% of the rows hidden; 500 queries, five rounds |
| `wiki100k-v2.tsv` | 100,000 | 768 | the same run again after the kernel of the records came to be chosen once; the gain did not move beyond the spread of the runs |
| `rows<N>.tsv` | N | 768 | no filter; 500 queries, five rounds |
| `dim<D>.tsv` | 50,000 | the first D | no filter; 300 queries, three rounds |
| `build100k.tsv` | 100,000 | 768 | seconds of a seal and of a merge with the records off and on, three rounds (`onebit803 build`, `build.py`) |

```
uv run --no-project python research/803-onebit-walk/table.py research/803-onebit-walk/*.tsv
```

The size and dimension runs were made with the limits on rows and dimensions lowered, so that small segments had records.
