#!/usr/bin/env bash
# smoke.sh (also: run.sh smoke): harness self-test at 20000 vectors, one JVM at a time (queue lines run it; never by hand). Results in a fresh dir under results/.
# Checks: brute-force recall 1.0 on sift128, dbpedia768 and a synthetic clustered set (dataset readers, ground truth); jvector fp32 sweep and BQ; the flat and graph tiers;
# the mixed turn for all; build; the yardstick (uv, hnswlib and faiss, skipped with a message when a wheel does not install); the table.
set -uo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
export OWNVEC_RESULTS=${OWNVEC_RESULTS:-~/build-scratch/own-vector-20261107/results/smoke-$(date +%Y%m%d-%H%M%S)}
echo "RESULTS $OWNVEC_RESULTS"
export TIMEOUT=${TIMEOUT:-900}
C=(--dataset sift128 --n 20000 --nq 1000)
fails=0
r() { echo "== $*"; "$HERE/run.sh" "$@" 2>&1 | grep -v -E '^(Running as unit|WARNING: Using incubator)'; [ "${PIPESTATUS[0]}" -eq 0 ] || { echo "FAILED: $*"; fails=$((fails + 1)); }; }
r gt "${C[@]}"
r recall "${C[@]}" --index brute --passes 1 --warmup 0
r recall --dataset dbpedia768 --n 20000 --nq 1000 --index brute --passes 1 --warmup 0
r recall --dataset synth-cluster-128 --n 5000 --nq 200 --index brute --passes 1 --warmup 0
r recall "${C[@]}" --index jvector --sweep efSearch=0:20:50:100:200
r recall "${C[@]}" --index jvector --ctor arm=bq --sweep rerankFactor=1:5
r recall "${C[@]}" --index flat --ctor quant=SQ8 --sweep rerankFactor=1:5:50
r recall "${C[@]}" --index graph --sweep efSearch=20:50:100:200
for i in jvector graph flat brute; do r mixed "${C[@]}" --index "$i" --turns 200; done
r build "${C[@]}" --index jvector
r recall "${C[@]}" --index tier --sweep ef=50
r mixed "${C[@]}" --index tier --turns 200
if [ -d "$HERE/../ivf" ]; then r recall "${C[@]}" --index ivf --sweep nprobe=1:4:16; else echo "src/ivf not present yet: ivf smoke skipped"; fi
if [ -d "$HERE/../ivf" ]; then r mixed "${C[@]}" --index ivf --turns 200; fi
echo "== yardstick"
(cd "$HERE" && timeout "$TIMEOUT" uv run --no-project --with numpy --with hnswlib --with faiss-cpu python -I yardstick.py --dataset sift128 --n 20000 --libs hnswlib,faiss-hnsw,faiss-flat --M 16 --efc 200 --efs 20:50:100:200) 2>&1 | tail -25
echo "yardstick exit ${PIPESTATUS[0]}"
echo "== yardstick IVF and LanceDB arms"
(cd "$HERE" && timeout "$TIMEOUT" uv run --no-project --with numpy --with faiss-cpu --with lancedb python -I yardstick.py --dataset sift128 --n 20000 --libs faiss-ivfflat,faiss-ivfpq,faiss-ivfsq,lancedb-ivfpq,lancedb-ivfhnswsq --nprobes 1:4:16) 2>&1 | tail -40
echo "yardstick ivf exit ${PIPESTATUS[0]}"
echo "== table"
"$HERE/run.sh" table --in "$OWNVEC_RESULTS" --out "$OWNVEC_RESULTS/table.md" 2>&1 | grep -v -E '^(Running as unit|WARNING: Using incubator)'
echo "SMOKE DONE failures=$fails"
[ "$fails" -eq 0 ]
