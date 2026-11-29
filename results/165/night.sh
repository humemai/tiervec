#!/usr/bin/env bash
# tvnight-20261129: the unattended laptop night of tiervec#165 (many small collections). Rules and design: PREREG.md. Not tiervec#169: that study
# is registered for another host and runs there.
#
#   MODE=full (default)  the study, output in ./main, gates of night_lib.sh, one timed run at a time under the exclusive laptop lock
#   MODE=smoke           every cell at its smallest scale, output in ./smoke, no figure printed, shared lock, no gates (TVQ_GATES=1: gates too)
#   NIGHT_DEADLINE       epoch seconds, default 2026-11-30 10:00 KST: no step starts after it, a step in flight is killed at it
#
# Resumable: a step whose result file exists is skipped; a step that was cut off is run again from its start. A search round counts only when
# both its runs finished in the same launch. Stop at any moment with `systemctl --user stop tvnight-20261129`: every process of the unit gets
# SIGTERM, the locks fall with the processes, and the same command resumes. No container is started.
# Exit: 0 done, stopped or deadline; 1 steps failed or were skipped; 2 a pin, an input or the setup is wrong.
set -uo pipefail
KIT="$(cd "$(dirname "$0")" && pwd)"
export PATH="$HOME/.local/bin:$PATH"
MODE="${MODE:-full}"
WORK="${TVQ_WORK:-$HOME/tvq-165}"
case $MODE in
full) OUT="${OUT:-$KIT/main}" DATA="$WORK/data" GATES=1 ;;
smoke) OUT="${OUT:-$KIT/smoke}" DATA="$WORK/data-smoke" GATES="${TVQ_GATES:-0}" ;;
*)
    echo "MODE must be full or smoke" >&2
    exit 2
    ;;
esac
export TVQ_CPUS="${TVQ_CPUS:-6,7}"
export NIGHT_DEADLINE="${NIGHT_DEADLINE:-$(date -d '2026-11-30T10:00:00+09:00' +%s)}"
case $NIGHT_DEADLINE in '' | *[!0-9]*)
    echo "NIGHT_DEADLINE must be epoch seconds" >&2
    exit 2
    ;;
esac
[ "$GATES" = 1 ] || export NIGHT_DRY=1
# a tier opened from a directory keeps its lock file open: the 10,000-tier cells need more than the 1,024 files of a user unit
ulimit -Sn "$(ulimit -Hn)" || echo "could not raise the open-file limit" >&2
NOISE="$HOME/noise.jsonl"
SHA=7d954a3aa2d54258469755a031ba32e112b24270
REPO=tiervec-repo
JAVA="$WORK/jdk25/bin/java"
CLASSES="$WORK/classes"

mkdir -p "$OUT/logs" "$OUT/fail" "$OUT/build" "$OUT/foot" "$DATA" || exit 2
exec 9>"$OUT/.runner.lock"
flock -n 9 || {
    echo "another runner works on $OUT" >&2
    exit 2
}
exec >>"$OUT/night.log" 2>&1
# shellcheck source=/dev/null
. "$KIT/night_lib.sh"

log() { printf '%s %s\n' "$(date '+%F %T')" "$*"; }
trap 'log "stop requested: the step in flight is dropped; the same command resumes"; exit 0' TERM INT HUP
left() { echo $((NIGHT_DEADLINE - $(date +%s))); }
over() { [ "$(left)" -le 0 ]; }
py() { uv run --offline --no-project python -I -B "$KIT/score.py" "$@"; }
report() { py report "$OUT" "$MODE" || log "the report failed"; }
finish() {
    report
    log "$1"
    exit "$2"
}
deadline_check() { if over; then finish "deadline reached: stopped; a later launch with a later NIGHT_DEADLINE resumes" 0; fi; }

