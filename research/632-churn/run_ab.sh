#!/usr/bin/env bash
# Timed churn study of tiervec against the vector indexes its hosts ship (humemai/tiervec#632), one claim per run. The Worker starts it as
# `bash ./run_ab.sh` with OUT=<claim>:
#   build                          untimed: fetch the jars of jars-*.sha256 from Maven Central (checked), compile src/ with the JDK of config.env, build vec1.so
#   data                           untimed: write the runbooks (1M and 100k rows, read and write mix) with the generator of src/, and their SHA-256
#   data-smoke                     untimed: the 2,000-row runbook of the smoke only (a host that cannot hold 1M rows)
#   smoke                          untimed: all six arms on a runbook of 2,000 rows (window 1,500 operations); every arm must print scored rows (rows > 0, recall > 0)
#   <arm>-<size>-<mix>-r<N>        timed: run N (1 to 5) of one arm on one runbook. arm: tier, lucene, arcadedb (Java), sqlite-vec, vec1, libsql (Python);
#                                  size: 1m or 100k rows; mix: read (4 searches per written row) or write (1 search per 8 written rows)
#   summary                        untimed: one table from the result files of the cells in this folder (summarize.py)
# Heat rule (as kit tiervec-vec1-20261216): a cell whose host throttled while it ran (HUMEMOPS_RUN_SAMPLES, `throttle_ms` grew between the start and
# the end) is invalid and runs again, at most twice; if all three attempts throttle, the cell is not decided because of heat (exit 3). A timed cell
# without HUMEMOPS_RUN_SAMPLES stops at once (exit 2). Every attempt keeps its folder $OUT/attempt-N; the counting one is copied to $OUT/result.txt.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
mkdir -p "$OUT" "$CHURN_WORK"
# the kit's own lock: build, data and smoke take it alone, cells share it (several cells may run at once, none while the build or the data are made)
exec 9>"$CHURN_WORK/kit.lock"
case "$OUT" in build|data|data-smoke|smoke) flock 9 ;; *) flock -s 9 ;; esac
echo "COMMIT $(cat COMMIT) (the commit of humemai/tiervec that src/ is a git archive of)"
JAVA="$CHURN_JDK/bin/java"; JAVAC="$CHURN_JDK/bin/javac"
CP_MAIN="$CHURN_WORK/classes:$CHURN_WORK/lib/*"
CP_ARCADE="$CHURN_WORK/classes-arcadedb:$CHURN_WORK/lib-arcadedb/*"
TIMED=(--add-modules jdk.incubator.vector)
PYRUN=(uv run --no-project --python "$CHURN_PY")
for p in $CHURN_PIP; do PYRUN+=(--with "$p"); done

# ARM CP-VAR: the Java class path and the variant of an arm
java_cp() { case "$1" in arcadedb) echo "$CP_ARCADE" ;; *) echo "$CP_MAIN" ;; esac; }

fetch_jars() { # <list> <folder>
  mkdir -p "$2"
  while read -r sha rel; do
    f="$2/$(basename "$rel")"
    [ -s "$f" ] || curl -fsSL --retry 3 "https://repo1.maven.org/maven2/$rel" -o "$f"
    echo "$sha  $f" | sha256sum --quiet -c -
  done < "$1"
}

