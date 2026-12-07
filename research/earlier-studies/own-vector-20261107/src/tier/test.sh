#!/usr/bin/env bash
# Run the tier tests in one JVM under a timeout. Usage: test.sh [name-substring]   (FULL=1 for the 60 s concurrency test and longer stress)
# Self-contained (absolute JDK 25, --add-modules jdk.incubator.vector, -Xmx2g). Run by the MEASURE queue line ownvec-tier-test.
set -uo pipefail
JDK="~/build-scratch/exact-scan-micro-20261106/jdk25"
OUT="~/build-scratch/own-vector-20261107/tier/classes"
MODE=quick
LIMIT=600
if [ "${FULL:-0}" = "1" ]; then MODE=full; LIMIT=1500; fi
echo "=== TierTests $MODE ($(date -u +%FT%TZ)) ==="
timeout "$LIMIT" "$JDK/bin/java" --add-modules jdk.incubator.vector -Xmx2g -cp "$OUT" com.humemai.vec.TierTests "$MODE" "${1:-}"
rc=$?
echo "=== exit $rc ==="
exit $rc
