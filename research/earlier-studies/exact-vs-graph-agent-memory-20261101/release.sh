#!/usr/bin/env bash
# REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study is reported or dropped. release.sh (WRITTEN 2026-11-01, NOT RUN): the release step of the two timed lines (OUT=ab-native, OUT=ab-jvm): (1) a dry run on cores 14,15 (dry.sh), (2) its gate per package:
# dry_run_ab ended ALLDONE, every arm of rounds 0 and 1 printed CHECK ok on THAT package, G did explicit builds that grew the graph, X ran with 0 indexes on Memory and reported its per-row cost, score.py did not crash, and all 12 real-size probe runs of the package
# printed CHECK ok; (3) only then removes that package's skip marker. Any failure keeps the marker and says why. The probe's x_us_per_row values go to probe-summary.txt: replace the README estimate with them before the first timed round (README "Estimate").
set -u
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh" || exit 1
SKD=$H/../laptop-night-queue-20261022/skip
undo() { echo "release: $1"; }
bash "$H/dry.sh" > "$H/dry.log" 2>&1 || { undo "dry.sh failed (dry.log); skip markers kept"; exit 1; }
grep -a -q '^dry.sh finished' "$H/dry.log" || { undo "dry.log does not end with 'dry.sh finished'; skip markers kept"; exit 1; }
: > "$H/probe-summary.txt"; rc=0
for pk in native jvm; do
  ok=1; d=$H/dry-$pk/ab
  grep -a -q '^ALLDONE' "$H/dry-$pk.log" || { undo "$pk: dry-$pk.log has no ALLDONE"; ok=0; }
  for u in n2000; do for a in G X Z; do for k in 0 1; do f=$d/$u.$a.$k.txt
    [ -s "$f" ] && grep -a -q "^CHECK ok $u.$a\$" "$f" && grep -a -q "pkg $pk engine_build a3a5d12457" "$f" || { undo "$pk: $f missing, no CHECK ok, or not this package at the pinned engine"; ok=0; }
  done; done; done
  grep -a -q '^INFO explicit builds \[{' "$d/n2000.G.1.txt" 2> /dev/null || { undo "$pk: G made no explicit build"; ok=0; }
  grep -a -q '^INFO indexes on Memory: 0$' "$d/n2000.X.1.txt" 2> /dev/null && grep -a -q '^RESULT x_us_per_row ' "$d/n2000.X.1.txt" 2> /dev/null || { undo "$pk: X did not run with 0 indexes or has no x_us_per_row"; ok=0; }
  grep -a -q 'Traceback' "$H/dry-$pk/score.out" 2> /dev/null && { undo "$pk: score.py crashed (dry-$pk/score.out)"; ok=0; }
  n=0; for u in n10000 n30000 n100000; do for a in G X; do f=$H/probe/$pk.$u.$a.txt
    if [ -s "$f" ] && grep -a -q "^CHECK ok $u.$a\$" "$f"; then n=$((n + 1)); [ $a = X ] && printf '%s %s %s\n' "$pk" "$u" "$(grep -a -m1 '^RESULT x_us_per_row ' "$f") $(grep -a -m1 '^RESULT q_p50_ms ' "$f")" >> "$H/probe-summary.txt"
    else undo "$pk: probe $f missing or without CHECK ok"; fi
  done; done
  [ "$n" = 6 ] || { undo "$pk: $n of 6 probe runs CHECK ok"; ok=0; }
  if [ $ok = 1 ]; then rm -f "$SKD/exact-vs-graph-agent-memory-20261101@ab-$pk" && echo "release: $pk passed the dry run and the real-size probe; skip marker removed"; else echo "release: $pk NOT released; skip marker kept"; rc=1; fi
done
echo "probe summary (x_us_per_row = median SQL-scan cost per row; q_p50_ms of 12 turns):"; cat "$H/probe-summary.txt"
exit $rc
