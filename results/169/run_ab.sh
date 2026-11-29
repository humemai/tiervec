#!/usr/bin/env bash
# vkern169: tiervec#169, what the fixed-order lane sum (tiervec#105) costs in speed (PREREG.md has the question, arms, figures, and rules).
# The job runner of the benchmark host starts this in the study folder as `bash ./run_ab.sh` with OUT=<label> in the environment; output goes to night.log. Labels:
#   smoke            compare1, cell class compute. One round, one run per arm and unit. A setup check, never a result, prints no figure.
#   main, main-r2    compare1, cell class compute. The study (main-r2: the one unchanged rerun of PREREG.md section 8).
# Everything is written below ./$OUT. A restarted job keeps the finished units. $OUT/analysis.txt is written last.
# Exit: 0 every figure read (smoke: passed), 2 usage, a sum, a pin or an input is wrong, or a figure INVALID, 3 a figure WEAK,
# 4 a run failed a check, 5 not confined to the lane's cores, other: it broke.
# VK_DRYRUN=1 runs the orchestration and the report with a stand-in for the JVM and no host checks: it tests the kit and measures nothing.
# VK_OUT_ROOT moves the output of a dry run out of the kit folder.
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
[ "$DRY" != 1 ] || O="${VK_OUT_ROOT:?a dry run needs VK_OUT_ROOT}/$OUT"

(cd "$HERE" && sha256sum --quiet -c SHA256SUMS) || {
    echo "the kit differs from SHA256SUMS: a partial copy or an edit" >&2
    exit 2
}

# the two source trees differ in VKern.java and nothing else
srcdiff="$(diff -rq "$HERE/src/before" "$HERE/src/after" || true)"
if [ "$(printf '%s\n' "$srcdiff" | grep -c .)" != 1 ] || ! printf '%s\n' "$srcdiff" | grep -q '/ai/humem/tiervec/VKern\.java differ$'; then
    printf 'src/before and src/after differ in more or less than VKern.java:\n%s\n' "$srcdiff" >&2
    exit 2
fi

expand() { local part a b; for part in ${1//,/ }; do a=${part%-*}; b=${part#*-}; seq "$a" "$b"; done | tr '\n' ' '; }
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
lane="${HUMEM_HOST_LANE:-}"
cpus="${HUMEM_HOST_CPUS:-}"
mkdir -p "$O"
if [ "$DRY" != 1 ]; then
    if [ -z "$cpus" ] || [ "$(expand "$allowed")" != "$(expand "$cpus")" ] || [ "$(nproc)" != 2 ] || [ "$lane" != compare1 ]; then
        printf 'refused: Cpus_allowed_list=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE=%s nproc=%s; %s needs lane compare1 with 2 cpus\n' \
            "$allowed" "$cpus" "$lane" "$(nproc)" "$OUT" | tee "$O/REFUSED.txt" >&2
        exit 5
    fi
fi

{
    printf 'started %s\nhost %s\nkernel %s\nlabel %s\nphase %s\ndry %s\n' "$(date -Is)" "$(hostname)" "$(uname -srm)" "$OUT" "$PHASE" "$DRY"
    printf 'nproc %s\nCpus_allowed_list %s\n' "$(nproc)" "$allowed"
    printf 'HUMEM_HOST_LANE=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE_CLASS=%s HUMEM_HOST_CELL_CLASS=%s HUMEM_HOST_MEMORY_GB=%s\n' \
        "$lane" "$cpus" "${HUMEM_HOST_LANE_CLASS:-}" "${HUMEM_HOST_CELL_CLASS:-}" "${HUMEM_HOST_MEMORY_GB:-}"
    printf 'tiervec_before %s\ntiervec_after %s\n' "$VK_COMMIT_BEFORE" "$VK_COMMIT_AFTER"
    printf 'governor %s\nno_turbo %s\n' "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)" \
        "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo unknown)"
    grep -m1 'model name' /proc/cpuinfo
    printf 'uv %s\n' "$(uv --version)"
    printf 'kit sums:\n'
    cat "$HERE/SHA256SUMS"
} >>"$O/env.txt"

if [ "$DRY" != 1 ]; then
    [ "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo)" = 1 ] || { echo "turbo is on: the registration says turbo off" >&2; exit 2; }
    [ "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor)" = powersave ] || { echo "the governor is not powersave" >&2; exit 2; }
    for pair in "$VK_JDK21 $VK_JDK21_RUNTIME" "$VK_JDK25 $VK_JDK25_RUNTIME"; do
        read -r jdk want <<<"$pair"
        grep -qF "JAVA_RUNTIME_VERSION=\"$want\"" "$jdk/release" || {
            echo "the JDK at $jdk is missing or is not $want" >&2
            exit 2
        }
        { printf '%s\n' "$jdk"; "$jdk/bin/java" -version 2>&1; } >>"$O/env.txt"
    done
    # compile (untimed) with the javac of JDK 21: the library classes of each arm, and the harness once against the classes of A
    bash "$HERE/compile.sh" "$VK_JDK21/bin/javac" "$O" || exit 2
fi

rc=0
uv run --no-project --python 3.12 python -I -B "$HERE/study.py" "$PHASE" "$O" 2>&1 | tee -a "$O/log.txt" || rc=${PIPESTATUS[0]}
printf 'finished %s rc %s\n' "$(date -Is)" "$rc" >>"$O/env.txt"
exit "$rc"
