#!/usr/bin/env bash
# Launcher of the tiervec72 laptop kit (SQ8 against float32 on the sealed graph, timed half of tiervec#72). PREREG.md has the question, the cells and the rules; config.env the pins.
#   OUT=prep            the four data sets (sift128 for the cosine and dbpedia768, at 1M and 100k), untimed, needs the sources named in config.env
#   OUT=smoke           the three arms of sift128 at 20,000 rows on the JVM (data made here), one round: a setup check, never a result, prints no figure
#   OUT=smoke-native    the same as a native image (builds the image)
#   OUT=jvm-100k        JVM, sift128 and dbpedia768 at 100,000 rows
#   OUT=jvm-1m-sift     JVM, sift128 at 1,000,000 rows
#   OUT=jvm-1m-dbp      JVM, dbpedia768 at 999,000 rows
#   OUT=nat-100k | nat-1m-sift | nat-1m-dbp   the same three as a native image
#   The 999,000-row cell is too long for one job: OUT=jvm-1m-dbp-a (rounds 1-3), -b (rounds 4-5), -c (rounds 6-8, only when `judge.py merge` of a and b leaves fewer than 5 clean rounds); the same for nat-1m-dbp-a/-b/-c.
#   The runs of one cell from several labels are reported together: judge.py merge DEST OUT_A OUT_B ... then judge.py report DEST <label>.
# Arms of every round: fp32 (A), sq8 (B) and aa (A again, the A/A control), in a rotated order. The job runner confines the process to its own cores (taskset, HUMEM_HOST_CPUS); the launcher
# reads them back and refuses an unconfined one. Jobs on other cores are allowed and recorded. Resumable: a finished run is kept. Output: ./$OUT (KIT_OUT_ROOT moves it). Exit: 0, 2 pin or input wrong, 4 a run failed.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
export PATH="$HOME/.local/bin:$PATH"
# shellcheck source=config.env
. "$HERE/config.env"
OUT="${OUT:-}"
RLO=1 RHI=0 # RHI 0: all rounds up to MAXROUNDS, adaptive; a fixed range for the -a/-b/-c labels
BASE=$OUT
case $OUT in
*-dbp-a) BASE=${OUT%-a} RLO=1 RHI=3 ;;
*-dbp-b) BASE=${OUT%-b} RLO=4 RHI=5 ;;
*-dbp-c) BASE=${OUT%-c} RLO=6 RHI=8 ;;
esac
case $BASE in prep | smoke | smoke-native | jvm-100k | jvm-1m-sift | jvm-1m-dbp | nat-100k | nat-1m-sift | nat-1m-dbp) ;; *)
    echo "OUT must be prep, smoke, smoke-native, jvm-100k, jvm-1m-sift, jvm-1m-dbp-a/-b/-c, nat-100k, nat-1m-sift or nat-1m-dbp-a/-b/-c (got '$OUT')" >&2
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
. "$HERE/lib.sh"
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
mincpu="$KIT_LANE_CORES"
if [ "$nallowed" -lt "$mincpu" ] || [ "$nallowed" -ge "$ncpu" ]; then
    echo "needs at least $mincpu of its own cores and not all: allowed $cpus ($nallowed of $ncpu); the job runner pins it with taskset" >&2
    exit 2
fi
if [ -n "${HUMEM_HOST_CPUS:-}" ] && [ "$HUMEM_HOST_CPUS" != "$cpus" ]; then
    echo "HUMEM_HOST_CPUS $HUMEM_HOST_CPUS differs from the allowed cpus $cpus" >&2
    exit 2
fi
case $BASE in
smoke | smoke-native) CELLS=("sift128 sift20k 3 20000") MAXROUNDS=1 NEED=1 DATA_ROOT="$W/data-smoke" ;;
jvm-100k | nat-100k) CELLS=("sift128 sift100k 3 100000" "dbpedia768 dbpedia768-100k 4 100000") MAXROUNDS=14 NEED=10 DATA_ROOT="$W/data" ;;
jvm-1m-sift | nat-1m-sift) CELLS=("sift128 sift1m 8 1000000") MAXROUNDS=8 NEED=5 DATA_ROOT="$W/data" ;;
jvm-1m-dbp | nat-1m-dbp) CELLS=("dbpedia768 dbpedia768-1m 18 999000") MAXROUNDS=8 NEED=5 DATA_ROOT="$W/data" ;;
esac
KIND=jvm
case $BASE in nat-* | smoke-native) KIND=native ;; esac
if [ -n "${PARSE_ONLY:-}" ]; then # PARSE_ONLY=1: print what the label means and stop (a check of the label table, no run)
    echo "$OUT base=$BASE kind=$KIND rounds=$RLO..${RHI:-0}/$MAXROUNDS need=$NEED cells=${CELLS[*]}"
    exit 0
