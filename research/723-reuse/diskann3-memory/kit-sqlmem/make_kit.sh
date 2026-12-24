#!/usr/bin/env bash
# Writes a kit folder for one pushed commit:  bash make_kit.sh <commit, 40 hex> <output dir> [kit name]
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:-sqlmem-723-20261224v}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/run_ab.sh" "$K/settings.tsv" "$DEST/"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
KIT_SHA=$SHA
REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
WORK="\${KIT_WORK:-/bulk/tk/sqlmem-723v-work}"
POOL="\${KIT_POOL:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_base_prefix10M.bin}"
QUERIES="\${KIT_QUERIES:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_query.bin}"
METRIC=cos
# the effort of every arm: the least of one grid (EFFORTS in src/arms.rs) whose recall@10 on the tuning queries reaches this
TARGET=0.97
# threads of training and of a rebuild (named in src/vec1.rs)
BUILD_THREADS=3
SMOKE_N="\${KIT_SMOKE_N:-20000}"
SMOKE_OPS="\${KIT_SMOKE_OPS:-20000}"
EOT
cat > "$DEST/README.txt" <<EOT
$NAME: SQLite's own vector extension vec1 (the file that HumemDB ships, compiled against SQLite 3.55.0) on the stream of the kit
sqlmem-723-20261224e (DiskANN3 and tiervec): the write mix, cosine, 768 dimensions, 200 operations per second, k 10.
Commit $SHA.

Arms
  vec1-flat  what HumemDB's users get today: exact search, no training (rebuild with index "flat")
  vec1-ivf   an index that a user can train by hand, not HumemDB's default: sqrt(N) buckets, 64-byte OPQ codes, 200 candidates reranked
             with vec1_cos_distance, trained after the load on 100 rows per bucket; the effort is nprobe

As in kit e: the stream and its exact answers (made by this kit, label truth-<size>-write), a quota of 4 cores, WAL with synchronous NORMAL
and wal_autocheckpoint 4000, the SQLite page cache of settings.tsv, the grid of efforts (cut at the number of buckets) and the rule that
picks from it (the least effort with recall@10 of at least 0.97 on the 100 tuning queries; if none, the least within 0.002 of the best).
Unequal: vec1 stores the vectors once, in its own table (no base table); 3 threads train and rebuild, a query uses one; vec1 has no
background work and is not retrained during the stream. A run of vec1-ivf retrains after the stream and the open time (retrain.json).
A run that is more than 30 s behind its schedule stops ("aborted, too far behind" in the table) and keeps its figures up to there.
That is expected of vec1-flat at 1m.

Labels: build; smoke; truth-100k-write; truth-1m-write; <size>-write-<arm>-r<1..3> (timed); summary. size 100k or 1m.
Queue the rounds in this order: r1: vec1-flat vec1-ivf   r2: vec1-ivf vec1-flat   r3: vec1-flat vec1-ivf
One table beside kit e: kit-sqlmem/summarize.py with the run folders results/*-write-*-r[123] of both kits.
EOT
(cd "$DEST" && sha256sum run_ab.sh settings.tsv config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
