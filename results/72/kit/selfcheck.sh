#!/usr/bin/env bash
# Self-check of lib.sh, run by run.sh before any timed work and by hand: bash selfcheck.sh
#   1. corunners() exits 0 and prints 13 lines on a ps listing of 100,000 lines (it used to exit 141, SIGPIPE under pipefail, on more than 64 KiB).
#   2. two reads of thr() in a row give the same sums (3 tries: a real throttle event between two reads is possible, a different set of cpus is not).
#   3. thr() reads the cpus of launch, not the live affinity: after the shell is moved to one other allowed cpu the sums are the same.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
. "$HERE/lib.sh"
cpus="$(awk '/^Cpus_allowed_list/{print $2}' /proc/self/status)"
ps() { awk 'BEGIN{for(i=0;i<100000;i++)print i, "0.0", i, "/usr/bin/some-long-command --with --many --arguments --to-pad-the-line-out-past-the-cut-width-of-160-characters-for-sure-0123456789"}'; }
out="$(corunners)" || { echo "selfcheck FAIL: corunners exit $?" >&2; exit 1; }
[ "$(printf '%s\n' "$out" | wc -l)" = 13 ] || { echo "selfcheck FAIL: corunners printed $(printf '%s\n' "$out" | wc -l) lines" >&2; exit 1; }
unset -f ps
ok=0
for _ in 1 2 3; do
    a="$(thr)"
    b="$(thr)"
    [ "$a" = "$b" ] && ok=1 && break
done
[ "$ok" = 1 ] || { echo "selfcheck FAIL: two reads of the throttle counters differ ($a, $b)" >&2; exit 1; }
if [ "$(cpulist | wc -l)" -ge 2 ]; then
    taskset -pc "$(cpulist | tail -n 1)" $$ >/dev/null
    ok=0
    for _ in 1 2 3; do
        c="$(thr)"
        [ "$c" = "$a" ] && ok=1 && break
        a="$(thr)"
    done
    [ "$ok" = 1 ] || { echo "selfcheck FAIL: thr changed with the live affinity ($a, $c)" >&2; exit 1; }
fi
echo "selfcheck OK: cpus $cpus, throttle sums $a"
