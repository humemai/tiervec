#!/usr/bin/env bash
# test_native_rung.sh (queue line ownvec-native-rung-test): proves, before the run line starts, that the whole native rung works end to end. NBench.java was written without a compiler at hand: THIS TEST IS ITS FIRST COMPILE, and step 2
# is the first thing after the syntax checks, with its own message, so a compile error is the first and clearest line of the log.
#  1. syntax: bash -n of the five shell files; compile(src, name, "exec") and pyflakes of the scorer;
#  2. the first compile of NBench.java and the repo sources at the pinned SHA (javac only, nothing else yet);
#  3. the scorer: --selftest, --check-wrapper, --check-sources (thresholds against their source rows);
#  4. build_native.sh in DRYRUN mode (staging and record), then the real build with NATIVE_RUNG_SUFFIX=-test-<time> (a directory of its own; the real directory of the SHA stays free): the three images, then a second call that must REFUSE (immutable);
#  5. NBench kernels on the JVM and in each image, pinned to 8-11: the kernel switch of every arm and cpus 4 in the image arms (if an image does not honour the pin, the message names IMAGE_EXTRA_FLAGS=-XX:ActiveProcessorCount=4);
#  6. the wrapper in NATIVE_RUNG_SMOKE=1 mode (sift128 n=3000 nq=50: C1 one layout, C2 30 turns, C3 n=3000, 2 reps, all arms; real JVMs and images, the wait-for-quiet, the sidecars), then the scorer on that result with --smoke;
#  7. (only when a pinned harness build of the same SHA exists) NBench J-G1 against Bench at n=3000: recall within 0.002 and the same layout; else the step is reported as skipped.
# P0 (p0_smoke.sh) is a separate queue line and is NOT repeated here. Untimed, one process at a time, pinned. The test directories stay (small, plus the three images of about 30 MB each).
# Needs NATIVE_RUNG_REF (a full SHA or ref of the tiervec clone; the queue line names it). Never by hand: the queue guard denies javac, java and native-image in a session shell.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd); STUDY=$(cd "$HERE/.." && pwd); BENCH=$(cd "$STUDY/../.." && pwd)
SCORER=$BENCH/research/own-vector-native-rung-20261108.py
B=${NATIVE_RUNG_BASE:-~/build-scratch/own-vector-20261107}
JDK=${JDK:-~/build-scratch/exact-scan-micro-20261106/jdk25}
REPO=${TIERVEC_REPO:-~/repos/humemai/tiervec}
REF=${NATIVE_RUNG_REF:?NATIVE_RUNG_REF (the pinned SHA) is required}
TS=$(date +%Y%m%d%H%M%S)
PY=(uv run --no-project python -I)
FULL=$(git -C "$REPO" rev-parse --verify --quiet "${REF}^{commit}") || { echo "test_native_rung.sh: '$REF' is not a commit of $REPO" >&2; exit 1; }
echo "=== test_native_rung.sh start $(date -Is) sha=$FULL ts=$TS ==="
echo "=== 1/7 syntax ==="
for f in build_native.sh run_native_rung.sh p0_smoke.sh test_native_rung.sh; do bash -n "$HERE/$f" && echo "bash -n ok $f"; done
"${PY[@]}" -c "import sys; src = open(sys.argv[1]).read(); compile(src, sys.argv[1], 'exec'); print('compile ok', sys.argv[1])" "$SCORER"
uv run --no-project --with pyflakes python -m pyflakes "$SCORER"
echo "pyflakes ok"
echo "=== 2/7 FIRST COMPILE of NBench.java against the repo sources at $FULL ==="
CD=$B/native-rung-compile-test-$TS
mkdir -p "$CD/tiervec" "$CD/classes" "$CD/nbench/com/humemai/vec"
git -C "$REPO" archive --format=tar "$FULL" src/main/java | tar -x -C "$CD/tiervec"
cp "$HERE/src/com/humemai/vec/NBench.java" "$CD/nbench/com/humemai/vec/NBench.java"
( cd "$CD" && { find nbench -name '*.java'; find tiervec/src/main/java -name '*.java'; } | LC_ALL=C sort > sources.list )
rc=0
( cd "$CD" && "$JDK/bin/javac" -Xlint:all -Xmaxerrs 100 --add-modules jdk.incubator.vector -d classes @sources.list ) > "$CD/javac.log" 2>&1 || rc=$?
if [ "$rc" != 0 ]; then
  cat "$CD/javac.log"
  echo "test_native_rung.sh: NBench.java DOES NOT COMPILE (rc $rc). This was its first compile; the compiler output is above, log $CD/javac.log" >&2
  exit 1
