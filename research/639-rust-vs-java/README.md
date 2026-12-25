# Timed Rust against Java (#639)

The kit of [#639](https://github.com/humemai/tiervec/issues/639): the Rust build and the Java build of tiervec on the same sealed segments, timed on search at matched recall, build (seal and merge), the write path, and resident memory per row. The rules, with every setting and the bars, are in [PREREG.md](PREREG.md), written before any claim. The harness of [#259](https://github.com/humemai/tiervec/pull/259) (`research/71-rust-pilot/harness`, workflow `rust-compare.yml`) checks untimed that both builds return the same answers; this kit times them.

| File | What it is |
|---|---|
| `PREREG.md` | The builds, the cells, the rules, the bars, the limits |
| `run_ab.sh` | The script of one claim: `build`, `prep-<ds>-<size>`, `smoke`, the timed cells `search-`, `build-` and `write-`, `summary` |
| `summarize.py` | The tables and verdicts from the result files, with the A/A validity rule of PREREG.md |
| `make_kit.sh` | Builds the folder of a kit (`src/` is `git archive` of a commit) with its `SHA256SUMS` |
| `kits/<kit>/` | The pins of a kit: `config.env` and `README.txt` |

The two drivers print the same JSON lines for the same steps: [`rust/examples/cmp639.rs`](https://github.com/humemai/tiervec/blob/cca846275361b17efd3db6ff0748c0c02a980a79/rust/examples/cmp639.rs) and [`java/src/bench/java/ai/humem/tiervec/Cmp639.java`](https://github.com/humemai/tiervec/blob/cca846275361b17efd3db6ff0748c0c02a980a79/java/src/bench/java/ai/humem/tiervec/Cmp639.java) (both removed with the Java build on 2026-12-17; the links are to the commit that added them). The Java build writes the sealed directories (`--checkpoint`); both read them. The exact truth comes from `bench/vec1` (`vec1-head-to-head truth`), as in the vec1 kit.

Run (the Worker starts each claim as `OUT=<claim> bash ./run_ab.sh` in the kit folder): `bash make_kit.sh 20261217a <commit> <folder>`, then the claims in the order of `kits/20261217a/README.txt`. Nothing here queues itself.
