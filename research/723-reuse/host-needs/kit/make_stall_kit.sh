#!/usr/bin/env bash
# Writes the kit of stall_run_ab.sh for one pushed commit:  bash make_stall_kit.sh <commit, 40 hex> <output dir> [kit name] [work folder] [operations]
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:-hostneeds-723-20261224b}"
WORKDIR="${4:-/bulk/tk/hostneeds-723b-work}"; OPSN="${5:-300000}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/stall_run_ab.sh" "$DEST/run_ab.sh"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
KIT_SHA=$SHA
REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
WORK="\${KIT_WORK:-$WORKDIR}"
POOL="\${KIT_POOL:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_base_prefix10M.bin}"
QUERIES="\${KIT_QUERIES:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_query.bin}"
ROWS="\${KIT_ROWS:-1000000}"
OPS="\${KIT_OPS:-$OPSN}"
EOT
cat > "$DEST/README.txt" <<EOT
$NAME: who holds SQLite's write lock while a host write waits, with tiervec's own SQLite adapter (segments, 8-bit codes, exact recheck).
1,000,000 rows, one load, then $OPSN operations at 200 per second ($((OPSN / 12000)) minutes). Commit $SHA.
Labels: build; stall1m (timed, a quota of 4 cores, about 10 GB of disk under WORK, which stays). See research/723-reuse/host-needs.
EOT
(cd "$DEST" && sha256sum run_ab.sh config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