fi
[ -s "$CD/classes/com/humemai/vec/NBench.class" ] || { echo "test_native_rung.sh: javac said ok but NBench.class is missing" >&2; exit 1; }
grep -c 'NBench' "$CD/javac.log" | sed 's/^/javac warnings that name NBench: /' || true
echo "NBench compiles (javac log $CD/javac.log, $(wc -l < "$CD/javac.log") lines)"
echo "=== 3/7 scorer: selftest, wrapper tables, thresholds against their sources ==="
"${PY[@]}" "$SCORER" --selftest | cut -c1-200
"${PY[@]}" "$SCORER" --check-wrapper
"${PY[@]}" "$SCORER" --check-sources | cut -c1-300
echo "=== 4/7 build_native.sh: dry run, then the real build with the suffix -test-$TS ==="
NATIVE_RUNG_DRYRUN=1 NATIVE_RUNG_SUFFIX=-test-$TS bash "$HERE/build_native.sh" "$FULL" | cut -c1-200
BL=$B/native-rung-build-test-$TS.log
NATIVE_RUNG_SUFFIX=-test-$TS bash "$HERE/build_native.sh" "$FULL" > "$BL" 2>&1 || { tail -40 "$BL"; echo "test_native_rung.sh: build_native.sh failed, log $BL" >&2; exit 1; }
grep -E '^(COMPILE|IMAGE|BUILT|NATIVE_RUNG=)' "$BL"
PIN=$(sed -n 's/^NATIVE_RUNG=\([^ ]*\) .*/\1/p' "$BL" | tail -1)
[ -n "$PIN" ] || { echo "test_native_rung.sh: no NATIVE_RUNG= line in $BL" >&2; exit 1; }
D=$B/native-rung-$PIN
rc=0; NATIVE_RUNG_SUFFIX=-test-$TS bash "$HERE/build_native.sh" "$FULL" > "$B/native-rung-build-test-$TS.again.log" 2>&1 || rc=$?
[ "$rc" = 2 ] && grep -q 'immutable' "$B/native-rung-build-test-$TS.again.log" || { echo "test_native_rung.sh: the second build_native.sh did not refuse (rc $rc)" >&2; exit 1; }
echo "second build refused (immutable)"
sed -n '1,16p' "$D/BUILD-RECORD.txt" | cut -c1-200
grep '^image_' "$D/BUILD-RECORD.txt" | cut -c1-260
echo "=== 5/7 NBench kernels: the JVM and the three images, pinned to cores 8-11 ==="
KD=$B/native-rung-kernels-test-$TS
mkdir -p "$KD"
taskset -c 8-11 "$JDK/bin/java" --add-modules jdk.incubator.vector --enable-native-access=ALL-UNNAMED -cp "$D/classes" com.humemai.vec.NBench kernels --results "$KD/jvm.jsonl" > /dev/null
for v in vec scalar engine; do taskset -c 8-11 "$D/nbench-$v" kernels --results "$KD/$v.jsonl" > /dev/null; done
"${PY[@]}" - "$KD" <<'EOF'
import json, sys
kd = sys.argv[1]
def row(n):
    return [json.loads(l) for l in open("%s/%s.jsonl" % (kd, n)) if l.startswith("{") and json.loads(l).get("cmd") == "kernels"][-1]
bad = []
for n in ("jvm", "vec", "scalar", "engine"):
    r = row(n)
    print("kernels %-6s runtime %-5s cpus %s vector %s native %s jvm %s lanes %s init %s reason %s" % (n, r["runtime"], r["cpus"], r["kernels_vector"], r["kernels_native"], r["kernels_jvm"], r["kernels_lanes"], r["nk_init"], r["kernels_reason"][:60]))
    if r["cpus"] != 4:
        bad.append("%s sees %s cpus under taskset 8-11 (an image that does not honour the pin: set IMAGE_EXTRA_FLAGS=-XX:ActiveProcessorCount=4 in the run line and the test)" % (n, r["cpus"]))
j, v, s = row("jvm"), row("vec"), row("scalar")
if not (j["runtime"] == "jvm" and j["kernels_jvm"] is True): bad.append("JVM arm has no JVM Vector API kernels")
if not (v["runtime"] == "image" and v["kernels_vector"] is True and v["kernels_native"] is True and v["kernels_lanes"] == 8 and v["nk_init"] == "buildtime"): bad.append("N-V kernels line is not vector/native/8 lanes/buildtime")
if not (s["runtime"] == "image" and s["kernels_vector"] is False): bad.append("N-S kernels line is not scalar")
if bad:
    print("test_native_rung.sh: KERNEL CHECK FAILED: " + "; ".join(bad)); sys.exit(1)