fi
if [ "${OUT#smoke}" != "$OUT" ]; then
    prep_script
    [ -f "$DATA_ROOT/sift20k/meta.properties" ] || prep sift "$KIT_SIFT_HDF5" "$DATA_ROOT/sift20k" --limit 20000
fi
bash "$HERE/selfcheck.sh" || exit 2 # the counter read and the co-runner list, before any timed work
CL="$W/classes"
stamp="$KIT_COMMIT"
if [ "$(cat "$CL/.stamp" 2>/dev/null)" != "$stamp" ]; then
    rm -rf "$W/src" "$CL"
    mkdir -p "$W/src" "$CL"
    git -C "$KIT_REPO" archive "$KIT_COMMIT" java/src/main java/src/bench/java | tar -x -C "$W/src"
    find "$W/src/java/src/main/java" "$W/src/java/src/bench/java" -name '*.java' | LC_ALL=C sort >"$W/srcs.txt"
    nice "$KIT_JDK/bin/javac" -J-Xmx1g -d "$CL" --add-modules jdk.incubator.vector @"$W/srcs.txt"
    printf '%s' "$stamp" >"$CL/.stamp"
fi
if [ "$KIND" = native ]; then
    grep -qF "JAVA_RUNTIME_VERSION=\"$KIT_GRAAL_RUNTIME\"" "$KIT_GRAAL/release" 2>/dev/null || {
        echo "the GraalVM at $KIT_GRAAL is not $KIT_GRAAL_RUNTIME" >&2
        exit 2
    }
    [ -x "$KIT_GRAAL/bin/native-image" ] || {
        echo "KIT_GRAAL has no native-image: the native cells do not run" >&2
        exit 2
    }
    NATIVE="$W/bench-native-$KIT_COMMIT"
    [ -x "$NATIVE" ] || nice "$KIT_GRAAL/bin/native-image" -cp "$CL:$W/src/java/src/main/resources" --no-fallback --add-modules jdk.incubator.vector -H:+VectorAPISupport \
        -o "$NATIVE" ai.humem.tiervec.Bench
