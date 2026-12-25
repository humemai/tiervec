#!/usr/bin/env bash
# The pool file of the 10M runs: a new header, the rows of the original 10M file, the extra rows. The original is only read.
#   build.sh OUTPUT   (ORIG ORIG_SHA256 ORIG_ROWS EXTRA_ROWS BOUNDARY_ROWS DATA WRITE_MB_S from config.env)
set -euo pipefail
out=$1 here="$(cd "$(dirname "$0")" && pwd)" row=3072
tail_f="$DATA/rows_$((ORIG_ROWS - BOUNDARY_ROWS))_$((ORIG_ROWS - 1)).f32"
extra_f="$DATA/rows_${ORIG_ROWS}_$((ORIG_ROWS + EXTRA_ROWS - 1)).f32"
(cd "$DATA" && sha256sum --strict -c "${KIT_DATA_SHA256:-$here/data.sha256}") || exit 4
[ "$(stat -c %s "$ORIG")" = $((8 + ORIG_ROWS * row)) ] || { echo "the original has the wrong size"; exit 4; }
[ "$(stat -c %s "$extra_f")" = $((EXTRA_ROWS * row)) ] || { echo "the extra rows have the wrong size"; exit 4; }
# the rows before the boundary, fetched with the extra rows, must equal the last rows of the original
tail -c $((BOUNDARY_ROWS * row)) "$ORIG" | cmp - "$tail_f" || { echo "boundary rows differ"; exit 4; }
rm -f "$out.part"  # left by an attempt that failed
[ "$(df --output=avail -B1 "$(dirname "$out")" | tail -n 1)" -gt $((8 + (ORIG_ROWS + EXTRA_ROWS) * row + (1 << 30))) ] || { echo "not enough disk"; exit 4; }
u32() { local v=$1 i; for i in 0 8 16 24; do printf '%b' "\\x$(printf '%02x' $(((v >> i) & 255)))"; done; }
{ u32 $((ORIG_ROWS + EXTRA_ROWS)); u32 768; tail -c +9 "$ORIG"; cat "$extra_f"; } |
    uv run --no-project python -I "$here/copy.py" "$out.part" "$WRITE_MB_S" "$ORIG" $((ORIG_ROWS * row)) "$ORIG_SHA256"
[ "$(stat -c %s "$out.part")" = $((8 + (ORIG_ROWS + EXTRA_ROWS) * row)) ] || { echo "wrong output size"; exit 1; }
mv "$out.part" "$out"
echo "built $out"
