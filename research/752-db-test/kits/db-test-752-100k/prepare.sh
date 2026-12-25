#!/usr/bin/env bash
# The untimed labels in one command: build (the harness and the adapters of SHA), data, and smoke. Stops at the first that fails.
set -euo pipefail
cd "$(dirname "$0")"
for label in build data smoke; do
    echo "== $label"
    OUT=$label bash ./run_ab.sh
done
