# shellcheck shell=bash
# shellcheck disable=SC2154 # cg, allowed, and the config are set by run_ab.sh, which sources this file
# The aging test of the 10M kit, sourced by run_ab.sh (which gives R, OUT, HERE, WORK, POOL, QUERIES, EFFORT_GRID, cg, allowed, refuse, fail, and the load functions).
#   aging-build              the driver at AGING_DRIVER_SHA (untimed)
#   aging-pool               the derived pool file of the stream, from the 10,600,000-row pool (untimed, 4 cpu)
#   aging-truth              the exact answers, on AGING_GEN_CPU threads (untimed)
#   aging-claims             the claim of each run, from the clean kit's 1m aging runs
#   aging-smoke              every candidate at 100,000 vectors (untimed)
#   <name>-aging-r<N>        run N (1 to 3) of one candidate (timed, one stream of 9 hours)
#   aging-summary            the table, the safety rule, and which names need a repeat; removes the shared file of live rows
# The candidates are the names of aging-names.txt (at most four: tiervec and up to three others), names of the clean kit's results/pick/picked.tsv. It is
# filled after the 1m rounds, before the first aging run.
A_SRC="$WORK/aging-src"; A_D="$A_SRC/research/752-core-bakeoff/target/release/bakeoff"
A_POOL="$WORK/aging-pool-$AGING_N-$AGING_OPS-s$AGING_SEED-r$AGING_REUSE.bin"
A_TRUTH="$WORK/truth-aging-$AGING_N-$AGING_OPS-s$AGING_SEED-r$AGING_REUSE-w$AGING_SETTLE.bin"
A_STREAM=(--n "$AGING_N" --ops "$AGING_OPS" --seed "$AGING_SEED" --settle-ops "$AGING_SETTLE" --reuse-after "$AGING_REUSE")
read -r -a A_RANGES <<< "$AGING_RANGES"

