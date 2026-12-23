#!/usr/bin/env bash
# Everything, one step after the other, with 3 threads. Run from this folder: bash measure.sh WORKDIR (large temporary files go there).
set -euo pipefail
export OMP_NUM_THREADS=3 OPENBLAS_NUM_THREADS=3 MKL_NUM_THREADS=3 MALLOC_ARENA_MAX=2
WORK=$1
BIN=${CARGO_TARGET_DIR:-graph/target}/release/centring-drift
py() { uv run --no-project --with numpy python "$@"; }
FLAT=(static:wiki static:caselaw static:dbpedia static:sift topic-first:wiki topic-first:caselaw topic-to-topic:wiki
  topic-sorted:wiki topic-sorted:caselaw then:dbpedia+wiki then:wiki+dbpedia made-opposite:wiki made-opposite:dbpedia made-isotropic:wiki)
GRAPH=(static:wiki topic-first:wiki topic-to-topic:wiki then:dbpedia+wiki then:wiki+dbpedia made-opposite:wiki static:sift topic-first:caselaw)
py control.py raw/control.tsv
OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1 py flat.py raw/flat.tsv "${FLAT[@]}"
py first_n.py raw/first-n.tsv
uv run --no-project --python 3.13 --with numpy --with h5py python byte_values.py raw/byte-values.tsv
py graph.py "$BIN" "$WORK" raw/graph.tsv "${GRAPH[@]}"
py tables.py
