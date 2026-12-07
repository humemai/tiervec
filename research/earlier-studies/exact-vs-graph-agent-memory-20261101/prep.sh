#!/usr/bin/env bash
# REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study is reported or dropped. prep.sh [N0LIST [TMAX [QS]]]: UNTIMED. WRITTEN 2026-11-01, NOT RUN. am_exact.py data (insert stream, query set, plan, truth pieces for every N0) and am_exact.py build for every database variant
# of every unit n<N0> (variants_of in env.sh: `inf` = LSM_VECTOR graph for G and Z, `none` = rows only for X) into $PREP. The `inf` databases of n10000 and n100000 are COPIED from the old study's prep ($OLDPREP, engine e353330c5c, graph built by CREATE INDEX with
# mutationsBeforeRebuild 1e9, the same `am.py build` arguments) when its db.pins lists every file of that directory with the same size; anything else is built. Built with the JVM wheel (PREP_WHEELFILE to change): a database is package-neutral (same engine, same on-disk format).
# Never on the timed cores 6,7 (refused); cores PREP_CPUS (default 8-13). Refuses when $PREP/prep.txt exists. Online on purpose (UVFLAGS="" below): it fills the uv cache with both wheels' dependencies (the timed runs are offline). Defaults: N0LIST 10000,30000,100000  TMAX 3000  QS 500.
set -u
export WHEELFILE=${PREP_WHEELFILE:-~/build-scratch/merged-wheels-pair-release-26.11.1/jvm/arcadedb_jvm-26.11.1-py3-none-manylinux_2_28_x86_64.whl}
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1; N0S=${1:-10000,30000,100000}; TMAX=${2:-3000}; QS=${3:-500}; PC=${PREP_CPUS:-8-13}
case $PC in 6,7|6|7) echo "prep.sh: never on the timed cores 6,7" >&2; exit 4;; esac
[ -f "$DATA768/base.npy" ] && [ -f "$DATA768/q.npy" ] && [ -f "$DATA1536M/base.npy" ] || { echo "prep.sh: data missing ($DATA768, $DATA1536M)" >&2; exit 1; }
[ -s "$PREP/prep.txt" ] && { echo "prep.sh: $PREP is already prepared (prep.txt exists): not rebuilding" >&2; exit 1; }
mkdir -p "$PREP/data" "$PREP/db" || exit 1
UVFLAGS="" ; UVRUN=(uv run --no-project --python "$PY" --with "$WHEELFILE" --with numpy python -I)
# warm the uv cache for BOTH wheels (the timed runs are --offline): importing is enough, no database is opened
for w in "$NATIVE_WHEEL" "$JVM_WHEEL"; do [ -s "$w" ] || { echo "prep.sh: wheel missing: $w" >&2; exit 1; }
  uv run --no-project --python "$PY" --with "$w" --with numpy python -I -c 'import arcadedb, numpy; print("INFO cache warm", arcadedb.__backend__)' || { echo "prep.sh: cannot import $w" >&2; exit 1; }; done
taskset -c "$PC" "${UVRUN[@]}" "$H/am_exact.py" data "$PREP/data" "$N0S" "$TMAX" "$QS" 2>&1 | grep -a -E '^(INFO|DATA|CHECK|Traceback|[A-Za-z.]*(Error|Exception))|^\s+File|^\s+at ' | cut -c1-600
[ "${PIPESTATUS[0]}" = 0 ] && [ -s "$PREP/data/data.json" ] || { echo "prep.sh: data step failed" >&2; exit 1; }
copy_old() { # N0 VARIANT: copy $OLDPREP/db/n<N0>-<VARIANT> when it is the same database; 0 = copied and verified
  local s=$OLDPREP/db/n$1-$2 d=$PREP/db/n$1-$2 want have
  [ "$2" = inf ] && [ -d "$s" ] && [ -s "$OLDPREP/db.pins" ] || return 1
  want=$(grep -a "^n$1-$2/" "$OLDPREP/db.pins" | sed "s#^n$1-$2/##" | LC_ALL=C sort); [ -n "$want" ] || return 1
  taskset -c "$PC" cp -a "$s" "$d" || return 1
  have=$( cd "$d" && find . -type f ! -name '*.lck' -printf '%P %s\n' | LC_ALL=C sort ); [ "$have" = "$want" ] && { echo "INFO copied $s ($(echo "$have" | wc -l) files, sizes equal to the old db.pins)"; return 0; }
  rm -rf "${d:?}"; return 1; }
for n0 in ${N0S//,/ }; do
  for v in $(variants_of "n$n0"); do
    d=$PREP/db/n$n0-$v; mbr=$(mbr_of "$v")
    copy_old "$n0" "$v" && continue
    taskset -c "$PC" "${UVRUN[@]}" "$H/am_exact.py" build "$d" "$n0" "$mbr" 2>&1 | grep -a -E '^(INFO|CHECK|Traceback|[A-Za-z.]*(Error|Exception))|^\s+File|^\s+at ' | cut -c1-600
    [ "${PIPESTATUS[0]}" = 0 ] && [ -d "$d" ] || { echo "prep.sh: build $d failed" >&2; exit 1; }
  done
done
( cd "$PREP/db" && find . -type f ! -name '*.lck' -printf '%P %s\n' | LC_ALL=C sort ) > "$PREP/db.pins"
( cd "$PREP/data" && sha256sum *.npy *.npz ) > "$PREP/data.sha256"
printf 'wheel %s python %s n0 %s tmax %s qs %s qpt %s ef %s heap %s built_with %s\n' "$WHEEL" "$PY" "$N0S" "$TMAX" "$QS" "$AM_QPT" "$AM_EF" "$AM_HEAP" "$(basename "$WHEELFILE")" > "$PREP/prep.txt"
echo "PREP DONE $PREP"
