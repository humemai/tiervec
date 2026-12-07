#!/usr/bin/env bash
# REMOVE WHEN: the exact-scan-microbench-20261106 study is reported or dropped. run_cell.sh JDK KIND N THREADS DIM OUTDIR: ONE process (ScanBench) on pinned cores, around it with_sidecar.sh (core 15). stdout of ScanBench = OUTDIR/run.txt, ids = OUTDIR/ids.txt, sidecar = OUTDIR/sc/.
# Never on cores 0-3 or 6,7 (the pins of env.sh). Env: SB_MAXQ, SB_WARM_S, SB_BUDGET_S (dry runs shorten them).
# KIND numpyb<B> (B = 1, 8, 32; amendment 2026-11-07): the numpy reference arm, JDK-independent (argument 1 is ignored, pass -); T = BLAS threads.
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
V=$1; KIND=$2; N=$3; T=$4; DIM=$5; OUT=$6
mkdir -p "$OUT" || exit 1
CPUS=$(cpus_of "$T"); [ "$KIND" = graph ] && CPUS=8-11
case "$KIND" in numpyb*)   # 2026-11-07: numpy arm, JDK argument ignored (pass -); src/numpy_scan.py under the venv python of env.sh (np_python), the same core pins as the Java arm with T threads, BLAS thread env set BEFORE python starts
  PYX=$(np_python) && [ -x "$PYX" ] || { echo "run_cell.sh: no numpy python (np_python)" >&2; exit 4; }
  SIDECAR_QUIET=1 SIDECAR_CPU=15 "$H/../resource-profile-20261106/with_sidecar.sh" "$OUT/sc" - -- \
    taskset -c "$CPUS" env OPENBLAS_NUM_THREADS="$T" OMP_NUM_THREADS="$T" MKL_NUM_THREADS="$T" SB_MAXQ="${SB_MAXQ:-1000}" SB_WARM_S="${SB_WARM_S:-3}" SB_BUDGET_S="${SB_BUDGET_S:-8}" \
    "$PYX" -I "$H/src/numpy_scan.py" "$KIND" "$N" "$T" "$DIM" "$DATA/base.npy" "$DATA/q.npy" "$OUT/ids.txt" > "$OUT/run.txt" 2> "$OUT/run.err"
  rc=$?; echo "pins cpus=$CPUS sidecar_cpu=15 numpy rc=$rc" > "$OUT/cell.meta"; exit "$rc";;
esac
[ -e "$BASE/prep.txt" ] || { echo "run_cell.sh: not prepared (prep.sh)" >&2; exit 3; }
CP=$(ls "$JARS"/*.jar | tr '\n' ':')$BASE/classes$V
SBP=(-Dsb.maxq="${SB_MAXQ:-1000}" -Dsb.warm_s="${SB_WARM_S:-3}" -Dsb.budget_s="${SB_BUDGET_S:-8}")
SIDECAR_QUIET=1 SIDECAR_CPU=15 "$H/../resource-profile-20261106/with_sidecar.sh" "$OUT/sc" - -- \
  taskset -c "$CPUS" "$(JDKDIR "$V")/bin/java" "${JFLAGS[@]}" -Xmx"$(xmx_of "$N")" "${SBP[@]}" -cp "$CP" ScanBench "$KIND" "$N" "$T" "$DIM" "$DATA/base.npy" "$DATA/q.npy" "$OUT/ids.txt" > "$OUT/run.txt" 2> "$OUT/run.err"
rc=$?
echo "pins cpus=$CPUS sidecar_cpu=15 jdk=$V rc=$rc" > "$OUT/cell.meta"
exit "$rc"
