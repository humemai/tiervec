#!/usr/bin/env bash
# The release gates of issue #321 on a GitHub runner (workflow release-gates-runner.yml, issue #369): correctness only, no timing claims.
#
#   runner-gates.sh bars POSTED OUT WRITE_SECONDS ABORT_HOURS
#       OUT is the posted gates file with every key that a timing check reads loosened, so that no timing check can fail, and the write
#       phase shortened to WRITE_SECONDS, and a load that does not settle in ABORT_HOURS ends the run. Every correctness bar stays the posted one.
#   runner-gates.sh verdict DIR [GATE/CHECK ...]
#       reads DIR/gates.tsv and DIR/result.txt of one run (ScaleGate gate --only-run N) and prints, as Markdown, the correctness checks only.
#       A timing check is never printed, and no value of one leaves this script. Exit 0 only when every correctness check of the list below
#       was taken and passed. A GATE/CHECK argument names a check that the size does not apply to: it is printed as not judged and does not count.
#       A check that is in neither list fails the verdict: when the program gets a check, it is put in one of them here.
set -euo pipefail

# the 13 checks whose verdict depends on timing (issue #321, comment of 2026-12-07): never judged, never printed
is_timing() { # gate check
  case "$1/$2" in
    ingest/settleHours | latency/* | filtered/p99Ms@* | writes/p99OverIdleP99 | writes/maxAddMs | writes/addPaceShare | writes/deletePaceShare \
      | writes/searchPaceShare | restart/openPlusFirstSearchSeconds) return 0 ;;
  esac
  return 1
}
# the 32 checks whose verdict does not
is_correctness() { # gate check
  case "$1/$2" in
    recall/afterLoad | recall/afterLoadWrongHits | recall/afterChurn | recall/afterChurnWrongHits) return 0 ;;
    filtered/recall@* | filtered/wrongHits@*) return 0 ;;
    writes/wrongAnswers | writes/failedSealsOrMerges) return 0 ;;
    memory/bytesHeldOverExpected | memory/outOfMemory | memory/peakAnonGiB | memory/peakAnonReopenGiB | memory/inputCachedShare) return 0 ;;
    restart/residentShareBeforeOpen | restart/rebuilt | restart/changedAnswers) return 0 ;;
    crash/*) return 0 ;;
  esac
  return 1
}
CORRECTNESS_CHECKS=32

bars() {
  local posted=$1 out=$2 seconds=$3 abort=$4
  case "$seconds" in '' | *[!0-9]*) echo "WRITE_SECONDS must be a number" >&2; return 2 ;; esac
  cp "$posted" "$out"
  # Every key here is read by a timing check or sets how long a timed phase lasts. The adds and deletes of the write phase are slower than the
  # posted pace (50 adds a second: 600 seconds of them are 30,000, below the 50,000 new vectors that a data file of exactly 1,000,000 rows holds
  # after the churn). memory.peakAnonMaxGiB is the memory of the runner (15,982 MB), not a bar of the plan: a larger peak cannot happen.
  # ingest.abortHours stops a load that does not settle, so that a job ends with its result and not at the limit of the job.
  case "$abort" in '' | *[!0-9.]*) echo "ABORT_HOURS must be a number" >&2; return 2 ;; esac
  local kv key
  for kv in filtered.p99MaxMs=1000000 latency.p50MaxMs=1000000 latency.p99MaxMs=1000000 writes.p99MaxRatio=1000000 writes.addMaxMs=3600000 \
      writes.minPaceShare=0 ingest.maxHours=24 ingest.abortHours="$abort" restart.maxSeconds=1000000 memory.peakAnonMaxGiB=15 \
      writes.seconds="$seconds" writes.idleSeconds=60 writes.addsPerSecond=50 writes.deletesPerSecond=10 writes.searchesPerSecond=50; do
    key=${kv%%=*}
    grep -q "^${key//./\\.}=" "$out" || { echo "the posted gates file has no key $key" >&2; return 1; }
    sed -i "s/^${key//./\\.}=.*/$kv/" "$out"
  done
  diff "$posted" "$out" || true
}

verdict() {
  local dir=$1 tsv=$1/gates.tsv res=$1/result.txt
  shift
  local skip=" $* " skipped=0 want
  test -s "$tsv" && test -s "$res" || { echo "no result files in $dir" >&2; return 1; }
  local bad=0 found=0 gate check value op bar status run
  echo "GitHub runner, correctness only, no timing claims. Timing checks of this run are not judged and not shown."
  echo
  echo "| gate | check | value | op | bar | status |"
  echo "|---|---|---:|---|---:|---|"
  while IFS=$'\t' read -r run gate check value op bar status; do
    [ "$run" = run ] && continue
    if is_timing "$gate" "$check"; then
      [ "$status" = PASS ] || { echo "a timing check ended $status although its bar was loosened: $gate $check" >&2; bad=1; }
      continue
    fi
    if ! is_correctness "$gate" "$check"; then
      echo "a check that is neither a timing nor a correctness check: $gate $check" >&2
      bad=1
      continue
    fi
    case "$skip" in
      *" $gate/$check "*) skipped=$((skipped + 1)); echo "| $gate | \`$check\` | $value | $op | $bar | not judged at this size |"; continue ;;
    esac
    found=$((found + 1))
    echo "| $gate | \`$check\` | $value | $op | $bar | $status |"
    [ "$status" = PASS ] || bad=1
  done < "$tsv"
  echo
  want=$((CORRECTNESS_CHECKS - $(wc -w <<< "$*")))
  if [ "$found" -ne "$want" ] || [ "$skipped" -ne "$(wc -w <<< "$*")" ]; then
    echo "expected $want judged and $(wc -w <<< "$*") not judged correctness checks, found $found and $skipped" >&2
    bad=1
  fi
  # the run says what it is: custom bars, a runner, one run of the gates file
  grep -q '^RUN started=[^ ]* host=github-runner$' "$res" || { echo "result.txt does not say host=github-runner" >&2; bad=1; }
  grep -q '^SCALEGATE-SUMMARY mode=gate bars=custom ' "$res" || { echo "result.txt does not say mode=gate bars=custom" >&2; bad=1; }
  if [ "$bad" -eq 0 ]; then echo "Verdict: PASS ($found correctness checks)"; else echo "Verdict: FAIL"; return 1; fi
}

case "${1:-}" in
  bars) shift; [ $# -eq 4 ] || { echo "usage: $0 bars POSTED OUT WRITE_SECONDS ABORT_HOURS" >&2; exit 2; }; bars "$@" ;;
  verdict) shift; [ $# -ge 1 ] || { echo "usage: $0 verdict DIR [GATE/CHECK ...]" >&2; exit 2; }; verdict "$@" ;;
  *) echo "usage: $0 bars POSTED OUT WRITE_SECONDS ABORT_HOURS | verdict DIR [GATE/CHECK ...]" >&2; exit 2 ;;
esac