case "$OUT" in
  build)
    fetch_jars jars-bench.sha256 "$CHURN_WORK/lib"
    fetch_jars jars-arcadedb.sha256 "$CHURN_WORK/lib-arcadedb"
    rm -rf "$CHURN_WORK/classes" "$CHURN_WORK/classes-arcadedb"; mkdir -p "$CHURN_WORK/classes" "$CHURN_WORK/classes-arcadedb"
    "$JAVAC" -d "$CHURN_WORK/classes" "${TIMED[@]}" -cp "$CHURN_WORK/lib/*" \
      $(find src/main/java src/bench/java src/bench/lucene src/bench/jvector -name '*.java') > "$OUT/javac.log" 2>&1
    "$JAVAC" -d "$CHURN_WORK/classes-arcadedb" "${TIMED[@]}" -cp "$CHURN_WORK/lib-arcadedb/*" \
      $(find src/main/java src/bench/java src/bench/arcadedb -name '*.java') >> "$OUT/javac.log" 2>&1
    # vec1 as shipped in SQLite 3.55.0 (src/vec1/PIN names its SHA-256), as a loadable extension, the build line of its own header
    want="$(sed -n 's/^vec1_sha256=//p' src/vec1/PIN)"
    [ "$(sha256sum src/vec1/vec1.c | cut -d' ' -f1)" = "$want" ] || { echo "vec1.c differs from src/vec1/PIN" >&2; exit 2; }
    gcc -O3 -DNDEBUG -mavx2 -mfma src/vec1/vec1.c -shared -fPIC -o "$CHURN_WORK/vec1.so" -lm
    "${PYRUN[@]}" python -I -c 'import numpy, apsw, sqlite_vec, libsql; print("python deps ok", numpy.__version__, apsw.apsw_version(), apsw.sqlite_lib_version())' > "$OUT/versions.txt"
    { "$JAVA" -version 2>&1 | head -1; gcc --version | head -1; echo "arcadedb $CHURN_ARCADEDB"; ls "$CHURN_WORK/lib" "$CHURN_WORK/lib-arcadedb"; } >> "$OUT/versions.txt"
    exit 0 ;;
  data|data-smoke)
    [ -d "$CHURN_WORK/classes" ] || { echo "run the claim build first" >&2; exit 2; }
    : > "$OUT/runbooks.sha256"
    gen() { # <file> <rows> <mix>
      [ -s "$CHURN_WORK/$1" ] || "$JAVA" -Xmx"$CHURN_XMX" "${TIMED[@]}" -cp "$CP_MAIN" ai.humem.tiervec.AgentMemoryTimed --write-runbook "$CHURN_WORK/$1" \
        --rows "$2" --dim "$CHURN_DIM" --mix "$3" --latent "$CHURN_LATENT" --seed "$CHURN_SEED" --turnover "$CHURN_TURNOVER" | tee -a "$OUT/data.log"
      (cd "$CHURN_WORK" && sha256sum "$1") >> "$OUT/runbooks.sha256"
    }
    if [ "$OUT" = data ]; then
      gen rb-1m-read.rb 1000000 read; gen rb-1m-write.rb 1000000 write
      gen rb-100k-read.rb 100000 read; gen rb-100k-write.rb 100000 write
    fi
    gen rb-smoke.rb 2000 read
    cat "$OUT/runbooks.sha256"
    exit 0 ;;
  summary)
    uv run --no-project python -I ./summarize.py "$HERE" | tee "$OUT/summary.md"
    exit 0 ;;
esac

# one arm on one runbook, into the folder $1 (the work folder of the cell is $CHURN_WORK/cell-<folder name>)
run_arm() { # <arm> <runbook> <rate> <window-ops> <score-queries> <folder>
  local arm="$1" rb="$2" rate="$3" window="$4" score="$5" dir="$6" work
  work="$CHURN_WORK/cell-$(echo "$dir" | tr '/' '_')"
  rm -rf "$work"; mkdir -p "$work" "$dir"
  case "$arm" in
    tier|lucene|arcadedb)
      "$JAVA" -Xmx"$CHURN_XMX" "-Dchurn.work=$work" "-Xlog:gc*:file=$HERE/$dir/gc-%p.log:time,uptime,level,tags:filesize=0" "${TIMED[@]}" -cp "$(java_cp "$arm")" \
        ai.humem.tiervec.AgentMemoryTimed --runbook "$CHURN_WORK/$rb" --variant "$arm $arm" --rates "$rate" --window-ops "$window" --score-queries "$score" \
        --warmup "$CHURN_WARMUP" --restarts none --host-label "${CHURN_HOST:-ex63}" --out "$dir" 2>&1 | tee "$dir/run.log" | cut -c1-400 ;;
    sqlite-vec|vec1|libsql)
      "${PYRUN[@]}" python -I ./churn_sqlite.py --arm "$arm" --runbook "$CHURN_WORK/$rb" --work "$work" --out "$dir" --rate "$rate" --window-ops "$window" \
        --score-queries "$score" --warmup "$CHURN_WARMUP" --nprobe "$CHURN_VEC1_NPROBE" --threads "$CHURN_THREADS" --vec1-so "$CHURN_WORK/vec1.so" \
        --host-label "${CHURN_HOST:-ex63}" 2>&1 | tee "$dir/run.log" | cut -c1-400 ;;
  esac
}

