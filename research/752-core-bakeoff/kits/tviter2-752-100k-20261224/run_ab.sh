#!/usr/bin/env bash
# A fast loop for tiervec changes at 100,000 vectors (humemai/tiervec#752). The Worker starts it as `bash ./run_ab.sh` with OUT=<label>.
# One driver and one adapter source (FROZEN_SHA), one adapter build for each commit in arms.tsv. An arm is one line of arms.tsv.
#   build                       the driver, and the adapter of every commit of arms.tsv that is not built yet (untimed; run again after a new line)
#   truth, truth-seed2          the exact answers of the two streams (and the aging pool file) for seed 1 or 2 (untimed)
#   smoke                       every arm that has no passing check yet, on a small write stream (untimed)
#   <arm>-write-<c>-f<effort>-r1..r5
#                               the write mix at a FIXED search effort (timed). <c>: core type of the claim, p (performance) or e (efficiency)
#   <arm>-aging-<c>-f<effort>-r1..r5
#                               the aging stream at a fixed effort (timed)
#   <arm>-seed2-write-..., <arm>-seed2-aging-...
#                               the same with seed 2, held back: only for the arms that win with seed 1
#   summary, summary-seed2      every arm beside its comparison arm on the same host and core type; also reads peers/<host>/, another host's results
# Runs may share the host: nothing is refused for other programs. load.tsv keeps what ran beside each run, env.txt the quota. A label that has a
# counted run (RAN) is never run again.
# Results: results/$OUT/{result.jsonl, console.txt, env.txt, load.tsv, ARM, HOST, RAN}. Exit: 0 ran, 2 usage or SHA256SUMS, 3 the program failed,
# 4 precondition (run it again), 5 cpus.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
OUT="${OUT:?OUT names the label}"
[[ "$OUT" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || { echo "bad label $OUT" >&2; exit 2; }
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: copy the kit again, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
export PATH="$HOME/.cargo/bin:$HOME/.local/bin:$PATH"
unset CARGO_TARGET_DIR
: "${WORK:?}"
R="$HERE/results/$OUT"; mkdir -p "$R"
refuse() { echo "ITER FAIL $1" | tee -a "$R/console.txt" >&2; exit "${2:-4}"; }
fail() { refuse "$1" "${2:-3}"; }
mkdir -p "$WORK/tmp"
case "$(stat -f -c %T "$WORK")" in tmpfs | ramfs) refuse "WORK is in memory ($WORK): its files would count as memory of the runs" ;; esac
export TMPDIR="$WORK/tmp"
allowed="$(sed -n 's/^Cpus_allowed_list:[[:space:]]*//p' /proc/self/status)"
cg="/sys/fs/cgroup$(sed -n 's/^0:://p' /proc/self/cgroup)"
SRC="$WORK/src"; TREE="$WORK/build-$FROZEN_SHA"; FROZEN="$TREE/frozen/research/752-core-bakeoff"; D="$FROZEN/target/release/bakeoff" # builds are keyed by FROZEN_SHA
so_of() { echo "$TREE/arms/$1/research/752-core-bakeoff/adapters/tiervec/target/release/libbk_tiervec.so"; } # commit

# --- arms.tsv: name, commit, params, and optionally the arm it is also compared with ---
declare -A COMMIT=() PARAMS=() LINE=() AGAINST=()
ARMS=()
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    [[ "$line" != *$'\t\t'* ]] || refuse "arms.tsv: one tab between the columns: $line" 2
    IFS=$'\t' read -r name commit params against <<< "$line"
    [[ "$name" =~ ^[a-z0-9]+$ && "$name" != summary && "$name" != seed2 ]] || refuse "arms.tsv: bad arm name '$name' (letters and digits)" 2
    [[ "$commit" =~ ^[0-9a-f]{40}$ ]] || refuse "arms.tsv: $name: the commit is 40 hex digits" 2
    [[ "$params" == \{*\} ]] || refuse "arms.tsv: $name: the params are one JSON object (tabs between the columns)" 2
    [ -z "${COMMIT[$name]:-}" ] || refuse "arms.tsv: $name is there twice" 2
    ARMS+=("$name"); COMMIT[$name]="$commit"; PARAMS[$name]="$params"; AGAINST[$name]="$against"; LINE[$name]="$name"$'\t'"$commit"$'\t'"$params"
done < arms.tsv
[ -n "${COMMIT[base]:-}" ] || refuse "arms.tsv has no arm 'base'" 2
for name in "${ARMS[@]}"; do
    [ -z "${AGAINST[$name]}" ] || [ -n "${COMMIT[${AGAINST[$name]}]:-}" ] || refuse "arms.tsv: $name is compared with '${AGAINST[$name]}', which is no arm" 2
done
built() { [ -f "$TREE/arms/$1/BUILT" ] && [ -x "$D" ] && [ -s "$(so_of "$1")" ]; } # commit

# --- the load of other programs: busy CPU time of the host minus the CPU time of this job's own control group ---
busy() { awk '/^cpu /{print $2+$3+$4+$7+$8+$9}' /proc/stat; }
own() { awk '$1=="usage_usec"{print $2}' "$cg/cpu.stat" 2> /dev/null || echo 0; }
snap() { echo "$(date +%s.%N) $(busy) $(own)"; }
other_cores() { # snapshot before, snapshot after
    awk -v a="$1" -v b="$2" -v hz="$(getconf CLK_TCK)" 'BEGIN{split(a,x," "); split(b,y," "); t=y[1]-x[1]; if(t<=0)t=1; o=((y[2]-x[2])/hz-(y[3]-x[3])/1e6)/t; printf "%.2f\n", o<0?0:o}'
}
watch_load() { # one line a minute, and one for the rest at the end (also for a run shorter than a minute): seconds, other cores, loadavg
    local a b s start n=0; a="$(snap)"; start="${a%%.*}"
    window() { b="$(snap)"; s=$((${b%%.*} - start)); echo -e "$s\t$(other_cores "$a" "$b")\t$(cut -d' ' -f1-3 /proc/loadavg)"; a="$b"; n=$((n + 1)); }
    trap 'kill "${nap:-}" 2> /dev/null || true; b="$(snap)"; [ "$n" -gt 0 ] && [ $((${b%%.*} - ${a%%.*})) -lt 20 ] || window; exit 0' TERM
    while :; do sleep 60 & nap=$!; wait "$nap"; window; done
}

truth_file() { echo "$TREE/truth-$1-$N-$2-s$3.bin"; } # mix ops seed
pool_aging() { echo "$TREE/aging-pool-$N-$AGING_OPS-s$1.bin"; } # seed
one() { # arm mix seed n ops pool truth out extra... : one run of an arm
    local arm="$1" mix="$2" seed="$3" n="$4" ops="$5" p="$6" t="$7" o="$8" w rc=0; shift 8
    w="$WORK/run/$OUT-$arm"; rm -rf "${w:?}"; mkdir -p "$w"
    TMPDIR="$w" "$D" run --adapter "$(so_of "${COMMIT[$arm]}")" --pool "$p" --queries "$QUERIES" --truth "$t" --n "$n" --ops "$ops" --seed "$seed" --mix "$mix" \
        --metric cos --threads "$THREADS" --effort-grid "$EFFORT_GRID" --label "${LABEL:-$arm}" --params "${PARAMS[$arm]}" --work "$w" --out "$o" "$@" \
        >> "$R/console.txt" 2>&1 || rc=3
    rm -rf "${w:?}"; return "$rc"
}

case "$OUT" in
    build)
        exec 9> "$WORK/build.lock"; flock -n 9 || refuse "another build is going"
        export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
        [ -d "$SRC/.git" ] || git clone -q "$REPO" "$SRC"
        git -C "$SRC" fetch -q origin
        crate() { (cd "$1" && cargo build --release --locked) >> "$R/build.log" 2>&1; } # from the crate's folder: its rust-toolchain.toml names the compiler
        have() { git -C "$SRC" cat-file -e "$1^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$1" || fail "commit $1 is not on GitHub"; }
        if [ ! -d "$TREE/frozen" ]; then
            have "$FROZEN_SHA"; rm -rf "${TREE:?}/frozen.new"; mkdir -p "$TREE/frozen.new" "$TREE/arms"
            git -C "$SRC" archive "$FROZEN_SHA" research | tar -x -C "$TREE/frozen.new" && mv "$TREE/frozen.new" "$TREE/frozen" || fail "sources of the driver"
        fi
        crate "$FROZEN" || { tail -n 30 "$R/build.log"; fail "build of the driver"; }
        bad=()
        arm_build() { # arm commit: the adapter of FROZEN_SHA beside rust/ of the arm's commit
            local c="$2" d="$TREE/arms/$2"
            if [ ! -d "$d" ]; then
                git -C "$SRC" cat-file -e "$c^{commit}" 2> /dev/null || git -C "$SRC" fetch -q origin "$c" || { echo "commit $c is not on GitHub"; return 1; }
                rm -rf "${d:?}.new"; mkdir -p "$d.new"
                git -C "$SRC" archive "$c" rust | tar -x -C "$d.new" &&
                    git -C "$SRC" archive "$FROZEN_SHA" research/752-core-bakeoff/adapters research/752-core-bakeoff/include | tar -x -C "$d.new" &&
                    mv "$d.new" "$d" || return 1
            fi
            TIERVEC_COMMIT="$c" crate "$d/research/752-core-bakeoff/adapters/tiervec" || { tail -n 30 "$R/build.log"; return 1; }
            "$D" conformance --adapter "$(so_of "$c")" --work "$WORK/tmp" --params '{}' > "$R/conformance-$c.txt" 2>&1 || return 1
            : > "$d/BUILT"
        }
        for arm in "${ARMS[@]}"; do # an arm that does not build does not stop the others
            c="${COMMIT[$arm]}"; ! built "$c" || continue
            arm_build "$arm" "$c" || bad+=("$arm")
        done
        for arm in "${ARMS[@]}"; do
            ! built "${COMMIT[$arm]}" || echo "$arm $(sha256sum < "$(so_of "${COMMIT[$arm]}")" | cut -c1-16) ${COMMIT[$arm]}" | tee -a "$R/console.txt"
        done
        [ "${#bad[@]}" = 0 ] || fail "not built: ${bad[*]}" ;;
    truth | truth-seed2)
        seed=1; [ "$OUT" = truth ] || seed=2
        [ -x "$D" ] || refuse "run OUT=build first"
        t="$(truth_file write "$WRITE_OPS" "$seed")"
        if [ ! -s "$t" ]; then
            "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$N" --ops "$WRITE_OPS" --mix write --metric cos --seed "$seed" --out "$t.tmp" >> "$R/console.txt" 2>&1 && mv "$t.tmp" "$t" || fail "truth of the write stream"
        fi
        p="$(pool_aging "$seed")"; t="$(truth_file aging "$AGING_OPS" "$seed")"
        if [ ! -s "$p" ]; then
            "$D" aging-pool --pool "$POOL" --out "$p.tmp" --n "$N" --ops "$AGING_OPS" --seed "$seed" --settle-ops "$AGING_SETTLE_OPS" >> "$R/console.txt" 2>&1 && mv "$p.tmp" "$p" || fail "aging pool"
        fi
        if [ ! -s "$t" ]; then
            "$D" gen --pool "$p" --queries "$QUERIES" --n "$N" --ops "$AGING_OPS" --mix aging --metric cos --seed "$seed" --settle-ops "$AGING_SETTLE_OPS" --out "$t.tmp" >> "$R/console.txt" 2>&1 && mv "$t.tmp" "$t" || fail "truth of the aging stream"
        fi ;;
    smoke)
        [ -x "$D" ] || refuse "run OUT=build first"
        t="$WORK/tmp/truth-smoke.bin"
        "$D" gen --pool "$POOL" --queries "$QUERIES" --n "$SMOKE_N" --ops "$SMOKE_OPS" --mix write --metric cos --seed 1 --out "$t" >> "$R/console.txt" 2>&1 || fail truth
        missing=(); bad=()
        for arm in "${ARMS[@]}"; do
            [ "$(cat "$R/$arm.pass" 2> /dev/null)" != "${LINE[$arm]}" ] || continue
            built "${COMMIT[$arm]}" || { missing+=("$arm"); continue; }
            rm -f "${R:?}/${arm:?}.pass" "${R:?}/${arm:?}.jsonl"
            one "$arm" write 1 "$SMOKE_N" "$SMOKE_OPS" "$POOL" "$t" "$R/$arm.jsonl" --effort "$SMOKE_EFFORT" || { bad+=("$arm"); continue; }
            [ "$(wc -l < "$R/$arm.jsonl")" = 1 ] || { bad+=("$arm"); continue; }
            ! grep -q '"violations_deleted_returned":[1-9]' "$R/$arm.jsonl" || { echo "smoke $arm: a deleted row came back" | tee -a "$R/console.txt"; bad+=("$arm"); continue; }
            printf '%s' "${LINE[$arm]}" > "$R/$arm.pass"
        done
        [ "${#bad[@]}" = 0 ] || fail "failed the check: ${bad[*]}"
        [ "${#missing[@]}" = 0 ] || refuse "not built, so not checked: ${missing[*]} (run OUT=build)" ;;
    summary | summary-seed2)
        seed2=""; [ "$OUT" = summary ] || seed2="-seed2"
        uv run --no-project python -I -B "$HERE/summary.py" "$HERE" "$seed2" > "$R/table.md.tmp" && mv "$R/table.md.tmp" "$R/table.md" || fail summary
        cat "$R/table.md" ;;
    *)
        [[ "$OUT" =~ ^([a-z0-9]+)(-seed2)?-(write|aging)-([pe])-f([1-9][0-9]*)-r[1-5]$ ]] || refuse "unknown label $OUT" 2
        arm="${BASH_REMATCH[1]}"; seed=1; [ -z "${BASH_REMATCH[2]}" ] || seed=2; mix="${BASH_REMATCH[3]}"; core="${BASH_REMATCH[4]}"; effort="${BASH_REMATCH[5]}"
        [ "$mix" != write ] || [[ " $WRITE_EFFORTS " == *" $effort "* ]] || refuse "write effort $effort is not one of: $WRITE_EFFORTS" 2
        [ -n "${COMMIT[$arm]:-}" ] || refuse "no arm $arm in arms.tsv" 2
        c="${COMMIT[$arm]}"; built "$c" || refuse "$arm is not built: run OUT=build"
        [ "$(cat "$HERE/results/smoke/$arm.pass" 2> /dev/null)" = "${LINE[$arm]}" ] || refuse "run OUT=smoke first: $arm has not passed with this line"
        [ ! -f "$R/RAN" ] || refuse "$OUT has a counted run already"
        extra=(--effort "$effort")
        if [ "$mix" = write ]; then
            ops="$WRITE_OPS"; p="$POOL"
        else
            ops="$AGING_OPS"; p="$(pool_aging "$seed")"; extra+=(--settle-ops "$AGING_SETTLE_OPS")
        fi
        t="$(truth_file "$mix" "$ops" "$seed")"
        [ -s "$t" ] && [ -s "$p" ] || refuse "no truth file for seed $seed: run OUT=truth or OUT=truth-seed2"
        [ "$allowed" = "${HUMEM_HOST_CPUS:-}" ] || refuse "cpus $allowed, given ${HUMEM_HOST_CPUS:-none}" 5
        q="${HUMEM_HOST_CPU:-}"; [ "${q%.0}" = "$CLAIM_CPU" ] || refuse "the claim must be $CLAIM_CPU cpu, is ${HUMEM_HOST_CPU:-none}" 5
        # the claim's cpus must all be of the core type that the label names (Linux lists them for hybrid processors)
        type_file=/sys/devices/cpu_core/cpus; [ "$core" = p ] || type_file=/sys/devices/cpu_atom/cpus
        if [ -z "${KIT_ANY_CPUS:-}" ]; then
            [ -r "$type_file" ] || refuse "this host does not list its core types ($type_file)" 5
            cpu_list() { echo "$1" | awk -F, '{for(i=1;i<=NF;i++){n=split($i,a,"-"); for(c=a[1];c<=a[n];c++) print c}}'; }
            stray="$(grep -vxFf <(cpu_list "$(cat "$type_file")") <(cpu_list "$allowed") || true)"
            [ -z "$stray" ] || refuse "the label says core type $core, the claim has other cpus: $allowed" 5
        fi
        exec 9> "$R/lock"; flock -n 9 || refuse "$OUT is running already"
        [ ! -f "$R/env.txt" ] || cat "$R/env.txt" >> "$R/attempts.log"
        { date -Is; hostname; echo "label $OUT commit $c quota $q core type $core cpus $allowed"; echo "params ${PARAMS[$arm]}"; echo "effort $effort"; env | grep "^KIT_" || true; echo "cpu.max $(cat "$cg/cpu.max" 2> /dev/null || echo unknown)"
          cat /proc/loadavg; grep -E 'MemTotal|MemAvailable' /proc/meminfo; sha256sum "$D" "$(so_of "$c")"; } > "$R/env.txt"
        printf '%s' "${LINE[$arm]}" > "$R/ARM"; echo "$HOST_LABEL" > "$R/HOST"; : > "$R/result.jsonl"; rc=0
        watch_load > "$R/load.tsv" 9>&- & mon=$!
        held() { echo "quota $1: $(grep -E '^(nr_periods|nr_throttled|throttled_usec) ' "$cg/cpu.stat" 2> /dev/null | tr '\n' ' ')" >> "$R/env.txt"; }
        held "before the run"; a="$(snap)"; LABEL="$OUT" one "$arm" "$mix" "$seed" "$N" "$ops" "$p" "$t" "$R/result.jsonl" "${extra[@]}" --cpus "$allowed" 9>&- || rc=$?
        b="$(snap)"; held "after the run"; kill "$mon" 2> /dev/null || true; wait "$mon" 2> /dev/null || true
        echo "other cores during the run: mean $(other_cores "$a" "$b"), loadavg after $(cat /proc/loadavg)" >> "$R/env.txt"
        if [ "$rc" != 0 ] || [ "$(wc -l < "$R/result.jsonl")" != 1 ]; then echo "program failed" > "$R/RAN"; fail "$arm: no result row (exit $rc)"; fi
        ! grep -q '"violations_deleted_returned":[1-9]' "$R/result.jsonl" || { echo "a deleted row came back" > "$R/RAN"; fail "a deleted row came back"; }
        echo "result" > "$R/RAN" ;;
esac
echo "ITER PASS $OUT" | tee -a "$R/console.txt"
