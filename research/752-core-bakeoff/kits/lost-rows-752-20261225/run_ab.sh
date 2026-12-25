#!/usr/bin/env bash
# lost-rows-752: live rows that no search finds, for every candidate of the final kit (README.txt). Nothing here is timed.
#   OUT=build            the lost-rows program and the aging pool; the adapters are the final kit's, read where they are
#   OUT=<candidate>-r1   one candidate of config.env
#   OUT=summary          results/summary/table.md from the runs
# Exit: 0 ran, 2 usage or SHA256SUMS, 3 a program failed, 4 precondition (run it again)
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
# shellcheck source=config.env
. ./config.env
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
R="$HERE/results/$OUT"; mkdir -p "$R" "$LOST_WORK/tmp"
export TMPDIR="$LOST_WORK/tmp"
fail() { echo "LOST-ROWS FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
done_line() { echo "LOST-ROWS PASS $OUT" | tee -a "$R/console.txt"; }

if [ "$OUT" = summary ]; then
    uv run --no-project python -I -B "$HERE/summary.py" "$HERE/results" "$R/table.md" "$CANDIDATES" 2>&1 | tee -a "$R/console.txt" || fail summary
    done_line; exit 0
fi

# the final kit's pins and data, as its own config.env gives them on this host
[ -f "$FINAL/config.env" ] || fail "no final kit at $FINAL" 4
pins="$(cd "$FINAL" && { . ./config.env; for v in DRIVER_SHA ADAPTERS_SHA DISKANN3 WORK POOL_SOURCE QUERIES_SOURCE NEW_START SCORED SCORED_FIRST EFFORT EFFORT_FIRST SEED THREADS; do printf 'F_%s=%q\n' "$v" "${!v}"; done; })" || fail "cannot read the pins of $FINAL/config.env" 4
eval "$pins"
TREE="$F_WORK/driver-$F_DRIVER_SHA"
[ ! -f "$TREE/IMPORTING" ] || fail "the final kit's last build-import did not finish: run its OUT=build-import again" 4
# a build that the final kit imported from another host: its libraries are found as that kit finds them
if [ -f "$TREE/IMPORTED" ]; then
    libs=""; while IFS= read -r d; do [ -z "$d" ] || libs="$libs${libs:+:}$F_WORK/$d"; done < "$TREE/IMPORTED"
    export LD_LIBRARY_PATH="$libs"
fi
BAKEOFF="$TREE/frozen/research/752-core-bakeoff/target/release/bakeoff"
CRATE="$LOST_WORK/src-$LOST_SHA/research/752-core-bakeoff"
BIN="$CRATE/target/release/lost-rows"
POOL="$LOST_WORK/aging-pool-$ROWS-$OPS-s$F_SEED-w$SETTLE-r$F_NEW_START-${F_DRIVER_SHA:0:12}.bin"

if [ "$OUT" = build ]; then
    exec 9> "$LOST_WORK/build.lock"; flock -n 9 || fail "another build is going" 4
    [ -x "$BAKEOFF" ] || fail "the final kit's driver is not built ($BAKEOFF)" 4
    export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
    src="$LOST_WORK/src"
    [ -d "$src/.git" ] || git clone -q "$LOST_REPO" "$src" || fail "cannot clone $LOST_REPO"
    git -C "$src" fetch -q origin || fail "cannot fetch from $LOST_REPO"
    git -C "$src" cat-file -e "$LOST_SHA^{commit}" 2> /dev/null || git -C "$src" fetch -q origin "$LOST_SHA" || fail "commit $LOST_SHA is not there"
    if [ ! -d "$LOST_WORK/src-$LOST_SHA" ]; then
        rm -rf "${LOST_WORK:?}/src-$LOST_SHA.new"; mkdir -p "$LOST_WORK/src-$LOST_SHA.new"
        git -C "$src" archive "$LOST_SHA" research | tar -x -C "$LOST_WORK/src-$LOST_SHA.new" || fail sources
        mv "$LOST_WORK/src-$LOST_SHA.new" "$LOST_WORK/src-$LOST_SHA"
    fi
    (cd "$CRATE" && cargo build --release --locked --bin lost-rows) >> "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail "build of lost-rows"; }
    if [ ! -s "$POOL" ]; then
        "$BAKEOFF" aging-pool --pool "$F_POOL_SOURCE" --out "$POOL.tmp" --n "$ROWS" --ops "$OPS" --seed "$F_SEED" --settle-ops "$SETTLE" \
            --first-row "$F_NEW_START" >> "$R/console.txt" 2>&1 || fail "aging pool"
        mv "$POOL.tmp" "$POOL"
    fi
    sha256sum "$BIN" "$POOL" | tee -a "$R/console.txt"
    done_line; exit 0
fi

[[ "$OUT" == *-r1 ]] || fail "unknown label $OUT" 2
name="${OUT%-r1}"
[[ " $CANDIDATES " == *" $name "* ]] || fail "no candidate $name in config.env" 2
[ -x "$BIN" ] && [ -s "$POOL" ] || fail "run OUT=build first" 4
[ ! -f "$R/RAN" ] || fail "$OUT has a run already" 4
threads="$F_THREADS"; setting="$name"
[[ "$name" != *-t1 ]] || { setting="${name%-t1}"; threads=1; }
commit=""; lib=""; params=""; folder=tiervec
if [[ "$setting" == tiervec-* ]]; then
    lib=tiervec
    IFS=$'\t' read -r commit params <<< "$(awk -F'\t' -v n="${setting#tiervec-}" '$1==n{print $2 "\t" $3}' "$FINAL/versions.tsv")"
    so="$TREE/versions/$commit/research/752-core-bakeoff/adapters/tiervec/target/release/libbk_tiervec.so"
else
    IFS=$'\t' read -r lib params <<< "$(awk -F'\t' -v n="$setting" '$1==n{print $2 "\t" $3}' "$FINAL/settings.tsv")"
    folder="$lib"; [ "$lib" != diskann3 ] || folder="$F_DISKANN3"
    a="$F_WORK/adapters-$F_DRIVER_SHA-$F_ADAPTERS_SHA/src/research/752-core-bakeoff/adapters/$folder"
    case "$folder" in
        qdrant | diskann3 | diskann3-store) so="$a/target/release/libbk_${folder//-/_}.so" ;;
        *) so="$a/build/libbk_$folder.so" ;;
    esac
