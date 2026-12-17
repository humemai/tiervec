#!/usr/bin/env bash
# Timed study of the Rust build against the Java build of tiervec on the same sealed segments (humemai/tiervec#639), one claim per run. The Worker
# starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   build                          untimed: compile src/Cmp639.java and src/main with the JDK of config.env; cargo build --release --locked of the Rust driver
#                                  (src/rust, example cmp639) and of the truth tool (src/bench/vec1); versions.txt
#   prep-<ds>-<size>               untimed: exact truth of the first queries (checked against the published truth where there is one), the sealed directories
#                                  written by the Java build (fp32 and sq8, one segment each), and the check that Java and Rust return the same ids and score bits
#   smoke                          untimed: the whole chain (prep, search, build, write cells with heat off) at 4,000 rows and 50 queries of both data sets;
#                                  every kind of line must have rows > 0
#   search-<ds>-<size>-<codes>-r<N>        timed: open, first query, warm set, beam sweep of both builds (A/A: each build twice)
#   build-<ds>-<size>-r<N>                 timed: adds, seal and merge of both builds (A/A), fp32 and sq8, one segment and four merged; one thread too at 100k
#   write-<ds>-<size>-<codes>-r<N>         timed: the seeded add, replace and delete sequence on a copy of the prepared directory (A/A)
#   summary                        untimed: tables and verdicts from the result files of the claims in this folder (summarize.py)
# ds: wiki (768 dimensions, cosine) or caselaw (1536, squared L2); size: 100k or 1m; codes: fp32 or sq8; N: 1 to 5.
# Heat rule (as kit tiervec-vec1-20261216): a process whose host throttled while it ran (HUMEMOPS_RUN_SAMPLES, `throttle_ms` grew between its start and
# its end) is invalid and runs again, at most twice; if all three attempts throttle, it is not decided because of heat (exit 3). A timed claim without
# HUMEMOPS_RUN_SAMPLES stops at once (exit 2). Every attempt keeps its folder $OUT/attempt-N; the counting lines go to $OUT/results.jsonl.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
mkdir -p "$OUT" "$CMP_WORK"
# the kit's own lock: build, prep and smoke take it alone, cells share it (the queue decides what runs beside a timed cell)
exec 9>"$CMP_WORK/kit.lock"
case "$OUT" in build|prep-*|smoke) flock 9 ;; *) flock -s 9 ;; esac
echo "COMMIT $(cat COMMIT) (the commit of humemai/tiervec that src/ is a git archive of)"
JAVA="$CMP_JDK/bin/java"; JAVAC="$CMP_JDK/bin/javac"
CLASSES="$CMP_WORK/classes"
RUST="$CMP_WORK/target-rust/release/examples/cmp639"
TRUTHBIN="$CMP_WORK/target-vec1/release/vec1-head-to-head"
export RUSTUP_TOOLCHAIN="$CMP_RUSTUP_TOOLCHAIN"

# ---- the two builds, the same arguments
jrun() { local xmx="$1"; shift; "$JAVA" -Xmx"$xmx" --add-modules jdk.incubator.vector -cp "$CLASSES:src/main/resources" ai.humem.tiervec.Cmp639 "$@"; }
rrun() { "$RUST" "$@"; }

# ---- data and scale of a (ds, size): sets BASE QUERIES METRIC PUB N NQ XMX OPS EFS REPS
scale() { # <ds> <size>
  case "$1" in
    wiki) BASE="$CMP_DATA/wiki-cohere-768/wikipedia_base_prefix1M.bin"; QUERIES="$CMP_DATA/wiki-cohere-768/wikipedia_query.bin"; METRIC=cosine; PUB="" ;;
    caselaw) BASE="$CMP_DATA/caselaw-1536/caselaw_base_prefix1M.bin"; QUERIES="$CMP_DATA/caselaw-1536/caselaw_query_embeddings.bin"; METRIC=l2; PUB="" ;;
    *) echo "unknown data set $1" >&2; exit 2 ;;
  esac
  NQ="$CMP_NQ"; EFS="$CMP_EFS"; WARM="$CMP_WARM"
  case "$2" in
    100k) N=100000; XMX="$CMP_XMX_100K"; OPS="$CMP_OPS_100K"; REPS=2; if [ "$1" = caselaw ]; then PUB="$CMP_DATA/caselaw-1536/caselaw_gt_100K.bin"; fi ;;
    1m) N=1000000; XMX="$CMP_XMX_1M"; OPS="$CMP_OPS_1M"; REPS=1; if [ "$1" = caselaw ]; then PUB="$CMP_DATA/caselaw-1536/caselaw_gt_1M.bin"; fi ;;
    smoke) N=4000; NQ=50; XMX=2g; OPS=400; REPS=2; EFS=10,20,40,80,160; WARM=1 ;;
    *) echo "unknown size $2" >&2; exit 2 ;;
  esac
}
idx_dir() { echo "$CMP_WORK/idx/$1-$2-$3"; }   # <ds> <size> <codes>
truth_file() { echo "$CMP_WORK/truth/$1-$2.bin"; } # <ds> <size>

