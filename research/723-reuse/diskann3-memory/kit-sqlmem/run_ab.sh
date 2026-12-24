#!/usr/bin/env bash
# The comparison inside SQLite of humemai/tiervec#723 at 1,000,000 vectors: DiskANN3 (arm dkm), tiervec's own SQLite adapter (tv-seg-rc,
# src/tv.rs) and SQLite's vec1 (vec1-ivf, vec1-flat, src/vec1.rs), from one commit and one program, on one stream. Two runs go at the same
# time, one per disk: the label names the disk. The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
#   build                  clone at the pin, build the program, and put on each disk the program, the queries and the first rows of the
#                          pool (untimed)
#   smoke                  the write mix at 20,000 rows for the four arms: every operation done, no deleted row returned, new rows found,
#                          rows scored at every checkpoint, for tiervec at least one seal and one merge, the open time after a close, the
#                          retrain of vec1-ivf (untimed)
#   truth-1m               the exact answers of the stream, one copy on each disk (untimed)
#   1m-<arm>-r<i>-<disk>   one run: load, choice of the effort, the stream at 200 operations per second, then the open time of the database
#                          it leaves, and for vec1-ivf a retrain; with a quota of 4 cores (timed). arm dkm tv-seg-rc vec1-ivf vec1-flat,
#                          i 1 2 3, disk bulk home. The databases of the run are removed when its figures are taken.
#   summary                one table of every run of this kit
# Results: results/$OUT/{result.jsonl, open.json, open-clean.json (dkm), retrain.json (vec1-ivf), disk.json, host.json, console.txt, env.txt}. host.json: what else
# used the host during a timed run (the run of the other lane included).
# Exit: 0 ran (the table says whether the limits are met), 2 usage or SHA256SUMS, 3 the program failed, 4 precondition, 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
[[ "$KIT_SHA" =~ ^[0-9a-f]{40}$ ]] || { echo "KIT_SHA is not a commit: make the kit with make_kit.sh" >&2; exit 2; }
# config.env may narrow a kit: ARMS_LIST (its arms), LABELS (its timed runs), REUSE_BULK and REUSE_HOME (work folders of an earlier kit
# whose data copies and truth files are linked after a checksum, not written again), TRUTH_SHA256, EARLIER (that kit's folder),
# DKM_KIT (see summary)
read -ra ARMS <<< "${ARMS_LIST:-dkm tv-seg-rc vec1-ivf vec1-flat}"
RUN='^1m-(dkm|tv-seg-rc|vec1-ivf|vec1-flat)-r([123])-(bulk|home)$'
[[ "$OUT" =~ ^(build|smoke|summary|truth-1m)$ || "$OUT" =~ $RUN ]] || { echo "unknown OUT $OUT" >&2; exit 2; }
if [[ "$OUT" =~ $RUN ]] && [ -n "${LABELS:-}" ] && [[ " $LABELS " != *" $OUT "* ]]; then echo "not a run of this kit: $OUT" >&2; exit 2; fi
DISK=bulk
[[ "$OUT" =~ $RUN ]] && DISK="${BASH_REMATCH[3]}"
work_of() { case "$1" in bulk) echo "$WORK_BULK" ;; home) echo "$WORK_HOME" ;; esac; }
WORK="$(work_of "$DISK")"
R="$HERE/results/$OUT"; mkdir -p "$R" "$WORK/tmp"
export TMPDIR="$WORK/tmp" CARGO_BUILD_JOBS=4
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
{ date -Is; hostname; echo "label $OUT sha $KIT_SHA cpus $allowed disk $DISK work $WORK"; cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; df -h "$WORK"; } >> "$R/env.txt"
SRC="$WORK_BULK/tiervec"; C="$SRC/research/723-reuse/diskann3-memory"
BIN="$WORK/bin/diskann3-memory-proto"; DATA_POOL="$WORK/data/pool.bin"; DATA_QUERIES="$WORK/data/queries.bin"
fail() { echo "FINAL FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-3}"; }
le32() { local v="$1" i; for i in 0 1 2 3; do printf '%b' "\\x$(printf '%02x' $(((v >> (8 * i)) & 255)))"; done; }
# the first POOL_ROWS rows of the pool, with their own header (u32 n, u32 d), and the queries, on the disk of a lane
reuse_of() { case "$1" in bulk) echo "${REUSE_BULK:-}" ;; home) echo "${REUSE_HOME:-}" ;; esac; }
data_on() { # work folder, work folder of an earlier kit or nothing
    [ -s "$POOL" ] && [ -s "$QUERIES" ] || fail "pool or queries missing: $POOL $QUERIES" 4
    mkdir -p "$1/data"
    local n d bytes
    n="$(od -An -tu4 -N4 "$POOL" | tr -d ' ')"; d="$(od -An -tu4 -j4 -N4 "$POOL" | tr -d ' ')"
    [ "$n" -ge "$POOL_ROWS" ] || fail "the pool holds $n rows, $POOL_ROWS are needed" 4
    bytes=$((POOL_ROWS * d * 4))
    if [ -n "$2" ] && [ -s "$2/data/pool.bin" ] && [ -s "$2/data/queries.bin" ]; then
        local want have
        want="$({ le32 "$POOL_ROWS"; le32 "$d"; dd if="$POOL" bs=4M iflag=skip_bytes,count_bytes skip=8 count="$bytes" status=none; } | sha256sum)"
        have="$(sha256sum < "$2/data/pool.bin")"
        if [ "$want" = "$have" ] && cmp -s "$QUERIES" "$2/data/queries.bin"; then
            ln -f "$2/data/pool.bin" "$1/data/pool.bin" && ln -f "$2/data/queries.bin" "$1/data/queries.bin" || fail "link to the data of $2"
            echo "data linked from $2, checksums equal ${want%% *}" | tee -a "$R/console.txt"; return 0
        fi
        echo "the data of $2 differ from the pool: writing a copy" | tee -a "$R/console.txt"
    fi
    { le32 "$POOL_ROWS"; le32 "$d"; dd if="$POOL" bs=4M iflag=skip_bytes,count_bytes skip=8 count="$bytes" status=none; } > "$1/data/pool.bin.tmp"
    [ "$(stat -c %s "$1/data/pool.bin.tmp")" = $((bytes + 8)) ] || fail "short copy of the pool"
    mv "$1/data/pool.bin.tmp" "$1/data/pool.bin"
    cp "$QUERIES" "$1/data/queries.bin"
}
if [ "$OUT" = build ]; then
    mkdir -p "$WORK_BULK" "$WORK_HOME"
    [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
    git -C "$SRC" fetch -q origin
    git -C "$SRC" cat-file -e "$KIT_SHA^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$KIT_SHA"
    git -C "$SRC" checkout -q --detach "$KIT_SHA"
    [ -z "$(git -C "$SRC" status --porcelain --untracked-files=no)" ] || fail "edited files in $SRC: the build would not be the pin" 4
    # from the crate's folder: its rust-toolchain.toml names the compiler
    (cd "$C" && CARGO_TARGET_DIR="$C/target" KIT_PIN="$KIT_SHA" cargo build --release --locked) > "$R/build.log" 2>&1 || { tail -n 30 "$R/build.log"; fail build; }
    for disk in bulk home; do
        w="$(work_of "$disk")"
        mkdir -p "$w/bin" "$w/tmp"
        cp "$C/target/release/diskann3-memory-proto" "$w/bin/"
        data_on "$w" "$(reuse_of "$disk")"
        echo "$KIT_SHA" > "$w/BUILT"
        df -h "$w" | tee -a "$R/console.txt"
    done
    echo "FINAL PASS build" | tee -a "$R/console.txt"; exit 0
fi
[ "$(cat "$WORK/BUILT" 2> /dev/null)" = "$KIT_SHA" ] || fail "not built at $KIT_SHA: run OUT=build" 4
export KIT_PIN_EXPECT="$KIT_SHA"
[ -s "$DATA_POOL" ] && [ -s "$DATA_QUERIES" ] || fail "no data on $DISK: run OUT=build" 4
# settings.tsv: size, rows, operations, SQLite page cache in MiB
field() { awk -F'\t' -v s="$1" -v f="$2" '$1==s{print $f}' settings.tsv; }
truth_name() { echo "truth-write-$(field 1m 2)-$(field 1m 3).bin"; }
gen() { # n ops out
    "$BIN" gen --metric "$METRIC" --pool "$DATA_POOL" --queries "$DATA_QUERIES" --n "$1" --ops "$2" --mix write --seed 1 --out "$3" >> "$R/console.txt" 2>&1
}
# the program's arm of an arm of this kit
kind_of() {
    case "$1" in
        tv-seg-rc) echo tv-segments-recheck ;;
        dkm | vec1-ivf | vec1-flat) echo "$1" ;;
        *) return 1 ;;
    esac
}
run() { # n ops truth arm outdir; the database stays in $w until the open time is read and vec1-ivf is retrained
    local kind; kind="$(kind_of "$4")"
    local db="$w/$kind-write-$1-r1.db"
    # the settings of dkm come from the environment: the defaults of the program, but for these
    local with=(env -u DKM_RERANK -u DKM_SIGMAS DKM_APPLY=background DKM_THREADS="$BUILD_THREADS")
    # dkm saves at a clean close. Its stream ends without that save, so that the first open replays the unsaved changes, as after a
    # crash (the open that the older runs measured); then one open that saves at its close, and one open after that clean close
    local save=1
    [ "$kind" = dkm ] && save=0
    "${with[@]}" DKM_SAVE_ON_CLOSE="$save" "$BIN" stream --metric "$METRIC" --arm "$kind" --n "$1" --ops "$2" --mix write --rate 200 --target "$TARGET" --pool "$DATA_POOL" \
        --queries "$DATA_QUERIES" --truth "$3" --work "$w" --out "$5/result.jsonl" >> "$R/console.txt" 2>&1 &&
        "${with[@]}" DKM_SAVE_ON_CLOSE="$save" "$BIN" opentime --arm "$kind" --metric "$METRIC" --db "$db" 2>> "$R/console.txt" >> "$5/open.json" &&
        if [ "$kind" = dkm ]; then
            "${with[@]}" DKM_SAVE_ON_CLOSE=1 "$BIN" opentime --arm "$kind" --metric "$METRIC" --db "$db" >> "$R/console.txt" 2>&1 &&
                "${with[@]}" DKM_SAVE_ON_CLOSE=1 "$BIN" opentime --arm "$kind" --metric "$METRIC" --db "$db" 2>> "$R/console.txt" >> "$5/open-clean.json"
        fi &&
        if [ "$kind" = vec1-ivf ]; then
            "$BIN" vec1retrain --metric "$METRIC" --db "$db" --queries "$DATA_QUERIES" --truth "$3" --result "$5/result.jsonl" \
                2>> "$R/console.txt" > "$5/retrain.json"
        fi
}
# busy CPU time of the host, CPU time of this job's own control group, microseconds in which every task that ran waited for a disk
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
snap() {
    echo "$(date +%s.%N) $(awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat) $(awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat") $(sed -n 's/^full.*total=//p' /proc/pressure/io)"
}
host_json() { # snapshot before, snapshot after
    awk -v a="$1" -v b="$2" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t
        printf "{\"seconds\":%.0f,\"other_cores\":%.2f,\"disk_stall\":%.4f}\n", t, o<0?0:o, (y[4]-x[4])/1e6/t}'
}
disk_json() { printf '{"disk":"%s","work":"%s","device":"%s"}\n' "$DISK" "$WORK" "$(findmnt -no SOURCE -T "$WORK")" > "$1/disk.json"; }
case "$OUT" in
    truth-1m)
        t="$WORK_BULK/$(truth_name)"
        right() { [ -s "$1" ] && { [ -z "${TRUTH_SHA256:-}" ] || [ "$(sha256sum < "$1")" = "$TRUTH_SHA256  -" ]; }; }
        for disk in bulk home; do
            w="$(work_of "$disk")"; old="$(reuse_of "$disk")"
            if [ -n "$old" ] && right "$old/$(truth_name)"; then
                ln -f "$old/$(truth_name)" "$w/$(truth_name)" || fail truth
                echo "truth linked from $old" | tee -a "$R/console.txt"
            else
                if [ ! -s "$R/truth.tmp" ]; then gen "$(field 1m 2)" "$(field 1m 3)" "$R/truth.tmp" || fail truth; fi
                right "$R/truth.tmp" || fail "the truth differs from TRUTH_SHA256"
                cp "$R/truth.tmp" "$w/$(truth_name).tmp" && mv "$w/$(truth_name).tmp" "$w/$(truth_name)" || fail truth
            fi
        done
        rm -f "$R/truth.tmp"
        sha256sum "$t" "$WORK_HOME/$(truth_name)" | tee -a "$R/console.txt" ;;
    smoke)
        w="$WORK/run/smoke"; rm -rf "$w"; mkdir -p "$w"
        export DK_CACHE_MIB; DK_CACHE_MIB="$(field 1m 4)"
        gen "$SMOKE_N" "$SMOKE_OPS" "$w/truth.bin" || fail "smoke truth"
        dirs=()
        for a in "${ARMS[@]}"; do
            d="$R/$a"; mkdir -p "$d"; : > "$d/result.jsonl"; : > "$d/open.json"; rm -f "$d/open-clean.json"; disk_json "$d"
            run "$SMOKE_N" "$SMOKE_OPS" "$w/truth.bin" "$a" "$d" || fail "smoke $a"
            dirs+=("$d")
        done
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" --smoke "$SMOKE_OPS" "${dirs[@]}" > "$R/table.md" || { cat "$R/table.md"; fail smoke; }
        cat "$R/table.md" | tee -a "$R/console.txt"
        rm -rf "$w" ;;
    summary)
        dirs=()
        for d in "$HERE"/results/1m-*-r[123]-*; do [ -d "$d" ] && dirs+=("$d"); done
        each=()
        [ "${#dirs[@]}" -gt 0 ] || fail "no runs under results/" 4
        # DKM_KIT: the kit of tiervec's new version. One table over it, the dkm runs of DKM_KIT, the vec1 runs of EARLIER, and EARLIER's
        # one run of tiervec as it was before. Otherwise: beside the runs of the earlier kit, without its runs of the arms that this kit
        # replaces
        if [ -n "${DKM_KIT:-}" ]; then
            each=(--each)
            for d in "$HERE/$DKM_KIT"/results/1m-dkm-r[123]-* "$HERE/$EARLIER"/results/1m-vec1-{flat,ivf}-r[123]-*; do
                [ -d "$d" ] && dirs+=("$d")
            done
            d="$HERE/$EARLIER/results/1m-tv-seg-rc-r1-home"
            if [ -d "$d" ]; then dirs+=("before:$d"); else echo "no run of tiervec before the change: $d" | tee -a "$R/console.txt"; fi
        elif [ -n "${EARLIER:-}" ]; then
            for d in "$HERE/$EARLIER"/results/1m-*-r[123]-*; do
                n="${d##*/}"; n="${n#1m-}"; n="${n%-r[123]-*}"
                [ -d "$d" ] && [[ " ${ARMS[*]} " != *" $n "* ]] && dirs+=("$d")
            done
        fi
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" "${each[@]}" "${dirs[@]}" > "$R/table.md" || { cat "$R/table.md"; fail summary; }
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ $RUN ]]
        arm="${BASH_REMATCH[1]}"
        t="$WORK/$(truth_name)"; [ -s "$t" ] || fail "no truth: run OUT=truth-1m" 4
        [ "${HUMEM_HOST_CPU:-}" = 4 ] || fail "a quota of ${HUMEM_HOST_CPU:-no} cores, the run takes 4" 5
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || fail "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        export DK_CACHE_MIB; DK_CACHE_MIB="$(field 1m 4)"
        # the run folder of this label, and nothing else, is removed: before the run, and when its figures are taken
        w="$WORK/run/$OUT"; rm -rf "$w"; mkdir -p "$w"; : > "$R/result.jsonl"; : > "$R/open.json"; rm -f "$R/open-clean.json"; disk_json "$R"
        before="$(snap)"
        run "$(field 1m 2)" "$(field 1m 3)" "$t" "$arm" "$R" || { rm -rf "$w"; fail "$OUT"; }
        host_json "$before" "$(snap)" > "$R/host.json"
        ls -l "$w" >> "$R/console.txt"; rm -rf "$w"
        [ "$(wc -l < "$R/result.jsonl")" = 1 ] || fail "no result row"
        uv run --no-project python -I "$C/kit-sqlmem/summarize.py" "$R" | tee -a "$R/console.txt" ;;
esac
echo "FINAL PASS $OUT" | tee -a "$R/console.txt"
