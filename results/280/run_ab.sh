#!/usr/bin/env bash
# night1-tv280: humemai/tiervec#280, the Rust port's scan_below 0.02 against the default 0 (rules: results/280/README.md of PR #291).
# The laptop's Worker starts this in the study folder as `bash ./run_ab.sh` with OUT=<label> in the environment; output goes to night.log.
#   smoke   one round, 10 queries, 1 pass, 3 shares: a setup check and a time estimate, never a result
#   main    the check: 10 rounds of the 4 layouts and data sets, 60 cells
# Lane: compare1 (6,7) or compare2 (10,11), cell class compute. The unit is pinned to the lane; the search runs on the last core of
# HUMEM_HOST_CPUS. Everything is written below ./$OUT; a restarted job keeps the finished (round, layout) files. $OUT/analysis.txt last.
# Exit: 0 the analysis is written (its outcome line says what it found), 1 a run failed twice, 2 usage, a sum or an input is wrong,
# 5 not confined to a lane of 2 cpus.
# N1_DRYRUN=1 skips the lane check and runs 2 tiny rounds into $N1_OUT_ROOT/$OUT: it tests the kit and measures nothing.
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
    read -r -a list <<<"$(expand "$cpus")"
    PIN=(taskset -c "${list[-1]}")
else
    PIN=()
fi

pkg_temp() { local z; for z in /sys/class/thermal/thermal_zone*; do [ "$(cat "$z/type")" = x86_pkg_temp ] && { echo $(($(cat "$z/temp") / 1000)); return; }; done; echo NA; }
throttle_ms() { cat /sys/devices/system/cpu/cpu0/thermal_throttle/package_throttle_total_time_ms 2>/dev/null || echo NA; }

{
    printf 'started %s\nhost %s\nkernel %s\nlabel %s\ndry %s\n' "$(date -Is)" "$(hostname)" "$(uname -srm)" "$OUT" "$DRY"
    printf 'nproc %s\nCpus_allowed_list %s\nsearch pinned to %s\n' "$(nproc)" "$allowed" "${PIN[*]:-none}"
    printf 'HUMEM_HOST_LANE=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_CELL_CLASS=%s HUMEM_HOST_MEMORY_GB=%s NIGHT_DEADLINE=%s\n' \
        "$lane" "$cpus" "${HUMEM_HOST_CELL_CLASS:-}" "${HUMEM_HOST_MEMORY_GB:-}" "${NIGHT_DEADLINE:-}"
    printf 'tiervec %s\nrounds %s passes %s queries %s shares %s\n' "$N1_TIERVEC_COMMIT" "$ROUNDS" "$PASSES" "$QUERIES" "$SHARES"
    printf 'governor %s\nno_turbo %s\npkg_c %s\n' "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)" \
        "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo unknown)" "$(pkg_temp)"
    grep -m1 'model name' /proc/cpuinfo
    printf 'kit sums:\n'
    cat "$HERE/SHA256SUMS"
} >>"$O/env.txt"

# the inputs: the binary, the graphs and tiers of results/12/below, and the data files
[ "$(sha256sum <"$N1_BIN" | cut -d' ' -f1)" = "$N1_BIN_SHA256" ] || { echo "$N1_BIN is missing or is not the pinned build" >&2; exit 2; }
(cd "$N1_GRAPHS" && sha256sum --quiet -c "$HERE/graphs.sha256") || { echo "a graph or tier differs from graphs.sha256" >&2; exit 2; }
sed "s#\$HOME#$HOME#" "$HERE/data.sha256" | sha256sum --quiet -c - || { echo "a data file differs from data.sha256" >&2; exit 2; }

# layout and data set: label index data dim metric
combos=(
    "single-sift128 $N1_GRAPHS/sift128-100000.tvg $N1_SIFT 0 l2"
    "single-dbpedia768 $N1_GRAPHS/dbpedia768-100000.tvg $N1_DBPEDIA 768 dot"
    "tier8-sift128 $N1_GRAPHS/tier8-sift128-100000 $N1_SIFT 0 l2"
    "tier8-dbpedia768 $N1_GRAPHS/tier8-dbpedia768-100000 $N1_DBPEDIA 768 dot"
)
[ -s "$O/meta.tsv" ] || printf 'round\tlabel\tattempt\trc\tstart\twall_ms\tpkg_c_start\tpkg_c_end\tthrottle_ms\n' >"$O/meta.tsv"
failed=0
for round in $(seq 1 "$ROUNDS"); do
    mkdir -p "$O/r$round"
    for i in 0 1 2 3; do
        read -r label index data dim metric <<<"${combos[$(((i + round) % 4))]}"
        tsv="$O/r$round/$label.tsv"
        [ -s "$tsv" ] && continue
        if [ -n "${NIGHT_DEADLINE:-}" ] && [ "$(date +%s)" -gt $((NIGHT_DEADLINE - 600)) ]; then
            echo "$(date -Is) within 10 minutes of the deadline: no new process; the analysis reports what was measured" | tee -a "$O/log.txt"
            break 2
        fi
        dimarg=()
        [ "$dim" = 0 ] || dimarg=(--dim "$dim")
        for attempt in 1 2; do
            t0=$(date +%s%3N) c0=$(pkg_temp) th0=$(throttle_ms) rc=0
            "${PIN[@]}" "$N1_BIN" --index "$index" --data "$data" "${dimarg[@]}" --metric "$metric" --rows 100000 \
                --queries "$QUERIES" --passes "$PASSES" --shares "$SHARES" --round "$round" --label "$label" \
                --out "$tsv.part" >>"$O/log.txt" 2>&1 || rc=$?
            t1=$(date +%s%3N) th1=$(throttle_ms)
            [ "$th0" = NA ] || [ "$th1" = NA ] || th1=$((th1 - th0))
            printf '%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n' "$round" "$label" "$attempt" "$rc" "$(date -d "@$((t0 / 1000))" -Is)" \
                $((t1 - t0)) "$c0" "$(pkg_temp)" "$th1" >>"$O/meta.tsv"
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
printf 'finished %s failed %s\n' "$(date -Is)" "$failed" >>"$O/env.txt"
grep -m1 '^outcome' "$O/analysis.txt"
[ "$failed" = 0 ] || exit 1
exit 0
