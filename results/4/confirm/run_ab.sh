#!/usr/bin/env bash
# mergepol4c: the confirmatory run of tiervec#4 (comment 7298727816): the deciding arms def, defaa, r10, ref under the unchanged rules of
# comment 7213369181, on new code (PREREG.md has the pins and what differs from mergepol4).
# The mini's Worker starts this in the study folder as `bash ./run_ab.sh` with OUT=<label> in the environment; output goes to night.log. Labels:
#   smoke                           solo lane. A short run of def, r10 and ref per dataset, for plumbing and heat. Never a result.
#   main                            solo lane. The four deciding arms on both datasets.
#   main-sift-r2, main-dbpedia-r2   solo lane. The one rerun of a dataset that was INVALID or WEAK.
# Everything is written below ./$OUT. A restarted job skips the runs it finished. $OUT/analysis.txt is written last.
# Exit: 0 read, 2 usage, a sum, a pin or an input is wrong, or INVALID, 3 WEAK, 4 a timed run failed, 5 not confined to the lane's cores,
# other: it broke.
# MP_DRYRUN=1 runs the orchestration and the report with a stand-in for the JVM and no host checks: it tests the kit and measures nothing.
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
main) PHASE=main ;;
main-sift-r2) PHASE=main-sift ;;
main-dbpedia-r2) PHASE=main-dbpedia ;;
*)
    echo "OUT must be smoke, main, main-sift-r2 or main-dbpedia-r2 (got '$OUT')" >&2
    exit 2
    ;;
esac
DRY="${MP_DRYRUN:-0}"
O="${MP_OUT_ROOT:-$HERE}/$OUT"

(cd "$HERE" && sha256sum --quiet -c SHA256SUMS) || {
    echo "the kit differs from SHA256SUMS: a partial copy or an edit" >&2
    exit 2
}

expand() { local part a b; for part in ${1//,/ }; do a=${part%-*}; b=${part#*-}; seq "$a" "$b"; done | tr '\n' ' '; }
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
lane="${HUMEM_HOST_LANE:-}"
cpus="${HUMEM_HOST_CPUS:-}"
mkdir -p "$O"
if [ "$DRY" != 1 ]; then
    if [ -z "$cpus" ] || [ "$(expand "$allowed")" != "$(expand "$cpus")" ] || [ "$(nproc)" != 12 ] || [ "$lane" != solo ]; then
        printf 'refused: Cpus_allowed_list=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE=%s nproc=%s; %s needs lane solo with 12 cpus\n' \
            "$allowed" "$cpus" "$lane" "$(nproc)" "$OUT" | tee "$O/REFUSED.txt" >&2
        exit 5
    fi
fi
export MP_JVM="$MP_JDK/bin/java" MP_CLASSES="$O/classes" MP_DBPEDIA_ROOT MP_SIFT_ROOT MP_GATE_C

{
    printf 'started %s\nhost %s\nkernel %s\nlabel %s\nphase %s\ndry %s\n' "$(date -Is)" "$(hostname)" "$(uname -srm)" "$OUT" "$PHASE" "$DRY"
    printf 'nproc %s\nCpus_allowed_list %s\n' "$(nproc)" "$allowed"
    printf 'HUMEM_HOST_LANE=%s HUMEM_HOST_CPUS=%s HUMEM_HOST_LANE_CLASS=%s HUMEM_HOST_CELL_CLASS=%s HUMEM_HOST_MEMORY_GB=%s\n' \
        "$lane" "$cpus" "${HUMEM_HOST_LANE_CLASS:-}" "${HUMEM_HOST_CELL_CLASS:-}" "${HUMEM_HOST_MEMORY_GB:-}"
    printf 'tiervec_commit %s\njdk_dir %s\n' "$MP_TIERVEC_COMMIT" "$MP_JDK"
    printf 'governor %s\nno_turbo %s\n' "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor 2>/dev/null || echo unknown)" \
        "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo unknown)"
    grep -m1 'model name' /proc/cpuinfo
    printf 'uv %s\n' "$(uv --version)"
    printf 'kit sums:\n'
    cat "$HERE/SHA256SUMS"
} >"$O/env.txt"

if [ "$DRY" != 1 ]; then
    [ "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo)" = 1 ] || { echo "turbo is on: the registration says turbo off" >&2; exit 2; }
    [ "$(cat /sys/devices/system/cpu/cpu0/cpufreq/scaling_governor)" = powersave ] || { echo "the governor is not powersave" >&2; exit 2; }
    grep -qF "JAVA_RUNTIME_VERSION=\"$MP_JDK_RUNTIME\"" "$MP_JDK/release" || {
        echo "the JDK at $MP_JDK is missing or is not $MP_JDK_RUNTIME" >&2
        exit 2
    }
    for f in meta.properties vectors.f32 queries.f32 truth.i32; do
        [ -f "$MP_DBPEDIA_ROOT/real1m/$f" ] || { echo "missing input $MP_DBPEDIA_ROOT/real1m/$f" >&2; exit 2; }
        [ -f "$MP_SIFT_ROOT/sift128-l2/$f" ] || { echo "missing input $MP_SIFT_ROOT/sift128-l2/$f" >&2; exit 2; }
    done
    grep -qx 'count=999000' "$MP_DBPEDIA_ROOT/real1m/meta.properties"
    grep -qx 'count=1000000' "$MP_SIFT_ROOT/sift128-l2/meta.properties"
    grep -qx 'metric=l2' "$MP_SIFT_ROOT/sift128-l2/meta.properties"
    (cd "$MP_DBPEDIA_ROOT" && sha256sum --quiet -c "$HERE/data-dbpedia.sha256") || { echo "the dbpedia data differs from data-dbpedia.sha256" >&2; exit 2; }
    (cd "$MP_SIFT_ROOT" && sha256sum --quiet -c "$HERE/data-sift.sha256") || { echo "the sift data differs from data-sift.sha256" >&2; exit 2; }
    { printf 'data:\n'; cat "$HERE/data-dbpedia.sha256" "$HERE/data-sift.sha256"; "$MP_JVM" -version 2>&1; } >>"$O/env.txt"
    # compile the pinned sources (untimed), the way the CI of the repository does
    rm -rf "$O/classes"
    mkdir -p "$O/classes"
    find "$HERE/src/main" "$HERE/src/bench/java" -name '*.java' | LC_ALL=C sort >"$O/sources.txt"
    "$MP_JDK/bin/javac" -d "$O/classes" --add-modules jdk.incubator.vector @"$O/sources.txt" >"$O/javac.log" 2>&1 || { cat "$O/javac.log" >&2; exit 2; }
fi

rc=0
uv run --no-project --python 3.12 python -I -B "$HERE/study.py" "$PHASE" "$O" 2>&1 | tee -a "$O/log.txt" || rc=${PIPESTATUS[0]}
printf 'finished %s rc %s\n' "$(date -Is)" "$rc" >>"$O/env.txt"
exit "$rc"
