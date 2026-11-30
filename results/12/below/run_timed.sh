#!/usr/bin/env bash
# tiervec#12, filterScanBelow 0.02 against the default 0: the timed runs of FilterRange under the rules on the issue. 3 rounds, in each one fresh
# JVM per layout, data set, and size, pinned to cores 6 and 7, one at a time under the exclusive laptop lock with the gates of the script in
# GATES_LIB. No run starts after the deadline and a run in flight is stopped at it. Resumes: a finished run is kept. Stop at any moment: the run
# in flight is dropped. A run is invalid when the package throttled for more than 1% of its wall time, or when other processes used more than 0.2 of
# a core on cores 6 and 7; it is repeated once, and the invalid directory is kept.
# WAIT_UNIT, WAIT_LOG, NOT_BEFORE: do not start while another timed unit works: wait until NOT_BEFORE, or until that unit has written its log
# and is no longer active.
# SMOKE=1: tiny runs into smoke/, shared lock, no gates, no figure for a claim.
set -u
export PATH="$HOME/.local/bin:$PATH"
KIT=$HOME/build-scratch/tv12b
SIFT=$HOME/build-scratch/kits28-data/sift128-l2
JAVA=$KIT/jdk25/bin/java
export NIGHT_DEADLINE=${NIGHT_DEADLINE:-$(date -d '2026-11-30T11:00:00+09:00' +%s)}
# shellcheck source=/dev/null
. "${GATES_LIB:?path of the script that defines the lock and gate functions night_*}"
SMOKE=${SMOKE:-0}
OUT=$KIT/timed
ROUNDS="1 2 3" PASSES=3 SHARES=0.5,0.1,0.05,0.03,0.02,0.015,0.01,0.005,0.001
# layout:data:rows, in the order of a round
RUNS="single:sift128:100000 single:dbpedia768:100000 single:dbpedia1536:100000
tier8:sift128:100000 tier8:dbpedia768:100000 tier8:dbpedia1536:100000
single:sift128:10000 single:dbpedia768:10000 single:dbpedia1536:10000"
if [ "$SMOKE" = 1 ]; then
    OUT=$KIT/smoke ROUNDS=1 PASSES=1 SHARES=0.5,0.02,0.001
    RUNS="single:sift128:10000 tier8:sift128:100000 single:dbpedia1536:10000 tier8:dbpedia768:100000"
fi
CPUS=6,7
THROTTLE=/sys/devices/system/cpu/cpu6/thermal_throttle/package_throttle_total_time_ms
mkdir -p "$OUT"
log() { echo "$(date +%T) $*" | tee -a "$OUT/run.log"; }
trap 'log "stop requested: the run in flight is dropped; the same command resumes"; exit 0' TERM INT HUP
cd "$KIT/wt" || exit 2
busy() { awk '$1 == "cpu6" || $1 == "cpu7" { s += $2 + $3 + $4 + $7 + $8 + $9 } END { print s }' /proc/stat; } # jiffies of 10 ms
left() { echo $((NIGHT_DEADLINE - $(date +%s))); }

one() { # one LAYOUT DATA ROWS DIR : 0 done, 1 failed, 3 deadline
    local layout=$1 set=$2 rows=$3 dir=$4 rc t0 t1 th0 th1 temp b0 b1 cpu queries=200 segments=1 graph
    local -a args cmd
    case $set in
    sift128) args=(--data "$SIFT") ;;
    dbpedia768) args=(--data "$KIT/data/dbpedia" --dim 768) ;;
    *) args=(--data "$KIT/data/dbpedia") ;;
    esac
    graph=$KIT/graphs/$set-$rows.tvg
    if [ "$layout" = tier8 ]; then
        segments=8 queries=100 graph=$KIT/graphs/tier8-$set-$rows
    fi
    [ "$SMOKE" != 1 ] || queries=10
    [ -f "$graph.ok" ] || { echo "no graph $graph" >&2; return 1; }
    mkdir -p "$dir"
    cmd=(taskset -c "$CPUS" "$JAVA" -Xms3g -Xmx3g -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector
        -cp "$KIT/classes" ai.humem.tiervec.FilterRange "${args[@]}" --rows "$rows" --queries "$queries" --passes "$PASSES" --shares "$SHARES"
        --arms walk,below --below 0.02 --segments "$segments" --graph "$graph" --out "$dir")
    if [ "$SMOKE" = 1 ]; then
        flock -s "$NIGHT_LOCK" "${cmd[@]}" >"$dir/run.out" 2>&1
        return $?
    fi
    [ "$(left)" -gt 0 ] || return 3
    night_take || return 3
    if ! night_arm_gate || [ "$(left)" -le 0 ]; then
        night_release
        return 3
    fi
    temp=$(night_temp_c)
    th0=$(cat "$THROTTLE")
    b0=$(busy)
    t0=$(date +%s%3N)
    timeout -k 30 "$(left)" /usr/bin/time -o "$dir/cpu.txt" -f '%U %S' "${cmd[@]}" >"$dir/run.out" 2>&1 8>&-
    rc=$?
    t1=$(date +%s%3N)
    b1=$(busy)
    th1=$(cat "$THROTTLE")
    night_release
    [ $rc != 0 ] && [ "$(left)" -le 0 ] && return 3
    cpu=$(tail -1 "$dir/cpu.txt" | awk '{ printf "%d", ($1 + $2) * 1000 }')
    echo "{\"layout\": \"$layout\", \"set\": \"$set\", \"rows\": $rows, \"segments\": $segments, \"rc\": $rc, \"start_ms\": $t0, \"wall_ms\": $((t1 - t0)), \"start_pkg_c\": ${temp:-null}, \"throttle_ms\": $((th1 - th0)), \"jvm_cpu_ms\": ${cpu:-0}, \"other_cpu_ms\": $(((b1 - b0) * 10 - ${cpu:-0}))}" >"$dir/meta.json"
    return $rc
}

