#!/usr/bin/env bash
# Small-memory gates of tiervec (humemai/tiervec#331), kit 20261216, one claim per label. The Worker starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   build        compile src/ with the JDK of config.env (seconds, untimed)
#   smoke        SmallMemoryGate --smoke at 128 dimensions with the posted bars: plumbing only, never a result (8 s of mixed load, 3 kills)
#   s<S>-<dim>   all eleven gates at scale S (collections in steps of 100: 100 = 10,000) and dim 768 or 1536, posted bars, --report-only:
#                gate 8 runs 3,600 s of mixed load, gate 11 kills 20 child JVMs
# The cold opens of gate 6 drop the file cache of the gate's directory with posix_fadvise(DONTNEED) (dropcache.py), because the mini has no passwordless sudo
# for `echo 3 > /proc/sys/vm/drop_caches`: it empties the pages of the gate's own files only. Data are generated (data=generated on every result line).
# Result: result.txt, gates.tsv and run.log in $OUT/. Exit 0 when every gate was measured (a missed bar is a result).
# Lock: flock on $GATE_WORK/.kit.lock, which names "<kit name> <pid>"; a second start of this kit is refused while the first runs (kits need private work folders, never a shared one).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
JAVA="$GATE_JDK/bin/java"; JAVAC="$GATE_JDK/bin/javac"
KIT="$(basename "$HERE")"
mkdir -p "$OUT" "$GATE_WORK"
LOCK="$GATE_WORK/.kit.lock"
# flock on a descriptor that stays open for the whole run: the kernel drops it when the process ends, so there is no stale lock to clear and no race
exec 9>>"$LOCK"
if ! flock -n 9; then
  read -r held_name held_pid < "$LOCK" || true
  echo "the lock $LOCK is held by ${held_name:-?} (pid ${held_pid:-?}): not starting a second claim of this kit" >&2
  exit 2
fi
: > "$LOCK"; echo "$KIT $$" > "$LOCK"
case "$OUT" in
  build)
    rm -rf classes; mkdir classes
    "$JAVAC" -d classes --add-modules jdk.incubator.vector $(find src/main/java src/bench/java -name '*.java') > "$OUT/javac.log" 2>&1
    "$JAVA" -version > "$OUT/java-version.txt" 2>&1
    exit 0 ;;
esac
[ -d classes ] || { echo "run the claim build first" >&2; exit 2; }
WORK="$GATE_WORK/$OUT"
if [ -e "$WORK" ]; then mv "$WORK" "$WORK.prev-$(date -u +%Y%m%dT%H%M%SZ)"; fi
mkdir -p "$WORK"
# sh -c runs this: quote both paths so a space in either stays one argument
DROP="sync; uv run --no-project python -I $(printf %q "$HERE/dropcache.py") $(printf %q "$WORK/run")"
# results of an earlier run of this claim must not pass for this one
rm -f "$OUT/result.txt" "$OUT/gates.tsv" "$OUT/gc.log" "$OUT/safepoint.log" "$OUT/run.log"
rc=0
if [ "$OUT" = smoke ]; then
  "$JAVA" -Xmx2g --add-modules jdk.incubator.vector -cp classes ai.humem.tiervec.SmallMemoryGate gate --smoke --dim 128 --dir "$WORK/run" \
    --report-only --drop-cache "$DROP" --host-label mini > "$OUT/run.log" 2>&1 || rc=$?
else
  [[ "$OUT" =~ ^s([0-9]+)-(768|1536)$ ]] || { echo "unknown claim OUT=$OUT" >&2; exit 2; }
  SCALE="${BASH_REMATCH[1]}"; DIM="${BASH_REMATCH[2]}"
  XMX_VAR="GATE_XMX_$DIM"
  # the GC log and the safepoint log of the whole JVM (the question of gate 8 at 1,536 dimensions: a global pause or not), copied with the results
  "$JAVA" -Xmx"${!XMX_VAR}" -Xlog:"gc*:file=$HERE/$OUT/gc.log:time,uptime,level,tags" -Xlog:"safepoint:file=$HERE/$OUT/safepoint.log:time,uptime,level,tags" \
    --add-modules jdk.incubator.vector -cp classes ai.humem.tiervec.SmallMemoryGate gate --dim "$DIM" --scale "$SCALE" --dir "$WORK/run" \
    --mixed-seconds 3600 --kills 20 --crash-collections 100 \
    --report-only --drop-cache "$DROP" --host-label mini > "$OUT/run.log" 2>&1 || rc=$?
fi
if ! cp "$WORK/run/result.txt" "$WORK/run/gates.tsv" "$OUT/"; then
  echo "could not copy the result files to $OUT: the work folder $WORK stays" >&2
  [ "$rc" -ne 0 ] || rc=4
fi
if [ "$rc" -eq 0 ]; then rm -rf "$WORK"; fi
echo "claim $OUT finished rc=$rc"
exit "$rc"
