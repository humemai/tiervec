#!/usr/bin/env bash
# Who holds SQLite's write lock while a host write waits (humemai/tiervec#723): one load of tiervec's own adapter (segments, 8-bit codes,
# exact recheck from the host table), then the write stream at 200 operations per second with the maintenance on two threads, and every
# write transaction recorded with its file reads, writes, and syncs. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build     clone at the pin and build the program (untimed)
#   stall1m   load, stream, and the tables (timed, a quota of 4 cores)
# Results: results/$OUT/{load,writes}.jsonl, table.md, console.txt, env.txt, host.json.
# The script removes nothing: the two databases stay under $WORK/run/stall1m (about 10 GB) until they are deleted by hand.
# Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program or the table failed, 4 precondition, 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
[[ "$KIT_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "KIT_SHA is not a commit: make the kit with make_stall_kit.sh" >&2; exit 2; }
[[ "$OUT" =~ ^(build|stall1m)$ ]] || { echo "unknown OUT $OUT" >&2; exit 2; }
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
{ date -Is; hostname; echo "label $OUT sha $KIT_SHA cpus $allowed"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; df -h "$WORK" | tail -n 1; } >> "$R/env.txt"
SRC="$WORK/tiervec"; C="$SRC/research/723-reuse/host-needs"; BIN="$C/target/release/host-needs"
fail() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
if [ "$OUT" = build ]; then
    [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
    git -C "$SRC" fetch -q origin
    git -C "$SRC" cat-file -e "$KIT_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$KIT_SHA"
    git -C "$SRC" checkout -q --detach "$KIT_SHA"
    [ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || fail "edited files in $SRC: the build would not be the pin" 4
    # from the crate's folder: its rust-toolchain.toml names the compiler
    (cd "$C" && CARGO_TARGET_DIR="$C/target" cargo build --release --locked) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    echo "$KIT_SHA" > "$WORK/BUILT"; echo "FINAL PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$KIT_SHA" ] || fail "not built at $KIT_SHA: run OUT=build" 4
[ -s "$POOL" ] && [ -s "$QUERIES" ] || fail "pool or queries missing: $POOL $QUERIES" 4
if [ "${KIT_UNTIMED:-}" != 1 ]; then
    [ "${HUMEM_HOST_CPU:-}" = 4 ] || fail "a quota of ${HUMEM_HOST_CPU:-no} cores, the run takes 4" 5
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || fail "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
fi
# the program empties these two folders of its own database files before it writes them
W="$WORK/run/$OUT"; mkdir -p "$W"
: > "$R/load.jsonl"; : > "$R/writes.jsonl"
data=(--pool "$POOL" --queries "$QUERIES")
# busy CPU time of the host, CPU time of this job's own control group, microseconds in which every task that ran waited for a disk
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
snap() {
    local own; own="$(awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat" 2> /dev/null || true)"
    echo "$(date +%s.%N) $(awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat) ${own:-0} $(sed -n 's/^full.*total=//p' /proc/pressure/io)"
}
"$BIN" load --arm tv-segments-recheck --n "$ROWS" --dir "$W/fresh" "${data[@]}" --out "$R/load.jsonl" >> "$R/console.txt" 2>&1 || fail load
before="$(snap)"
"$BIN" writes --from "$W/fresh" --dir "$W/work" --ops "$OPS" --rate 200 "${data[@]}" --out "$R/writes.jsonl" >> "$R/console.txt" 2>&1 || fail writes
awk -v a="$before" -v b="$(snap)" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t
    printf "{\"seconds\":%.0f,\"other_cores\":%.2f,\"disk_stall\":%.4f}\n", t, o<0?0:o, (y[4]-x[4])/1e6/t}' > "$R/host.json"
du -sh "$W" >> "$R/console.txt"
uv run --no-project python -I "$C/kit/summarize_stall.py" "$R" > "$R/table.md" || { cat "$R/table.md"; fail table; }
cat "$R/table.md"
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