if [ "$SMOKE" != 1 ] && [ -n "${NOT_BEFORE:-}" ]; then
    log "waiting for the other timed unit (at the latest until $(date -d "@$NOT_BEFORE" '+%T %Z'))"
    while [ "$(date +%s)" -lt "$NOT_BEFORE" ]; do
        [ -s "${WAIT_LOG:-/nonexistent}" ] && ! systemctl --user is-active --quiet "${WAIT_UNIT:?}" && break
        sleep 60
    done
fi
log "start smoke=$SMOKE deadline=$(date -d "@$NIGHT_DEADLINE" '+%F %T %Z') commit=$(git rev-parse HEAD)"
if [ "$SMOKE" != 1 ]; then
    {
        echo "launch $(date -Is)"
        git rev-parse HEAD
        uname -srm
        grep -m1 'model name' /proc/cpuinfo
        echo "no_turbo $(cat /sys/devices/system/cpu/intel_pstate/no_turbo) governor $(cat /sys/devices/system/cpu/cpu6/cpufreq/scaling_governor) cpus $CPUS"
        echo "power_online $(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')"
        "$JAVA" -version 2>&1
    } >>"$OUT/env.txt"
fi

problems=0
for round in $ROUNDS; do
    for run in $RUNS; do
        IFS=: read -r layout set rows <<<"$run"
        dir=$OUT/r$round/$layout-$set-$rows
        [ -f "$dir/done" ] && continue
        for attempt in 1 2; do
            [ -d "$dir.invalid2" ] && break
            [ "$attempt" = 1 ] && [ -d "$dir.invalid1" ] && continue
            log "run round $round $layout $set $rows attempt $attempt"
            one "$layout" "$set" "$rows" "$dir"
            rc=$?
            [ $rc = 3 ] && { log "deadline: stop"; exit 0; }
            if [ $rc != 0 ] || [ ! -s "$dir/timed.tsv" ] || ! grep -q '^SUMMARY status=OK failures=0' "$dir/result.txt"; then
                log "FAILED rc $rc: $(grep -m1 -E 'FAILURE|Exception|Error' "$dir/run.out")"
                problems=1
                break
            fi
            if [ "$SMOKE" = 1 ]; then
                touch "$dir/done"
                break
            fi
            th=$(sed -n 's/.*"throttle_ms": \([0-9]*\).*/\1/p' "$dir/meta.json")
            wall=$(sed -n 's/.*"wall_ms": \([0-9]*\).*/\1/p' "$dir/meta.json")
            other=$(sed -n 's/.*"other_cpu_ms": \(-*[0-9]*\).*/\1/p' "$dir/meta.json")
            log "done in $((wall / 1000)) s, throttle $th ms, other processes on the cores $other ms"
            if [ $((th * 100)) -le "$wall" ] && [ $((other * 5)) -le "$wall" ]; then
                touch "$dir/done"
                break
            fi
            mv "$dir" "$dir.invalid$attempt" || exit 2
            log "invalid: kept as $(basename "$dir").invalid$attempt"
        done
    done
done
log "timed runs done, problems=$problems"
exit $problems
