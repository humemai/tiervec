#!/usr/bin/env bash
# tiervec#12, the timed runs of FilterRange under the rules on the issue: 3 rounds, one fresh JVM per data set and size in each, pinned to cores
# 6 and 7, one at a time under the exclusive laptop lock with the gates of night_lib.sh. No run starts after the deadline. Resumes: a run with a
# timed.tsv is kept. A run during which the package throttled for more than 1% of its wall time is repeated once and the first kept as invalid.
# SMOKE=1: one tiny run per data set at 10,000 rows into smoke/, shared lock, no gates, no figure for a claim.
set -u
export PATH="$HOME/.local/bin:$PATH"
KIT=$HOME/build-scratch/tv12
SIFT=$HOME/build-scratch/kits28-data/sift128-l2
JAVA=$KIT/jdk25/bin/java
export NIGHT_DEADLINE=${NIGHT_DEADLINE:-$(date -d '2026-11-30T06:30:00+09:00' +%s)}
# shellcheck source=/dev/null
. "${GATES_LIB:?path of the script that defines the lock and gate functions night_*}"
SMOKE=${SMOKE:-0}
OUT=$KIT/timed
ROUNDS="1 2 3" ROWS="10000 100000" QUERIES=200 PASSES=3 SHARES=0.5,0.3,0.2,0.1,0.05,0.02,0.01,0.001
if [ "$SMOKE" = 1 ]; then OUT=$KIT/smoke ROUNDS=1 ROWS=10000 QUERIES=10 PASSES=1 SHARES=0.5,0.01; fi
CPUS=6,7
THROTTLE=/sys/devices/system/cpu/cpu6/thermal_throttle/package_throttle_total_time_ms
log() { echo "$(date +%T) $*" | tee -a "$OUT/run.log"; }
mkdir -p "$OUT"
cd "$KIT/wt" || exit 2

one() { # one DATA ROWS DIR : 0 done, 1 failed, 3 deadline
    local set=$1 rows=$2 dir=$3 rc t0 t1 th0 th1 temp
    local -a args cmd
    case $set in
    sift128) args=(--data "$SIFT") ;;
    dbpedia768) args=(--data "$KIT/data/dbpedia" --dim 768) ;;
    *) args=(--data "$KIT/data/dbpedia") ;;
    esac
    mkdir -p "$dir"
    cmd=(taskset -c "$CPUS" "$JAVA" -Xms3g -Xmx3g -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector
        -cp "$KIT/classes" ai.humem.tiervec.FilterRange "${args[@]}" --rows "$rows" --queries "$QUERIES" --passes "$PASSES" --shares "$SHARES"
        --arms walk,scanfirst --graph "$KIT/graphs/$set-$rows.tvg" --out "$dir")
    if [ "$SMOKE" = 1 ]; then
        flock -s "$NIGHT_LOCK" "${cmd[@]}" >"$dir/run.out" 2>&1
        return $?
    fi
    [ "$(date +%s)" -ge "$NIGHT_DEADLINE" ] && return 3
    night_take || return 3
    if ! night_arm_gate || [ "$(date +%s)" -ge "$NIGHT_DEADLINE" ]; then
        night_release
        return 3
    fi
    temp=$(night_temp_c)
    th0=$(cat "$THROTTLE")
    t0=$(date +%s%3N)
    timeout -k 30 1500 "${cmd[@]}" >"$dir/run.out" 2>&1 8>&-
    rc=$?
    t1=$(date +%s%3N)
    th1=$(cat "$THROTTLE")
    night_release
    echo "{\"set\": \"$set\", \"rows\": $rows, \"rc\": $rc, \"start_ms\": $t0, \"wall_ms\": $((t1 - t0)), \"start_pkg_c\": ${temp:-null}, \"throttle_ms\": $((th1 - th0))}" >"$dir/meta.json"
    return $rc
}

problems=0
for round in $ROUNDS; do
    for rows in $ROWS; do
        for set in sift128 dbpedia768 dbpedia1536; do
            dir=$OUT/r$round/$set-$rows
            [ -s "$dir/timed.tsv" ] && continue
            [ -f "$KIT/graphs/$set-$rows.tvg.ok" ] || { log "no graph for $set $rows"; problems=1; continue; }
            for attempt in 1 2; do
                log "run round $round $set $rows attempt $attempt"
                one "$set" "$rows" "$dir"
                rc=$?
                [ $rc = 3 ] && { log "deadline: stop"; exit 3; }
                if [ $rc != 0 ] || [ ! -s "$dir/timed.tsv" ]; then
                    log "FAILED rc $rc: $(grep -m1 -E 'FAILURE|Exception|Error' "$dir/run.out")"
                    problems=1
                    break
                fi
                [ "$SMOKE" = 1 ] && break
                th=$(sed -n 's/.*"throttle_ms": \([0-9]*\).*/\1/p' "$dir/meta.json")
                wall=$(sed -n 's/.*"wall_ms": \([0-9]*\).*/\1/p' "$dir/meta.json")
                log "done in $((wall / 1000)) s, throttle $th ms"
                [ $((th * 100)) -le "$wall" ] && break
                mv "$dir" "$dir.invalid$attempt" || exit 2
                log "throttled over 1%: kept as invalid"
            done
        done
    done
done
log "timed runs done, problems=$problems"
exit $problems
