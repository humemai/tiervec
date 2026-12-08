#!/usr/bin/env bash
# Exact answers for the first 3,000,000 rows of the Cohere Wikipedia base file (humemai/tiervec#338), untimed, mini bulk lane. OUT=run:
#   1. derive_truth.py over the first 300 queries and the first 1,000,000 rows, compared with the published wikipedia-1M answers (validity check:
#      --check exits 3 unless every query has the published id set, and set -e then stops the claim before step 2)
#   2. derive_truth.py over all 5,000 queries and the first 3,000,000 rows: wikipedia-3M-derived (k=100, negated inner product, lowest id on ties)
# Before any derivation the first 1,000,000 and 3,000,000 rows of the base file are checked against pinned sha256 (config.env).
# Result in $OUT/: check1m.txt, derive3m.txt, wikipedia-3M-derived, sha256.txt. Our own derivation, labelled so: not a published file.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS" >&2; exit 2; }
set -a; . ./config.env; set +a
[ "$OUT" = run ] || { echo "unknown claim OUT=$OUT (run)" >&2; exit 2; }
mkdir -p "$OUT" "$(dirname "$DERIVE_WORK")"
# the lock file sits beside the work folder, not in it: the cleanup at the end removes the folder, and a lock inside would vanish with it
LOCK="$DERIVE_WORK.lock"
exec 9>>"$LOCK"
flock -n 9 || { echo "lock held: $(cat "$LOCK")" >&2; exit 2; }
: > "$LOCK"; echo "$(basename "$HERE") $$" > "$LOCK"
mkdir -p "$DERIVE_WORK"
B="$VEC_DIR/$BASE_FILE"; Q="$VEC_DIR/wikipedia_query.bin"
# pin the rows that the derivation reads: nothing else ties the rows above 1,000,000 to the published file. A mismatch stops the claim.
[ "$(head -c 3072000008 "$B" | sha256sum | cut -d' ' -f1)" = "$BASE_1M_SHA256" ] || { echo "the first 1,000,000 rows of $B differ from the manifest prefix" >&2; exit 2; }
[ "$(head -c 9216000008 "$B" | sha256sum | cut -d' ' -f1)" = "$BASE_3M_SHA256" ] || { echo "the first 3,000,000 rows of $B differ from the pinned sha256" >&2; exit 2; }
export OMP_NUM_THREADS=6 OPENBLAS_NUM_THREADS=6
echo "lane ${HUMEM_HOST_LANE:-?} cpus ${HUMEM_HOST_CPUS:-?} allowed $(grep Cpus_allowed_list /proc/self/status | cut -f2)" > "$OUT/lane.txt"
uv run --no-project --python 3.12 --with numpy python -I derive_truth.py "$B" "$Q" "$DERIVE_WORK/check1m.out" --rows 1000000 --queries-limit 300 --check "$VEC_DIR/wikipedia-1M" > "$OUT/check1m.txt" 2>&1
uv run --no-project --python 3.12 --with numpy python -I derive_truth.py "$B" "$Q" "$OUT/wikipedia-3M-derived" --rows "$ROWS" > "$OUT/derive3m.txt" 2>&1
sha256sum "$OUT/wikipedia-3M-derived" > "$OUT/sha256.txt"; stat -c '%s bytes' "$OUT/wikipedia-3M-derived" >> "$OUT/sha256.txt"
rm -rf "$DERIVE_WORK"
echo "claim $OUT finished rc=0"
