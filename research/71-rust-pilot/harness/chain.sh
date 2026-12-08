#!/usr/bin/env bash
# The whole chain of the comparison of issue #71 (research/71-rust-pilot/PLAN.md): build the arms, write the cells, check the same work,
# time, and compute the verdicts.
#
#   chain.sh smoke WORK                          small generated cells, 2 counted rounds: tests the chain, reports no figure (CI runs this)
#   chain.sh timed WORK SIFT_DIR DBPEDIA_DIR OUT  the four cells of the plan, with its rules; only on the laptop bulk lane, pinned (PLAN.md rule 1)
#
# SIFT_DIR and DBPEDIA_DIR hold the files of scripts/prep_ann_hdf5.py and scripts/prep_real_dataset.py (docs/BENCHMARKS.md). Both modes need
# TEMURIN_HOME and GRAALVM_HOME (see build.sh) and uv on the path. Cells and the build go to WORK, the run files to WORK/run (smoke) or OUT.
set -euo pipefail

mode="${1:?usage: chain.sh smoke WORK | chain.sh timed WORK SIFT_DIR DBPEDIA_DIR OUT}"
work="${2:?WORK is missing}"
here="$(cd "$(dirname "$0")" && pwd)"
mkdir -p "$work"
work="$(cd "$work" && pwd)"

"$here/build.sh" "$work/build"
prepare() {
  "$TEMURIN_HOME/bin/java" -Xmx3g --add-modules jdk.incubator.vector -cp "$work/build/pilot71.jar" ai.humem.tiervec.Pilot71Prepare "$@"
}
py() { uv run --no-project python "$here/pilot71.py" "$@"; }

py self-test
case "$mode" in
  smoke)
    rm -rf "$work/cells" "$work/run"
    prepare "$work/cells/1-l2-fp32" --layout one --codes fp32 --hidden 0 --synthetic l2 128 4000 200 1
    prepare "$work/cells/2-cos-fp32" --layout one --codes fp32 --hidden 0 --synthetic cosine 768 3000 200 2
    prepare "$work/cells/3-cos-sq8" --layout one --codes sq8 --hidden 0 --synthetic cosine 768 3000 200 3
    prepare "$work/cells/4-cos-hidden" --layout default --codes fp32 --hidden 0.1 --synthetic cosine 768 6000 200 4
    py run --smoke --build "$work/build" --cells "$work"/cells/* --out "$work/run" --min-pairs 2 --max-rounds 3 --threads 2
    ;;
  timed)
    sift="${3:?SIFT_DIR is missing}"
    dbpedia="${4:?DBPEDIA_DIR is missing}"
    run_out="${5:?OUT is missing}"
    for d in "$sift" "$dbpedia"; do
      if [ ! -f "$d/meta.properties" ]; then
        echo "chain.sh: $d/meta.properties is missing, so the data set is not complete" >&2
        exit 1
      fi
    done
    if [ -e "$work/cells" ]; then
      echo "chain.sh: $work/cells exists; the cells are written once, so give another WORK" >&2
      exit 1
    fi
    prepare "$work/cells/1-sift-fp32" --layout one --codes fp32 --hidden 0 --data "$sift" --rows 100000 --queries 1000
    prepare "$work/cells/2-dbpedia-fp32" --layout one --codes fp32 --hidden 0 --data "$dbpedia" --rows 100000 --queries 1000
    prepare "$work/cells/3-dbpedia-sq8" --layout one --codes sq8 --hidden 0 --data "$dbpedia" --rows 100000 --queries 1000
    prepare "$work/cells/4-dbpedia-hidden" --layout default --codes fp32 --hidden 0.1 --data "$dbpedia" --rows 100000 --queries 1000
    py run --build "$work/build" --cells "$work"/cells/* --out "$run_out"
    ;;
  *)
    echo "chain.sh: the mode is smoke or timed, not $mode" >&2
    exit 1
    ;;
esac
