#!/usr/bin/env bash
# Rebuild of the vector manifest's Wikipedia 3 million answers on a second host (humemai/tiervec#338), untimed. Nothing is downloaded: the claims
# read the files that the host already holds (numpy comes from the package index if uv has no copy). OUT:
#   small   size, sha256, host md5 and header of every published file of manifest.json (the 1,000,000-row subset) with vectors.py verify
#   derive  1. the first 1,000,000 rows of the base file have the sha256 of the manifest's prefix file
#           2. derive_truth.py over 300 queries and those rows against the published wikipedia-1M answers (exit 3 stops the claim)
#           3. derive_truth.py over all queries and the first 3,000,000 rows, then vectors.py verify of the file and of the source rows against
#              the `derived` entry of manifest.json: any hash that differs fails the claim (the file stays in $OUT/ for a look)
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS" >&2; exit 2; }
set -a; . ./config.env; set +a
case "$OUT" in small|derive) ;; *) echo "unknown claim OUT=$OUT (small, derive)" >&2; exit 2 ;; esac
mkdir -p "$OUT" "$REBUILD_WORK"
exec 9>>"$REBUILD_WORK/$OUT.lock"
flock -n 9 || { echo "the claim $OUT is running already" >&2; exit 2; }
PY=(uv run --no-project --python 3.12)
if [ "$OUT" = small ]; then
  rc=0; "${PY[@]}" python -I vectors.py verify "$VEC_DIR" > "$OUT/verify.txt" 2>&1 || rc=$?
  cat "$OUT/verify.txt"
  echo "claim $OUT finished rc=$rc"
  exit "$rc"
fi
B="$VEC_DIR/$BASE_FILE"; Q="$VEC_DIR/wiki-cohere-768/wikipedia_query.bin"; NAME=wiki-cohere-768/wikipedia-3M-derived
[ -f "$B" ] && [ -f "$Q" ] || { echo "missing $B or $Q: this kit downloads nothing" >&2; exit 2; }
# the pin of the manifest's 1,000,000-row prefix file
read -r ONE_BYTES ONE_SHA < <("${PY[@]}" python -I -c 'import json
e = next(e for e in json.load(open("manifest.json"))["entries"] if e["file"] == "wiki-cohere-768/wikipedia_base_prefix1M.bin")
print(e["bytes"], e["sha256"])')
[ "$(head -c "$ONE_BYTES" "$B" | sha256sum | cut -d' ' -f1)" = "$ONE_SHA" ] || { echo "the first rows of $B differ from the manifest's 1M prefix" >&2; exit 2; }
export OMP_NUM_THREADS="$THREADS" OPENBLAS_NUM_THREADS="$THREADS"
RUN=("${PY[@]}" --with "numpy==$NUMPY" python -I derive_truth.py "$B" "$Q")
rm -f "$OUT/check1m.txt" "$OUT/derive3m.txt" "$OUT/verify.txt" "$OUT/wikipedia-3M-derived"
TREE="$REBUILD_WORK/tree"; rm -rf "$TREE"; mkdir -p "$TREE/wiki-cohere-768"
"${RUN[@]}" "$TREE/check1m.out" --rows "$CHECK_ROWS" --queries-limit 300 --check "$VEC_DIR/wiki-cohere-768/wikipedia-1M" > "$OUT/check1m.txt" 2>&1 \
  || { rc=$?; cat "$OUT/check1m.txt"; exit "$rc"; }
"${RUN[@]}" "$TREE/$NAME" --rows "$ROWS" > "$OUT/derive3m.txt" 2>&1 || { rc=$?; cat "$OUT/derive3m.txt"; exit "$rc"; }
cp "$TREE/$NAME" "$OUT/wikipedia-3M-derived"
rc=0; "${PY[@]}" python -I vectors.py verify "$TREE" "$NAME" --source "$B" > "$OUT/verify.txt" 2>&1 || rc=$?
cat "$OUT/check1m.txt" "$OUT/derive3m.txt" "$OUT/verify.txt"
rm -rf "$TREE"
echo "claim $OUT finished rc=$rc"
exit "$rc"
