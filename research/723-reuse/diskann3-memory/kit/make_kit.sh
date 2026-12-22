#!/usr/bin/env bash
# Writes a kit folder for one pushed commit:  bash make_kit.sh <commit, 40 hex> <output dir> <kit name>
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:?kit name}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/run_ab.sh" "$K/settings.tsv" "$DEST/"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
TIERVEC_SHA=$SHA
TIERVEC_REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
WORK="\${KIT_WORK:-/bulk/tk/dkmem-723-work}"
POOL="\${KIT_POOL:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_base_prefix10M.bin}"
QUERIES="\${KIT_QUERIES:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_query.bin}"
METRIC=cos
SMOKE_N="\${KIT_SMOKE_N:-20000}"
SMOKE_OPS="\${KIT_SMOKE_OPS:-2000}"
SMOKE_TEST_N="\${KIT_SMOKE_TEST_N:-1500}"
EOT
cat > "$DEST/README.txt" <<EOT
$NAME: DiskANN3 (8-bit codes in RAM), a change log in SQLite, and a snapshot file (research/723-reuse/diskann3-memory), in the update
test of humemai/tiervec#723, cosine, 768 dimensions, 200 operations per second. Commit $SHA.
Labels, in order: build; smoke; truth-100k-write, truth-100k-read, truth-1m-write, truth-1m-read (untimed);
100k-write-commit, 100k-write-background, 100k-read-commit, 100k-read-background, then the same four for 1m
(timed, exactly 4 cores from HUMEM_HOST_CPUS each); summary.
Question: recall@10 at least 0.95 at every checkpoint, search p99 at most 100 ms, slowest operation at most 1 s, no deleted row returned.
EOT
(cd "$DEST" && sha256sum run_ab.sh settings.tsv config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
