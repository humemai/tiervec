#!/usr/bin/env bash
# bash sums.sh: writes SHA256SUMS again after a change of a kit file. Not once a run exists: a result belongs to the files it ran with.
set -euo pipefail
cd "$(dirname "$0")"
if compgen -G "results/*/RAN" > /dev/null; then echo "sums: runs exist here, the kit does not change under them" >&2; exit 2; fi
sha256sum config.env run_ab.sh settings.tsv data.py heat.py warm.py order.py summary.py machine.py > SHA256SUMS
