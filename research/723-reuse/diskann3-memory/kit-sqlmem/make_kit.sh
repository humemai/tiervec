#!/usr/bin/env bash
# Writes a kit folder for one pushed commit:  bash make_kit.sh <commit, 40 hex> <output dir> [kit name]
set -euo pipefail
SHA="${1:?commit}"; DEST="${2:?output dir}"; NAME="${3:-sqlmem-723-20261224e}"
K="$(cd "$(dirname "$0")" && pwd)"
[[ "$SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "give the full commit" >&2; exit 2; }
[ ! -e "$DEST" ] || { echo "$DEST exists: a change is a new kit" >&2; exit 2; }
mkdir -p "$DEST"
cp "$K/run_ab.sh" "$K/settings.tsv" "$DEST/"
cat > "$DEST/config.env" <<EOT
# Pins of the kit $NAME (humemai/tiervec#723). In SHA256SUMS: a change is a new kit.
KIT_SHA=$SHA
REPO="\${KIT_REPO:-https://github.com/humemai/tiervec.git}"
WORK="\${KIT_WORK:-/bulk/tk/sqlmem-723e-work}"
POOL="\${KIT_POOL:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_base_prefix10M.bin}"
QUERIES="\${KIT_QUERIES:-/bulk/tk/mmdb-data/vectors/wiki-cohere-768/wikipedia_query.bin}"
METRIC=cos
# the effort of every arm: the least of one grid (EFFORTS in src/arms.rs) whose recall@10 on the tuning queries reaches this
TARGET=0.97
# threads of a build, for every arm (tiervec's arms name 3 in src/tv.rs)
BUILD_THREADS=3
SMOKE_N="\${KIT_SMOKE_N:-20000}"
SMOKE_OPS="\${KIT_SMOKE_OPS:-20000}"
EOT
cat > "$DEST/README.txt" <<EOT
$NAME: DiskANN3 (with a change log in SQLite) and tiervec's own SQLite adapter (SqliteIndex) over the same base(id, v) table, from one
commit and one program, on the same stream: the write mix, cosine, 768 dimensions, 200 operations per second, k 10.
Commit $SHA.

Two groups. Only arms of one group are compared.
  8-bit codes with an exact recheck from the host table: dkm, tv-seg-rc, tv-one-rc
  codes only (a sealed row is never read from the host): tv-seg, tv-one

The same for all arms: the stream and its exact answers (made by this kit, label truth-<size>-write), a quota of 4 cores, 3 build threads,
WAL with synchronous NORMAL and wal_autocheckpoint 4000 (kit d: SQLite's default of 1000), the SQLite page cache of settings.tsv for the
searching connection, one grid of efforts and one rule that picks
from it (the least effort with recall@10 of at least 0.97 on the 100 tuning queries; if none, the least within 0.002 of the best).
Unequal: DiskANN3 applies on one background thread, tiervec seals and merges on two; DiskANN3 keeps its index in a snapshot file beside
the database, tiervec inside it; graph shapes differ (DiskANN3: alpha 1.2, up to 41 links; tiervec: alpha 1.0, 32 links in layer 0).
host.json of a run has the cores that other programs used and the share of the time that all tasks waited for a disk.

Arms: dkm = DiskANN3, applied in the background; tv-seg and tv-one = tiervec with its default segments and with one graph; -rc = with the
exact recheck. (Labels have at most 30 characters.)
Labels: build; smoke; truth-100k-write; truth-1m-write; <size>-write-<arm>-r<1..3> (timed); summary. size 100k or 1m.
Queue the rounds in this order, so that no arm always runs first:
  r1: dkm tv-seg tv-one tv-seg-rc tv-one-rc
  r2: tv-one-rc dkm tv-seg-rc tv-seg tv-one
  r3: tv-seg-rc tv-one tv-one-rc dkm tv-seg
EOT
(cd "$DEST" && sha256sum run_ab.sh settings.tsv config.env README.txt > SHA256SUMS && bash -n run_ab.sh)
echo "kit in $DEST"
