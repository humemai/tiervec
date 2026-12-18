#!/usr/bin/env bash
# rebuilds SHA256SUMS (everything but itself, mk_sums.sh and the claim folders)
set -euo pipefail
cd "$(dirname "$0")"
find . -maxdepth 1 -type f \( -name run_ab.sh -o -name env_txt.sh -o -name config.env -o -name report.py -o -name heat_window.py -o -name COMMIT -o -name README.txt \) | sort | xargs sha256sum > SHA256SUMS
