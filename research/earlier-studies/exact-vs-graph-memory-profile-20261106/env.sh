# REMOVE WHEN: the exact-vs-graph-memory-profile-20261106 study (README.md here) is reported or dropped. Sourced by run_cell.sh and run_all.sh. WRITTEN 2026-11-06, NOT RUN.
# Wheels and sha256 COPIED from ../exact-vs-graph-agent-memory-20261101/env.sh (the released 26.11.1 pair, bindings 2f28a328be, engine a3a5d12457). Nothing of that folder is edited or sourced.
NATIVE_WHEEL=~/build-scratch/native-release-26.11.1/dist/arcadedb-26.11.1-py3-none-manylinux_2_28_x86_64.whl
JVM_WHEEL=~/build-scratch/merged-wheels-pair-release-26.11.1/jvm/arcadedb_jvm-26.11.1-py3-none-manylinux_2_28_x86_64.whl
NATIVE_SHA=3baccb356e5b48425c7d1c7d6f916b3a646a8429cf82ae595bcecdb9e30c8c54
JVM_SHA=fb88664af2e9a52f0a8099e7b0e3d2bceb03437c1658f4c7fc825777b0db8934
WHEEL=26.11.1; ENGINE_BUILD=a3a5d12457; PY=3.12
BASE=${BASE:-$HOME/build-scratch/exact-vs-graph-memory-20261106}      # disk: databases (deleted after each rep) and markers
DATA=${DATA:-$HOME/build-scratch/vector-quant-screen/data/dbpedia-openai3-1536-1000000}   # base.npy 999000 x 1536 unit norm, q.npy 1000 x 1536; 768-d = first 768 coordinates renormalised (as am_exact.py data)
# pins: cells run on 8-13 (six cores: the graph build uses cores - 1 threads), the sidecar on 15. Never 0-3 or 6,7. Cores 10,11 are shared with the Stateloop browser audits (CORES.md): a slower cell, not a wrong one; the sidecar records load and runnable threads.
CELL_CPUS=${CELL_CPUS:-8-13}
heap_of() { if [ "$1" -ge 900000 ]; then echo 8g; else echo 4g; fi; }        # fixed per size class, recorded in every cell (INFO heap_*): 4g as the timed study up to 300k, 8g only for the 1M stage
arm_pairs() { echo "G X Z"; }