clean_pin() { sed -n "s/^$1=//p" "$CLEAN_KIT/config.env" | head -n 1; }
names() { grep -v '^#' "$HERE/aging-names.txt" | grep -v '^$' || true; }
named() {
    local n; n="$(names | wc -l)"
    [ "$n" -ge 1 ] && [ "$n" -le 4 ] || refuse "aging-names.txt has $n names: fill it after the 1m rounds with at most four names of the clean kit's picked.tsv" 2
}
cand() { awk -F'\t' -v s="$1" -v c="$2" '$1==s{print $c}' "$CLEAN_KIT/results/pick/picked.tsv"; } # name column (2 library, 3 params, 4 version)
a_so() { # name
    local lib driver adapters commit
    lib="$(cand "$1" 2)"; driver="$(clean_pin DRIVER_SHA)"; adapters="$(clean_pin ADAPTERS_SHA)"
    case "$lib" in
        tiervec) commit="$(awk -F'\t' -v v="$(cand "$1" 4)" '$1==v{print $2}' "$CLEAN_KIT/results/pick/CANDIDATES")"
            echo "$CLEAN_WORK/driver-$driver/versions/$commit/research/752-core-bakeoff/adapters/tiervec/target/release/libbk_tiervec.so" ;;
        qdrant | diskann3) echo "$CLEAN_WORK/adapters-$driver-$adapters/src/research/752-core-bakeoff/adapters/$lib/target/release/libbk_$lib.so" ;;
        faiss | vsag | rabitq) echo "$CLEAN_WORK/adapters-$driver-$adapters/src/research/752-core-bakeoff/adapters/$lib/build/libbk_$lib.so" ;;
        *) echo "no-library-for-$1" ;;
    esac
}
a_line() { echo "$1 $(cand "$1" 3) $(a_so "$1" | sed "s|$CLEAN_WORK/||") driver $AGING_DRIVER_SHA n $AGING_N ops $AGING_OPS settle $AGING_SETTLE reuse $AGING_REUSE seed $AGING_SEED"; }
a_built() { [ "$(cat "$WORK/AGING_BUILT" 2> /dev/null)" = "$AGING_DRIVER_SHA" ] && [ -x "$A_D" ] || refuse "run OUT=aging-build first"; }
a_claim_of() { uv run --no-project python -I -B "$HERE/aging.py" claim "$1" "$(cand "$1" 2)" "$CLEAN_KIT/results" "$AGING_N"; } # name : memory_gb expect_gb
a_run() { # name n ops reuse settle pool truth out extra... : one run; the label in the result line is $LABEL
    local s="$1" n="$2" ops="$3" reuse="$4" settle="$5" p="$6" t="$7" o="$8" w rc=0; shift 8
    w="$WORK/run/$OUT-$s"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$A_D" run --adapter "$(a_so "$s")" --pool "$p" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$AGING_SEED" --mix aging --metric cos \
        --reuse-after "$reuse" --settle-ops "$settle" --threads "$AGING_CPU" --exact-threads "$AGING_CPU" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$s}" \
        --params "$(cand "$s" 3)" --work "$w" --out "$o" "${A_RANGES[@]}" "$@" >> "$R/console.txt" 2>&1 || rc=$?
    rm -rf "${w:?}"; return "$rc"
}
a_counted() { # name : one counted run, with the load beside it
    local s="$1" q max need expect mon a b rc=0
    a_built
    [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
    [ -s "$A_POOL" ] && [ -s "$A_TRUTH" ] || refuse "run OUT=aging-pool and OUT=aging-truth first"
    [ "$(cat "$HERE/results/aging-smoke/$s.pass" 2> /dev/null)" = "$(a_line "$s")" ] || refuse "run OUT=aging-smoke first: $s has not passed with this line"
    [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
    q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = "$AGING_CPU" ] || refuse "the claim must be $AGING_CPU cpu, is ${HUMEM_HOST_CPU:-none}" 5
    read -r need expect <<< "$(a_claim_of "$s")"
    [ -n "$expect" ] || refuse "no memory figure for $s: the clean kit has no 1m aging run of it"
    max="$(cat "$cg/memory.max" 2> /dev/null || echo max)"
    [ "$max" = max ] || [ "$max" -ge $((need * (1 << 30))) ] || refuse "a memory limit of $max bytes; the claim of $s is memory_gb $need" 5
    exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
    { date -Is; hostname; echo "label $OUT quota ${HUMEM_HOST_CPU:-none} cpus $allowed memory.max $max"; echo "line $(a_line "$s")"; cat /proc/loadavg
      grep -E 'MemTotal|MemAvailable' /proc/meminfo; sha256sum "$A_D" "$(a_so "$s")"; } > "$R/env.txt"
    a_line "$s" > "$R/LINE"; : > "$R/result.jsonl"
    mkdir -p "$WORK/live"
    watch_load > "$R/load.tsv" 9>&- & mon=$!
    a="$(snap)"; LABEL="$OUT" a_run "$s" "$AGING_N" "$AGING_OPS" "$AGING_REUSE" "$AGING_SETTLE" "$A_POOL" "$A_TRUTH" "$R/result.jsonl" \
        --live-rows-dir "$WORK/live" --cpus "$allowed" 9>&- || rc=$?
    b="$(snap)"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
    echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
    echo "driver exit $rc; memory.events: $(tr '\n' ' ' < "$cg/memory.events" 2> /dev/null)" >> "$R/env.txt"
    case "$rc" in 129 | 130 | 137 | 143) fail "$s: killed from outside (a stop, or the claim's memory): not counted, run it again" 4 ;; 2) fail "$s: the driver refused its arguments: not counted" 4 ;; esac
    if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$s: no result row (exit $rc)"; fi
    ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "$s: a deleted row came back"; }
    echo "result" > "$R/RAN"
}

