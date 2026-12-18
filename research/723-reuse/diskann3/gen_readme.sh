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
  if [ -s results/smoke.jsonl ]; then
    echo; echo "### Smoke, 3,000 rows, cosine and L2, every option (laptop)"; echo
    echo '```'; cat results/metriccheck.txt; echo '```'; echo
    uv run --no-project python -I analyze.py results/smoke.jsonl | sed 's/^## /#### /'
  fi
} > README.md
