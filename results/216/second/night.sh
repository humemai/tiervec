#!/usr/bin/env bash
# tv217f: the unattended laptop A/B of the fold on top of tiervec#217 (A = main, B = the branch). Rules: PREREG.md (the text posted on tiervec#216).
#
#   MODE=full (default)  output in ./main, gates of night_lib.sh, one pair at a time under the exclusive laptop lock
#   MODE=smoke           every cell at a small scale, output in ./smoke, shared lock, no gates
#   NIGHT_DEADLINE       epoch seconds, default 2026-11-30 08:30 KST: no pair starts after it, a run in flight is killed at it
#
# Order per round: defdel, dbdel, cand, def. The control (def) is dropped first when time is short: it starts only when the long cells still fit.
# Resumable: a pair (one round of one cell) counts when both its runs finished in the same launch (a .done file); a finished pair is skipped.
# Stop at any moment with `systemctl --user stop tv217f-20261130`.
# Exit: 0 done, stopped or deadline; 1 runs failed; 2 a pin, an input or the setup is wrong.
set -uo pipefail
KIT="$(cd "$(dirname "$0")" && pwd)"
export PATH="$HOME/.local/bin:$PATH"
MODE="${MODE:-full}"
WORK=work
SHARED=work-first
case $MODE in
full) OUT="$KIT/main" GATES=1 ;;
smoke) OUT="$KIT/smoke" GATES=0 ;;
*)
    echo "MODE must be full or smoke" >&2
    exit 2
    ;;
esac
export NIGHT_DEADLINE="${NIGHT_DEADLINE:-$(date -d '2026-11-30T08:30:00+09:00' +%s)}"
case $NIGHT_DEADLINE in '' | *[!0-9]*)
    echo "NIGHT_DEADLINE must be epoch seconds" >&2
    exit 2
    ;;
esac
[ "$GATES" = 1 ] || export NIGHT_DRY=1
CPUS=4-11
NOISE=noise.jsonl
BASE_SHA=e068d5b9711b84feac188dbfd1f46f6098a41e9b
HEAD_SHA=6d1e58062c243eb7789903a778733f156a8ab6a5
REPO=tiervec-repo
JAVA="$SHARED/jdk25/bin/java"
SIFT=data/sift128-l2
DB="$SHARED/dbpedia768"

mkdir -p "$OUT/runs" "$OUT/logs" "$OUT/fail" "$WORK/raw/$MODE" || exit 2
exec 9>"$OUT/.runner.lock"
flock -n 9 || {
    echo "another runner works on $OUT" >&2
    exit 2
}
exec >>"$OUT/night.log" 2>&1
# shellcheck source=/dev/null
. "$KIT/night_lib.sh" # the gate library of the benchmark machine, not part of these files

log() { printf '%s %s\n' "$(date '+%F %T')" "$*"; }
trap 'log "stop requested: the pair in flight is dropped; the same command resumes"; exit 0' TERM INT HUP
left() { echo $((NIGHT_DEADLINE - $(date +%s))); }
py() { uv run --offline --no-project python -I -B "$KIT/score.py" "$@"; }
report() { py report "$OUT" || log "the report failed"; }
finish() {
    report
    log "$1"
    exit "$2"
}

log "start mode=$MODE gates=$GATES out=$OUT cpus=$CPUS deadline=$(date -d "@$NIGHT_DEADLINE" '+%F %T %Z')"
[ "$(left)" -gt 0 ] || finish "deadline reached" 0
(cd "$KIT" && sha256sum --quiet -c SHA256SUMS) || finish "the kit differs from SHA256SUMS" 2
grep -qF 'JAVA_RUNTIME_VERSION="25.0.5+8-LTS"' "$SHARED/jdk25/release" || finish "the JDK is missing or is not Temurin 25.0.5+8" 2
(cd "$SIFT" && printf '%s\n' "$(sed 's#sift128-l2/##' "$KIT/data-sift.sha256")" | sha256sum --quiet -c -) || finish "the sift data differs" 2
(cd "$DB" && sha256sum --quiet -c "$KIT/data-dbpedia768.sha256") || finish "the dbpedia data differs" 2
if [ "$GATES" = 1 ] && [ $(($(date +%s) - $(stat -c %Y "$NOISE" 2>/dev/null || echo 0))) -gt 60 ]; then
    finish "the noise sampler has written nothing for 60 s" 2
fi

