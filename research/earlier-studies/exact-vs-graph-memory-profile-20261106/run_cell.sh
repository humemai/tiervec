#!/usr/bin/env bash
# REMOVE WHEN: the exact-vs-graph-memory-profile-20261106 study is reported or dropped. run_cell.sh PKG MODE N DIM ARM DBDIR OUTDIR: ONE process of amp.py (MODE build|query) on a fresh `uv run --no-project --offline` with the wheel of PKG (native|jvm), pinned to $CELL_CPUS,
# around it with_sidecar.sh (core 15, db dir walk). stdout of amp.py (PHASE / RESULT / INFO / CHECK lines) = OUTDIR/run.txt; the sidecar = OUTDIR/sc/. The sidecar's process tree includes the `uv run` launcher (a few tens of MiB, procs_max 2): the headline figures are the in-process PHASE ones.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
PKG=$1; MODE=$2; N=$3; DIM=$4; ARM=$5; DB=$6; OUT=$7
case $PKG in native) W=$NATIVE_WHEEL; SHA=$NATIVE_SHA;; jvm) W=$JVM_WHEEL; SHA=$JVM_SHA;; *) echo "bad pkg" >&2; exit 2;; esac
echo "$SHA  $W" | sha256sum -c --quiet - || { echo "run_cell.sh: wheel sha256 differs: $W" >&2; exit 4; }
mkdir -p "$OUT" || exit 1
export AMP_PKG=$PKG AMP_DATA=$DATA AMP_HEAP=$(heap_of "$N") AMP_NQ=${AMP_NQ:-100} AMP_WHEEL=$WHEEL AMP_ENGINE_BUILD=$ENGINE_BUILD AMP_IDS=$OUT/ids.txt
[ "$N" -ge 900000 ] && export AMP_NQ=${AMP_NQ_1M:-30}
env -u ARCADEDB_NATIVE_LIB -u ARCADEDB_BACKEND -u ARCADEDB_JVM_ARGS -u ARCADEDB_NATIVE_ISOLATE_ARGS -u PYTHONPATH ARCADEDB_VECTOR_PROVIDER=native \
  SIDECAR_QUIET=1 SIDECAR_CPU=15 "$H/../resource-profile-20261106/with_sidecar.sh" "$OUT/sc" "$DB" -- \
  taskset -c "$CELL_CPUS" uv run --no-project --offline --python "$PY" --with "$W" --with numpy python -I "$H/amp.py" "$MODE" "$DB" "$N" "$DIM" "$ARM" > "$OUT/run.txt" 2> "$OUT/run.err" < /dev/null
rc=$?
echo "pins cpus=$CELL_CPUS sidecar_cpu=15 pkg=$PKG heap=$AMP_HEAP rc=$rc" > "$OUT/cell.meta"
exit "$rc"
