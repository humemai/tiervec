#!/usr/bin/env bash
# night4-tv169-lanesum: humemai/tiervec#169, third study. Arm A is tiervec main (the fixed lane order of #105, computed with slice), arm B
# is the same src/main with VKern.java of PR #214 (the same order with one shuffle and four lane reads), arm Z is A again (the A/A arm).
# The 14 figures of the first two studies: dot, l2 and dotQ8 at 768 and 128 dimensions and the search p50, on JDK 21 and 25.
# Rules: results/169/README.md of tiervec, section "Third study", merged before any timed run. analyze.py applies them.
# The laptop's Worker starts this in the study folder as `bash ./run_ab.sh` with OUT=<label> in the environment; output goes to night.log.
#   smoke    one round, one run per arm and unit: a setup check and a time estimate, never a result
#   main     the study; main-r2 the one unchanged rerun the rules allow when a figure is not read
# Lane: compare1 (6,7) with no cell class, so the Worker keeps compare2 waiting while it runs (humem-ops #604). Every JVM runs on the
# lane's two cpus (study.py checks the cores each JVM reports).
# One timed study at a time: the run takes ~/build-scratch/laptop-timed.lock exclusively (agents' heavy builds take it shared), then
# refuses unless the laptop Worker reports every other lane idle and no other job running (lanes_idle.py; lanes-start.txt). Throttle
# counters of the lane's cpus go to env.txt at the start and the end; every run's meta.json has its throttle time and max RSS.
# Everything is written below ./$OUT; a restarted job keeps the finished units. $OUT/analysis.txt is written last.
# Exit: 0 every figure read (smoke: passed; the outcome line of analysis.txt says what it found), 2 usage, a sum, a pin or an input is
# wrong, 3 a figure not read, 4 a run failed a check, 5 not confined to a lane of 2 cpus, 6 another timed study or job runs (or the lane
# state cannot be read).
# VK_DRYRUN=1 skips the lane confinement, the lane check's refusal and the timed lock, and runs real JVMs for one round with one run per
# arm and unit (phase dry) into $VK_OUT_ROOT/$OUT: it tests the kit and the pinned build, measures nothing, and records peak RSS.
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
smoke) PHASE=smoke ;;
main | main-r2) PHASE=main ;;
*)
    echo "OUT must be smoke, main or main-r2 (got '$OUT')" >&2
    exit 2
    ;;
esac
DRY="${VK_DRYRUN:-0}"
O="$HERE/$OUT"
if [ "$DRY" = 1 ]; then
    O="${VK_OUT_ROOT:?a dry run needs VK_OUT_ROOT}/$OUT"
    PHASE=dry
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
fi

# --- one timed study at a time (the block of night3-tv298w-java-20261201) ---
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

# the inputs: the two JDKs, and the class trees that pin.sh built (A, B, and the harness H), checked file by file
for pair in "$VK_JDK21 $VK_JDK21_RUNTIME" "$VK_JDK25 $VK_JDK25_RUNTIME"; do
    read -r jdk want <<<"$pair"
    grep -qF "JAVA_RUNTIME_VERSION=\"$want\"" "$jdk/release" || { echo "the JDK at $jdk is missing or is not $want" >&2; exit 2; }
done
sed "s#\$HOME#$HOME#" "$HERE/jdk.sha256" | sha256sum --quiet -c - || { echo "a JDK differs from jdk.sha256" >&2; exit 2; }
(cd "$VK_BUILD" && sha256sum --quiet -c "$HERE/classes.sha256") || { echo "a class file in $VK_BUILD differs from classes.sha256" >&2; exit 2; }
[ "$(find "$VK_BUILD/classes-A" "$VK_BUILD/classes-B" "$VK_BUILD/classes-H" -type f | wc -l)" = "$(wc -l <"$HERE/classes.sha256")" ] ||
    { echo "$VK_BUILD holds files that classes.sha256 does not list" >&2; exit 2; }
export VK_IDENT="$HERE/ident.json"

pkg_temp() { local z; for z in /sys/class/thermal/thermal_zone*; do [ "$(cat "$z/type")" = x86_pkg_temp ] && { echo $(($(cat "$z/temp") / 1000)); return; }; done; echo NA; }
{
    printf 'started %s\nhost %s\nkernel %s\nlabel %s\nphase %s\ndry %s\n' "$(date -Is)" "$(hostname)" "$(uname -srm)" "$OUT" "$PHASE" "$DRY"
    printf 'nproc %s\nCpus_allowed_list %s\n' "$(nproc)" "$allowed"
    printf 'cpu_core %s\ncpu_atom %s\n' "$(cat /sys/devices/cpu_core/cpus 2>/dev/null || echo unknown)" "$(cat /sys/devices/cpu_atom/cpus 2>/dev/null || echo unknown)"
    printf 'HUMEM_HOST_LANE=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE_CLASS=%s HUMEM_HOST_CELL_CLASS=%s HUMEM_HOST_MEMORY_GB=%s NIGHT_DEADLINE=%s\n' \
        "$lane" "$cpus" "${HUMEM_HOST_LANE_CLASS:-}" "${HUMEM_HOST_CELL_CLASS:-}" "${HUMEM_HOST_MEMORY_GB:-}" "${NIGHT_DEADLINE:-}"
    printf 'tiervec A %s\nVKern.java of B from %s\nbuild %s\n' "$VK_COMMIT_A" "$VK_COMMIT_B_VKERN" "$VK_BUILD"
    printf 'governor %s\nno_turbo %s\npkg_c %s\n' "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)" \
        "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo unknown)" "$(pkg_temp)"
    for c in $(expand "${cpus:-$allowed}"); do
        printf 'cpu%s max_freq %s\n' "$c" "$(cat /sys/devices/system/cpu/cpu"$c"/cpufreq/cpuinfo_max_freq 2>/dev/null || echo unknown)"
    done
    printf 'power_online %s\n' "$(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')"
    grep -m1 'model name' /proc/cpuinfo
    printf 'uv %s\n' "$(uv --version)"
    for jdk in "$VK_JDK21" "$VK_JDK25"; do { printf '%s\n' "$jdk"; "$jdk/bin/java" -version 2>&1; }; done
    printf 'ident %s\nkit sums:\n' "$(cat "$VK_IDENT")"
    cat "$HERE/SHA256SUMS"
    throttle start
} >>"$O/env.txt"

rc=0
uv run --no-project --python 3.12 python -I -B "$HERE/study.py" "$PHASE" "$O" 2>&1 | tee -a "$O/log.txt" || rc=${PIPESTATUS[0]}
throttle end >>"$O/env.txt"
lanes_check end >"$O/lanes-end.txt" 2>&1 || true
printf 'finished %s rc %s pkg_c %s\n' "$(date -Is)" "$rc" "$(pkg_temp)" >>"$O/env.txt"
grep -m1 -e '^outcome' -e 'PASSED' -e 'FAILED' -e '^STOPPED' "$O/analysis.txt" || true
exit "$rc"