log "start mode=$MODE gates=$GATES out=$OUT cpus=$TVQ_CPUS deadline=$(date -d "@$NIGHT_DEADLINE" '+%F %T %Z')"
deadline_check
(cd "$KIT" && sha256sum --quiet -c SHA256SUMS) || finish "the kit differs from SHA256SUMS" 2
grep -qF 'JAVA_RUNTIME_VERSION="25.0.5+8-LTS"' "$WORK/jdk25/release" || finish "the JDK at $WORK/jdk25 is missing or is not Temurin 25.0.5+8" 2
if [ "$GATES" = 1 ] && [ $(($(date +%s) - $(stat -c %Y "$NOISE" 2>/dev/null || echo 0))) -gt 60 ]; then
    finish "the noise sampler (tools/laptop_noise.py) has written nothing for 60 s: start it first" 2
fi

# compile once per pinned commit and harness (untimed)
stamp="$SHA $(sha256sum "$KIT/harness/ai/humem/tiervec/ManyTiers.java" | cut -d' ' -f1)"
if [ "$(cat "$CLASSES/.stamp" 2>/dev/null)" != "$stamp" ]; then
    rm -rf "$WORK/src" "$CLASSES"
    mkdir -p "$WORK/src" "$CLASSES"
    git -C "$REPO" archive "$SHA" src/main | tar -x -C "$WORK/src" || finish "git archive of $SHA failed" 2
    mapfile -t sources < <(find "$WORK/src/src/main/java" -name '*.java' | LC_ALL=C sort)
    timeout "$(left)" flock -s "$NIGHT_LOCK" nice "$WORK/jdk25/bin/javac" -J-Xmx1g -d "$CLASSES" --add-modules jdk.incubator.vector \
        "${sources[@]}" "$KIT/harness/ai/humem/tiervec/ManyTiers.java" || finish "javac failed" 2
    printf '%s' "$stamp" >"$CLASSES/.stamp"
fi
{
    printf 'launch %s\nmode %s\ncommit %s\nkernel %s\n' "$(date -Is)" "$MODE" "$SHA" "$(uname -srm)"
    grep -m1 'model name' /proc/cpuinfo
    printf 'no_turbo %s\ngovernor %s\n' "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo)" \
        "$(cat /sys/devices/system/cpu/cpu6/cpufreq/scaling_governor)"
    printf 'power_online %s\n' "$(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')"
    "$JAVA" -version 2>&1
    findmnt -no SOURCE,FSTYPE,OPTIONS -T "$DATA"
    (cd "$CLASSES" && find . -name '*.class' | LC_ALL=C sort | xargs -d '\n' sha256sum | sha256sum)
} >>"$OUT/env.txt"

avail_gb() { awk '/^MemAvailable:/{print int($2/1048576)}' /proc/meminfo; }
need_mem() { # need_mem GB: wait up to 15 minutes for it
    local want=$1 t0=$SECONDS
    while [ "$(avail_gb)" -lt "$want" ]; do
        over && return 1
        [ $((SECONDS - t0)) -ge 900 ] && return 1
        sleep 30
    done
}

# run_step ID RESULT HEAP_GB KIND ARGS... : one JVM. KIND build|foot hold the lock shared, KIND timed is pinned (the caller holds the lock).
# 0 done (now or before), 2 failed or skipped. Two failures of a step: it is skipped from then on (delete $OUT/fail/ID to try again).
PROBLEMS=0
run_step() {
    local id=$1 result=$2 heap=$3 kind=$4 rc n
    shift 4
    [ -s "$result" ] && return 0
    deadline_check
    n=0
    [ -f "$OUT/fail/$id" ] && n=$(wc -l <"$OUT/fail/$id")
    if [ "$n" -ge 2 ]; then
        log "skip $id: it failed $n times"
        PROBLEMS=1
        return 2
    fi
    if ! need_mem $((heap + 2)); then
        deadline_check
        log "skip $id: needs $((heap + 2)) GB available, has $(avail_gb)"
        PROBLEMS=1
        return 2
    fi
    mkdir -p "$(dirname "$result")"
    local -a cmd flags
    case $kind in
    build) cmd=(flock -s "$NIGHT_LOCK" nice -n 5) flags=("-Xmx${heap}g") ;;
    foot) cmd=(flock -s "$NIGHT_LOCK" nice -n 5) flags=(-Xms64m "-Xmx${heap}g" -XX:MinHeapFreeRatio=5 -XX:MaxHeapFreeRatio=10) ;;
    timed)
        cmd=(taskset -c "$TVQ_CPUS")
        [ "$GATES" = 1 ] || cmd=(flock -s "$NIGHT_LOCK" taskset -c "$TVQ_CPUS")
        flags=("-Xms${heap}g" "-Xmx${heap}g" -XX:+AlwaysPreTouch)
        ;;
    esac
    log "run $id (heap ${heap} g)"
    local t0=$SECONDS
    timeout -k 30 "$(left)" "${cmd[@]}" "$JAVA" "${flags[@]}" -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector \
        --enable-native-access=ALL-UNNAMED -cp "$CLASSES" ai.humem.tiervec.ManyTiers "$@" "$result" >>"$OUT/logs/$id.log" 2>&1
    rc=$?
    if [ "$rc" = 0 ] && [ -s "$result" ]; then
        log "done $id in $((SECONDS - t0)) s"
        return 0
    fi
    rm -f "$result.tmp"
    deadline_check
    case $rc in 130 | 143) finish "stop requested during $id (rc $rc): the same command resumes" 0 ;; esac
    echo "$(date -Is) rc $rc" >>"$OUT/fail/$id"
    log "FAILED $id rc $rc after $((SECONDS - t0)) s: $(grep -m1 -E 'CHECK FAILED|Exception|Error' "$OUT/logs/$id.log")"
    PROBLEMS=1
    return 2
}

