#!/usr/bin/env bash
# REMOVE WHEN: the tiervec measurements of 2026-11-12 are read and their result files are committed to humemai/tiervec (results/) or the study is dropped.
# usage: run.sh MODE      RE-PINNED 2026-11-12 to SHA below, after the package rename com.humemai.vec -> ai.humem.tiervec (humemai/tiervec#94). The script that ran tvm-smoke and tvm-probe at e8456f0 is run.sh.e8456f0-original (a record, not for running).
#   smoke2       compile the pinned commit (tests + the probe), run the probe at 3,000 probes and GraphTest quick on both JDKs (gates bench, h100k-smoke and h1m); results/smoke2-*.txt
#   smoke, probe REFUSED (exit 3): they ran at e8456f0 (tvm-smoke, tvm-probe) and stay rows of record there; results/smoke-*.txt and results/probe-*.txt are never re-run or overwritten
#   bench        measurement (2): `GraphTest bench`, 5 runs per JDK, alternating 25 and 21
#   h100k-smoke  harness smoke at n = 100,000 (needs HARNESS_SHA); gates h1m
#   h1m          measurement (3): the 1,000,000-vector harness run on JDK 25 (needs HARNESS_SHA)
#   h1m-diag     follow-up of the recall finding of h1m: d1 the same build, d2 efConstruction 400 and M 32, d3 one rebuildFrom; long ef curve, no concurrent phase (README section 11)
# Pins and rules: README.md, PINS. Every JVM runs under `nice -n 19`; the cpuset (cores 12-15) comes from the queue's quiet_build.
# Result files: results/<name>.txt, each starts with ENV lines (hardware, JDK, commit, CPU flags of the first allowed core). Nothing is posted anywhere.
set -u
H=$(cd "$(dirname "$0")" && pwd)
W=$HOME/build-scratch/tiervec-measure-20261112
REPO=~/repos/humemai/tiervec
JDK25=~/build-scratch/exact-scan-micro-20261106/jdk25
JDK21=~/build-scratch/exact-scan-micro-20261106/jdk21
M2=$HOME/.m2/repository
JUNIT=$M2/org/junit/jupiter/junit-jupiter-api/6.1.1/junit-jupiter-api-6.1.1.jar:$M2/org/junit/platform/junit-platform-commons/6.1.1/junit-platform-commons-6.1.1.jar:$M2/org/opentest4j/opentest4j/1.3.0/opentest4j-1.3.0.jar:$M2/org/apiguardian/apiguardian-api/1.1.2/apiguardian-api-1.1.2.jar
SHA=70d5dee6c373c7cd547ef3c3c9d685e849c3f820   # tiervec main, 2026-11-12 (after #94 rename, #95, #96, #100): smoke2, bench and the harness lines (HARNESS_SHA is the same commit); the probe rows stand at e8456f05e6
LABEL=${HOST_LABEL:-laptop-lpe-cores-12-15}
MODE=${1:-}
mkdir -p "$W" "$H/results" "$H/logs"

die() { echo "run.sh: $*" >&2; exit 3; }
jdk_dir() { case $1 in 25) echo "$JDK25" ;; 21) echo "$JDK21" ;; *) die "no such jdk $1" ;; esac; }

