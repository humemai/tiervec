#!/usr/bin/env bash
# Writes a kit folder for one pushed commit:  bash make_kit.sh <commit, 40 hex> <output dir> [kit name] [dkm|tv]
# With `dkm` the kit runs the arm dkm alone, to replace that column of the kit sqlmem-723-20261224v: give the sha256 of that kit's truth
# file in TRUTH_SHA256.
# With `tv` it runs tiervec's arm alone (the adapter with shared chunks), and its summary is one table over kit v, kit w, and itself.
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:-sqlmem-723-20261224v}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
VARIANT="${4:-}"
[[ -z "$VARIANT" || "$VARIANT" = dkm || "$VARIANT" = tv ]] || { echo "the variants are dkm and tv" >&2; exit 2; }
[[ -z "$VARIANT" || "${TRUTH_SHA256:-}" =~ ^[0-9a-f]{64}$ ]] || { echo "give TRUTH_SHA256" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/run_ab.sh" "$K/settings.tsv" "$DEST/"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
KIT_SHA=$SHA
REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
# one work folder per disk: two runs at a time, never on one disk
WORK_BULK="\${KIT_WORK_BULK:-/bulk/tk/sqlmem-723v-work}"
WORK_HOME="\${KIT_WORK_HOME:-/home/tk/sqlmem-723v-work}"
# the rows of the pool that each disk gets: 1,000,000 to load and the fresh vectors of 600,000 operations
POOL_ROWS="\${KIT_POOL_ROWS:-1500000}"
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
$NAME: the comparison inside SQLite at 1,000,000 vectors (humemai/tiervec#723): DiskANN3 with a change log in SQLite, tiervec's own SQLite
adapter, and SQLite's vec1 (the file that HumemDB ships, compiled against SQLite 3.55.0), from one commit and one program, on the same
stream: the write mix, cosine, 768 dimensions, 200 operations per second, k 10, 600,000 operations, seed 1.
Commit $SHA.

Arms
  dkm        DiskANN3, applied in the background; 8-bit codes, exact recheck from the host table
  tv-seg-rc  tiervec, default segments, 8-bit codes, exact recheck from the host table
  vec1-ivf   an index that a user can train by hand, not HumemDB's default: sqrt(N) buckets, 64-byte OPQ codes, 200 candidates reranked
             with vec1_cos_distance, trained after the load on 100 rows per bucket; the effort is nprobe
  vec1-flat  what HumemDB's users get today: exact search, no training (rebuild with index "flat")

The same for all arms, as in the kit sqlmem-723-20261224e: the stream and its exact answers (label truth-1m), a quota of 4 cores, WAL with
synchronous NORMAL and wal_autocheckpoint 4000, a page cache of 256 MiB for the searching connection, one grid of efforts and one rule that
picks from it (the least effort with recall@10 of at least 0.97 on the 100 tuning queries; if none, the least within 0.002 of the best).
Unequal: vec1 stores the vectors once, in its own table (no base table); DiskANN3 applies on one background thread, tiervec seals and merges
on two, vec1 has no background work and is not retrained during the stream; a vec1 query uses one thread. 3 threads build and train.
A run of vec1-ivf retrains after the stream and the open time (retrain.json). A run that is more than 30 s behind its schedule stops
("aborted, too far behind" in the table) and keeps its figures up to there; that is expected of vec1-flat.

Disks: the label names the disk, bulk (/bulk/tk/sqlmem-723v-work) or home (/home/tk/sqlmem-723v-work). Each has its own program, pool
(the first 1,500,000 rows), queries, truth, temporary files, and databases. Results and console output of both lanes go to this folder. A
run removes its own run folder (work folder/run/<label>) when its figures are taken. disk.json of a run names its disk.

Labels: build; smoke; truth-1m; 1m-<arm>-r<1..3>-<bulk|home> (timed); summary.
Order: build, smoke, truth-1m, then pairs, one run in each lane at a time. Each arm meets each other arm once, and each runs on both disks.
  pair  bulk lane                 home lane
  1     1m-dkm-r1-bulk            1m-tv-seg-rc-r1-home
  2     1m-vec1-ivf-r1-bulk       1m-vec1-flat-r1-home
  3     1m-dkm-r2-bulk            1m-vec1-ivf-r2-home
  4     1m-vec1-flat-r2-bulk      1m-tv-seg-rc-r2-home
  5     1m-vec1-flat-r3-bulk      1m-dkm-r3-home
  6     1m-tv-seg-rc-r3-bulk      1m-vec1-ivf-r3-home
Start a pair when both runs of the pair before it are done. If the lanes run freely instead, the neighbours drift: env.txt of each run has
its start time. host.json counts the other lane's run in "cores that other programs used", and the disk stall is that of the whole host.
One table beside kit e: kit-sqlmem/summarize.py with the run folders of both kits.
EOT
if [ "$VARIANT" = dkm ]; then
    sed -i 's/sqlmem-723v-work/sqlmem-723w-work/g' "$DEST/config.env"
    cat >> "$DEST/config.env" <<EOT
ARMS_LIST=dkm
LABELS="1m-dkm-r1-bulk 1m-dkm-r2-bulk 1m-dkm-r3-home"
REUSE_BULK="\${KIT_REUSE_BULK:-/bulk/tk/sqlmem-723v-work}"
REUSE_HOME="\${KIT_REUSE_HOME:-/home/tk/sqlmem-723v-work}"
TRUTH_SHA256=$TRUTH_SHA256
EARLIER=../sqlmem-723-20261224v
EOT
    cat > "$DEST/README.txt" <<EOT
$NAME: the arm dkm of the kit sqlmem-723-20261224v again, with the improved DiskANN3 layer (humemai/tiervec#723).
Commit $SHA. Kit v is at 17c3fba6b7ee928747060493e31e106cd7a66697.

The same harness, stream, seed, rate, recall target, limits, SQLite settings, 4 cores and two disks as kit v (its README). For the arm
dkm the program differs from kit v's in the layer (src/lib.rs, src/graph.rs, src/snapshot.rs) and in the lines of src/arms.rs that
read its new setting DKM_SAVE_ON_CLOSE and write its new counters full_scans and reloads. Its other changes are subcommands (filtered
search, replaycheck) and the vec1 arm, which a run of dkm does not execute.

Open times: the layer now saves at a clean close. The stream of a run ends with that save off (DKM_SAVE_ON_CLOSE=0), and the first
open (open.json) replays the unsaved changes, as after a crash: that is what kit v's runs measured. Then one open with the save on,
and one more open after that clean close (open-clean.json). The table has both.

Labels: build; smoke; truth-1m; 1m-dkm-r1-bulk; 1m-dkm-r2-bulk; 1m-dkm-r3-home; summary. Work folders: sqlmem-723w-work on each disk.
Data copies and truth files of kit v are linked, not written again, after their checksums match (the pool against the first rows of the
source pool, the queries byte for byte, the truth against TRUTH_SHA256 of config.env). So run build and truth-1m after those of kit v,
and not beside a timed run: both read several GB. summary puts these runs beside kit v's tv-seg-rc, vec1-ivf and vec1-flat, leaving
kit v's dkm out.
EOT
fi
if [ "$VARIANT" = tv ]; then
    sed -i 's/sqlmem-723v-work/sqlmem-723x-work/g' "$DEST/config.env"
    cat >> "$DEST/config.env" <<EOT
ARMS_LIST=tv-seg-rc
LABELS="1m-tv-seg-rc-r1-bulk 1m-tv-seg-rc-r2-home 1m-tv-seg-rc-r3-bulk 1m-tv-seg-rc-r3-home"
REUSE_BULK="\${KIT_REUSE_BULK:-/bulk/tk/sqlmem-723v-work}"
REUSE_HOME="\${KIT_REUSE_HOME:-/home/tk/sqlmem-723v-work}"
TRUTH_SHA256=$TRUTH_SHA256
EARLIER=../sqlmem-723-20261224v
DKM_KIT=../sqlmem-723-20261224w
EOT
    cat > "$DEST/README.txt" <<EOT
$NAME: the arm tv-seg-rc of the kit sqlmem-723-20261224v again, with tiervec's SQLite adapter that writes fewer bytes: it keeps the
SQ8 codes in chunks of their own (tables _tv_chunk and _tv_ref), so that a merge that keeps the graph writes only the chunks that
changed (humemai/tiervec#723). Commit $SHA. Kit v is at 17c3fba6b7ee928747060493e31e106cd7a66697.

The same harness, stream, seed, rate, recall target, limits, SQLite settings, 4 cores and two disks as kit v (its README). For the arm
tv-seg-rc the program differs from kit v's in rust/ (the adapter). Outside it: the image bytes that opentime writes to open.json now
count the chunks too (src/tv.rs; not a figure of the table: disk in total is the size of the database file, which holds every table),
and the layer of the arm dkm, its subcommands, and the vec1 arm have changed, which a run of tv-seg-rc does not execute.

Labels: build; smoke; truth-1m; 1m-tv-seg-rc-r1-bulk; 1m-tv-seg-rc-r2-home; 1m-tv-seg-rc-r3-bulk or -home (one of the two); summary.
Work folders: sqlmem-723x-work on each disk. Data copies and truth files of kit v are linked, not written again, after their checksums
match. So run build and truth-1m after those of kit v, and not beside a timed run: both read several GB.
summary: one table of these runs, the dkm runs of kit w, the vec1 runs of kit v, and kit v's run 1m-tv-seg-rc-r1-home as the column
"tiervec before the change". Each cell of several runs is the median and then every run. A run that is not finished is left out and
named under the table.
EOT
fi
(cd "$DEST" && sha256sum run_ab.sh settings.tsv config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
