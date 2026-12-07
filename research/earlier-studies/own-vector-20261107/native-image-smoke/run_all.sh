#!/usr/bin/env bash
# One MEASURE-QUEUE job (MEASURE 1, cores 8,9): the whole native-image Vector API smoke, strictly one process at a time, no loops.
# Results: results/*.jsonl and results/*.log next to this script; native and class files in ~/build-scratch/own-vector-20261107/ni-smoke.
# A failed step is logged and the next one still runs (a build failure must not hide the JVM numbers).
set -u
HERE=$(cd "$(dirname "$0")" && pwd)
R=$HERE/results
mkdir -p "$R" ~/build-scratch/own-vector-20261107/ni-smoke
BCAP="systemd-run --user --scope -p MemoryMax=6G -p MemorySwapMax=0 timeout 900"
RCAP="systemd-run --user --scope -p MemoryMax=3G -p MemorySwapMax=0 timeout 300"
# small scans for the arms where the Vector API may run as uncompiled lane loops (hundreds of times slower)
SMALL="2000 3 5 12000"
BIG="100000 15 20 12000"
FAILS=0   # 2026-11-11: the script used to exit 0 with every step failed (Toy.java never compiled), so the queue marked it done
step() { echo "$(date +%FT%T) $*" >> "$R/steps.log"; case "$1" in FAILED*) FAILS=$((FAILS + 1));; esac; }

step "build v3"; $BCAP bash "$HERE/build.sh" v3 > "$R/build-v3.log" 2>&1 || step "FAILED build v3"
step "run jvm big";  $RCAP bash "$HERE/run.sh" jvm $BIG > "$R/jvm-100k.jsonl" 2> "$R/jvm-100k.err" || step "FAILED jvm big"
step "run jvm small"; $RCAP bash "$HERE/run.sh" jvm $SMALL > "$R/jvm-2k.jsonl" 2> "$R/jvm-2k.err" || step "FAILED jvm small"
step "run native v3 big";  $RCAP bash "$HERE/run.sh" native v3 $BIG > "$R/native-v3-100k.jsonl" 2> "$R/native-v3-100k.err" || step "FAILED native v3 big"
step "run native v3 small"; $RCAP bash "$HERE/run.sh" native v3 $SMALL > "$R/native-v3-2k.jsonl" 2> "$R/native-v3-2k.err" || step "FAILED native v3 small"
step "build v3-novec"; $BCAP bash "$HERE/build.sh" v3-novec > "$R/build-v3-novec.log" 2>&1 || step "FAILED build v3-novec"
step "run native v3-novec small"; $RCAP bash "$HERE/run.sh" native v3-novec $SMALL > "$R/native-v3-novec-2k.jsonl" 2> "$R/native-v3-novec-2k.err" || step "FAILED native v3-novec"
step "build compat"; $BCAP bash "$HERE/build.sh" compat > "$R/build-compat.log" 2>&1 || step "FAILED build compat"
step "run native compat small"; $RCAP bash "$HERE/run.sh" native compat $SMALL > "$R/native-compat-2k.jsonl" 2> "$R/native-compat-2k.err" || step "FAILED native compat"
step "done ($FAILS step(s) failed)"
touch ~/build-scratch/own-vector-20261107/ni-smoke/run_all.done
[ "$FAILS" -eq 0 ] || exit 1