check_inputs() {
  (cd "$H" && grep -v ' README.md$' SHA256SUMS | sha256sum -c --quiet -) || die "SHA256SUMS does not match"
  [ "$(cat "$H/HARNESS_SHA" 2>/dev/null)" = "$SHA" ] || die "HARNESS_SHA is not SHA ($SHA)"
  local d j
  for d in "$JDK25" "$JDK21"; do [ -x "$d/bin/java" ] && [ -x "$d/bin/javac" ] || die "no JDK tree at $d"; done
  for j in ${JUNIT//:/ }; do [ -f "$j" ] || die "no jar $j"; done
}

# tree SHA: a detached worktree of the pinned commit under ~/build-scratch (disk, not /tmp); prints its path
tree() {
  local sha=$1 wt=$W/wt-${1:0:10}
  [ -d "$wt" ] || git -C "$REPO" worktree add --detach "$wt" "$sha" >&2 || die "git worktree add $sha failed"
  [ "$(git -C "$wt" rev-parse HEAD)" = "$sha" ] || die "worktree $wt is not at $sha"
  [ -z "$(git -C "$wt" status --porcelain --untracked-files=no)" ] || die "worktree $wt has modified files"
  echo "$wt"
}

# env_header SHA: the ENV lines of a result file
env_header() {
  local sha=$1 first
  first=$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status | sed 's/[-,].*//')
  echo "ENV date=$(date -u +%FT%TZ) label=$LABEL"
  echo "ENV tiervec_sha=$sha study=tiervec-measure-20261112"
  echo "ENV cpu_model=$(awk -F': ' -v c="$first" '/^processor/{p=($2==c)} p&&/^model name/{print $2; exit}' /proc/cpuinfo)"
  echo "ENV cpus_allowed=$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status) logical_cpus=$(grep -c '^processor' /proc/cpuinfo) nproc=$(nproc)"
  echo "ENV cpu_flags_of_cpu${first}=$(awk -F': ' -v c="$first" '/^processor/{p=($2==c)} p&&/^flags/{print $2; exit}' /proc/cpuinfo)"
  echo "ENV mem_total_kib=$(awk '/^MemTotal/{print $2}' /proc/meminfo) mem_available_kib=$(awk '/^MemAvailable/{print $2}' /proc/meminfo)"
  echo "ENV governor=$(cat /sys/devices/system/cpu/cpu${first}/cpufreq/scaling_governor 2>/dev/null || echo unknown) no_turbo=$(cat /sys/devices/system/cpu/intel_pstate/no_turbo 2>/dev/null || echo unknown) cpu_max_khz=$(cat /sys/devices/system/cpu/cpu${first}/cpufreq/cpuinfo_max_freq 2>/dev/null || echo unknown)"
  echo "ENV os=$(uname -sr) arch=$(uname -m) load_before=$(cut -d' ' -f1-3 /proc/loadavg)"
}

jdk_header() { local jd; jd=$(jdk_dir "$1"); echo "ENV jdk_home=$jd $(grep -E '^(JAVA_VERSION|IMPLEMENTOR)=' "$jd/release" | tr '\n' ' ')"; }

# compile NAME SHA JAVAC_ARGS...: javac of the JDK 21 tree (release 21 class files run on JDK 21 and 25) into $W/classes-NAME-SHA10; prints the dir
compile() {
  local name=$1 sha=$2 wt out; shift 2
  wt=$(tree "$sha") || exit 3
  out=$W/classes-$name-${sha:0:10}
  rm -rf "$out"; mkdir -p "$out"
  "$JDK21/bin/javac" -nowarn -d "$out" --add-modules jdk.incubator.vector "$@" >&2 || die "compile $name failed"
  echo "$out"
}

compile_tests() { # the sources the probe and GraphTest need, through -sourcepath
  local wt; wt=$(tree "$SHA") || exit 3
  compile tests "$SHA" -cp "$JUNIT" -sourcepath "$wt/src/main/java:$wt/src/test/java" \
    "$wt/src/test/java/ai/humem/tiervec/GraphTest.java" "$H/probe/GraphReadYourWritesExperiment.java" "$H/probe/RywMain.java"
}

# run_probe JDK SEED PROBES OUTFILE
run_probe() {
  local v=$1 seed=$2 probes=$3 o=$4 jd cls rc
  jd=$(jdk_dir "$v"); cls=$W/classes-tests-${SHA:0:10}
  { echo "PROBE-RESULT format=1 what=graph-self-search jdk=$v seed=$seed probes_per_mode=$probes"
    env_header "$SHA"; jdk_header "$v"
    echo "ENV probe_source=humemai/tiervec commit d1675fc src/test/java/com/humemai/vec/GraphReadYourWritesExperiment.java sha256 $(sha256sum "$H/probe/GraphReadYourWritesExperiment.java.d1675fc-original" | cut -d' ' -f1); run here as probe/GraphReadYourWritesExperiment.java sha256 $(sha256sum "$H/probe/GraphReadYourWritesExperiment.java" | cut -d' ' -f1) = d1675fc with the package line and imports renamed (com.humemai.vec to ai.humem.tiervec), nothing else; started through probe/RywMain.java"
    echo "ENV command=nice -n 19 $jd/bin/java -Xmx2g --add-modules jdk.incubator.vector -Dryw.seed=$seed -Dryw.probes=$probes -Dryw.maxSeconds=3600 -cp CLASSES:JUNIT ai.humem.tiervec.RywMain (the experiment's own ef is 100, 4 modes 1,2,3,4)"
    echo "ENV started=$(date -u +%FT%TZ)"
  } > "$o"
  nice -n 19 "$jd/bin/java" -Xmx2g --add-modules jdk.incubator.vector -Dryw.seed="$seed" -Dryw.probes="$probes" -Dryw.maxSeconds=3600 \
    -cp "$cls:$JUNIT" ai.humem.tiervec.RywMain >> "$o" 2>&1
  rc=$?
  echo "ENV ended=$(date -u +%FT%TZ) rc=$rc load_after=$(cut -d' ' -f1-3 /proc/loadavg)" >> "$o"
  return $rc
}