take() {
    [ "$GATES" = 1 ] || return 0
    night_take || finish "deadline reached while waiting for the timed lock" 0
}
release() { [ "$GATES" != 1 ] || night_release; }
gate() {
    [ "$GATES" = 1 ] || return 0
    night_arm_gate || {
        release
        finish "deadline reached in the quiet gate" 0
    }
}
settle() { [ "$GATES" = 1 ] || sleep 6; } # without gates (smoke) the noise sampler still needs one row after a run

heap_of() { # heap in GB of a cell
    [ "$MODE" = smoke ] && {
        echo 2
        return
    }
    case $1 in
    n10000r200 | n1000r2000) echo 12 ;; # sized from the smoke: about 4 GB held, about 10 GB at the peak of the shared build
    n10000r20 | skew | n1000r200 | n100r2000) echo 5 ;;
    *) echo 3 ;;
    esac
}

if [ "$MODE" = full ]; then
    CELLS=(n1000r200 n1000r2000 n10000r200 n10000r20 skew n100r200 n100r2000 n1000r20 n100r20)
    EMPTY=(n1000r20 n10000r20) STANDALONE=n1000r20
    REOPEN_TIERS=200 REOPEN_WARMUPS=600 REOPEN_RUNS=3 REOPEN_MAX=5
    ROUNDS=5 MAX_ROUNDS=7 MIN_CLEAN=4 WARM_S=20 TIMED_S=15
else
    # the same nine cells with the number of collections divided by 50, and a small skewed mix
    CELLS=(n20r200 n20r2000 n200r200 n200r20 skewsmoke n2r200 n2r2000 n20r20 n2r20)
    EMPTY=(n20r20 n200r20) STANDALONE=n20r20
    REOPEN_TIERS=5 REOPEN_WARMUPS=40 REOPEN_RUNS=1 REOPEN_MAX=1
    ROUNDS=1 MAX_ROUNDS=1 MIN_CLEAN=0 WARM_S=2 TIMED_S=6
fi

# ---------------------------------------------------------------- 1. reopen: checkpoint, close, open, first search
for r in 20 200 2000; do
    dir="$DATA/reopen-r$r"
    if [ ! -f "$dir/.built" ] || [ ! -s "$OUT/reopen-build/r$r.json" ]; then
        rm -rf "$dir" "$OUT/reopen-build/r$r.json"
        run_step "reopen-build-r$r" "$OUT/reopen-build/r$r.json" 3 build reopen-build "$r" "$REOPEN_TIERS" "$dir" 8 && touch "$dir/.built"
    fi
