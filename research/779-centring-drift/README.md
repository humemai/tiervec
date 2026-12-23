# Centred 8-bit codes when the data changes (#779)

`graph.sq8Centered` subtracts one mean per segment before SQ8 coding. This study asks what recall@10 costs when the rows that arrive later are unlike the rows that the mean was taken from. Every number is in [TABLES.md](TABLES.md), written by `tables.py`.

## Result

- **With the fp32 rescore, a stale mean changes nothing that the study can see** (scan: the two "Headlines" tables and "with the rescore"; graph: the row `never-rescore below off-rescore`). What follows is about codes alone (`graph.sq8Only`).
- **A sudden change of topic within one model** (the first 1,000 rows from one topic, then the others): a mean that is never renewed keeps most of the gain of centring on Cohere, and stays near or above no centring on both models tried.
- **A change to rows of another model, or made opposite rows**: a mean that is never renewed can end below no centring. The coding error can be several times that without a mean.
- **One mean per segment**, which tiervec does at a seal and a rebuild, needs no recoding and was the rule with the smallest worst loss.
- **A new mean at each doubling** misses the 0.005 bar after a sharp change of model (real or made), mostly just before a doubling. It is not better than one mean per segment, and a codes-only segment has no 16-bit rows to code again from.
- **A fresh mean over a mixture is not the best code for the smaller part of it.** Its recall there falls to that of no centring, or below when the two parts are opposite.
- **SIFT** (not a text embedding) is the case where centring raises the coding error on unchanged data, also with a fresh mean. The recall changes little.
- **The number of rows hardly matters**: a mean of 100 random rows codes within a few percent of the mean of all. A mean from one topic stays worse in error however many rows it has, with no visible effect on recall.

The 0.005 bar is close to the noise of the study: rules that code static data equally well differ by about that much on one seed and 200 to 300 queries (rows `static:*` of "largest loss against a fresh mean").

## Method

- Sets (local files): Cohere Wikipedia 768-d (`wiki`), `caselaw` 1536-d, OpenAI `text-embedding-3-large` cut to 768-d (`dbpedia`), SIFT 128-d scaled to length 1 (scored by L2), and SIFT as published for the byte-value check. Cosine except SIFT.
- Scenarios (`data.py`): `static:S` one set in random order. `topic-first:S` 1,000 rows of the topic (spherical k-means, 20 clusters) farthest from the mean of all, then the other topics. `topic-to-topic:S` that topic, then only the topic farthest from it (small: the size of one cluster). `topic-sorted:S` topics one after another. `then:A+B` 1,000 rows of model A, then model B. `made-opposite:S` (made) later rows are negated. `made-isotropic:S` (made) later rows are random unit vectors.
- Scan (`flat.py`): the quantizer of `rust/src/build.rs` in numpy, up to 100,000 rows, the library's code score (dot with the decoded row). Rules: `off`, `never` (mean of the first 1,000 rows), `fresh`, `double` (codes from an fp16 copy), `seg2k`, `seg10k`. 3 seeds, 15 sizes, 200 queries held out from the first rows and 300 from the later ones.
- Graph (`graph.py`, `graph/`): tiervec itself through its public API, 20,000 rows, 1,000 at a time, `ef` 40, 80 and 320, 3 seeds. `never` is `mergeMode` `INSERT`, which keeps the mean of the first seal; `fresh` is one seal of everything; `seg5k` is unmerged segments. The public API cannot express the doubling rule, so `proxy-*` are dot-product graphs over rows coded and decoded outside the library.
- Control (`control.py`): on the static rows of [779-sq8-mean](../779-sq8-mean/README.md) the coding errors are the published ones.

## Limits

Recall and coding error only, nothing timed. No deletes or updates. At most 100,000 rows (20,000 in the graph). `dbpedia` and `wiki` in one index is not a realistic workload; it stands for the harshest real change. The graph builds use 3 threads, so they are not deterministic. A search over several segments splits its beam, so compare `seg5k` with `off-seg5k`, not with one segment. Dot product and unnormalised float data other than SIFT bytes were not tried.

## Run

The files are read from `$DRIFT_VECTORS` and `$DRIFT_PREPARED` (defaults in `data.py`). From this folder, with about 6 GB of memory and 3 threads (about an hour and a half on a busy laptop):

```
export CARGO_TARGET_DIR=/some/target
cargo build --release --manifest-path graph/Cargo.toml
bash measure.sh /some/work/folder
```