# compile both pinned commits with the one harness (untimed)
stamp="$BASE_SHA $HEAD_SHA $(sha256sum "$KIT/harness/ai/humem/tiervec/SealAB.java" | cut -d' ' -f1)"
if [ "$(cat "$WORK/.stamp" 2>/dev/null)" != "$stamp" ]; then
    for b in base head; do
        sha=$BASE_SHA
        [ $b = head ] && sha=$HEAD_SHA
        rm -rf "${WORK:?}/$b" "${WORK:?}/classes-$b"
        mkdir -p "$WORK/$b" "$WORK/classes-$b"
        git -C "$REPO" archive "$sha" src/main src/bench/java | tar -x -C "$WORK/$b" || finish "git archive of $sha failed" 2
        mapfile -t sources < <(find "$WORK/$b/src/main/java" -name '*.java' | LC_ALL=C sort)
        B="$WORK/$b/src/bench/java/ai/humem/tiervec"
        flock -s "$NIGHT_LOCK" nice "$SHARED/jdk25/bin/javac" -J-Xmx1g -d "$WORK/classes-$b" --add-modules jdk.incubator.vector \
            "${sources[@]}" "$B/Bench.java" "$B/MergeGenerations.java" "$B/RealData.java" "$KIT/harness/ai/humem/tiervec/SealAB.java" ||
            finish "javac failed for $b" 2
    done
    printf '%s' "$stamp" >"$WORK/.stamp"
fi
{
    printf 'launch %s\nmode %s\nmain %s\npr %s\nkernel %s\n' "$(date -Is)" "$MODE" "$BASE_SHA" "$HEAD_SHA" "$(uname -srm)"
    grep -m1 'model name' /proc/cpuinfo
    printf 'no_turbo %s\ngovernor %s\ncpus %s\n' "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo)" \
        "$(cat /sys/devices/system/cpu/cpu4/cpufreq/scaling_governor)" "$CPUS"
    printf 'power_online %s\n' "$(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')"
    "$JAVA" -version 2>&1
    for b in base head; do printf 'classes-%s %s\n' $b "$(cd "$WORK/classes-$b" && find . -name '*.class' | LC_ALL=C sort | xargs -d '\n' sha256sum | sha256sum)"; done
} >>"$OUT/env.txt"

CAND=(--max-segments 2 --merge-fan 2 --merge-trigger-ratio 0.10 --split-beam true)
cell_args() { # sets ARGS for a cell
    if [ "$MODE" = full ]; then
        case $1 in
        cand) ARGS=(--data "$SIFT" --base 200000 --inserts 60000 --rate 400 "${CAND[@]}") ;;
        def) ARGS=(--data "$SIFT" --base 200000 --inserts 40000 --rate 400) ;;
        defdel) ARGS=(--data "$SIFT" --base 300000 --inserts 25000 --rate 500 --delete-fraction 0.31) ;;
        dbdel) ARGS=(--data "$DB" --base 100000 --inserts 16000 --rate 500 --delete-fraction 0.31) ;;
        layout-sift) ARGS=(--mode layout --data "$SIFT" --base 200000) ;;
        layout-db) ARGS=(--mode layout --data "$DB" --base 100000 --layouts 0:8000,0:4000,1:4000,2:4000,4:4000) ;;
        esac
        ARGS+=(--cool-to 65 --cool-cap 120 --idle-seconds 10)
    else
        case $1 in
        cand) ARGS=(--data "$SIFT" --base 10000 --inserts 12000 --rate 4000 "${CAND[@]}") ;;
        def) ARGS=(--data "$SIFT" --base 10000 --inserts 12000 --rate 4000) ;;
        defdel) ARGS=(--data "$SIFT" --base 20000 --inserts 12000 --rate 4000 --delete-fraction 0.31) ;;
        dbdel) ARGS=(--data "$DB" --base 10000 --inserts 10000 --rate 4000 --delete-fraction 0.31) ;;
        layout-sift) ARGS=(--mode layout --data "$SIFT" --base 10000) ;;
        layout-db) ARGS=(--mode layout --data "$DB" --base 10000) ;;
        esac
        ARGS+=(--idle-seconds 2 --warmup false)
    fi
}
avail_gb() { awk '/^MemAvailable:/{print int($2/1048576)}' /proc/meminfo; }
need_mem() {
    local t0=$SECONDS
    while [ "$(avail_gb)" -lt "$1" ]; do
        [ "$(left)" -le 0 ] && return 1
        [ $((SECONDS - t0)) -ge 900 ] && return 1
        sleep 30
    done
}
run_one() { # run_one ID BUILD CELL: one JVM, pinned; the caller holds the lock
    local id=$1 b=$2 cell=$3 res="$OUT/runs/$1.txt" rc t0=$SECONDS
    local -a cmd=(taskset -c "$CPUS") ARGS
    [ "$GATES" = 1 ] || cmd=(flock -s "$NIGHT_LOCK" taskset -c "$CPUS")
    cell_args "$cell"
    rm -f "$res"
    log "run $id (package $(night_temp_c) C)"
    timeout -k 30 "$(left)" "${cmd[@]}" "$JAVA" -Xms6g -Xmx6g -XX:+UseG1GC -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError \
        --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -cp "$WORK/classes-$b" ai.humem.tiervec.SealAB \
        "${ARGS[@]}" --build-label "$b" --out "$res" --dump "$WORK/raw/$MODE/$id" >"$OUT/logs/$id.log" 2>&1
    rc=$?
    if [ "$rc" = 0 ] && grep -q '^TV217M-END' "$res"; then
        log "done $id in $((SECONDS - t0)) s"
        return 0
    fi
    [ "$(left)" -le 0 ] && finish "deadline reached during $id: the pair is dropped" 0
    case $rc in 130 | 143) finish "stop requested during $id (rc $rc)" 0 ;; esac
    log "FAILED $id rc $rc: $(grep -m1 -E '^FAIL|Exception|Error' "$OUT/logs/$id.log")"
    [ -f "$res" ] && mv "$res" "$OUT/fail/$id.$(date +%H%M%S).txt"
    return 2
}

