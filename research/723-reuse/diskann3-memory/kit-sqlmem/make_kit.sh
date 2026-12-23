#!/usr/bin/env bash
# Writes a kit folder for one pushed commit:  bash make_kit.sh <commit, 40 hex> <output dir> [kit name]
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:-sqlmem-723-20261224}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/run_ab.sh" "$K/settings.tsv" "$DEST/"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
TIERVEC_SHA=$SHA
TIERVEC_REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
WORK="\${KIT_WORK:-/bulk/tk/sqlmem-723-work}"
POOL="\${KIT_POOL:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_base_prefix10M.bin}"
QUERIES="\${KIT_QUERIES:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_query.bin}"
METRIC=cos
SMOKE_N="\${KIT_SMOKE_N:-20000}"
SMOKE_OPS="\${KIT_SMOKE_OPS:-20000}"
# the DiskANN3 kit that this one is compared with: its program's commit, its work folder (exact answers) and its folder (results)
DKMEM_SHA=d705948cbd0be239e16a6e3e0f89642f4d71bda5
DKMEM_WORK="\${KIT_DKMEM_WORK:-/bulk/tk/dkmem-723-work}"
DKMEM_KIT="\${KIT_DKMEM_KIT:-../dkmem-723-20261223c}"
EOT
cat > "$DEST/README.txt" <<EOT
$NAME: tiervec's own SQLite adapter (SqliteIndex over base(id, v); 8-bit codes, centred, mergeMode INSERT, 32 links, buildThreads 3) on the
same stream as the kit dkmem-723-20261223c (DiskANN3 with a change log in SQLite), cosine, 768 dimensions, 200 operations per second.
Commit $SHA.
Labels, in order: build; smoke; truth-100k-write, truth-1m-write (untimed; they compare the exact answers with those of the DiskANN3 kit
byte for byte); 100k-write-segments, 100k-write-onegraph, 100k-write-segments-recheck, 100k-write-onegraph-recheck, then the same four for 1m
(timed, a quota of 4 cores each, HUMEM_HOST_CPU); summary. The read mix has the same labels with read in place of write.
segments: the default merge policy (at most 2 segments). onegraph: maxSegments 1, tailLimit 5000.
Without -recheck: a sealed row is scored on its codes alone (graph.sq8Only). With -recheck: rescored from the base table, as DiskANN3 does.
EOT
(cd "$DEST" && sha256sum run_ab.sh settings.tsv config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
