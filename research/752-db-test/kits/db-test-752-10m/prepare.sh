#!/usr/bin/env bash
# bash prepare.sh DEST [trial]: installs this kit folder at DEST from the checkout that holds it, checks the copy, and prints the claims of the
# labels to queue. It builds and runs nothing. trial: the same folder at 1,000,000 rows with data of its own and its own WORK, to see that the
# labels run and how much memory they take; its results are not results of the 10,000,000-row test.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dest="${1:?usage: prepare.sh DEST [trial]}" trial="${2:-}"
[ -z "$trial" ] || [ "$trial" = trial ] || { echo "usage: prepare.sh DEST [trial]" >&2; exit 2; }
[ ! -e "$dest/results" ] || { echo "$dest has results already: install into a new folder" >&2; exit 2; }
git -C "$here" diff --quiet HEAD -- "$here" || { echo "the kit folder differs from its commit" >&2; exit 2; }
mkdir -p "$dest"
dest="$(cd "$dest" && pwd)" # the copy below runs from the kit folder
(cd "$here" && git ls-files -z . | xargs -0 cp -t "$dest")
(cd "$here" && git ls-files -z . | xargs -0 sha256sum) | (cd "$dest" && sha256sum --quiet --strict -c -)
if [ -n "$trial" ]; then
    cat >> "$dest/config.env" <<'TRIAL'
# TRIAL (prepare.sh DEST trial): 1,000,000 rows, a tenth of the stream, data made under its own WORK
N=1000000 AGING_OPS=972000 SETTLE=18000 REUSE_AFTER=100000 FIRST_ROW=0 DATA_IN=
WORK="${KIT_WORK:-/bulk/tk/humem-drill/work/db-test-752-10m}-trial"
TRIAL
fi
# shellcheck source=config.env
sha="$(. "$dest/config.env" > /dev/null && echo "$SHA")"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || { echo "SHA is not set in config.env" >&2; exit 2; }
echo "installed at $dest from $(git -C "$here" rev-parse HEAD)${trial:+ (TRIAL, 1,000,000 rows)}; it builds and runs $sha"
cat <<'CLAIMS'

Each label is run as `OUT=<label> bash ./run_ab.sh` in the installed folder, in this order: build, data, smoke, order, then the labels of
results/order/order-p.txt, the two of a line started together (none, alone on its line, beside the first pair), then summary. Claims (hours, expected memory, and floor are estimates, not
measurements; core_type -: any). memory_gb is the same for every timed run: summary refuses runs of different limits.
label                                          cpu  memory_gb  expect_gb  timed  est_hours  core_type  floor_gb
build                                          4    12         8          no     0.5        -          -
data (10,000,000: checks sums; trial: makes)   2    24         12         no     0.2 (0.7)  -          -
smoke                                          2    5          3          no     0.7        -          -
order, summary                                 1    1          1          no     0.1        -          -
diskann3-store-, tiervec-*-aging-p-r<1..3>     2    40         18         yes    12 (2)     p          26
none-aging-p-r1                                2    40         4          yes    10 (1.5)   p          4
(in brackets: the trial, whose timed runs may be queued with expect_gb 6 and floor_gb 8). floor_gb: the memory that admission keeps for a run over its whole time, for the rebuild beside the live index late
in its life; the two runs of a pair rebuild one at a time.
CLAIMS