case "$OUT" in
  smoke)
    [ -s "$CHURN_WORK/rb-smoke.rb" ] || { echo "run the claim data first" >&2; exit 2; }
    for arm in tier lucene arcadedb sqlite-vec vec1 libsql; do
      run_arm "$arm" rb-smoke.rb 300 1500 50 "$OUT/$arm"
    done
    # every arm printed a RUNG line with operations, scored queries and a recall above 0 (rows > 0 is the bar of the smoke), and no failed write
    uv run --no-project python -I -c '
import glob, re, sys
arms = ["tier", "lucene", "arcadedb", "sqlite-vec", "vec1", "libsql"]
seen = {}
for a in arms:
    t = open("%s/%s/result.txt" % (sys.argv[1], a)).read()
    m = re.search(r"^RUNG .*? operations=(\d+) .*? refused=(\d+) .*? recallAt10=([0-9.]+) scoredQueries=(\d+)", t, re.M)
    seen[a] = None if not m else (int(m[1]), int(m[2]), float(m[3]), int(m[4]))
bad = [a for a, v in seen.items() if v is None or v[0] <= 0 or v[1] != 0 or v[2] <= 0 or v[3] <= 0]
print("SMOKE rows (operations, refused, recall, scored):", seen)
if bad:
    sys.exit("smoke: arms without scored rows: %s" % bad)
print("SMOKE ok: %d of %d arms scored" % (len(seen), len(arms)))' "$OUT"
    exit 0 ;;
esac

[[ "$OUT" =~ ^(tier|lucene|arcadedb|sqlite-vec|vec1|libsql)-(100k|1m)-(read|write)-r([1-5])$ ]] || { echo "unknown claim OUT=$OUT" >&2; exit 2; }
ARM="${BASH_REMATCH[1]}"; SIZE="${BASH_REMATCH[2]}"; MIX="${BASH_REMATCH[3]}"
[ -n "${HUMEMOPS_RUN_SAMPLES:-}" ] || { echo "the Worker did not give HUMEMOPS_RUN_SAMPLES (a timed claim never starts without a heat check)" >&2; exit 2; }
RB="rb-$SIZE-$MIX.rb"
[ -s "$CHURN_WORK/$RB" ] || { echo "run the claim data first" >&2; exit 2; }
# the runbook is the one that the data claim wrote: the same bytes for every arm
(cd "$CHURN_WORK" && grep " $RB\$" "$HERE/data/runbooks.sha256" 2>/dev/null | sha256sum --quiet -c -) || { echo "the runbook $RB differs from data/runbooks.sha256 (or the data claim ran in another folder)" >&2; exit 2; }
throttle() { tail -n 1 "$HUMEMOPS_RUN_SAMPLES" | grep -o '"throttle_ms": *[0-9]*' | grep -o '[0-9]*$' || echo 0; }
: > "$OUT/ATTEMPT-COUNTS"
counted=""
for ATT in 1 2 3; do
  A="$OUT/attempt-$ATT"
  before="$(throttle)"
  rc=0
  run_arm "$ARM" "$RB" "$CHURN_RATE" "$CHURN_WINDOW_OPS" "$CHURN_SCORE_QUERIES" "$A" || rc=$?
  after="$(throttle)"
  printf '%s\tattempt=%s\trc=%s\tthrottle_before=%s\tthrottle_after=%s\n' "$OUT" "$ATT" "$rc" "$before" "$after" >> "$OUT/heat.tsv"
  rm -rf "$CHURN_WORK/cell-$(echo "$A" | tr '/' '_')"
  if [ "$after" = "$before" ]; then counted="$ATT"; break; fi
  echo "attempt $ATT is invalid: throttled while it ran (rc=$rc is not a verdict)"
done
if [ -z "$counted" ]; then
  echo "not decided because of heat: all 3 attempts throttled" >> "$OUT/ATTEMPT-COUNTS"; exit 3
fi
echo "counting attempt: $counted (run rc=$rc)" >> "$OUT/ATTEMPT-COUNTS"
cp "$OUT/attempt-$counted/result.txt" "$OUT/result.txt" 2>/dev/null || true
echo "claim $OUT finished rc=$rc"
exit "$rc"