throttle() { tail -n 1 "$HUMEMOPS_RUN_SAMPLES" | grep -o '"throttle_ms": *[0-9]*' | grep -o '[0-9]*$' || echo 0; }
HEAT_BAD=0
# arm <dir> <label> <timed 0|1> <command...>: one process (or function) under the heat rule; its JSON lines go to <dir>/results.jsonl with the arm and attempt
arm() {
  local dir="$1" label="$2" timed="$3" before after att d
  shift 3
  mkdir -p "$dir"
  for att in 1 2 3; do
    d="$dir/attempt-$att"; mkdir -p "$d"
    if [ "$timed" = 1 ]; then before="$(throttle)"; else before=0; fi
    "$@" > "$d/$label.jsonl" 2> "$d/$label.err" || { echo "arm $label failed (attempt $att), see $d/$label.err" >&2; tail -n 20 "$d/$label.err" >&2; exit 1; }
    if [ "$timed" = 1 ]; then after="$(throttle)"; else after=0; fi
    printf '%s\tattempt=%s\tthrottle_before=%s\tthrottle_after=%s\n' "$label" "$att" "$before" "$after" >> "$dir/heat.tsv"
    if [ "$after" = "$before" ]; then
      sed "s/^{/{\"arm\":\"$label\",\"attempt\":$att,/" "$d/$label.jsonl" >> "$dir/results.jsonl"
      echo "$label counts attempt $att" >> "$dir/ATTEMPT-COUNTS"
      return 0
    fi
  done
  echo "$label not decided because of heat (throttled in all three attempts)" >> "$dir/ATTEMPT-COUNTS"; HEAT_BAD=1
}
ARMS=(java-a rust-a java-b rust-b)
rotated() { local s=$(( ($1 - 1) % 4 )); echo "${ARMS[@]:s}" "${ARMS[@]:0:s}"; } # <run>

# ---- the cells (one function per kind; each takes the results folder)
search_arm() { # <impl> <ds> <size> <codes> <dir> ; sweep of one build
  scale "$2" "$3"
  local common=(search --index "$(idx_dir "$2" "$3" "$4")" --queries "$QUERIES" --truth "$(truth_file "$2" "$3")" --nq "$NQ" --metric "$METRIC" --efs "$EFS" --warm "$WARM" --ef0 "$CMP_EF0" --label "$2-$3-$4")
  if [ "$1" = java ]; then jrun "$XMX" "${common[@]}"; else rrun "${common[@]}"; fi
}
build_arm() { # <impl> <ds> <size> <codes> <layout> <threads> <dir>
  scale "$2" "$3"
  local common=(build --data "$BASE" --n "$N" --metric "$METRIC" --codes "$4" --layout "$5" --threads "$6" --reps "$REPS" --label "$2-$3-$4-$5-t$6")
  if [ "$1" = java ]; then jrun "$XMX" "${common[@]}"; else rrun "${common[@]}"; fi
}
write_arm() { # <impl> <ds> <size> <codes> <dir>
  scale "$2" "$3"
  local work="$CMP_WORK/cell-$(echo "$5" | tr '/' '_')-$1"
  rm -rf "$work" && cp -a "$(idx_dir "$2" "$3" "$4")" "$work"
  local common=(churn --index "$work" --data "$BASE" --n "$N" --codes "$4" --ops "$OPS" --seed "$CMP_CHURN_SEED" --metric "$METRIC" --label "$2-$3-$4")
  if [ "$1" = java ]; then jrun "$XMX" "${common[@]}" || { rm -rf "$work"; return 1; }; else rrun "${common[@]}" || { rm -rf "$work"; return 1; }; fi
  rm -rf "$work"
}
# a function name runs as one arm: impl is the part of the label before the dash
run_cell() { # <dir> <timed> <run> <kind> <args...>: the four arms in the order of the run
  local dir="$1" timed="$2" run="$3" kind="$4" a impl; shift 4
  mkdir -p "$dir"; : > "$dir/ATTEMPT-COUNTS"; : > "$dir/results.jsonl"
  for a in $(rotated "$run"); do
    impl="${a%%-*}"
    case "$kind" in
      search) arm "$dir" "$a" "$timed" search_arm "$impl" "$@" "$dir" ;;
      write) arm "$dir" "$a" "$timed" write_arm "$impl" "$@" "$dir" ;;
      build) arm "$dir" "$a" "$timed" build_arm "$impl" "$@" "$dir" ;;
    esac
  done
}

