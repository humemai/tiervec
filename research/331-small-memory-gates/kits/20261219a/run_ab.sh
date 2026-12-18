#!/usr/bin/env bash
# Small-memory gates of tiervec (humemai/tiervec#331) on the RUST build, kit 20261219a, one claim per label. The Worker starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   build              cargo build --release --locked --example small_gate of src/rust (untimed; no RUSTFLAGS, no target-cpu)
#   check              the data files are in place with the sizes of the manifest (seconds, untimed)
#   smoke              small_gate gate --smoke at 128 dimensions on generated data with the posted bars: plumbing only, never a result (8 s of mixed load, 3 kills, under a minute)
#   smoke-data-<dim>   the same smoke on the published vectors at 768 or 1536 dimensions (reads the real files: plumbing of --data, never a result)
#   s100-<dim>-r<N>    run N (1 to 3) of all eleven gates on 10,000 collections and the published vectors (one contiguous slice of the file for each collection) at dim 768 or 1536,
#                      posted bars: gate 8 runs 3,600 s of mixed load, gate 11 kills 20 child processes over 100 collections
# The cold opens of gate 6 drop the file cache of the gate's directory with posix_fadvise(DONTNEED) (dropcache.py), not a global drop of the page cache: it empties
# the pages of the gate's own files only. Say so with any figure of gate 6. The smoke is on generated data (data=generated); every other claim reads the published vectors (data=<set name> on every result line); a run on generated data that is not a smoke is a rehearsal and exits 3.
# Result: result.txt, gates.tsv, run.log and score.txt in $OUT/. score.py (bars from results/331/bars.properties, nothing typed twice) works every bar out again from the bars
# file and the run's own shape, compares it with the program's rows, and sets the exit code of the claim: 0 all passed, 1 a check failed, 3 something not run or not
# measured, 2 a row that is not what the bars say. No claim of this kit takes a lock beside the others: claims pack (README.txt); a claim refuses to start twice into one work folder.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export RUSTUP_TOOLCHAIN="$GATE_RUSTUP_TOOLCHAIN"; export PATH="$HOME/.cargo/bin:$PATH"
BIN="$GATE_WORK/target/release/examples/small_gate"
mkdir -p "$OUT" "$GATE_WORK"
echo "COMMIT $(cat COMMIT) (the commit of humemai/tiervec that src/ is a git archive of)"
case "$OUT" in
  build)
    # a build with other flags is a different measurement: refuse them (environment, cargo config of the user, of the source tree)
    for v in RUSTFLAGS CARGO_ENCODED_RUSTFLAGS CARGO_BUILD_RUSTFLAGS CARGO_BUILD_TARGET; do [ -z "${!v:-}" ] || { echo "$v is set: the kit builds with no flags" >&2; exit 2; }; done
    # a flag variable of one target triple (CARGO_TARGET_<TRIPLE>_RUSTFLAGS, and the linker and runner of a triple) changes the build as much as RUSTFLAGS
    tv=$(compgen -v | grep -E '^CARGO_TARGET_.*_(RUSTFLAGS|LINKER|RUNNER)$' || true)
    [ -z "$tv" ] || { echo "$tv is set: the kit builds with no flags" >&2; exit 2; }
    # only the paths that exist (grep exits 2 on a missing one, which pipefail would turn into "no match"); a search that fails is a refusal too
    CH="${CARGO_HOME:-$HOME/.cargo}"; cfgs=(); for f in "$HOME/.cargo/config.toml" "$HOME/.cargo/config" "$CH/config.toml" "$CH/config" src/rust/.cargo; do [ -e "$f" ] && cfgs+=("$f"); done
    if [ "${#cfgs[@]}" -gt 0 ]; then
      rc_grep=0; found=$(grep -rIl -E 'rustflags|target-cpu|\[build\]' "${cfgs[@]}") || rc_grep=$?
      [ "$rc_grep" -le 1 ] || { echo "the search of the cargo configs failed (exit $rc_grep): refused" >&2; exit 2; }
      [ -z "$found" ] || { echo "a cargo config sets build flags: refused ($found)" >&2; exit 2; }
    fi
    (cd src/rust && CARGO_TARGET_DIR="$GATE_WORK/target" cargo build --release --locked --example small_gate) > "$OUT/cargo.log" 2>&1
    { (cd src/rust && cargo --version && rustc --version); echo "commit $(cat COMMIT)"; sha256sum "$BIN"; } > "$OUT/versions.txt"
    (cd src/rust && rustc --version) | grep -q "rustc $GATE_RUSTUP_TOOLCHAIN" || { echo "rustc is not $GATE_RUSTUP_TOOLCHAIN" >&2; exit 2; }
    exit 0 ;;
  check)
    uv run --no-project python -I ./check_data.py "$GATE_DATA" "$OUT/check.json"
    exit $? ;;
