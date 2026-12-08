#!/usr/bin/env bash
# Self-check of lib.sh, run by run.sh before any timed work and by hand: bash selfcheck.sh
# corunners() exits 0 and prints 13 lines on a ps listing of 100,000 lines (it used to exit 141, SIGPIPE under pipefail, on more than 64 KiB).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/lib.sh"
ps() { awk 'BEGIN{for(i=0;i<100000;i++)print i, "0.0", i, "/usr/bin/some-long-command --with --many --arguments --to-pad-the-line-out-past-the-cut-width-of-160-characters-for-sure-0123456789"}'; }
out="$(corunners)" || { echo "selfcheck FAIL: corunners exit $?" >&2; exit 1; }
[ "$(printf '%s\n' "$out" | wc -l)" = 13 ] || { echo "selfcheck FAIL: corunners printed $(printf '%s\n' "$out" | wc -l) lines" >&2; exit 1; }
echo "selfcheck OK"
