#!/usr/bin/env bash
# Launcher of the sq8-72 kit. PREREG.md has the question, the cells and the rules; config.env the pins.
#   OUT=prep         the four data sets (sift128 for the cosine and dbpedia768, at 1M and 100k), untimed, needs the sources named in config.env
#   OUT=smoke        both arms of sift128 at 20,000 rows (data made here), one pair: a setup check, never a result, prints no figure
#   OUT=main         the study on the JVM: 4 cells, both arms, 5 clean pairs each, up to 8 rounds
#   OUT=main-native  the same on the native image (needs KIT_GRAAL), only after its own smoke ran
# The job runner confines the process to its own cores (taskset); the launcher reads them back and refuses an unconfined one. Jobs on other cores are
# allowed and recorded, never a reason to refuse. Resumable: a finished run is kept. Output: ./$OUT (KIT_OUT_ROOT moves it). Exit: 0, 2 pin or input
# wrong, 4 a run failed.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.local/bin:$PATH"
# shellcheck source=config.env
. "$HERE/config.env"
OUT="${OUT:-}"
case $OUT in prep | smoke | main | main-native) ;; *)
    echo "OUT must be prep, smoke, main or main-native (got '$OUT')" >&2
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
W="$KIT_WORK"
O="${KIT_OUT_ROOT:-$HERE}/$OUT"
mkdir -p "$O/runs" "$O/logs" "$W"
exec 9>"$O/.lock"
flock -n 9 || {
    echo "another launch works on $O" >&2
    exit 2
}
py() { uv run --offline --no-project python -I -B "$HERE/judge.py" "$@"; }
corunners() { # a pipe into head would end ps with SIGPIPE under pipefail
    local t
    t="$(ps -eo pid,pcpu,etimes,args --sort=-pcpu | cut -c1-160)"
    printf '%s\n' "$t" | head -13
}
prep_script() { git -C "$KIT_REPO" show "$KIT_COMMIT:scripts/prep_real_dataset.py" >"$W/prep_real_dataset.py"; }
prep() { # prep_set.py with the pinned prep script, on the cores of the job
    uv run --python 3.12 "$HERE/prep_set.py" "$1" "${@:2}" --prep-script "$W/prep_real_dataset.py"
}
if [ "$OUT" = prep ]; then
    prep_script
    D="$W/data"
    mkdir -p "$D"
    [ -f "$D/sift1m/meta.properties" ] || prep sift "$KIT_SIFT_HDF5" "$D/sift1m"
    [ -f "$D/sift100k/meta.properties" ] || prep subset "$D/sift1m" "$D/sift100k" --n 100000
    [ -f "$D/dbpedia768-1m/meta.properties" ] || prep dbpedia "$KIT_DBPEDIA_SHARDS" "$D/dbpedia768-1m" --expect-rows 1000000
    [ -f "$D/dbpedia768-100k/meta.properties" ] || prep subset "$D/dbpedia768-1m" "$D/dbpedia768-100k" --n 100000
    for s in sift1m sift100k dbpedia768-1m dbpedia768-100k; do uv run --python 3.12 "$HERE/prep_set.py" check "$D/$s"; done
    touch "$O/DONE"
    exit 0
fi

cpus="$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status)"
ncpu="$(nproc --all)"
nallowed="$(taskset -cp $$ | sed 's/.*: //' | awk -F, '{n=0; for(i=1;i<=NF;i++){split($i,a,"-"); n+=(a[2]==""?1:a[2]-a[1]+1)}; print n}')"
mincpu=5
[ "$OUT" != smoke ] || mincpu=2 # a setup check runs on any confined cores
if [ "$nallowed" -lt "$mincpu" ] || [ "$nallowed" -ge "$ncpu" ]; then
    echo "needs at least $mincpu of its own cores (the study: 4 build threads and 1 search thread) and not all: allowed $cpus ($nallowed of $ncpu); the job runner pins it with taskset" >&2
    exit 2
fi
case $OUT in
smoke) CELLS=("sift128 sift20k 3 20000") MAXROUNDS=1 NEED=1 DATA_ROOT="$W/data-smoke" ;;
*) CELLS=("sift128 sift100k 3 100000" "dbpedia768 dbpedia768-100k 4 100000" "sift128 sift1m 8 1000000" "dbpedia768 dbpedia768-1m 14 999000") MAXROUNDS=8 NEED=5 DATA_ROOT="$W/data" ;;
esac
KIND=jvm
[ "$OUT" != main-native ] || KIND=native
if [ "$OUT" = smoke ]; then
    prep_script
    [ -f "$DATA_ROOT/sift20k/meta.properties" ] || prep sift "$KIT_SIFT_HDF5" "$DATA_ROOT/sift20k" --limit 20000
fi
CL="$W/classes"
stamp="$KIT_COMMIT"
if [ "$(cat "$CL/.stamp" 2>/dev/null)" != "$stamp" ]; then
    rm -rf "$W/src" "$CL"
    mkdir -p "$W/src" "$CL"
    git -C "$KIT_REPO" archive "$KIT_COMMIT" src/main src/bench | tar -x -C "$W/src"
    find "$W/src/src/main/java" "$W/src/src/bench/java" -name '*.java' | LC_ALL=C sort >"$W/srcs.txt"
    nice "$KIT_JDK/bin/javac" -J-Xmx1g -d "$CL" --add-modules jdk.incubator.vector @"$W/srcs.txt"
    printf '%s' "$stamp" >"$CL/.stamp"
