#!/usr/bin/env bash
# Graph-tier tests, one JVM at a time, each under a timeout and -Xmx2g. Self-contained (absolute JDK 25 path).
# Default (quick, a few minutes): functional tests, 15 s concurrency test with background consolidate, latency before/during/after consolidate (30000 vectors).
# FULL=1: all functional tests plus the n=20000 recall curve, the descriptive build/query timings at n=20000 and 100000,
#         the 60 s concurrency test of rule G2 (fp32 and sq8), the latency test at 50000, and a JDK 21 run of the quick functional tests.
# Exit status is nonzero when any step failed; every step is still run.
set -uo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
JDK25=~/build-scratch/exact-scan-micro-20261106/jdk25
JDK21=~/build-scratch/exact-scan-micro-20261106/jdk21
CP25=~/build-scratch/own-vector-20261107/graph/classes
CP21=~/build-scratch/own-vector-20261107/graph/classes-jdk21
rc=0
step() { # step <jdk> <classpath> <timeout-seconds> <class> [args...]
  local jdk="$1" cp="$2" to="$3" cls="$4"; shift 4
  echo "=== $(date +%H:%M:%S) $cls $* (jdk $(basename "$jdk"))"
  timeout "$to" "$jdk/bin/java" --add-modules jdk.incubator.vector -Xmx2g -cp "$cp" "com.humemai.vec.$cls" "$@"
  local r=$?
  echo "=== exit $r: $cls $*"
  [ "$r" -eq 0 ] || rc=1
}
if [ "${FULL:-0}" = "1" ]; then
  step "$JDK25" "$CP25" 900 GraphTest all
  step "$JDK25" "$CP25" 1200 GraphTest bench
  step "$JDK25" "$CP25" 300 GraphConcurrencyTest 60
  step "$JDK25" "$CP25" 300 GraphConcurrencyTest 60 sq8
  step "$JDK25" "$CP25" 600 GraphLatencyTest 50000
  if [ -d "$CP21" ]; then step "$JDK21" "$CP21" 600 GraphTest quick; fi
else
  step "$JDK25" "$CP25" 300 GraphTest quick
  step "$JDK25" "$CP25" 120 GraphConcurrencyTest 15
  step "$JDK25" "$CP25" 300 GraphLatencyTest 30000
fi
exit $rc
