#!/usr/bin/env bash
# REMOVE WHEN: humemai/tiervec#105 is merged or closed and the numbers are in it (README.md).
# selftest.sh: tests run_ab.sh, run_one.sh and score.py end to end WITHOUT a JVM and WITHOUT timing: fake JDK directories whose java is selftest_fake_java.sh (made-up numbers), a fake taskset that only drops its
# "-c CPUS", a PREP stand-in (selftest_prep.sh), a python3 that is `uv run --no-project python`, NIGHT_DRY=1 (no gates), a throwaway lock, cores 14,15 in the names only, SCORE_NOISE=none. Everything goes to
# ~/build-scratch/tiervec-vkern-order-ab-20261112-selftest/. Nothing here is a result; no number is quoted from it. Scenarios: (1) a normal run of 11 rounds in both families; (2) arm B reports another VKern.class (identity):
# round 0 must end the study with exit 2; (3) arm B changes bits: CHECK FAIL, three runs in a row stop the study with exit 1.
set -u
# it runs pinned to the light-check cores and niced: its shells, awk and python must never land on the timed cores (CORES.md); the first start of this file did not do this (2026-11-12 17:01 KST, 16 s)
[ -z "${SELFTEST_PINNED:-}" ] && exec env SELFTEST_PINNED=1 nice -n 19 taskset -c "${SELFTEST_CPUS:-14,15}" bash "$0" "$@"
H=$(cd "$(dirname "$0")" && pwd)
T=${SELFTEST_DIR:-$HOME/build-scratch/tiervec-vkern-order-ab-20261112-selftest}
case $T in *selftest*) ;; *) echo "SELFTEST_DIR must contain 'selftest'"; exit 2;; esac
rm -rf "${T:?}"; mkdir -p "$T/bin" "$T/jdk25/bin" "$T/jdk21/bin" "$T/work"
printf '#!/usr/bin/env bash\nshift 2\nexec "$@"\n' > "$T/bin/taskset"
printf '#!/usr/bin/env bash\ncd "$HOME" && exec uv run --no-project python "$@"\n' > "$T/bin/python3"
for j in jdk25 jdk21; do cp "$H/selftest_fake_java.sh" "$T/$j/bin/java"; printf '#!/bin/sh\nexit 0\n' > "$T/$j/bin/javac"; printf 'JAVA_VERSION="fake"\nIMPLEMENTOR="selftest"\n' > "$T/$j/release"; done
chmod +x "$T/bin/taskset" "$T/bin/python3" "$T"/jdk*/bin/java "$T"/jdk*/bin/javac
SHA_B10=$(sed -n 's/^SHA_B=\([0-9a-f]\{10\}\).*/\1/p' "$H/env.sh")
common=(env "PATH=$T/bin:$PATH" "W=$T/work" "JDK25=$T/jdk25" "JDK21=$T/jdk21" "PREP=$H/selftest_prep.sh" "STUDY_H=$H" "FAKE_SHA_B10=$SHA_B10" NIGHT_DRY=1 "NIGHT_LOCK=$T/lock" CPUS=14,15 SCORE_NOISE=none
        VM_WARM=20 VM_BLOCKS=5 "NIGHT_DEADLINE=$(( $(date +%s) + 7200 ))")
echo "== scenario 1: normal run, rounds 0..11, both families"
"${common[@]}" NROUNDS=11 MAXR=11 "OUT=$T/out1" bash "$H/run_ab.sh" > "$T/run1.log" 2>&1; rc=$?
echo "run_ab rc $rc (expected 0); $(ls "$T/out1/ab" | wc -l) files in out1/ab (expected 432: 12 rounds x 2 families x 2 workloads x 3 arms x 3 files)"
tail -n 25 "$T/run1.log"; grep -n 'STATUS\|^- ' "$T/out1/ab-score.md" | head -30
echo "== scenario 2: arm B with another VKern.class"
"${common[@]}" FAKE_BAD_IDENT=1 NROUNDS=1 MAXR=1 "OUT=$T/out2" bash "$H/run_ab.sh" > "$T/run2.log" 2>&1; echo "run_ab rc $? (expected 2)"; tail -n 3 "$T/run2.log"
echo "== scenario 3: arm B changes bits"
"${common[@]}" FAKE_B_BITS=1 NROUNDS=3 MAXR=3 "OUT=$T/out3" bash "$H/run_ab.sh" > "$T/run3.log" 2>&1; echo "run_ab rc $? (expected 1 or 2)"; tail -n 4 "$T/run3.log"
