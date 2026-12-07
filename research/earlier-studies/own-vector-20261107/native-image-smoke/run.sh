#!/usr/bin/env bash
# Run Toy on the JDK 25 JVM or as a native image. usage: run.sh jvm [N WARM TIMED BUDGET_MS] | run.sh native VARIANT [N WARM TIMED BUDGET_MS]
# Called by run_all.sh under: systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 300 bash run.sh ...
set -euo pipefail
OUT=~/build-scratch/own-vector-20261107/ni-smoke
JDK=~/build-scratch/exact-scan-micro-20261106/jdk25
MODE=${1:?jvm|native}
case "$MODE" in
  jvm) shift; exec "$JDK/bin/java" -Xmx1g -XX:+UseSerialGC --add-modules jdk.incubator.vector -cp "$OUT/classes" Toy jdk25-jvm "$@" ;;
  native) V=${2:?variant}; shift 2; exec "$OUT/toy-$V" -Xmx1g "native-$V" "$@" ;;
  *) echo "unknown mode $MODE" >&2; exit 2 ;;
esac