# run_bench JDK RUNNO OUTFILE
run_bench() {
  local v=$1 n=$2 o=$3 jd cls rc
  jd=$(jdk_dir "$v"); cls=$W/classes-tests-${SHA:0:10}
  { echo "BENCH-RESULT format=1 what=GraphTest-bench jdk=$v run=$n"
    env_header "$SHA"; jdk_header "$v"
    echo "ENV command=nice -n 19 $jd/bin/java -Xmx4g --add-modules jdk.incubator.vector -cp CLASSES ai.humem.tiervec.GraphTest bench (build with 8 threads runs on the 4 allowed cores)"
    echo "ENV started=$(date -u +%FT%TZ)"
  } > "$o"
  nice -n 19 "$jd/bin/java" -Xmx4g --add-modules jdk.incubator.vector -cp "$cls" ai.humem.tiervec.GraphTest bench >> "$o" 2>&1
  rc=$?
  echo "ENV ended=$(date -u +%FT%TZ) rc=$rc load_after=$(cut -d' ' -f1-3 /proc/loadavg)" >> "$o"
  return $rc
}

probe_ok() { [ "$(grep -c '^RYW SUMMARY ' "$1")" = 4 ] && grep -q '^RYW MAIN DONE' "$1" && ! grep -q 'ERROR' "$1"; }
bench_ok() { grep -q '^RESULT checks=.* failures=0' "$1" && [ "$(grep -c 'BENCH n=100000 ef=' "$1")" = 5 ]; }

