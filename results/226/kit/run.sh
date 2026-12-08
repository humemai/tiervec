#!/usr/bin/env bash
# Launcher of the checkpoint226 kit. PREREG.md has the question, the cases, and the rules; config.env the pins.
#   OUT=smoke bash run.sh   2 sizes, 4 tiers each, one run each: a setup check, never a result, prints no figure
#   OUT=main  bash run.sh   the study: sizes 20, 200, 2000 rows, 200 tiers per run, 3 runs per size, up to 6 while fewer than 3 are clean
# The job runner confines the process to its cores (taskset); the launcher reads them back and refuses an unconfined one. Other jobs on other cores
# are allowed and are recorded, never a reason to refuse. Output goes to ./$OUT (KIT_OUT_ROOT moves it, for a dry run). Resumable: a run whose
# result file exists is kept. Exit: 0 done, 2 usage, pin, input or confinement wrong, 4 a run failed a check.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.local/bin:$PATH"
# shellcheck source=config.env
. "$HERE/config.env"
OUT="${OUT:-}"
case $OUT in
smoke) SIZES=(20 200) TIERS=4 WARM=2 MINRUNS=1 MAXRUNS=1 ;;
main) SIZES=(20 200 2000) TIERS=200 WARM=40 MINRUNS=3 MAXRUNS=6 ;;
*)
    echo "OUT must be smoke or main (got '$OUT')" >&2
    exit 2
    ;;
esac
(sha256sum --quiet -c SHA256SUMS) || {
    echo "the kit differs from SHA256SUMS" >&2
    exit 2
}
grep -qF "JAVA_RUNTIME_VERSION=\"$KIT_JDK_RUNTIME\"" "$KIT_JDK/release" || {
    echo "the JDK at $KIT_JDK is not $KIT_JDK_RUNTIME" >&2
    exit 2
}
O="${KIT_OUT_ROOT:-$HERE}/$OUT"
mkdir -p "$O/runs" "$O/logs" "$KIT_WORK"
exec 9>"$O/.lock"
flock -n 9 || {
    echo "another launch works on $O" >&2
    exit 2
}
cpus="$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status)"
ncpu="$(nproc --all)"
nallowed="$(taskset -cp $$ | sed 's/.*: //' | awk -F, '{n=0; for(i=1;i<=NF;i++){split($i,a,"-"); n+=(a[2]==""?1:a[2]-a[1]+1)}; print n}')"
if [ "$nallowed" -lt 2 ] || [ "$nallowed" -ge "$ncpu" ]; then
    echo "not confined to its own cores: allowed $cpus ($nallowed of $ncpu); the job runner pins it with taskset" >&2
    exit 2
fi
corunners() { # a pipe into head would end ps with SIGPIPE under pipefail
    local t
    t="$(ps -eo pid,pcpu,etimes,args --sort=-pcpu | cut -c1-160)"
    printf '%s\n' "$t" | head -13
}
CL="$KIT_WORK/classes"
stamp="$KIT_COMMIT $(sha256sum harness/ai/humem/tiervec/CheckpointCost.java | cut -d' ' -f1)"
if [ "$(cat "$CL/.stamp" 2>/dev/null)" != "$stamp" ]; then
    rm -rf "$KIT_WORK/src" "$CL"
    mkdir -p "$KIT_WORK/src" "$CL"
    git -C "$KIT_REPO" archive "$KIT_COMMIT" src/main | tar -x -C "$KIT_WORK/src"
    find "$KIT_WORK/src/src/main/java" -name '*.java' | LC_ALL=C sort >"$KIT_WORK/srcs.txt"
    nice "$KIT_JDK/bin/javac" -J-Xmx1g -d "$CL" --add-modules jdk.incubator.vector @"$KIT_WORK/srcs.txt" harness/ai/humem/tiervec/CheckpointCost.java
    printf '%s' "$stamp" >"$CL/.stamp"
fi
{
    printf 'launch %s\nout %s\ncommit %s\nkernel %s\ncpus_allowed %s of %s\n' "$(date -Is)" "$OUT" "$KIT_COMMIT" "$(uname -srm)" "$cpus" "$ncpu"
    grep -m1 'model name' /proc/cpuinfo
    printf 'no_turbo %s\ngovernor %s\n' "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null)" "$(cat /sys/devices/system/cpu/cpu"${cpus%%[,-]*}"/cpufreq/scaling_governor 2>/dev/null)"
    printf 'power_online %s\nloadavg %s\n' "$(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')" "$(cat /proc/loadavg)"
    "$KIT_JDK/bin/java" -version 2>&1
    findmnt -no SOURCE,FSTYPE,OPTIONS -T "$KIT_WORK"
    (cd "$CL" && find . -name '*.class' | LC_ALL=C sort | xargs -d '\n' sha256sum | sha256sum)
    echo "co-runners at launch (ps by cpu):"
    corunners
} >>"$O/env.txt"
py() { uv run --offline --no-project python -I -B "$HERE/judge.py" "$@"; }
fail=0
for ((n = 1; n <= MAXRUNS; n++)); do
    for r in "${SIZES[@]}"; do
        [ "$n" -le "$MINRUNS" ] || [ "$(py clean-count "$O/runs" "$r" "$TIERS")" -lt "$MINRUNS" ] || continue
        res="$O/runs/r$r.run$n.json"
        [ -s "$res" ] && continue
        corunners >"$O/runs/r$r.run$n.corunners-before.txt"
        if nice -n 5 "$KIT_JDK/bin/java" -Xms3g -Xmx3g -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector \
            --enable-native-access=ALL-UNNAMED -cp "$CL" ai.humem.tiervec.CheckpointCost "$r" "$TIERS" "$WARM" "$KIT_WORK/data-$r" "$res" >"$O/logs/r$r.run$n.log" 2>&1; then
            corunners >"$O/runs/r$r.run$n.corunners-after.txt"
            echo "$(date '+%F %T') r$r run$n: $(py run "$res" "$TIERS")"
        else
            echo "$(date '+%F %T') r$r run$n FAILED: $(grep -m1 -E 'CHECK FAILED|Exception|Error' "$O/logs/r$r.run$n.log")" >&2
            fail=4
        fi
    done
done
KIT_TIERS=$TIERS py report "$O" "$OUT" | tee "$O/summary.md"
[ "$fail" = 0 ] && touch "$O/DONE"
exit "$fail"