PROBLEMS=0
pair() { # pair CELL ROUND NEED_SECONDS
    local cell=$1 n=$2 need=$3 done_file="$OUT/runs/$1.r$2.done" b ok=1 fails=0
    [ -f "$done_file" ] && return 0
    [ -f "$OUT/fail/$cell.r$n.count" ] && fails=$(wc -l <"$OUT/fail/$cell.r$n.count")
    [ "$fails" -ge 2 ] && { PROBLEMS=1 && return 0; }
    [ "$(left)" -gt "$need" ] || { log "not started: $cell r$n needs about $need s, $(left) s are left" && return 0; }
    need_mem 8 || { log "skip $cell r$n: needs 8 GB available" && PROBLEMS=1 && return 0; }
    local -a order=(base head)
    [ $((n % 2)) = 1 ] || order=(head base)
    if [ "$GATES" = 1 ]; then night_take || finish "deadline reached while waiting for the timed lock" 0; fi
    for b in "${order[@]}"; do
        if [ "$GATES" = 1 ]; then night_arm_gate || finish "deadline reached in the quiet gate" 0; fi
        run_one "$cell.r$n.$b" "$b" "$cell" || {
            ok=0
            break
        }
    done
    [ "$GATES" != 1 ] || night_release
    if [ "$ok" = 1 ]; then
        touch "$done_file"
        for b in base head; do log "judge $cell r$n $b: $(py judge "$OUT/runs/$cell.r$n.$b.txt")"; done
        report
    else
        date -Is >>"$OUT/fail/$cell.r$n.count"
        PROBLEMS=1
    fi
}
layout() { # layout NAME NEED_SECONDS: search latency and recall of fixed layouts (information only), on the PR head: the search code is the same
    local name=$1 need=$2
    [ -f "$OUT/runs/$name.done" ] && return 0
    [ "$(left)" -gt "$need" ] || { log "not started: $name needs about $need s, $(left) s are left" && return 0; }
    need_mem 8 || return 0
    if [ "$GATES" = 1 ]; then night_take || finish "deadline reached while waiting for the timed lock" 0; fi
    if [ "$GATES" = 1 ]; then night_arm_gate || finish "deadline reached in the quiet gate" 0; fi
    if run_one "$name" head "$name"; then touch "$OUT/runs/$name.done"; else PROBLEMS=1; fi
    [ "$GATES" != 1 ] || night_release
    report
}

ROUNDS=5
[ "$MODE" = smoke ] && ROUNDS=1
# seconds a pair of a long cell takes with its gates, from the first study (an estimate, used only to decide whether the control may start)
declare -A EST=([defdel]=330 [dbdel]=360 [cand]=500)
long_need() { # long_need UPTO: seconds the long-cell pairs of rounds 1..UPTO that are not done still need
    local r c sum=0
    for ((r = 1; r <= $1; r++)); do
        for c in defdel dbdel cand; do [ -f "$OUT/runs/$c.r$r.done" ] || sum=$((sum + EST[$c])); done
    done
    echo "$sum"
}
for ((n = 1; n <= ROUNDS; n++)); do
    pair defdel "$n" 420
    pair dbdel "$n" 420
    pair cand "$n" 600
    keep=3
    [ "$n" -le 3 ] || keep=$ROUNDS
    [ "$MODE" != smoke ] || keep=0
    rest=0
    for ((r = n + 1; r <= keep; r++)); do for c in defdel dbdel cand; do [ -f "$OUT/runs/$c.r$r.done" ] || rest=$((rest + EST[$c])); done; done
    if [ "$(left)" -gt $((400 + rest)) ]; then
        pair def "$n" 400
    else
        log "control dropped: def r$n, the long cells still need about $rest s and $(left) s are left"
    fi
done
log "long cells still open: about $(long_need "$ROUNDS") s"
if [ "$PROBLEMS" = 0 ]; then
    finish "queue complete" 0
fi
finish "queue ended with failed or skipped steps; the same command retries them" 1