print("kernel switch of every arm as expected")
EOF
echo "=== 6/7 wrapper smoke (NATIVE_RUNG_SMOKE=1) and the scorer on it ==="
SL=$B/native-rung-smoke-$TS.log
NATIVE_RUNG=$PIN NATIVE_RUNG_SMOKE=1 bash "$HERE/run_native_rung.sh" sift128 > "$SL" 2>&1 || { tail -40 "$SL"; echo "test_native_rung.sh: the wrapper smoke failed, log $SL" >&2; exit 1; }
tail -3 "$SL" | cut -c1-250
RD=$(sed -n 's/^run_native_rung.sh: start .* results=\([^ ]*\) sidecars=\(.*\)$/\1/p' "$SL" | head -1)
SD=$(sed -n 's/^run_native_rung.sh: start .* results=\([^ ]*\) sidecars=\(.*\)$/\2/p' "$SL" | head -1)
[ -n "$RD" ] && [ -s "$RD/recall.jsonl" ] && [ -n "$SD" ] || { echo "test_native_rung.sh: no smoke result directory in $SL" >&2; exit 1; }
"${PY[@]}" "$SCORER" --smoke --results "$RD" --sidecars "$SD" --reps 2 --tag own-vector-20261107-fix12-smoke > "$RD/score.md"
grep -q Traceback "$RD/score.md" && { echo "test_native_rung.sh: scorer traceback, see $RD/score.md" >&2; exit 1; }
grep -E '^Runs read' "$RD/score.md"
if grep -E '^- VOID .*(cpus|kernels line|nk_init|tier_failures|layout|loop_adds|fresh_hit_rate|ground truth|binary sha|incomplete)' "$RD/score.md"; then echo "test_native_rung.sh: a smoke run is VOID for a setup reason (above)" >&2; exit 1; fi
[ "$(grep -c '^Runs read: 48,' "$RD/score.md")" = 1 ] || { echo "test_native_rung.sh: expected 48 runs (10 recall + 10 p99 + 28 cold processes), got: $(grep '^Runs read' "$RD/score.md")" >&2; exit 1; }
echo "smoke score (T51 table):"
sed -n '/^## T51/,/^## T52/p' "$RD/score.md" | head -16 | cut -c1-200
echo "smoke cold figures (T55):"
sed -n '/^## T55/,/^## T56/p' "$RD/score.md" | cut -c1-200 | head -14
echo "=== 7/7 NBench J-G1 against Bench at n=3000 (needs a pinned harness build of the SHA) ==="
SHA12=${FULL:0:12}
if [ -s "$B/harness-pinned-$SHA12/PINNED-SOURCES.txt" ]; then
  BR=$B/native-rung-bench-test-$TS
  mkdir -p "$BR"
  TD="tailLimit=1000000000,tailAgeMs=0,maxSegments=1000000,mergeRatePerSec=0"
  PINNED=$SHA12 OWNVEC_RESULTS=$BR OWNVEC_TAG=own-vector-20261107-native-rung-bench-test XMX=2g MEMMAX=3G TIMEOUT=1200 \
    taskset -c 8-11 bash "$STUDY/src/harness/run-pinned.sh" recall --dataset sift128 --n 3000 --nq 50 --mmap 0 --index tier --ctor "$TD,sealEvery=3000" --sweep efSearch=50:100 > /dev/null 2>&1
  "${PY[@]}" - "$BR/recall.jsonl" "$RD/recall.jsonl" <<'EOF'
import json, sys
def rows(p, arm=None):
    out = {}
    for l in open(p):
        if not l.startswith("{"): continue
        r = json.loads(l)
        if r.get("cmd") != "recall" or (arm and (r.get("arm") != arm or r.get("rep") != 1)): continue
        out[int(float(r["sweep_val"]))] = r
    return out
b, n = rows(sys.argv[1]), rows(sys.argv[2], "J-G1")
assert set(b) == set(n) == {50, 100}, (sorted(b), sorted(n))
for ef in (50, 100):
    d = abs(b[ef]["recall10"] - n[ef]["recall10"])
    print("ef %d: Bench recall %.4f, NBench J-G1 recall %.4f, gap %.4f; layout Bench %s, NBench %s" % (ef, b[ef]["recall10"], n[ef]["recall10"], d, b[ef].get("tier_segmentSizes"), n[ef].get("tier_segmentSizes")))
    assert d <= 0.002 + 1e-9 and b[ef].get("tier_segmentSizes") == n[ef].get("tier_segmentSizes"), "NBench and Bench disagree"
print("NBench equals Bench in recall (within 0.002) and layout at n=3000")
EOF
else
  echo "step 7 skipped: no pinned harness build $B/harness-pinned-$SHA12 (build-pinned.sh $SHA12 makes it); NBench against Bench is then to be run by hand later"
fi
echo "test_native_rung.sh: done $(date -Is) build $D smoke results $RD score $RD/score.md"