esac
[ -x "$BIN" ] || { echo "run the claim build first" >&2; exit 2; }
# every open collection holds one descriptor (its lock file): the program raises the soft limit to the hard one, so the hard one must allow 10,000 and more
[ "$(ulimit -Hn)" = unlimited ] || [ "$(ulimit -Hn)" -ge 65536 ] || { echo "the hard limit of open files is $(ulimit -Hn): at least 65536 is needed for 10,000 open collections" >&2; exit 2; }
WORK="$GATE_WORK/$OUT"
exec 9>>"$GATE_WORK/$OUT.lock"
flock -n 9 || { echo "the claim $OUT is running already (lock $GATE_WORK/$OUT.lock)" >&2; exit 2; }
# a claim is not run twice into one directory: the files of an earlier one are kept beside it, never reused
if [ -e "$WORK" ]; then mv "$WORK" "$WORK.prev-$(date -u +%Y%m%dT%H%M%SZ)"; fi
mkdir -p "$WORK"
# sh -c runs this: quote both paths so a space in either stays one argument
DROP="sync; uv run --no-project python -I $(printf %q "$HERE/dropcache.py") $(printf %q "$WORK/run")"
# results of an earlier run of this claim must not pass for this one
rm -f "$OUT/result.txt" "$OUT/gates.tsv" "$OUT/run.log" "$OUT/score.txt"
rc=0
# the published vectors and the queries of the same set, by dimension (the files of the #321 gates)
data_args() {
  if [ "$1" = 768 ]; then DATA_ARGS=(--data "$GATE_DATA/wiki-cohere-768/wikipedia_base_prefix10M.bin" --queries "$GATE_DATA/wiki-cohere-768/wikipedia_query.bin")
  else DATA_ARGS=(--data "$GATE_DATA/caselaw-1536/caselaw_base_embeddings.bin" --queries "$GATE_DATA/caselaw-1536/caselaw_query_embeddings.bin"); fi
}
if [ "$OUT" = smoke ]; then
  "$BIN" gate --smoke --dim 128 --dir "$WORK/run" --repo . --bars results/331/bars.properties \
    --threads "$GATE_THREADS" --memory-budget-gb "$GATE_BUDGET_GB" --drop-cache "$DROP" --host-label ex63 > "$OUT/run.log" 2>&1 || rc=$?
elif [[ "$OUT" =~ ^smoke-data-(768|1536)$ ]]; then
  DIM="${BASH_REMATCH[1]}"; data_args "$DIM"
  "$BIN" gate --smoke --dim "$DIM" "${DATA_ARGS[@]}" --dir "$WORK/run" --repo . --bars results/331/bars.properties \
    --threads "$GATE_THREADS" --memory-budget-gb "$GATE_BUDGET_GB" --drop-cache "$DROP" --host-label ex63 > "$OUT/run.log" 2>&1 || rc=$?
else
  [[ "$OUT" =~ ^s100-(768|1536)-r([1-3])$ ]] || { echo "unknown claim OUT=$OUT" >&2; exit 2; }
  DIM="${BASH_REMATCH[1]}"; data_args "$DIM"
  "$BIN" gate --dim "$DIM" --scale 100 "${DATA_ARGS[@]}" --dir "$WORK/run" --repo . --bars results/331/bars.properties \
    --threads "$GATE_THREADS" --memory-budget-gb "$GATE_BUDGET_GB" --mixed-seconds 3600 --kills 20 --crash-collections 100 \
    --drop-cache "$DROP" --host-label ex63 > "$OUT/run.log" 2>&1 || rc=$?
fi
if ! cp "$WORK/run/result.txt" "$WORK/run/gates.tsv" "$OUT/"; then
  echo "could not copy the result files to $OUT: the work folder $WORK stays" >&2
  exit 4
fi
src=0; uv run --no-project python -I ./score.py results/331/bars.properties "$OUT" > "$OUT/score.txt" || src=$?
cat "$OUT/score.txt"
echo "program rc=$rc, score rc=$src"
# the program and the scoring must agree; a disagreement is a fault of the harness, not a verdict
[ "$rc" -eq "$src" ] || { echo "the program exits $rc and score.py $src: the work folder $WORK stays" >&2; exit 5; }
if [ "$rc" -eq 0 ]; then rm -rf "$WORK"; fi  # the files of a failed run stay for its reading
echo "claim $OUT finished rc=$rc"
exit "$rc"
