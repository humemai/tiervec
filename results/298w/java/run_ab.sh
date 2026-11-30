#!/usr/bin/env bash
# night3-tv298w-java: humemai/tiervec#298, walk first in Java: filterScanBelow 0.02 with walk first (arm B, --walk-first 1) against 0
# (and 0 again, the A/A arm) on the filters of the Rust check of #280 (random, positive = the m nearest rows, negative = the m farthest).
# Rules: results/298w/README.md of tiervec (PR #306), posted on #298 before any timed run; the cells, rounds and A/A rule are those of
# results/280, and rule 3 counts only the cells whose walk at 0 asks the filter more than the walk-first budget.
# The laptop's Worker starts this in the study folder as `bash ./run_ab.sh` with OUT=<label> in the environment; output goes to night.log.
#   smoke   one round, 10 queries, 1 pass, 3 shares: a setup check and a time estimate, never a result
#   main    the check: 10 rounds of the 4 layouts and data sets, 60 cells
# Lane: compare1 (6,7) with no cell class, so the Worker keeps compare2 waiting while it runs (humem-ops #604). The JVM (pinned build,
# pinned JDK and flags, config.env) runs on the lane's two cpus: the search on its main thread, JIT and GC beside it.
# One timed study at a time: the run takes ~/build-scratch/laptop-timed.lock exclusively (agents' heavy builds take it shared), then
# refuses unless the laptop Worker reports every other lane idle and no other job running (lanes_idle.py; lanes-start.txt). Throttle
# counters of the lane's cpus go to env.txt at the start and the end; meta.tsv has the package throttle time and max RSS per JVM.
# Everything is written below ./$OUT; a restarted job keeps the finished (round, layout) files. $OUT/analysis.txt last.
# Exit: 0 the analysis is written (its outcome line says what it found), 1 a run failed twice, 2 usage, a sum, a pin or an input is wrong,
# 5 not confined to a lane of 2 cpus, 6 another timed study or job runs (or the lane state cannot be read).
# N1_DRYRUN=1 skips the lane confinement, the lane check's refusal and the timed lock, and runs 2 tiny rounds into $N1_OUT_ROOT/$OUT:
# it tests the kit and measures nothing; the lane check still runs and its answer is recorded.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.local/bin:$PATH"
set -a
# shellcheck source=config.env
. "$HERE/config.env"
set +a

OUT="${OUT:-}"
case "$OUT" in
smoke) ROUNDS=1 PASSES=1 QUERIES=10 SHARES=0.001,0.02,0.5 MINR=1 ;;
main) ROUNDS=$N1_ROUNDS PASSES=$N1_PASSES QUERIES=$N1_QUERIES SHARES=$N1_SHARES MINR=$N1_ROUNDS ;;
*)
    echo "OUT must be smoke or main (got '$OUT')" >&2
    exit 2
    ;;
esac
DRY="${N1_DRYRUN:-0}"
O="$HERE/$OUT"
if [ "$DRY" = 1 ]; then
    O="${N1_OUT_ROOT:?a dry run needs N1_OUT_ROOT}/$OUT"
    ROUNDS=2 PASSES=1 QUERIES=5 SHARES=0.001,0.5 MINR=2
fi
mkdir -p "$O"

(cd "$HERE" && sha256sum --quiet -c SHA256SUMS) || {
    echo "the kit differs from SHA256SUMS: a partial copy or an edit" >&2
    exit 2
}

