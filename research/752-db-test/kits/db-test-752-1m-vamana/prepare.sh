#!/usr/bin/env bash
# bash prepare.sh DEST: installs this kit folder at DEST from the checkout that holds it, checks the copy, and prints the claims of the labels to
# queue. It builds and runs nothing.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
dest="${1:?usage: prepare.sh DEST}"
[ ! -e "$dest/results" ] || { echo "$dest has results already: install into a new folder" >&2; exit 2; }
git -C "$here" diff --quiet HEAD -- "$here" || { echo "the kit folder differs from its commit" >&2; exit 2; }
mkdir -p "$dest"
dest="$(cd "$dest" && pwd)" # the copy below runs from the kit folder
(cd "$here" && git ls-files -z . | xargs -0 cp -t "$dest")
(cd "$here" && git ls-files -z . | xargs -0 sha256sum) | (cd "$dest" && sha256sum --quiet --strict -c -)
# shellcheck source=config.env
sha="$(. "$dest/config.env" > /dev/null && echo "$SHA")"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || { echo "SHA is not set in config.env" >&2; exit 2; }
# shellcheck source=config.env
vamana="$(unset KIT_VAMANA_SHA && . "$dest/config.env" > /dev/null && echo "$VAMANA_SHA")" # the jobs do not have the caller's environment
[[ "$vamana" =~ ^[0-9a-f]{40}$ ]] || { echo "VAMANA_SHA is not set in config.env" >&2; exit 2; }
echo "installed at $dest from $(git -C "$here" rev-parse HEAD); it builds and runs $sha"
cat <<'CLAIMS'

Each label is run as `OUT=<label> bash ./run_ab.sh` in the installed folder, in this order: build, data, smoke, order, then the labels of
results/order/order-p.txt, then summary. Claims (hours, expected memory, and floor are estimates, not measurements; an empty core_type: any):
label                        cpu  memory_gb  expect_gb  timed  est_hours  core_type  floor_gb
build                        4    12         8          no     0.5        -          -
data                         2    24         12         no     0.7        -          -
smoke                        2    5          3          no     0.7        -          -
order, summary               1    1          1          no     0.1        -          -
<engine>-write-p-r<1..3>     2    12         8          yes    1.5        p          8
<engine>-aging-p-r<1..3>     2    12         8          yes    4.5        p          8
floor_gb: the memory that must still be free for a run late in its life (the rebuild beside the live index, the reopen, the crash check).
CLAIMS