fi
if [ "$KIND" = native ]; then
    [ -x "$KIT_GRAAL/bin/native-image" ] || {
        echo "KIT_GRAAL has no native-image: the native cells do not run" >&2
        exit 2
    }
    NATIVE="$W/bench-native"
    [ -x "$NATIVE" ] || nice "$KIT_GRAAL/bin/native-image" -cp "$CL:$W/src/src/main/resources" --no-fallback --add-modules jdk.incubator.vector -H:+VectorAPISupport \
        -o "$NATIVE" ai.humem.tiervec.Bench
fi
{
    printf 'launch %s\nout %s\ncommit %s\nkernel %s\ncpus_allowed %s of %s\n' "$(date -Is)" "$OUT" "$KIT_COMMIT" "$(uname -srm)" "$cpus" "$ncpu"
    grep -m1 'model name' /proc/cpuinfo
    printf 'no_turbo %s\npower_online %s\nloadavg %s\n' "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null)" "$(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')" "$(cat /proc/loadavg)"
    "$KIT_JDK/bin/java" -version 2>&1
    [ "$KIND" != native ] || "$KIT_GRAAL/bin/native-image" --version 2>&1
    findmnt -no SOURCE,FSTYPE,OPTIONS -T "$W"
    echo "co-runners at launch (ps by cpu):"
    corunners
} >>"$O/env.txt"
cpulist() { # the allowed cpus, one per line
    taskset -cp $$ | sed 's/.*: //' | tr ',' '\n' | awk -F- '{if($2=="")print $1; else for(i=$1;i<=$2;i++)print i}'
}
thr() { # summed core throttle ms of the allowed cpus, and the package throttle ms of the first
    local c core=0 first=1 pkg=0
    for c in $(cpulist); do
        core=$((core + $(cat /sys/devices/system/cpu/cpu"$c"/thermal_throttle/core_throttle_total_time_ms)))
        if [ "$first" = 1 ]; then
            pkg=$(cat /sys/devices/system/cpu/cpu"$c"/thermal_throttle/package_throttle_total_time_ms)
            first=0
        fi
    done
    echo "$core $pkg"
}
one_run() { # one_run CELL ROUND ARM  (data, dataset dir name, heap GB)
    local data=$1 dir=$2 heap=$3 n=$4 round=$5 arm=$6 q res=$O/runs/$1-$2.$KIND.round$5.$6
    [ -s "$res.txt" ] && return 0
    q=none
    [ "$arm" = sq8 ] || [ "$arm" = fp32 ] || return 2
    [ "$arm" = sq8 ] && q=sq8
    corunners >"$res.corunners-before.txt"
    read -r c0 p0 <<<"$(thr)"
    local rc=0 t0=$SECONDS
    local -a bench=(--data "$DATA_ROOT/$dir" --quant "$q" --load rebuild --shares '' --targets 0.95,0.99 --queries 1000 --reps 5 --build-threads 4 --conc-seconds 0 --host-label "$(hostname -s)-cores-$cpus" --out "$res.txt.tmp")
    if [ "$KIND" = jvm ]; then
        nice -n 5 "$KIT_JDK/bin/java" "-Xms${heap}g" "-Xmx${heap}g" -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector \
            --enable-native-access=ALL-UNNAMED -cp "$CL" ai.humem.tiervec.Bench "${bench[@]}" >"$O/logs/$(basename "$res").log" 2>&1 || rc=$?
    else
        nice -n 5 "$NATIVE" "-Xmx${heap}g" "${bench[@]}" >"$O/logs/$(basename "$res").log" 2>&1 || rc=$?
    fi
    read -r c1 p1 <<<"$(thr)"
    corunners >"$res.corunners-after.txt"
    printf '{"data":"%s","set":"%s","kind":"%s","round":%s,"arm":"%s","rc":%s,"seconds":%s,"throttle_core_ms":%s,"throttle_package_ms":%s,"cpus":"%s","rows":%s}\n' \
        "$data" "$dir" "$KIND" "$round" "$arm" "$rc" "$((SECONDS - t0))" "$((c1 - c0))" "$((p1 - p0))" "$cpus" "$n" >"$res.meta.json"
    if [ "$rc" = 0 ] && [ -s "$res.txt.tmp" ]; then
        mv "$res.txt.tmp" "$res.txt"
        echo "$(date '+%F %T') $data $dir $KIND round$round $arm done in $((SECONDS - t0)) s"
    else
        rm -f "$res.txt.tmp"
        echo "$(date '+%F %T') $data $dir $KIND round$round $arm FAILED rc $rc: $(grep -m1 -E 'FAIL|Exception|Error' "$O/logs/$(basename "$res").log")" >&2
        return 4
    fi
}
fail=0
for ((round = 1; round <= MAXROUNDS; round++)); do
    for cell in "${CELLS[@]}"; do
        read -r data dir heap n <<<"$cell"
        [ "$round" -le "$NEED" ] || [ "$(py clean-pairs "$O/runs" "$dir" "$KIND")" -lt "$NEED" ] || continue
        if [ $((round % 2)) = 1 ]; then order=(fp32 sq8); else order=(sq8 fp32); fi # the order alternates by round
        for arm in "${order[@]}"; do one_run "$data" "$dir" "$heap" "$n" "$round" "$arm" || fail=4; done
    done
done
py report "$O" "$OUT" | tee "$O/summary.md"
[ "$fail" = 0 ] && touch "$O/DONE"
exit "$fail"
