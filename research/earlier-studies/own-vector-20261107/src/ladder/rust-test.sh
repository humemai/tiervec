#!/usr/bin/env bash
# Tests of the Rust build (queue line ownvec-rust-test), one JVM at a time, each under a timeout. Self-contained (absolute JDK 25 path). Exit status is
# nonzero when any step failed; every step runs. Mirrors test.sh: the FFM handles are static finals bound to one library and one critical setting per
# JVM, so every library and setting is its own JVM.
#  1 to 3  the EXISTING LadderTest "native" mode against the Rust libraries (kernels against the double reference, empty functions, rungs L3p, L3b, L4
#          against L0 and brute force: same top-10 sets for at least 98 percent of the queries, recall within 0.002): vec, scalar, vec with ordinary downcalls
#  4, 5    RustSmokeTest (new): the library is the Rust one (marker), L4r, L3br and L3pr against L0 on a synthetic clustered graph, L2 and cosine, with a
#          dimension that has a vector tail (37) and one without (40)
#  6, 7    the launcher must REFUSE a Rust arm on the C library and a C arm on the Rust library (verify the arm, not the file name)
set -uo pipefail
JDK25=~/build-scratch/exact-scan-micro-20261106/jdk25
B=~/build-scratch/own-vector-20261107/ladder
CP="$B/classes-rs:$B/classes"
JF=(--add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -Xmx2g)
RSV="$B/native/libladder_rs_vec.so"
RSS="$B/native/libladder_rs_scalar.so"
CV="$B/native/libladder_vec.so"
rc=0
step() { # step <timeout-seconds> <label> <main class> [-Dprop ...] -- <class args...>
  local to="$1" label="$2" cls="$3"; shift 3
  local props=()
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do props+=("$1"); shift; done
  shift
  echo "=== $(date +%H:%M:%S) $label"
  timeout "$to" "$JDK25/bin/java" "${JF[@]}" ${props[@]+"${props[@]}"} -cp "$CP" "$cls" "$@"
  local r=$?
  echo "=== exit $r: $label"
  [ "$r" -eq 0 ] || rc=1
}
mustfail() { # mustfail <timeout-seconds> <label> <main class> [-Dprop ...] -- <class args...>: the command must exit nonzero, and not by the timeout
  local to="$1" label="$2" cls="$3"; shift 3
  local props=()
  while [ "$#" -gt 0 ] && [ "$1" != "--" ]; do props+=("$1"); shift; done
  shift
  echo "=== $(date +%H:%M:%S) $label (must fail)"
  timeout "$to" "$JDK25/bin/java" "${JF[@]}" ${props[@]+"${props[@]}"} -cp "$CP" "$cls" "$@"
  local r=$?
  echo "=== exit $r: $label (expected nonzero, not 124)"
  if [ "$r" -eq 0 ] || [ "$r" -eq 124 ]; then rc=1; fi
}
for f in "$RSV" "$RSS" "$CV"; do [ -f "$f" ] || { echo "MISSING $f"; exit 1; }; done
step 600 "LadderTest native, Rust vec library, critical downcalls" com.humemai.vec.LadderTest "-Dladder.lib=$RSV" "-Dladder.expect=vec" -- native
step 600 "LadderTest native, Rust scalar library, critical downcalls" com.humemai.vec.LadderTest "-Dladder.lib=$RSS" "-Dladder.expect=scalar" -- native
step 600 "LadderTest native, Rust vec library, ordinary downcalls" com.humemai.vec.LadderTest "-Dladder.lib=$RSV" "-Dladder.expect=vec" "-Dladder.critical=false" -- native
step 600 "RustSmokeTest, Rust vec library" com.humemai.vec.RustSmokeTest "-Dladder.lib=$RSV" "-Dladder.expect=vec" --
step 600 "RustSmokeTest, Rust scalar library" com.humemai.vec.RustSmokeTest "-Dladder.lib=$RSS" "-Dladder.expect=scalar" --
mustfail 120 "launcher: Rust arm L4r on the C library" com.humemai.vec.LadderRs "-Dladder.lib=$CV" -- run --arm L4r --flavor vec
mustfail 120 "launcher: C arm L4 on the Rust library" com.humemai.vec.LadderRs "-Dladder.lib=$RSV" -- run --arm L4 --flavor vec
exit $rc
