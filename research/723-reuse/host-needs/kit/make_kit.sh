#!/usr/bin/env bash
# Writes a kit folder for one pushed commit:  bash make_kit.sh <commit, 40 hex> <output dir> [kit name]
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:-hostneeds-723-20261224}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/run_ab.sh" "$K/settings.tsv" "$DEST/"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
KIT_SHA=$SHA
REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
WORK="\${KIT_WORK:-/bulk/tk/hostneeds-723-work}"
POOL="\${KIT_POOL:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_base_prefix10M.bin}"
QUERIES="\${KIT_QUERIES:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_query.bin}"
SMOKE_N="\${KIT_SMOKE_N:-20000}"
SMOKE_OPS="\${KIT_SMOKE_OPS:-10000}"
SMOKE_REPS="\${KIT_SMOKE_REPS:-5}"
EOT
cat > "$DEST/README.txt" <<EOT
$NAME: what a host database (one SQLite file, short command-line programs) gets from DiskANN3 (with a change log in SQLite), tiervec's
own SQLite adapter (codes only), and vec1's flat scan. Cosine, 768 dimensions. Commit $SHA.
Labels: build; smoke; 100k (timed); 1m (timed); summary. A timed label takes a quota of 4 cores. See research/723-reuse/host-needs.
EOT
(cd "$DEST" && sha256sum run_ab.sh settings.tsv config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