fi
{
    printf 'launch %s\nout %s\ncommit %s\nkernel %s\ncpus_allowed %s of %s\n' "$(date -Is)" "$OUT" "$KIT_COMMIT" "$(uname -srm)" "$cpus" "$ncpu"
    grep -m1 'model name' /proc/cpuinfo
    printf 'hostname %s\nHUMEM_HOST_CPUS %s\nmem_available_kb %s\n' "$(hostname -s)" "${HUMEM_HOST_CPUS:-unset}" "$(awk '/MemAvailable/{print $2}' /proc/meminfo)"
    for c in $(cpulist); do printf 'cpu%s governor %s cur_khz %s\n' "$c" "$(cat /sys/devices/system/cpu/cpu"$c"/cpufreq/scaling_governor 2>/dev/null)" "$(cat /sys/devices/system/cpu/cpu"$c"/cpufreq/scaling_cur_freq 2>/dev/null)"; done
    printf 'no_turbo %s\npower_online %s\nloadavg %s\n' "$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null)" "$(cat /sys/class/power_supply/A*/online 2>/dev/null | tr '\n' ' ')" "$(cat /proc/loadavg)"
    "$KIT_JDK/bin/java" -version 2>&1
    [ "$KIND" != native ] || "$KIT_GRAAL/bin/native-image" --version 2>&1
    findmnt -no SOURCE,FSTYPE,OPTIONS -T "$W"
    echo "co-runners at launch (ps by cpu):"
    corunners
} >>"$O/env.txt"
one_run() { # one_run CELL ROUND ARM  (data, dataset dir name, heap GB)
    local data=$1 dir=$2 heap=$3 n=$4 round=$5 arm=$6 q res=$O/runs/$1-$2.$KIND.round$5.$6
    [ -s "$res.txt" ] && return 0
    [ -n "${KIT_IGNORE_MOVE:-}" ] || [ "$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status)" = "$cpus" ] || {
        echo "$(date '+%F %T') $data $dir $KIND round$round $arm NOT STARTED: the cpus of the launcher changed from $cpus" >&2
        return 4
    }
    q=none
    [ "$arm" = sq8 ] || [ "$arm" = fp32 ] || [ "$arm" = aa ] || return 2
    [ "$arm" = sq8 ] && q=sq8
    corunners >"$res.corunners-before.txt"
    read -r c0 p0 <<<"$(thr)"
    local rc=0 t0=$SECONDS
    local -a bench=(--data "$DATA_ROOT/$dir" --quant "$q" --load rebuild --shares '' --targets 0.95,0.99 --queries 1000 --reps 5 --build-threads $KIT_BUILD_THREADS --conc-seconds 0 --host-label "$(hostname -s)-cores-$cpus" --out "$res.txt.tmp")
    if [ "$KIND" = jvm ]; then
        nice -n 5 "$KIT_JDK/bin/java" "-Xms${heap}g" "-Xmx${heap}g" -XX:+AlwaysPreTouch -XX:+ExitOnOutOfMemoryError --add-modules jdk.incubator.vector \
            --enable-native-access=ALL-UNNAMED -cp "$CL" ai.humem.tiervec.Bench "${bench[@]}" >"$O/logs/$(basename "$res").log" 2>&1 || rc=$?
    else
        nice -n 5 "$NATIVE" "-Xmx${heap}g" "${bench[@]}" >"$O/logs/$(basename "$res").log" 2>&1 || rc=$?
    fi
    read -r c1 p1 <<<"$(thr)"
    cend="$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status)"
    corunners >"$res.corunners-after.txt"
    printf '{"data":"%s","set":"%s","kind":"%s","round":%s,"arm":"%s","rc":%s,"seconds":%s,"throttle_core_ms":%s,"throttle_package_ms":%s,"cpus":"%s","cpus_end":"%s","rows":%s}\n' \
        "$data" "$dir" "$KIND" "$round" "$arm" "$rc" "$((SECONDS - t0))" "$((c1 - c0))" "$((p1 - p0))" "$cpus" "$cend" "$n" >"$res.meta.json"
    if [ "$rc" = 0 ] && [ -s "$res.txt.tmp" ]; then
        mv "$res.txt.tmp" "$res.txt"
        echo "$(date '+%F %T') $data $dir $KIND round$round $arm done in $((SECONDS - t0)) s"
    else
        rm -f "$res.txt.tmp"
        echo "$(date '+%F %T') $data $dir $KIND round$round $arm FAILED rc $rc: $(grep -m1 -E 'FAIL|Exception|Error' "$O/logs/$(basename "$res").log")" >&2
        return 4
    fi
}
MAXROUNDS="${KIT_ROUNDS_CAP:-$MAXROUNDS}" # set only for a timing probe (a smoke label of KIT_OUT_ROOT), never for a main label
fail=0
[ "$RHI" = 0 ] || MAXROUNDS=$RHI
for ((round = RLO; round <= MAXROUNDS; round++)); do
    for cell in "${CELLS[@]}"; do
        read -r data dir heap n <<<"$cell"
        [ "$RHI" != 0 ] || [ "$round" -le "$NEED" ] || [ "$(py clean-pairs "$O/runs" "$dir" "$KIND")" -lt "$NEED" ] || continue
        case $((round % 3)) in 1) order=(fp32 sq8 aa) ;; 2) order=(sq8 aa fp32) ;; *) order=(aa fp32 sq8) ;; esac # the order rotates by round
        for arm in "${order[@]}"; do one_run "$data" "$dir" "$heap" "$n" "$round" "$arm" || fail=4; done
    done
done
py report "$O" "${OUT/#smoke*/smoke}" | tee "$O/summary.md"
[ "$fail" = 0 ] && touch "$O/DONE"
exit "$fail"