expand() { local part a b; for part in ${1//,/ }; do a=${part%-*}; b=${part#*-}; seq "$a" "$b"; done | tr '\n' ' '; }
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
lane="${HUMEM_HOST_LANE:-}"
cpus="${HUMEM_HOST_CPUS:-}"
if [ "$DRY" != 1 ]; then
    if [ -z "$cpus" ] || [ "$(expand "$allowed")" != "$(expand "$cpus")" ] || [ "$(nproc)" != 2 ]; then
        printf 'refused: Cpus_allowed_list=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE=%s nproc=%s; %s needs a lane of 2 cpus\n' \
            "$allowed" "$cpus" "$lane" "$(nproc)" "$OUT" | tee "$O/REFUSED.txt" >&2
        exit 5
    fi
    PIN=(taskset -c "$cpus")
else
    PIN=()
fi

# --- one timed study at a time (the block of the night1 r2 kits, night1-hdb96-overhead-20261201-r2) ---
throttle() {
    local c d
    for c in $(expand "${cpus:-$allowed}"); do
        d=/sys/devices/system/cpu/cpu$c/thermal_throttle
        printf 'throttle %s cpu%s core %s package %s core_ms %s package_ms %s\n' "$1" "$c" \
            "$(cat "$d/core_throttle_count" 2>/dev/null || echo unknown)" "$(cat "$d/package_throttle_count" 2>/dev/null || echo unknown)" \
            "$(cat "$d/core_throttle_total_time_ms" 2>/dev/null || echo unknown)" "$(cat "$d/package_throttle_total_time_ms" 2>/dev/null || echo unknown)"
    done
}
lanes_check() {
    local units
    units="$(systemctl --user list-units --state=active --no-legend --plain 'humem-job-*' 2>/dev/null | awk '{print $1}' | tr '\n' ' ')"
    printf 'lane check %s at %s, lane %s, unit %s\n' "$1" "$(date -u +%FT%TZ)" "${lane:-none}" "${HUMEMOPS_JOB:-none}"
    # shellcheck disable=SC2086
    (cd "$HOME/.local/share/controlplane/app/current" && UV_NO_SYNC=1 UV_NO_DEV=1 uv run controlplane worker status --json) |
        uv run --no-project python -I "$HERE/lanes_idle.py" "$lane" "${HUMEMOPS_JOB:-}" $units
}
if [ "$DRY" != 1 ]; then
    exec 9>>"$HOME/build-scratch/laptop-timed.lock"
    flock -w 1800 9 || {
        echo "refused: $HOME/build-scratch/laptop-timed.lock stayed held for 30 minutes (another timed study or a heavy build)" | tee "$O/REFUSED.txt" >&2
        exit 6
    }
fi
lrc=0
lanes_check start >"$O/lanes-start.txt" 2>&1 || lrc=$?
if [ "$lrc" != 0 ]; then
    if [ "$DRY" != 1 ]; then
        { printf 'refused: one timed study at a time, and the lane check answered %s:\n' "$lrc"; cat "$O/lanes-start.txt"; } | tee "$O/REFUSED.txt" >&2
        exit 6
    fi
    printf 'dry run: the lane check answered %s (a real run would refuse here), see lanes-start.txt\n' "$lrc" >>"$O/env.txt"
fi
# --- end of the block ---

# the inputs: the jar, the JDK, the graphs and tiers of results/12/below, and the data files
[ "$(sha256sum <"$N1_JAR" | cut -d' ' -f1)" = "$N1_JAR_SHA256" ] || { echo "$N1_JAR is missing or is not the pinned build" >&2; exit 2; }
(cd "$N1_JDK" && sha256sum --quiet -c "$HERE/jdk.sha256") || { echo "$N1_JDK differs from jdk.sha256" >&2; exit 2; }
java="$N1_JDK/bin/java"
jv="$("$java" -version 2>&1)" || { echo "$java -version failed" >&2; exit 2; }
case "$jv" in *"$N1_JAVA_RUNTIME"*) ;; *) echo "$java is not $N1_JAVA_RUNTIME" >&2; exit 2 ;; esac
(cd "$N1_GRAPHS" && sha256sum --quiet -c "$HERE/graphs.sha256") || { echo "a graph or tier differs from graphs.sha256" >&2; exit 2; }
sed "s#\$HOME#$HOME#" "$HERE/data.sha256" | sha256sum --quiet -c - || { echo "a data file differs from data.sha256" >&2; exit 2; }
read -r -a JVM <<<"$N1_JVM_FLAGS"

pkg_temp() { local z; for z in /sys/class/thermal/thermal_zone*; do [ "$(cat "$z/type")" = x86_pkg_temp ] && { echo $(($(cat "$z/temp") / 1000)); return; }; done; echo NA; }
throttle_ms() { cat /sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_total_time_ms 2>/dev/null || echo NA; }

{
    printf 'started %s\nhost %s\nkernel %s\nlabel %s\ndry %s\n' "$(date -Is)" "$(hostname)" "$(uname -srm)" "$OUT" "$DRY"
    printf 'nproc %s\nCpus_allowed_list %s\nJVM pinned to %s\n' "$(nproc)" "$allowed" "${PIN[*]:-none}"
    printf 'HUMEM_HOST_LANE=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE_CLASS=%s HUMEM_HOST_CELL_CLASS=%s HUMEM_HOST_MEMORY_GB=%s NIGHT_DEADLINE=%s\n' \
        "$lane" "$cpus" "${HUMEM_HOST_LANE_CLASS:-}" "${HUMEM_HOST_CELL_CLASS:-}" "${HUMEM_HOST_MEMORY_GB:-}" "${NIGHT_DEADLINE:-}"
    printf 'tiervec %s\njar %s sha256 %s\njvm flags %s\n' "$N1_TIERVEC_COMMIT" "$N1_JAR" "$N1_JAR_SHA256" "$N1_JVM_FLAGS"
    printf 'rounds %s passes %s queries %s shares %s\n' "$ROUNDS" "$PASSES" "$QUERIES" "$SHARES"
    printf 'governor %s\nno_turbo %s\npkg_c %s\n' "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)" \
        "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo unknown)" "$(pkg_temp)"
    printf 'power_online %s\n' "$(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')"
    grep -m1 'model name' /proc/cpuinfo
    printf '%s\n' "$jv"
    printf 'flags the JVM chose (with -version):\n'
    "${PIN[@]}" "$java" "${JVM[@]}" -XX:+PrintCommandLineFlags -version 2>&1 || echo "the flag print failed"
    printf 'kit sums:\n'
    cat "$HERE/SHA256SUMS"
    throttle start
} >>"$O/env.txt"

