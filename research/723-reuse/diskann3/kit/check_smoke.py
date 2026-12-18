"""Checks the result lines of the smoke claim: every option has scored rows (a search sweep with recall above 0, ten checkpoints with recall above 0,
operations done, no deleted row returned), and on the small L2 set every option reaches a recall against the truth of its own distance.
Usage: python -I check_smoke.py smoke.jsonl metriccheck.txt"""
import json
import os
import re
import sys

MIN_RECALL = 0.80  # a correctness bar for a set of a few thousand rows, not a limit of the study
bad = []
rows = [json.loads(line) for line in open(sys.argv[1]) if line.startswith("{")]
seen = {}
kernels = {}
for r in rows:
    key = (r["metric"], r["arm"])
    seen[key] = r
    ck = r["checkpoints"]
    if not r["sweep"] or max(s["recall"] for s in r["sweep"]) <= 0:
        bad.append(f"{key}: no scored rows in the search sweep")
    if len(ck) != 10 or any(c["recall"] <= 0 for c in ck):
        bad.append(f"{key}: checkpoints not scored ({len(ck)} of 10, recalls {[c['recall'] for c in ck]})")
    if r["ops_done"] != r["ops"]:
        bad.append(f"{key}: {r['ops_done']} of {r['ops']} operations")
    if r["search"]["n"] == 0 or r["add"]["n"] == 0 or r["delete"]["n"] == 0 or r["update"]["n"] == 0:
        bad.append(f"{key}: an operation kind did not run")
    # the kernel level: every option must run its SIMD kernel (AVX2 and FMA or above) on a host that has it, never a scalar or SSE2 build
    if not r.get("kernel"):
        bad.append(f"{key}: the result line names no kernel")
    elif os.environ.get("EXPECT_AVX2", "1") == "1" and ("scalar" in r["kernel"] or "portable" in r["kernel"]):
        bad.append(f"{key}: kernel {r['kernel']} is below AVX2")
    kernels[(r["metric"], r["arm"])] = r["kernel"]
    if not r.get("cpus_allowed"):
        bad.append(f"{key}: the result line records no core set")
    if len(r.get("search_by_tenth", [])) != 10:
        bad.append(f"{key}: search_by_tenth is not 10 entries")
    if "@" not in r["arm"] and not r.get("target_met"):
        bad.append(f"{key}: the setting never reached recall {r['target']} (best setting {r['setting']}): the settings list is too short")
    if r["violations_deleted_returned"]:
        bad.append(f"{key}: {r['violations_deleted_returned']} deleted rows returned")
    if r["probe_checked"] and r["probe_not_found"] / r["probe_checked"] > 0.05:
        bad.append(f"{key}: {r['probe_not_found']} of {r['probe_checked']} new rows not found right after their write")
    if ck and min(c["recall"] for c in ck) < MIN_RECALL:
        bad.append(f"{key}: recall {min(c['recall'] for c in ck):.3f} below {MIN_RECALL} against the truth of its own distance")
for m in ("cos", "l2"):
    for arm in ("dk", "dk2", "tv", "tvt", "vec1", "vec1@32", "vec1@64", "vec1x", "scan"):
        if (m, arm) not in seen:
            bad.append(f"missing result line: {m} {arm}")
text = open(sys.argv[2]).read()
mm = re.search(r"mean overlap of the top-10 ([0-9.]+)", text)
if not mm or float(mm.group(1)) > 0.5:
    bad.append(f"L2 and cosine top-10 are not different enough on vectors of unequal length: {mm and mm.group(1)}")
if os.environ.get("EXPECT_AVX2", "1") == "1":
    # one level for all options: on a host with AVX2 and FMA no option may report less (a library may go higher, as diskann-wide does with AVX-512)
    print("kernels:", "; ".join(sorted({f"{a}: {k}" for (m, a), k in kernels.items() if m == "cos"})))
for b in bad:
    print("FAIL", b)
print("smoke:", "FAILED" if bad else f"ok, {len(rows)} lines, every option scored")
sys.exit(1 if bad else 0)