done
reopen_run() { # reopen_run ROWS K
    local r=$1 k=$2 dir="$DATA/reopen-r$1" res="$OUT/reopen/r$1/run$2.json"
    [ -f "$dir/.built" ] || return 0
    [ -s "$res" ] && grep -q '"clean"' "$res" && return 0
    rm -f "$res"
    take
    gate
    if run_step "reopen-r$r-run$k" "$res" 3 timed reopen "$r" "$REOPEN_TIERS" "$REOPEN_WARMUPS" "$dir" "$WORK/scratch-reopen"; then
        release
        sleep 6 # the noise sampler writes every 5 s: let it cover the end of the run
        log "reopen r$r run$k: $(py judge "$res" "$NOISE")"
    else
        release
    fi
}
for ((k = 1; k <= REOPEN_RUNS; k++)); do
    for r in 20 200 2000; do reopen_run "$r" "$k"; done
done
for ((k = REOPEN_RUNS + 1; k <= REOPEN_MAX; k++)); do
    for r in 20 200 2000; do
        [ "$(py clean-reopen "$OUT/reopen/r$r")" -ge 3 ] || reopen_run "$r" "$k"
    done
done
report

# ---------------------------------------------------------------- 2. footprints that need no build
for s in "${EMPTY[@]}"; do
    mkdir -p "$DATA/$s"
    run_step "foot-$s-per-empty" "$OUT/foot/$s-per-empty.json" 3 foot foot "$s" per empty "$DATA/$s"
done
mkdir -p "$DATA/$STANDALONE"
run_step "foot-$STANDALONE-per-standalone" "$OUT/foot/$STANDALONE-per-standalone.json" 3 foot foot "$STANDALONE" per standalone "$DATA/$STANDALONE"
report

# ---------------------------------------------------------------- 3. the cells: build, footprint, search rounds
for cell in "${CELLS[@]}"; do
    deadline_check
    h=$(heap_of "$cell")
    d="$DATA/$cell"
    built=1
    for layout in per shared; do
        if [ ! -f "$d/.built-$layout" ] || [ ! -s "$OUT/build/$cell-$layout.json" ]; then
            rm -rf "${d:?}/$layout" "$OUT/build/$cell-$layout.json"
            mkdir -p "$d"
            if run_step "build-$cell-$layout" "$OUT/build/$cell-$layout.json" "$h" build build "$cell" "$layout" "$d" 8; then
                touch "$d/.built-$layout"
            else
                built=0
            fi
        fi
    done
    [ "$built" = 1 ] || continue
    for layout in per shared; do
        run_step "foot-$cell-$layout-open" "$OUT/foot/$cell-$layout-open.json" "$h" foot foot "$cell" "$layout" open "$d"
    done
    case $cell in
    *r2000) ;; # a tail seals at 2,000 rows: the tail state of these cells is the sealed one
    *)
        th=$h
        [ "$cell" = n10000r200 ] && th=14
        run_step "foot-$cell-per-tail" "$OUT/foot/$cell-per-tail.json" "$th" foot foot "$cell" per tail "$d"
        ;;
    esac
    c="$OUT/search/$cell"
    mkdir -p "$c"
    for ((n = 1; n <= MAX_ROUNDS; n++)); do
        if [ "$n" -gt "$ROUNDS" ]; then
            [ "$(py clean-rounds "$c")" -ge "$MIN_CLEAN" ] && break
        fi
        [ -f "$c/r$n.done" ] && continue
        if [ $((n % 2)) = 1 ]; then order=(per shared); else order=(shared per); fi
        rm -f "$c/r$n-per.json" "$c/r$n-shared.json"
        ok=1
        take
        for layout in "${order[@]}"; do
            gate
            run_step "search-$cell-r$n-$layout" "$c/r$n-$layout.json" "$h" timed search "$cell" "$layout" "$d" "$WARM_S" "$TIMED_S" || {
                ok=0
                break
            }
            settle
        done
        release
        [ "$ok" = 1 ] || continue
        sleep 6 # the noise sampler writes every 5 s: let it cover the end of the last run
        for layout in per shared; do
            log "search $cell r$n $layout: $(py judge "$c/r$n-$layout.json" "$NOISE")"
        done
        touch "$c/r$n.done"
    done
    report
done

if [ "$PROBLEMS" = 0 ]; then
    touch "$OUT/DONE"
    finish "queue complete" 0
fi
finish "queue ended with failed or skipped steps (see summary.md); the same command retries them" 1