# harness_classes: the harness and the library of HARNESS_SHA, compiled by the JDK 21 tree
harness_classes() {
  local sha=${HARNESS_SHA:-}
  [ -n "$sha" ] || sha=$(cat "$H/HARNESS_SHA" 2>/dev/null) || die "no HARNESS_SHA (the merge commit of the harness PR)"
  [ ${#sha} = 40 ] || die "HARNESS_SHA is not a full sha: $sha"
  HSHA=$sha
  local wt; wt=$(tree "$sha") || exit 3
  [ -f "$wt/src/bench/java/ai/humem/tiervec/Bench.java" ] || die "$sha has no src/bench"
  find "$wt/src/main/java" "$wt/src/bench/java" -name '*.java' > "$W/sources-harness.txt"
  HCLS=$(compile harness "$sha" @"$W/sources-harness.txt") || exit 3
  HWT=$wt
}

# run_harness JDK OUTFILE XMX BENCH_ARGS...
run_harness() {
  local v=$1 o=$2 xmx=$3 jd rc; shift 3
  jd=$(jdk_dir "$v")
  # the result file is the harness's own (its header names the hardware, the JDK, the commit, the flags and every option); stdout goes to a log beside it
  ( cd "$HWT" && nice -n 19 "$jd/bin/java" -Xmx"$xmx" --add-modules jdk.incubator.vector -cp "$HCLS" ai.humem.tiervec.Bench --repo "$HWT" --host-label "$LABEL" --out "$o" "$@" ) > "$H/logs/$(basename "$o" .txt).stdout" 2>&1
  rc=$?
  echo "run.sh: harness rc=$rc out=$o"
  return $rc
}

case $MODE in
  smoke2)
    check_inputs
    compile_tests > /dev/null || exit 3
    fail=0
    for v in 25 21; do
      o=$H/results/smoke2-probe-jdk$v.txt
      run_probe "$v" 31 3000 "$o"; rc=$?
      if [ $rc = 0 ] && probe_ok "$o"; then echo "smoke probe jdk $v OK"; else echo "smoke probe jdk $v FAILED rc=$rc"; fail=1; fi
    done
    cls=$W/classes-tests-${SHA:0:10}
    nice -n 19 "$JDK25/bin/java" -Xmx2g --add-modules jdk.incubator.vector -cp "$cls" ai.humem.tiervec.GraphTest quick > "$H/results/smoke2-graphtest-quick.txt" 2>&1; rc=$?
    if [ $rc = 0 ] && grep -q '^RESULT checks=.* failures=0' "$H/results/smoke2-graphtest-quick.txt"; then echo "smoke GraphTest quick OK"; else echo "smoke GraphTest quick FAILED rc=$rc"; fail=1; fi
    exit $fail ;;
  smoke|probe)
    die "mode $MODE ran at e8456f0 (tvm-smoke, tvm-probe) and stays a row of record there; this run.sh is pinned to $SHA, its smoke is smoke2 (the script of the old rows: run.sh.e8456f0-original)" ;;
  bench)
    check_inputs
    [ -d "$W/classes-tests-${SHA:0:10}" ] || compile_tests > /dev/null || exit 3
    bad=0
    for r in 1 2 3 4 5; do
      for v in 25 21; do
        o=$H/results/bench-jdk$v-run$r.txt
        run_bench "$v" "$r" "$o"; rc=$?
        if [ $rc = 0 ] && bench_ok "$o"; then echo "bench jdk $v run $r OK"; else echo "bench jdk $v run $r FAILED rc=$rc"; bad=1; fi
      done
    done
    exit $bad ;;
  h100k-smoke)
    check_inputs
    harness_classes || exit 3
    run_harness 25 "$H/results/h100k-smoke-jdk25.txt" 4g --n 100000 --dim 768 --queries 100 --reps 3 --shares 0.1,0.01 --scan-below 0,1 --conc-seconds 60 --conc-window-s 15 --write-rate 300 --delete-rate 60 --final-queries 50 --min-recall 0.9 --min-scan-recall 0.99 || exit 1
    grep -q '^BENCH-SUMMARY status=OK' "$H/results/h100k-smoke-jdk25.txt" && grep -q '^BENCH-END' "$H/results/h100k-smoke-jdk25.txt" || exit 1
    echo "h100k-smoke OK (HARNESS_SHA $HSHA)"; exit 0 ;;
  h1m)
    check_inputs
    harness_classes || exit 3
    run_harness 25 "$H/results/h1m-jdk25.txt" 13g --n 1000000 --dim 768 --conc-seconds 600
    rc=$?
    grep -q '^BENCH-END' "$H/results/h1m-jdk25.txt" || exit 1
    exit $rc ;;
  h1m-diag)
    # follow-up of the recall finding of h1m (README section 11, pre-registered before any run): three 1,000,000-vector builds on JDK 25, each with a long ef curve, no concurrent phase
    # d1 the h1m build again (reproducibility of the recall at ef=100), d2 efConstruction 400 and degree 32, d3 one `rebuildFrom` instead of adds and merges
    check_inputs
    harness_classes || exit 3
    fail=0
    for d in d1 d2 d3; do
      case $d in
        d1) extra="" ;;
        d2) extra="--efc 400 --m 32" ;;
        d3) extra="--load rebuild" ;;
      esac
      o="$H/results/h1m-diag-$d-jdk25.txt"
      # $extra is split on purpose: it is empty or two option pairs
      run_harness 25 "$o" 13g --n 1000000 --dim 768 --conc-seconds 0 --shares 0.01 --scan-below 0 --ef-sweep 20,50,100,200,400,800,1600,3200 $extra || fail=1
      grep -q '^BENCH-END' "$o" || fail=1
    done
    exit $fail ;;
  *) echo "usage: run.sh smoke2|bench|h100k-smoke|h1m|h1m-diag" >&2; exit 2 ;;
esac