case "$OUT" in
    aging-build)
        [[ "$AGING_DRIVER_SHA" =~ ^[0-9a-f]{40}$ ]] || refuse "AGING_DRIVER_SHA is 40 hex digits" 2
        [ -d "$A_SRC/.git" ] || git clone -q "$REPO" "$A_SRC" || refuse "cannot clone $REPO"
        git -C "$A_SRC" fetch -q origin || refuse "cannot fetch from $REPO"
        git -C "$A_SRC" checkout -q --detach "$AGING_DRIVER_SHA" || fail "commit $AGING_DRIVER_SHA is not on GitHub"
        # the adapters were built against the clean kit's interface
        git -C "$A_SRC" diff --quiet "$(clean_pin DRIVER_SHA)" "$AGING_DRIVER_SHA" -- research/752-core-bakeoff/include || refuse "the adapter interface differs from the clean kit's"
        rm -f "$WORK/AGING_BUILT"
        (cd "$A_SRC/research/752-core-bakeoff" && cargo build --release --locked) >> "$R/console.txt" 2>&1 || fail "the driver does not build"
        echo "$AGING_DRIVER_SHA" > "$WORK/AGING_BUILT" ;;
    aging-pool)
        a_built
        [ -s "$POOL" ] || refuse "run OUT=pool first"
        [ ! -f "$A_POOL" ] || refuse "the aging pool exists: $A_POOL"
        nice -n 19 "$A_D" aging-pool --pool "$POOL" --out "$A_POOL" "${A_STREAM[@]}" >> "$R/console.txt" 2>&1 || fail "aging pool" ;;
    aging-truth)
        a_built
        [ -s "$A_POOL" ] || refuse "run OUT=aging-pool first"
        [ ! -f "$A_TRUTH" ] || refuse "the truth file exists: $A_TRUTH"
        nice -n 19 "$A_D" gen --pool "$A_POOL" --queries "$QUERIES" "${A_STREAM[@]}" --mix aging --metric cos "${A_RANGES[@]}" --exact-threads "$AGING_GEN_CPU" \
            --out "$A_TRUTH" >> "$R/console.txt" 2>&1 || fail truth
        sha256sum "$A_TRUTH" | tee -a "$R/console.txt" ;;
    aging-claims)
        named
        for s in $(names); do
            read -r need expect <<< "$(a_claim_of "$s")"
            echo "$s-aging-r1: cpu $AGING_CPU, core_type performance, memory_gb ${need:?no 1m aging run of $s}, expect_gb $expect"
        done | tee -a "$R/console.txt"
        echo "two runs side by side when their expect_gb and the 34 GB of the pool file in the page cache fit the host" | tee -a "$R/console.txt" ;;
    aging-smoke)
        a_built; named
        t="$WORK/tmp/truth-aging-smoke.bin"; p="$WORK/tmp/aging-pool-smoke.bin"
        st=(--n 100000 --ops 200000 --seed "$AGING_SEED" --settle-ops 6000 --reuse-after 10000)
        "$A_D" aging-pool --pool "$POOL" --out "$p" "${st[@]}" >> "$R/console.txt" 2>&1 || fail "aging pool"
        "$A_D" gen --pool "$p" --queries "$QUERIES" "${st[@]}" --mix aging --metric cos "${A_RANGES[@]}" --exact-threads 2 --out "$t" >> "$R/console.txt" 2>&1 || fail truth
        for s in $(names); do
            [ -s "$(a_so "$s")" ] || fail "$s: no adapter at $(a_so "$s")"
            rm -f "${R:?}/${s:?}.pass" "${R:?}/${s:?}.jsonl"
            a_run "$s" 100000 200000 10000 6000 "$p" "$t" "$R/$s.jsonl" || fail "smoke $s"
            [ "$(wc -l < "$R/$s.jsonl")" = 1 ] && ! grep -q '"violations_deleted_returned":[1-9]' "$R/$s.jsonl" || fail "smoke $s"
            a_line "$s" > "$R/$s.pass"
        done
        rm -f "${t:?}" "${p:?}" ;;
    aging-summary)
        named
        for s in $(names); do printf '%s\t%s\n' "$s" "$(a_line "$s")"; done > "$R/names.tsv"
        uv run --no-project python -I -B "$HERE/aging.py" table "$HERE/results" "$R/names.tsv" > "$R/table.md.tmp" && mv "$R/table.md.tmp" "$R/table.md" || fail summary
        rm -rf "${WORK:?}/live" # the runs share it; a later repeat writes it again
        cat "$R/table.md" ;;
    *-aging-r[1-3])
        named
        s="${OUT%-aging-r[1-3]}"
        [[ " $(names | tr '\n' ' ') " == *" $s "* ]] || refuse "$s is not in aging-names.txt" 2
        a_counted "$s" ;;
    *) echo "unknown OUT $OUT" >&2; exit 2 ;;
esac
