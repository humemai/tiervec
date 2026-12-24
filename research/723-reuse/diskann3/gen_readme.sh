#!/usr/bin/env bash
# README.md = README.in.md + tables generated from results/*.jsonl, results/facts.txt and the line counts. Usage: bash gen_readme.sh [smoke.jsonl metriccheck.txt]
set -euo pipefail
cd "$(dirname "$0")"
{
  cat README.in.md
  echo "### Sizes and lines"; echo
  echo '```'; cat results/facts.txt
  echo "lines of the adapter src/lib.rs: $(wc -l < src/lib.rs)"
  echo "lines of the harness src/{main,data,arms,run,tests}.rs: $(cat src/main.rs src/data.rs src/arms.rs src/run.rs src/tests.rs | wc -l)"
  echo '```'; echo
  echo "### Laptop runs at 100,000 rows (busy laptop, not a result: the program works)"; echo
  uv run --no-project python -I analyze.py results/res100k-a.jsonl results/res100k-b.jsonl | sed 's/^## /#### /'
  echo; echo "### Smoke, 3,000 rows, cosine and L2: kit a (before) against kit b (after), laptop, indicative"; echo
  uv run --no-project python -I compare.py smoke results/smoke-a.jsonl results/smoke-b.jsonl
  echo; echo "### SQLite page cache and memory map, 100,000 rows, static search (laptop, indicative)"; echo
  uv run --no-project python -I compare.py cache results/cache-check-laptop.jsonl
  echo; echo "### Smoke, 3,000 rows: write latency of the DiskANN3 and tiervec arms, kit b (before) against kit c (after), laptop, indicative"; echo
  uv run --no-project python -I compare.py waits results/smoke-b.jsonl results/smoke-c.jsonl
  echo; echo "### Memory record of the kit c smoke (page cache per connection, RssAnon, tiervec heap)"; echo
  uv run --no-project python -I compare.py mem results/smoke-c.jsonl
  echo; echo "### Tests of kit c (console)"; echo
  echo '```'; cat results/tests-console-c.txt; echo '```'; echo
  echo "### Smoke of kit c in full"; echo
  echo '```'; cat results/metriccheck-c.txt; echo '```'; echo
  uv run --no-project python -I analyze.py results/smoke-c.jsonl | sed 's/^## /#### /'
  echo; echo "### Smoke of kit b in full"; echo
  echo '```'; cat results/metriccheck.txt; echo '```'; echo
  uv run --no-project python -I analyze.py results/smoke-b.jsonl | sed 's/^## /#### /'
} > README.md
