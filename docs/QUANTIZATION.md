# Hardware and quantization

What tiervec stores in place of full fp32 vectors, which CPU instructions it uses, and what is planned. Facts come from `rust/src/config.rs`, `rust/src/flat.rs` and `rust/src/kernel.rs`; the kernels and the build precision come from `rust/src/quantkernel.rs` ([PR #650](https://github.com/humemai/tiervec/pull/650), merged).

## Codes today

| Form | Where | What it is |
|---|---|---|
| fp32 | all tiers | the vectors as given; the exact answer and the rerank read them |
| SQ8 (`graph.sq8`) | graph segments, IVF lists, the flat index | one byte per dimension; the walk scores on the codes and the best candidates are rescored on the full vectors |
| SQ8 only (`graph.sq8_only`) | graph segments | a sealed row keeps its codes and no full vector, for a host that already stores every vector in its own records; a hit then carries a code score |
| SQ8 centered (`graph.sq8_centered`) | graph segments | `AUTO` by default, which turns it on for a new cosine index that keeps the codes alone: the mean of the segment is subtracted before SQ8 coding, which lowers the coding error on embeddings whose dimensions have a large common part ([#779](https://github.com/humemai/tiervec/issues/779), [results](../research/779-sq8-mean/README.md)) |
| SQ8 at length 1 | graph segments, cosine | a code distance divides its dot by the length of the decoded row, which `SQ8_PARAMS` keeps, so the change of length that the coding makes does not move the score; it is done at search time, and no file changes ([#752](https://github.com/humemai/tiervec/issues/752)) |
| fp16 copy (`graph.fp16`) | graph segments (section `VEC16`) | the full vectors kept at half width, read for the rerank |
| Binary | the flat index | one bit per dimension, with an fp32 rerank |
| RaBitQ (`graph.codes`) | graph segments | 1, 2, or 4 bits per dimension with an error bound; the walk scores on the codes and the best candidates are rescored on the full vectors |
| int8 and fp16 kernels, build precision (`BuildPrecision`: `Fp32`, `Fp16`, `Sq8`, `Sq8Sym`) | on `main` ([PR #650](https://github.com/humemai/tiervec/pull/650)) | the graph build picks neighbours on a cheaper form of the vectors; stored vectors, codes and the segment format do not change |

The layout that keeps the codes (SQ8 or RaBitQ) in memory and the fp16 copy on disk for the rerank can be set with `graph.fp16` and `vectorStorage` `MAPPED` ([#646](https://github.com/humemai/tiervec/issues/646), [#642](https://github.com/humemai/tiervec/issues/642)); it is not the default, and it is not measured on a quiet host ([#774](https://github.com/humemai/tiervec/issues/774)). Codes of 1, 2 and 4 bits per dimension (RaBitQ, with a per-row estimator and an error bound, and AVX2, NEON and portable kernels) are on `main` ([PR #655](https://github.com/humemai/tiervec/pull/655)). A sealed graph segment can walk on them (`graph.codes`: `rabitq1`, `rabitq2`, `rabitq4`, off by default, [#74](https://github.com/humemai/tiervec/issues/74)). An index over a host column refuses them ([#775](https://github.com/humemai/tiervec/issues/775)). The widths 1, 2, 4, 8 (SQ8 and SQ8 symmetric) and 16 bits (fp16) are screened side by side on x86 without VNNI, x86 with VNNI and Arm, small first (1M, 10M, then 100M at 768 dimensions on a 64 GB machine with the codes in memory and the full vectors on disk): the scope is [#74](https://github.com/humemai/tiervec/issues/74) and the memory layout is [#164](https://github.com/humemai/tiervec/issues/164). Screen S46 of the build precision ([#642](https://github.com/humemai/tiervec/issues/642), [PR #661](https://github.com/humemai/tiervec/pull/661)) kept SQ8 symmetric and parked the fp16 and plain SQ8 builds. Measured recall of each code is in [SCREEN-IDEAS.md](SCREEN-IDEAS.md) and [EVIDENCE.md](EVIDENCE.md); a code is a default only after a screen on real embeddings says so. The code width is a setting for the user; by default the memory budget is to choose it ([#774](https://github.com/humemai/tiervec/issues/774)), and the core bake-off ([#752](https://github.com/humemai/tiervec/issues/752)) gives the figures for that rule.

## Kernels are chosen at run time

The crate has no build setting tied to one CPU (no `target-cpu` flag). At first use it asks the CPU what it has and picks a kernel set (`SumOrder::detect` in `rust/src/kernel.rs`):

| Kernel set | When | Where |
|---|---|---|
| Portable | any CPU, and the form every test compares against | `rust/src/kernel.rs` |
| AVX2 with FMA | x86-64 with AVX2 | `rust/src/kernel.rs` |
| NEON | aarch64 | `rust/src/kernel.rs` |
| AVX-512 VNNI and AVX-VNNI int8 dot (and the 2-bit and 4-bit RaBitQ sums), AVX2 int8 dot, Arm `sdot` int8 dot, F16C fp16 | when the CPU has them, else the portable form | on `main` (`rust/src/quantkernel.rs`) |

The sum order of the float kernels is fixed per lane width and does not depend on the CPU that runs it, so the same files give the same answers on an old machine and a new one; the tests check every form the CPU has against the portable form. The float kernels do not use AVX-512, and no kernel uses SVE ([#52](https://github.com/humemai/tiervec/issues/52)).

## Toolchain

The crate sets `rust-version = "1.98"` in `rust/Cargo.toml` as its minimum, and CI and releases build with the toolchain pinned in `rust/rust-toolchain.toml`. The rule for every kernel: a portable form that gives the same answer, SIMD forms picked at run time, no build tied to one CPU, and each screen records the kernel and the CPU that ran it (shared runners are usually AVX2 without VNNI; Arm runs too).
