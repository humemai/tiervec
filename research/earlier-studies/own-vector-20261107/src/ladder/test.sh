#!/usr/bin/env bash
# Ladder tests, one JVM at a time, each under a timeout. Self-contained (absolute JDK 25 path). Exit status is nonzero when any step failed; every step runs.
# The native tests run in their own JVMs because the FFM handles are static finals bound to one library and one critical setting per JVM
# (that is also how the measurement arms run): the vec library, the scalar library, the vec library with ordinary (non-critical) downcalls.
set -uo pipefail
JDK25=~/build-scratch/exact-scan-micro-20261106/jdk25
B=~/build-scratch/own-vector-20261107/ladder
CP="$B/classes"
JF=(--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Xmx2g)
rc=0
step() { # step <timeout-seconds> <label> [-Dprop ...] -- <class args...>
  local to="$1" label="$2"; shift 2
  local props=()
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do props+=("$1"); shift; done
  shift
  echo "=== $(date +%H:%M:%S) $label"
  timeout "$to" "$JDK25/bin/java" "${JF[@]}" ${props[@]+"${props[@]}"} -cp "$CP" com.humemai.vec.LadderTest "$@"
  local r=$?
  echo "=== exit $r: $label"
  [ "$r" -eq 0 ] || rc=1
}
step 900 "java rungs" -- java
step 600 "native vec library, critical downcalls" "-Dladder.lib=$B/native/libladder_vec.so" "-Dladder.expect=vec" -- native
step 600 "native scalar library, critical downcalls" "-Dladder.lib=$B/native/libladder_scalar.so" "-Dladder.expect=scalar" -- native
step 600 "native vec library, ordinary downcalls" "-Dladder.lib=$B/native/libladder_vec.so" "-Dladder.expect=vec" "-Dladder.critical=false" -- native
exit $rc
