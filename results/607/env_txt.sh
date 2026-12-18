#!/usr/bin/env bash
# env_txt.sh OUT NPROC ROUNDS QUERIES EF SEED: writes OUT/env.txt of a claim once. A resumed claim keeps the first file (its retained cells ran under it)
# and is refused (exit 2) when the core count of the new allocation differs from the one recorded.
set -euo pipefail
OUT="$1"; NPROC="$2"
F="$OUT/env.txt"
if [ -s "$F" ]; then
  OLD="$(sed -n 's/^nproc=//p' "$F")"
  [ "$OLD" = "$NPROC" ] || { echo "resume refused: $F records nproc=$OLD, this allocation has nproc=$NPROC (delete $OUT or resume with the same claim size)" >&2; exit 2; }
  echo "env.txt kept from the first attempt of this claim"
  exit 0
fi
{ echo "host=$(hostname)"; echo "date=$(date -u +%FT%TZ)"; echo "nproc=$NPROC"; free -b | sed -n 2p; echo "rounds=$3 queries=$4 ef=$5 seed=$6"; } > "$F"
