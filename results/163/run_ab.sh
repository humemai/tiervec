#!/usr/bin/env bash
# The launcher of a study kit (this folder; PREREG.md has the question, the arms, the figures, and the rules; config.env the pins).
# The job runner of the benchmark host starts it in the study folder as `bash ./run_ab.sh` with OUT=<label> in the environment; output goes to night.log. Labels:
#   smoke                    one round, one run per arm and unit, full settings. A setup check, never a result, prints no figure.
#   main, main-r2            the study (main-r2: the one unchanged rerun of PREREG.md).
#   main-cont, main-r2-cont  continues a launch that its deadline stopped before the planned rounds were done (also -cont2 to -cont9),
#                            in the folder of main or main-r2. Refused after a final analysis.
# Everything is written below ./$OUT without the -cont suffix. A restarted job keeps the finished units. analysis.txt is written last.
# Exit: 0 every figure read (smoke: passed), 2 usage, a sum, a pin or an input is wrong, 3 a figure WEAK, 6 a figure INVALID (3 and 6 are the
# declared end codes of END_CODES: the study ran and was read), 4 a run failed a check, 5 not confined to the lane's cores, 7 the deadline
# stopped the launch before the planned rounds were done (no figure is printed), other: it broke.
# KIT_DRYRUN=1 runs the orchestration and the report with a stand-in for the JVM and no host checks: it tests the kit and measures nothing.
# KIT_OUT_ROOT moves the output of a dry run out of the kit folder.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.local/bin:$PATH"
set -a
# shellcheck source=config.env
. "$HERE/config.env"
set +a

OUT="${OUT:-}"
CONT=0
if [ "$OUT" = smoke ]; then
    PHASE=smoke
    BASE=smoke
elif [[ "$OUT" =~ ^(main|main-r2)(-cont[2-9]?)?$ ]]; then
    PHASE=main
    BASE="${BASH_REMATCH[1]}"
    [ -z "${BASH_REMATCH[2]}" ] || CONT=1
else
    echo "OUT must be smoke, main, main-r2, or one of the last two with -cont (got '$OUT')" >&2
    exit 2
fi
DRY="${KIT_DRYRUN:-0}"
O="$HERE/$BASE"
[ "$DRY" != 1 ] || O="${KIT_OUT_ROOT:?a dry run needs KIT_OUT_ROOT}/$BASE"

(cd "$HERE" && sha256sum --quiet -c SHA256SUMS) || {
    echo "the kit differs from SHA256SUMS: a partial copy or an edit" >&2
    exit 2
}

# the two source trees differ in the registered files and nothing else
srcdiff="$(diff -rq "$HERE/src/A" "$HERE/src/B" | sed -n 's|^Files .*/src/B/main/java/ai/humem/tiervec/\([A-Za-z0-9_]*\.java\) differ$|\1|p' | LC_ALL=C sort | tr '\n' ' ' || true)"
srclines="$(diff -rq "$HERE/src/A" "$HERE/src/B" | grep -c . || true)"
if [ "$srcdiff" != "$KIT_SRC_DIFF " ] || [ "$srclines" != "$(wc -w <<<"$KIT_SRC_DIFF")" ]; then
    printf 'src/A and src/B differ in other files than registered: %s (%s lines of diff -rq), registered: %s\n' "$srcdiff" "$srclines" "$KIT_SRC_DIFF" >&2
    exit 2
fi

if [ "$CONT" = 1 ]; then
    [ -d "$O/units" ] || { echo "$OUT: there is no launch to continue in $O" >&2; exit 2; }
    if [ -f "$O/analysis.txt" ] && ! head -n1 "$O/analysis.txt" | grep -q '^INCOMPLETE'; then
        echo "$OUT: $O/analysis.txt is not an INCOMPLETE one: a finished or stopped launch is not continued" >&2
        exit 2
    fi
fi

expand() { local part a b; for part in ${1//,/ }; do a=${part%-*}; b=${part#*-}; seq "$a" "$b"; done | tr '\n' ' '; }
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
lane="${HUMEM_HOST_LANE:-}"
cpus="${HUMEM_HOST_CPUS:-}"
mkdir -p "$O"
if [ "$DRY" != 1 ]; then
    if [ -z "$cpus" ] || [ "$(expand "$allowed")" != "$(expand "$cpus")" ] || [ "$(nproc)" != 2 ] || [ "$lane" != "$KIT_LANE" ]; then
        printf 'refused: Cpus_allowed_list=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE=%s nproc=%s; %s needs lane %s with 2 cpus\n' \
            "$allowed" "$cpus" "$lane" "$(nproc)" "$OUT" "$KIT_LANE" | tee "$O/REFUSED.txt" >&2
        exit 5
    fi
fi

{
    printf 'started %s\nhost %s\nkernel %s\nlabel %s\nphase %s\ndry %s\n' "$(date -Is)" "$(hostname)" "$(uname -srm)" "$OUT" "$PHASE" "$DRY"
    printf 'nproc %s\nCpus_allowed_list %s\n' "$(nproc)" "$allowed"
    printf 'HUMEM_HOST_LANE=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE_CLASS=%s HUMEM_HOST_CELL_CLASS=%s HUMEM_HOST_MEMORY_GB=%s\n' \
        "$lane" "$cpus" "${HUMEM_HOST_LANE_CLASS:-}" "${HUMEM_HOST_CELL_CLASS:-}" "${HUMEM_HOST_MEMORY_GB:-}"
    printf 'commit_a %s\ncommit_b %s\n' "$KIT_COMMIT_A" "$KIT_COMMIT_B"
    printf 'governor %s\nno_turbo %s\n' "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)" \
        "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo unknown)"
    grep -m1 'model name' /proc/cpuinfo
    printf 'thp %s\n' "$(cat /sys/kernel/mm/transparent_hugepage/enabled 2>/dev/null || echo unknown)"
    printf 'uv %s\n' "$(uv --version)"
    printf 'kit sums:\n'
    cat "$HERE/SHA256SUMS"
} >>"$O/env.txt"

if [ "$DRY" != 1 ]; then
    [ "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo)" = 1 ] || { echo "turbo is on: the registration says turbo off" >&2; exit 2; }
    [ "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor)" = powersave ] || { echo "the governor is not powersave" >&2; exit 2; }
    for pair in "$KIT_JDK21 $KIT_JDK21_RUNTIME" "$KIT_JDK25 $KIT_JDK25_RUNTIME"; do
        read -r jdk want <<<"$pair"
        grep -qF "JAVA_RUNTIME_VERSION=\"$want\"" "$jdk/release" || {
            echo "the JDK at $jdk is missing or is not $want" >&2
            exit 2
        }
        { printf '%s\n' "$jdk"; "$jdk/bin/java" -version 2>&1; } >>"$O/env.txt"
    done
    # compile (untimed) with the javac of JDK 21: the library classes of each arm, and the harness
    bash "$HERE/compile.sh" "$KIT_JDK21/bin/javac" "$O" || exit 2
    { printf 'classes that differ between A and B:\n'; cat "$O/classes-changed.txt"; } >>"$O/env.txt"
fi

rc=0
uv run --no-project --python 3.12 python -I -B "$HERE/study.py" "$PHASE" "$O" 2>&1 | tee -a "$O/log.txt" || rc=${PIPESTATUS[0]}
printf 'finished %s rc %s\n' "$(date -Is)" "$rc" >>"$O/env.txt"
exit "$rc"