prep() { # <ds> <size>
  scale "$1" "$2"
  local ds="$1" size="$2" codes pub=() dir="$3"
  mkdir -p "$CMP_WORK/truth" "$CMP_WORK/idx" "$dir"
  [ -n "$PUB" ] && pub=(--published "$PUB")
  [ -s "$(truth_file "$ds" "$size")" ] || "$TRUTHBIN" truth --data "$BASE" --queries "$QUERIES" --n "$N" --nq "$NQ" --metric "$METRIC" \
    --threads "$CMP_THREADS_PREP" --out "$(truth_file "$ds" "$size")" "${pub[@]}" | tee "$dir/truth.log"
  for codes in fp32 sq8; do
    local idx; idx="$(idx_dir "$ds" "$size" "$codes")"
    if [ ! -e "$idx" ]; then # written next to its name and moved when the build has finished, so a failed prep leaves no directory that looks whole
      rm -rf "$idx.part"
      jrun "$XMX" build --data "$BASE" --n "$N" --metric "$METRIC" --codes "$codes" --layout one --threads "$CMP_THREADS_PREP" --reps 1 \
        --checkpoint "$idx.part" --label "prep-$ds-$size-$codes" | tee -a "$dir/prep.jsonl"
      mv "$idx.part" "$idx"
    fi
    # the same ids and score bits from both builds on the same directory (the property of #259), at one beam
    local common=(search --index "$idx" --queries "$QUERIES" --truth "$(truth_file "$ds" "$size")" --nq "$NQ" --metric "$METRIC" --efs "$CMP_CONF_EF" --warm 1 --ef0 "$CMP_EF0" --dump-ef "$CMP_CONF_EF")
    jrun "$XMX" "${common[@]}" --dump "$dir/answers-java-$codes.txt" --label conf > "$dir/conf-java-$codes.jsonl"
    rrun "${common[@]}" --dump "$dir/answers-rust-$codes.txt" --label conf > "$dir/conf-rust-$codes.jsonl"
    cmp -s "$dir/answers-java-$codes.txt" "$dir/answers-rust-$codes.txt" || { echo "CONFORMANCE FAILED: $ds-$size-$codes: Java and Rust answer differently (diff $dir/answers-*-$codes.txt)" >&2; exit 1; }
    echo "CONFORMANCE ok $ds-$size-$codes: $(wc -l < "$dir/answers-java-$codes.txt") queries, ids and score bits equal" | tee -a "$dir/conformance.txt"
  done
}

build_claim() {
  mkdir -p "$CMP_WORK/classes" "$CMP_WORK/target-rust" "$CMP_WORK/target-vec1"
  rm -rf "$CLASSES"; mkdir -p "$CLASSES"
  "$JAVAC" --add-modules jdk.incubator.vector -d "$CLASSES" $(find src/main/java -name '*.java') src/Cmp639.java > "$OUT/javac.log" 2>&1
  (cd src/rust && CARGO_TARGET_DIR="$CMP_WORK/target-rust" cargo build --release --locked --example cmp639) > "$OUT/cargo-rust.log" 2>&1
  (cd src/bench/vec1 && CARGO_TARGET_DIR="$CMP_WORK/target-vec1" cargo build --release --locked) > "$OUT/cargo-vec1.log" 2>&1
  [ -x "$RUST" ] && [ -x "$TRUTHBIN" ] || { echo "the binaries were not built" >&2; exit 2; }
  { "$JAVA" -version 2>&1 | head -1; (cd src/rust && cargo --version && rustc --version); echo "commit $(cat COMMIT)"; } > "$OUT/versions.txt"
  "$JAVA" -version 2>&1 | grep -q "\"$CMP_JDK_MAJOR\." || { echo "the JDK is not $CMP_JDK_MAJOR" >&2; exit 2; }
  (cd src/rust && rustc --version) | grep -q "rustc $CMP_RUSTUP_TOOLCHAIN" || { echo "rustc is not $CMP_RUSTUP_TOOLCHAIN" >&2; exit 2; }
}

