#!/usr/bin/env bash
# REMOVE WHEN: humemai/tiervec#105 is merged or closed and the numbers are in it (README.md).
# Untimed dry run (plumbing only, no timing claim, nothing in dry/ is a result). NOT RUN when this folder was prepared (2026-11-12): the laptop queue guard refuses javac and java from a session shell.
# Run it through quiet_build, on cores that are free when it is submitted (14,15 unless a heavy line holds them; read QUEUE.md first):
#   NEED_GB=3 JOB_MEM_GB=3 HEAVY_CPUS=14,15 bash ../../tools/quiet_build.sh ./dry.sh
# It runs prep.sh (the two worktrees and the javac of both arms and of the harness, the real identity check: this is the first compile of VKernMicro.java and BenchMain.java), then rounds 0 and 1 of both families
# in both workloads with a short warm-up (VM_WARM 30), no gates, a throwaway lock, cores 14,15 (CPUS overrides), SCORE_NOISE=none. Output in dry/ (dry.log has this script's lines). What to read: every run printed CHECK ok
# (grep -c '^CHECK ok' dry/ab/*.txt: 24 files of runs, one match each), prep.log in the build directory says "prep.sh ok", dry/ab-score.md has a table per family and workload (WEAK is expected: 1 clean pair).
# The build directory is the real one, so the real run reuses the worktrees and class directories after verifying their hashes (verify_ident); remove it (and `git worktree prune` in humemai/tiervec) only when the study is dropped.
H=$(cd "$(dirname "$0")" && pwd); cd "$H" || exit 1
export NIGHT_DRY=1 NIGHT_LOCK=$HOME/build-scratch/tiervec-vkern-order-ab-dry.lock CPUS=${CPUS:-14,15} NROUNDS=1 MAXR=1 OUT=$H/dry SCORE_NOISE=none NIGHT_DEADLINE=$(( $(date +%s) + 7200 ))
export VM_WARM=${VM_WARM:-30} VM_BLOCKS=${VM_BLOCKS:-5} VM_B768=${VM_B768:-20000} VM_B128=${VM_B128:-100000}
date '+%F %T'; bash "$H/run_ab.sh"; echo "run_ab rc $?"; date '+%F %T'
