"""Tables and the decision of tiervec-hardtail-20261218 (humemai/tiervec#645). Usage: analyze_hardtail.py DIR_OF_JSONL. Nothing is typed."""
import glob, json, statistics as st, sys

rows = {}
for p in sorted(glob.glob(sys.argv[1] + "/*.jsonl")):
    for l in open(p):
        d = json.loads(l)
        if d.get("kind") == "result":
            rows[(d["label"], d["round"])] = d
rounds = sorted({r for _, r in rows})
arms = sorted({a for a, _ in rows}, key=lambda a: int(a[2:]))
cols = ["search_p50_ms", "search_p99_ms", "add_p99_ms", "add_service_p99_ms", "stall_ms_total", "backpressure_waits",
        "cpu_s_per_1000_writes", "rows_built_per_row_written", "peak_tail_rows", "recall_at_10", "wall_s", "searches_scored", "failures"]
print("## Per arm and round\n")
print("| arm | round | " + " | ".join(cols) + " |\n|" + "---|" * (len(cols) + 2))
for a in arms:
    for r in rounds:
        d = rows.get((a, r))
        if d:
            print(f"| {a} | {r} | " + " | ".join(str(d[c]) for c in cols) + " |")
bad = [(k, d) for k, d in rows.items() if d["searches_scored"] <= 0 or d["failures"] != 0]
print(f"\nRows without scored searches or with failed maintenance: {len(bad)}")


def ratio(a, c, r):
    x, y = rows.get((a, r)), rows.get(("hf4", r))
    if not x or not y or not y[c]:
        return None
    return x[c] / y[c]


metrics = ["search_p50_ms", "search_p99_ms", "add_p99_ms", "stall_ms_total", "cpu_s_per_1000_writes", "rows_built_per_row_written", "peak_tail_rows"]
print("\n## Paired ratio to hf4 (same round), median [lowest, highest] over rounds\n")
print("| arm | metric | median | lowest | highest | rounds |\n|---|---|---|---|---|---|")
rat = {}
for a in ("hf2", "hf8"):
    for c in metrics:
        v = [x for x in (ratio(a, c, r) for r in rounds) if x is not None]
        rat[(a, c)] = v
        if v:
            print(f"| {a} | {c} | {st.median(v):.3f} | {min(v):.3f} | {max(v):.3f} | {len(v)} |")


def rdiff(a, r):
    x, y = rows.get((a, r)), rows.get(("hf4", r))
    return None if not x or not y else x["recall_at_10"] - y["recall_at_10"]


def spread(v):
    return (max(v) - min(v)) / st.median(v) if len(v) >= 2 and st.median(v) else 0.0


first3 = rounds[:3]
for c in ("search_p99_ms", "cpu_s_per_1000_writes"):
    for a in ("hf2", "hf8"):
        v = [x for x in (ratio(a, c, r) for r in first3) if x is not None]
        print(f"spread of the first three paired ratios {a} {c}: {spread(v):.3f}" + (" (above 0.05: rounds 4 and 5 count)" if spread(v) > 0.05 else ""))


def med(a, c): v = rat[(a, c)]; return st.median(v) if v else float("nan")
def mx(a, c): v = rat[(a, c)]; return max(v) if v else float("nan")
def mn(a, c): v = rat[(a, c)]; return min(v) if v else float("nan")


print("\n## Decision (rule in the README, fixed before any scored run)\n")
rd = {a: [rdiff(a, r) for r in rounds if rdiff(a, r) is not None] for a in ("hf2", "hf8")}
for a in ("hf2", "hf8"):
    ok = bool(rd[a]) and min(rd[a]) >= -0.005
    print(f"{a} recall within 0.005 of hf4 in every round: {'yes' if ok else 'NO'} (lowest difference {min(rd[a]) if rd[a] else 'n/a'})")
    rd[a] = ok
hf2 = rd["hf2"] and med("hf2", "search_p99_ms") <= 0.90 and mx("hf2", "search_p99_ms") < 1.0 and med("hf2", "add_p99_ms") <= 1.25 and med("hf2", "cpu_s_per_1000_writes") <= 1.25
hf8 = rd["hf8"] and med("hf8", "cpu_s_per_1000_writes") <= 0.80 and mx("hf8", "cpu_s_per_1000_writes") < 1.0 and med("hf8", "search_p99_ms") <= 1.10 and mx("hf8", "add_p99_ms") <= 1.0
print(f"hf2 moves (search p99 median <= 0.90 and every round < 1, add p99 median <= 1.25, CPU median <= 1.25): {'yes' if hf2 else 'no'}")
print(f"hf8 moves (CPU per 1000 writes median <= 0.80 and every round < 1, search p99 median <= 1.10, add p99 never above hf4): {'yes' if hf8 else 'no'}")
print("VERDICT: " + ("both pass; the larger win is stated on the issue" if hf2 and hf8 else "hardTailFactor 2 moves" if hf2 else "hardTailFactor 8 moves" if hf8 else "hardTailFactor stays 4"))
