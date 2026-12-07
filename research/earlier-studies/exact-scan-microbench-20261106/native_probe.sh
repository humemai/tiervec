#!/usr/bin/env bash
# REMOVE WHEN: the exact-scan-microbench-20261106 study is reported or dropped. native_probe.sh: EVIDENCE for README "Native image": does a GraalVM native image run the Vector API vectorised (fast) or fall back to plain Java loops (slow)?
# Builds src/NativeProbe.java three ways and runs each on core 8 (pass count 200, N 10000, 768-d): (1) HotSpot JVM, temurin 25 (reference), (2) native-image default target, (3) native-image -march=native. A build or run failure is itself the evidence and is kept in the output.
# Needs the GraalVM CE 25 in ~/build-scratch/graalvm-dl-25.4.4.1.1 (the one the repo builds the native wheel with) and prep.sh done. Through quiet_build (MEASURE 1, 8-11, NEED_GB 8, JOB_MEM_GB 9: the native-image build is memory heavy).
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
G=${GRAAL:-$HOME/build-scratch/graalvm-dl-25.4.4.1.1/graalvm-community-25.4.4.1.1+1.1}; O=$H/out-native-probe; rm -rf "$O"; mkdir -p "$O/classes"
[ -x "$G/bin/native-image" ] && [ -x "$(JDKDIR 25)/bin/java" ] || { echo "native_probe: GraalVM native-image or temurin 25 missing (prep.sh first)"; exit 3; }
{ date -Is; "$G/bin/native-image" --version 2>&1 | head -3; "$G/bin/java" -version 2>&1 | head -1; "$(JDKDIR 25)/bin/java" -version 2>&1 | head -1; grep -m1 'model name' /proc/cpuinfo; } > "$O/versions.txt"
"$G/bin/javac" --add-modules jdk.incubator.vector -d "$O/classes" "$H/src/NativeProbe.java" > "$O/compile.txt" 2>&1 || { echo "native_probe: compile failed"; cat "$O/compile.txt"; exit 1; }
run() { # name command...
  local n=$1; shift; echo "== $n"; taskset -c 8 "$@" 10000 768 200 2>&1 | head -30 | tee "$O/run-$n.txt"; echo "rc=${PIPESTATUS[0]}" | tee -a "$O/run-$n.txt"; }
run jvm-temurin25 "$(JDKDIR 25)/bin/java" --add-modules jdk.incubator.vector -cp "$O/classes" NativeProbe
for m in default native; do
  extra=(); [ $m = native ] && extra=(-march=native)
  ( cd "$O" && "$G/bin/native-image" --add-modules jdk.incubator.vector "${extra[@]}" -cp classes -o np-$m NativeProbe > "build-$m.txt" 2>&1 ); echo "build $m rc=$?" | tee -a "$O/builds.txt"
  if [ -x "$O/np-$m" ]; then run "native-image-$m" "$O/np-$m"; else echo "== native-image-$m: no executable (build failed, see build-$m.txt)" | tee "$O/run-native-image-$m.txt"; tail -n 15 "$O/build-$m.txt"; fi
done
echo PROBE-DONE | tee "$O/DONE"
