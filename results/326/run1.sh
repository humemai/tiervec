#!/usr/bin/env bash
# one screen run: run1.sh DIM ARM SEED   (ARM a = old behaviours, b = the change)
set -euo pipefail
DIM=$1; ARM=$2; SEED=$3
JD=$HOME/build-scratch/jv771-pr866/jdk25
V=$HOME/build-scratch/mmdb-data/vectors
if [ "$DIM" = 768 ]; then BASE=$V/wiki-cohere-768/wikipedia_base_prefix1M.bin; Q=$V/wiki-cohere-768/wikipedia_query.bin; GT=$V/wiki-cohere-768/wikipedia-100K; METRIC=dot; BUDGET=${BUDGET768:-0.5}
else BASE=$V/caselaw-1536/caselaw_base_prefix1M.bin; Q=$V/caselaw-1536/caselaw_query_embeddings.bin; GT=$V/caselaw-1536/caselaw_gt_100K.bin; METRIC=l2; BUDGET=${BUDGET1536:-1.0}; fi
D=$HOME/build-scratch/s326/runs/d$DIM-$ARM-s$SEED
rm -rf "$D"; mkdir -p "$D"
PROPS=()
if [ "$ARM" = a ]; then PROPS=(-Dai.humem.tiervec.sharedRescore=false -Dai.humem.tiervec.scanOnCodes=false); fi
nice -n 19 taskset -c 12-15 $JD/bin/java -Xmx3g "${PROPS[@]}" --add-modules jdk.incubator.vector -cp $HOME/build-scratch/c326 ai.humem.tiervec.ScaleGate study \
  --data $BASE --queries $Q --truth $GT --metric $METRIC --n 100000 --memory-budget-gb $BUDGET --gates $HOME/build-scratch/s326/gates.properties \
  --dir $D --host-label laptop-screen --repo $HOME/build-scratch/tiervec-wt-326 \
  --set maxSegments=8 --set mergeFan=4 --set mergeTriggerRatio=0 --set splitBeam=false --set graph.seed=$SEED > $D.log 2>&1 || true
echo "done $D"
