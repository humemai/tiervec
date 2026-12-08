#!/usr/bin/env bash
# Timed Rust pilot of tiervec (humemai/tiervec#71): the Rust read path against the Java native image, rules in research/71-rust-pilot/PLAN.md.
# The Worker starts it as `bash ./run_ab.sh` with OUT=<claim> on the laptop `bulk` lane (cores 12-15, pinned by the unit; PLAN.md rule 1):
#   smoke   chain.sh smoke: the whole chain on small generated cells, 2 counted rounds. Tests the plumbing, reports no figure.
#   timed   chain.sh timed: build the arms, write the four cells, check the same work, time in rounds, compute the verdicts (PLAN.md rules 2 to 8).
# The sources are cloned at PILOT_COMMIT into the private work folder, so the arms are built from that commit alone. Result: $OUT/attempt-<UTC time>/ (run files and
# verdicts of pilot71.py, build.tsv, kit-env.txt). Exit 0 when the chain finished; any other exit stops the job and its files stay.
# Lock: flock on $PILOT_WORK/.kit.lock, which names "<kit name> <pid>"; a second start of this kit is refused while the first runs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
# the arms are N, R, Z and J only (PLAN.md): an Oracle GraalVM from the caller's environment would add arm O to build.sh and to the rounds
unset ORACLE_GRAALVM_HOME
[ "$OUT" = smoke ] || [ "$OUT" = timed ] || { echo "unknown claim OUT=$OUT (smoke or timed)" >&2; exit 2; }
KIT="$(basename "$HERE")"
mkdir -p "$PILOT_WORK"
exec 9>>"$PILOT_WORK/.kit.lock"
if ! flock -n 9; then
  read -r held_name held_pid < "$PILOT_WORK/.kit.lock" || true
  echo "the lock $PILOT_WORK/.kit.lock is held by ${held_name:-?} (pid ${held_pid:-?}): not starting a second claim of this kit" >&2
  exit 2
fi
: > "$PILOT_WORK/.kit.lock"; echo "$KIT $$" > "$PILOT_WORK/.kit.lock"
# every attempt writes into its own folder $OUT/attempt-<UTC time> (made under the lock, never reused): a rerun (PLAN.md rule 6) keeps the first attempt
mkdir -p "$HERE/$OUT"
RES="$(mktemp -d "$HERE/$OUT/attempt-$(date -u +%Y%m%dT%H%M%SZ)-XXXX")"  # unique even for two starts in one second
# the pinned GraalVM tarball must be there and match the sha256 of the release (graal-25.6.5.1), and the extracted folder must hold native-image
[ -f "$GRAALVM_TARBALL" ] || { echo "the GraalVM tarball $GRAALVM_TARBALL is missing" >&2; exit 2; }
[ "$(sha256sum "$GRAALVM_TARBALL" | cut -d' ' -f1)" = "$GRAALVM_SHA256" ] || { echo "the GraalVM tarball differs from the pinned sha256" >&2; exit 2; }
[ -x "$GRAALVM_HOME/bin/native-image" ] || { echo "GRAALVM_HOME has no native-image: $GRAALVM_HOME" >&2; exit 2; }
# one work folder per start, never reused: a failed run keeps its folder and the next start makes another
WORK="$(mktemp -d "$PILOT_WORK/$OUT.$(date -u +%Y%m%dT%H%M%SZ).XXXX")"
git clone --quiet --no-checkout "$PILOT_REPO" "$WORK/src"
git -C "$WORK/src" checkout --quiet --detach "$PILOT_COMMIT"
[ "$(git -C "$WORK/src" rev-parse HEAD)" = "$PILOT_COMMIT" ]
{
  echo "kit $KIT claim $OUT commit $PILOT_COMMIT"
  echo "lane ${HUMEM_HOST_LANE:-?} cpus ${HUMEM_HOST_CPUS:-?} allowed $(grep Cpus_allowed_list /proc/self/status | cut -f2)"
  echo "started $(date -u +%Y-%m-%dT%H:%M:%SZ)"
  echo "graalvm tarball sha256 $GRAALVM_SHA256 (checked)"
  [ "$OUT" != timed ] || sha256sum "$SIFT_DIR"/vectors.f32 "$SIFT_DIR"/queries.f32 "$SIFT_DIR"/truth.i32 "$DBPEDIA_DIR"/vectors.f32 "$DBPEDIA_DIR"/queries.f32 "$DBPEDIA_DIR"/truth.i32
} > "$RES/kit-env.txt"
CHAIN="$WORK/src/research/71-rust-pilot/harness/chain.sh"
rc=0
if [ "$OUT" = smoke ]; then
  "$CHAIN" smoke "$WORK/w" > "$RES/run.log" 2>&1 || rc=$?
else
  "$CHAIN" timed "$WORK/w" "$SIFT_DIR" "$DBPEDIA_DIR" "$RES/run" > "$RES/run.log" 2>&1 || rc=$?
fi
cp "$WORK/w/build/build.tsv" "$RES/" 2>/dev/null || true
if [ "$OUT" = smoke ] && [ -d "$WORK/w/run" ] && ! cp -r "$WORK/w/run" "$RES/run"; then
  echo "could not copy the smoke run files to $RES: the work folder $WORK stays" >&2
  [ "$rc" -ne 0 ] || rc=4
fi
# PLAN.md rule 5: a timed run whose verdict file says INVALID stops the job and its files stay, though pilot71.py exits 0
if [ "$rc" -eq 0 ] && [ "$OUT" = timed ] && { [ ! -f "$RES/run/verdict.tsv" ] || grep -q 'INVALID' "$RES/run/verdict.tsv"; }; then
  echo "the timed verdict file is missing or has an INVALID row: stopping, the work folder $WORK stays" >&2
  rc=5
fi
if [ "$rc" -eq 0 ]; then rm -rf "$WORK"; else echo "failed rc=$rc: the work folder $WORK stays" >&2; fi
echo "claim $OUT finished rc=$rc"
exit "$rc"