case "$OUT" in
  build) build_claim; exit 0 ;;
  summary) uv run --no-project python -I ./summarize.py "$HERE" | tee "$OUT/summary.md"; exit 0 ;;
  prep-*)
    [ -x "$RUST" ] || { echo "run the claim build first" >&2; exit 2; }
    [[ "$OUT" =~ ^prep-(wiki|caselaw)-(100k|1m)$ ]] || { echo "unknown claim OUT=$OUT" >&2; exit 2; }
    prep "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "$OUT"; exit 0 ;;
  smoke)
    [ -x "$RUST" ] || { echo "run the claim build first" >&2; exit 2; }
    for ds in wiki caselaw; do
      sm="$OUT/$ds"; mkdir -p "$sm"
      rm -rf "$CMP_WORK/idx/$ds-smoke-fp32" "$CMP_WORK/idx/$ds-smoke-sq8" "$CMP_WORK/truth/$ds-smoke.bin" # the smoke always starts from nothing
      prep "$ds" smoke "$sm/prep"
      for codes in fp32 sq8; do
        run_cell "$sm/search-$codes" 0 1 search "$ds" smoke "$codes"
        run_cell "$sm/write-$codes" 0 1 write "$ds" smoke "$codes"
      done
      run_cell "$sm/build-fp32-one" 0 1 build "$ds" smoke fp32 one 1
      run_cell "$sm/build-fp32-four" 0 1 build "$ds" smoke fp32 four 0
      run_cell "$sm/build-sq8-one" 0 1 build "$ds" smoke sq8 one 0
    done
    # every kind of line of every cell printed rows: operations, scored queries with recall above 0, builds with the rows they were given, a write cell
    # whose live count is the expected one in both builds
    uv run --no-project python -I - "$OUT" <<'PY'
import glob, json, sys
root = sys.argv[1]
rows = {"open": 0, "sweep": 0, "build": 0, "churn": 0}
bad = []
for p in sorted(glob.glob(root + "/*/*/results.jsonl")):
    for l in open(p):
        d = json.loads(l)
        k = d["kind"]
        rows[k] += 1
        if k == "sweep" and not (d["recall"] > 0 and d["p50_us"] > 0): bad.append((p, d))
        if k == "open" and not (d["rows"] > 0 and d["bytes_per_row"] > 0): bad.append((p, d))
        if k == "build" and not (d["size"] == d["n"] and d["add_ms"] > 0 and d["seal_ms"] > 0): bad.append((p, d))
        if k == "churn" and not (d["ops"] > 0 and d["size"] == d["expected_live"] and d["idle"]): bad.append((p, d))
        if k == "churn" and d["deleted_live"] != d["deletes"]: bad.append((p, d))
for need in rows:
    if rows[need] == 0: bad.append(("no rows of kind", need))
print("SMOKE rows:", rows)
if bad:
    sys.exit("smoke: bad rows: %s" % bad[:5])
print("SMOKE ok")
PY
    exit 0 ;;
esac

# ---- timed claims
[ -n "${HUMEMOPS_RUN_SAMPLES:-}" ] || { echo "the Worker did not give HUMEMOPS_RUN_SAMPLES (a timed claim never starts without a heat check)" >&2; exit 2; }
[ -x "$RUST" ] || { echo "run the claim build first" >&2; exit 2; }
if [[ "$OUT" =~ ^search-(wiki|caselaw)-(100k|1m)-(fp32|sq8)-r([1-5])$ ]]; then
  [ -s "$(truth_file "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}")" ] && [ -d "$(idx_dir "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}")" ] || { echo "run the claim prep-${BASH_REMATCH[1]}-${BASH_REMATCH[2]} first" >&2; exit 2; }
  run_cell "$OUT" 1 "${BASH_REMATCH[4]}" search "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}"
elif [[ "$OUT" =~ ^write-(wiki|caselaw)-(100k|1m)-(fp32|sq8)-r([1-5])$ ]]; then
  [ -d "$(idx_dir "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}")" ] || { echo "run the claim prep-${BASH_REMATCH[1]}-${BASH_REMATCH[2]} first" >&2; exit 2; }
  run_cell "$OUT" 1 "${BASH_REMATCH[4]}" write "${BASH_REMATCH[1]}" "${BASH_REMATCH[2]}" "${BASH_REMATCH[3]}"
elif [[ "$OUT" =~ ^build-(wiki|caselaw)-(100k|1m)-r([1-5])$ ]]; then
  ds="${BASH_REMATCH[1]}"; size="${BASH_REMATCH[2]}"; run="${BASH_REMATCH[3]}"
  mkdir -p "$OUT"
  # the combinations: one segment and four merged segments, fp32 and sq8, the default build threads (0); one thread too at 100k (a 1m build on one thread is not in this kit)
  combos=("fp32 one 0" "sq8 one 0" "fp32 four 0" "sq8 four 0")
  [ "$size" = 100k ] && combos+=("fp32 one 1" "sq8 one 1")
  for c in "${combos[@]}"; do
    read -r codes layout thr <<< "$c"
    cd_="$OUT/$codes-$layout-t$thr"; mkdir -p "$cd_"; : > "$cd_/ATTEMPT-COUNTS"; : > "$cd_/results.jsonl"
    for a in $(rotated "$run"); do
      arm "$cd_" "$a" 1 build_arm "${a%%-*}" "$ds" "$size" "$codes" "$layout" "$thr" "$cd_"
    done
  done
else
  echo "unknown claim OUT=$OUT" >&2; exit 2
fi
[ "$HEAT_BAD" = 0 ] || exit 3