# layout and data set: label index data dim metric
combos=(
    "single-sift128 $N1_GRAPHS/sift128-100000.tvg $N1_SIFT 0 l2"
    "single-dbpedia768 $N1_GRAPHS/dbpedia768-100000.tvg $N1_DBPEDIA 768 dot"
    "tier8-sift128 $N1_GRAPHS/tier8-sift128-100000 $N1_SIFT 0 l2"
    "tier8-dbpedia768 $N1_GRAPHS/tier8-dbpedia768-100000 $N1_DBPEDIA 768 dot"
)
[ -s "$O/meta.tsv" ] || printf 'round\tlabel\tattempt\trc\tstart\twall_ms\tpkg_c_start\tpkg_c_end\tthrottle_ms\tmax_rss_kb\n' >"$O/meta.tsv"
failed=0
for round in $(seq 1 "$ROUNDS"); do
    mkdir -p "$O/r$round"
    for i in 0 1 2 3; do
        read -r label index data dim metric <<<"${combos[$(((i + round) % 4))]}"
        tsv="$O/r$round/$label.tsv"
        [ -s "$tsv" ] && continue
        if [ -n "${NIGHT_DEADLINE:-}" ] && [ "$(date +%s)" -gt $((NIGHT_DEADLINE - 600)) ]; then
            echo "$(date -Is) within 10 minutes of the deadline: no new JVM; the analysis reports what was measured" | tee -a "$O/log.txt"
            break 2
        fi
        dimarg=()
        [ "$dim" = 0 ] || dimarg=(--dim "$dim")
        for attempt in 1 2; do
            t0=$(date +%s%3N) c0=$(pkg_temp) th0=$(throttle_ms) rc=0
            "${PIN[@]}" /usr/bin/time -o "$tsv.rss" -f '%M' "$java" "${JVM[@]}" -cp "$N1_JAR" ai.humem.tiervec.ScanBelow --walk-first 1 \
                --index "$index" --data "$data" "${dimarg[@]}" --metric "$metric" --rows 100000 --queries "$QUERIES" --passes "$PASSES" \
                --shares "$SHARES" --round "$round" --label "$label" --out "$tsv.part" >>"$O/log.txt" 2>&1 || rc=$?
            t1=$(date +%s%3N) th1=$(throttle_ms)
            [ "$th0" = NA ] || [ "$th1" = NA ] || th1=$((th1 - th0))
            rss="$(tail -1 "$tsv.rss" 2>/dev/null || echo NA)"
            rm -f "$tsv.rss"
            printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$round" "$label" "$attempt" "$rc" "$(date -d "@$((t0 / 1000))" -Is)" \
                $((t1 - t0)) "$c0" "$(pkg_temp)" "$th1" "$rss" >>"$O/meta.tsv"
            if [ "$rc" = 0 ]; then
                mv "$tsv.part" "$tsv"
                break
            fi
            rm -f "$tsv.part"
            echo "$(date -Is) round $round $label attempt $attempt failed rc=$rc" | tee -a "$O/log.txt" >&2
            [ "$attempt" = 1 ] || failed=1
        done
    done
done

uv run --no-project --python 3.12 python -I -B "$HERE/analyze.py" "$O" --min-rounds "$MINR" >"$O/analysis.txt.part" && mv "$O/analysis.txt.part" "$O/analysis.txt"
throttle end >>"$O/env.txt"
lanes_check end >"$O/lanes-end.txt" 2>&1 || true
printf 'finished %s failed %s pkg_c %s\n' "$(date -Is)" "$failed" "$(pkg_temp)" >>"$O/env.txt"
grep -m1 '^outcome' "$O/analysis.txt"
[ "$failed" = 0 ] || exit 1
exit 0