fi
[[ -n "$lib" && "$params" == \{*\} ]] || fail "$setting is not in the final kit's lists" 4
[ -s "$so" ] || fail "no adapter $so" 4
# the effort: what the final kit's runs of this very candidate chose
# the name that the adapter gives itself in a result line
case "$folder" in qdrant) adapter=qdrant-edge ;; rabitq) adapter=rabitqlib ;; *) adapter="$folder" ;; esac
effort="$(uv run --no-project python -I -B "$HERE/effort.py" "$FINAL/results" "$adapter" "$params" "$threads" "$ROWS" "$commit" "$F_DRIVER_SHA" "$F_ADAPTERS_SHA" 2> "$R/effort.err")" || { cat "$R/effort.err"; fail "no effort for $name: run it in the final kit first" 4; }
read -r effort from <<< "$effort"
{ date -Is; hostname; echo "label $OUT lost $LOST_SHA driver $F_DRIVER_SHA adapters $F_ADAPTERS_SHA"; echo "adapter $(sha256sum < "$so" | cut -c1-16) $so"
  echo "effort $effort from $from"; echo "claim cpu ${HUMEM_HOST_CPU:-none} memory_gb ${HUMEM_HOST_MEMORY_GB:-none}"; } > "$R/env.txt"
: > "$R/result.jsonl"
w="$LOST_WORK/tmp/$OUT"; rm -rf "${w:?}"; mkdir -p "$w"
rc=0
TMPDIR="$w" "$BIN" --adapter "$so" --pool "$POOL" --queries "$F_QUERIES_SOURCE" --n "$ROWS" --ops "$OPS" --settle-ops "$SETTLE" --seed "$F_SEED" --mix aging --metric cos \
    --first-scored-query "$F_SCORED_FIRST" --scored-queries "$F_SCORED" --first-tune-query "$F_EFFORT_FIRST" --tune-queries "$F_EFFORT" --threads "$threads" \
    --effort "$effort" --exhaustive-effort "$EXHAUSTIVE" --confirm "$CONFIRM" --label "$name" --params "$params" --out "$R/result.jsonl" >> "$R/console.txt" 2>&1 || rc=$?
rm -rf "${w:?}"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
echo "exit $rc; memory.peak $(cat "$cg/memory.peak" 2> /dev/null || echo unknown)" >> "$R/env.txt"
[ "$rc" = 0 ] || { tail -n 20 "$R/console.txt"; fail "lost-rows exit $rc"; }
grep -q '"live_rows":[1-9]' "$R/result.jsonl" || fail "no rows were searched"
echo "$effort $from" > "$R/effort.txt"
: > "$R/RAN"
done_line
