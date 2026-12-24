#!/usr/bin/env bash
# Writes a kit folder for one pushed commit:  bash make_kit.sh <commit, 40 hex> <output dir> [kit name]
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:-sqlfilter-723-20261224b}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/run_ab.sh" "$DEST/"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
KIT_SHA=$SHA
REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
WORK="\${KIT_WORK:-/home/tk/sqlfilter-723b-work}"
POOL="\${KIT_POOL:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_base_prefix1M.bin}"
QUERIES="\${KIT_QUERIES:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_query.bin}"
N=1000000
CACHE_MIB=256
SMOKE_N=20000
EOT
cat > "$DEST/README.txt" <<EOT
$NAME: filtered search inside SQLite at 1,000,000 vectors of 768 dimensions, cosine, k 10, no writes (humemai/tiervec#723).
Commit $SHA.

Engines: exact (no index: SQL compares the rows that the condition selects with vec1_cos_distance, what HumemDB does up to 100,000
selected rows), tiervec (SqliteIndex over items.v, SearchParams::filter with allowed_count), dkm (DiskANN3 with a change log in
SQLite, Index::search_filtered over base(id, v); its row set is sorted, inside the timed set; it compares exactly, without the graph,
when the set is at most 2,000 rows or 2% of the rows, so its 1 percent cases at this size do not walk the graph), vec1-flat and vec1-ivf (the settings of
kit sqlmem-723-20261224v). vec1 answers in two ways: with its own metadata-column filter, and by returning all rows in order and keeping
the first that pass (what HumemDB does above 100,000 selected rows); IVF ranks 200 of them again by their exact vectors.

Cases: no filter, and 50, 20, 10 and 1 percent of the rows, each spread at random (column r) and close together (column c: the rows most
like one of 5 center rows; 100 queries near them and 100 pointing elsewhere, reported apart). 200 queries otherwise. The row set is read
with SELECT id FROM items WHERE r < 500 (and so on) on an indexed column, for every query, inside the search time.
Effort: the least of the grid that reaches recall 0.97 without a filter on 100 other queries; where a case is under 0.97, also the first
of 64 96 140 240 480 1000 (vec1 IVF: cut at the number of buckets, which is the last step) that reaches it, chosen on the
case's own queries, if one does. 20 queries warm each case, then one timed pass.

Labels: build; smoke; truth; db-<exact|tiervec|dkm|vec1-flat|vec1-ivf>; run-<engine>-r<1..3>; summary.
Order: build, smoke, truth, the five db labels, then the runs, then summary. One run of each (r1) answers the question; r2 and r3 give
the spread. Disk: WORK, about 30 GB. Do not run two runs on one disk at the same time.
EOT
(cd "$DEST" && sha256sum run_ab.sh config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
