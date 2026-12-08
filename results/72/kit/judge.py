"""Judge of the sq8-72 kit (rules: PREREG.md). Subcommands (all print to stdout):
  clean-pairs RUNS_DIR SET KIND   number of clean pairs (both arms of one round) of a data set and kind (jvm or native)
  report OUT MODE                 the verdict tables of a launch; MODE smoke prints validity only and no figure
The limits below are those of PREREG.md; a change is a new study."""
import glob
import json
import os
import random
import re
import statistics
import sys

TARGETS = ["0.95", "0.99"]
RATIO_LIMIT = 0.90  # the faster side at 0.90 or lower of the other
MIN_PAIRS = 5
BOOT = 20000
SEED = 72


def kv(line):
    return dict(re.findall(r"(\w+)=(\[.*?\]\]|\S+)", line))


def parse(path):
    r = {"matched": {}, "layout": [], "search": {}}
    for line in open(path):
        if line.startswith("MATCHED "):
            d = kv(line)
            r["matched"][d["target"]] = d
        elif line.startswith("LAYOUT "):
            r["layout"] = re.findall(r"SegmentLayout\[rows=(\d+), hidden=(\d+), mapped=(\w+), sq8=(\w+)\]", line)
        elif line.startswith("MEMORY-INDEX "):
            r["searchBytes"] = float(kv(line)["searchBytes"])
        elif line.startswith("MEMORY afterBuild"):
            r["heapAfterBuildMB"] = float(kv(line)["heapUsedMB"])
        elif line.startswith("MEMORY end"):
            r["rssPeakMB"] = float(kv(line)["rssPeakMB"])
        elif line.startswith("BUILD load="):
            r["buildSeconds"] = float(kv(line)["settledSeconds"])
        elif line.startswith("SEARCH kind=unfiltered") and kv(line).get("ef") == "100":
            r["recall100"] = float(kv(line)["recall"])
        elif line.startswith("BENCH-SUMMARY"):
            r["summary"] = kv(line)
    return r


def arm_run(base):
    meta = json.load(open(base + ".meta.json"))
    if not os.path.exists(base + ".txt"):
        return meta, None
    return meta, parse(base + ".txt")


def arm_why(arm, meta, r):
    why = []
    if meta["rc"] != 0 or r is None:
        return [f"{arm}: run failed (rc {meta['rc']})"]
    if r.get("summary", {}).get("status") != "OK":
        why.append(f"{arm}: BENCH-SUMMARY is not OK")
    if meta["throttle_core_ms"] != 0 or meta["throttle_package_ms"] != 0:
        why.append(f"{arm}: throttle grew (core {meta['throttle_core_ms']} ms, package {meta['throttle_package_ms']} ms)")
    if meta.get("cpus_end") != meta["cpus"]:
        why.append(f"{arm}: the cpus of the launcher changed from {meta['cpus']} to {meta.get('cpus_end')}")
    if len(r["layout"]) != 1:
        why.append(f"{arm}: {len(r['layout'])} segments, one sealed graph expected")
    elif r["layout"][0][3] != ("true" if arm == "sq8" else "false"):
        why.append(f"{arm}: sq8 of the layout is {r['layout'][0][3]}")
    if set(r["matched"]) != set(TARGETS):
        why.append(f"{arm}: MATCHED lines for {sorted(r['matched'])}")
    return why


def pairs_of(runs_dir, data, dset, kind):
    out = []
    rounds = sorted({int(m.group(1)) for f in glob.glob(os.path.join(runs_dir, f"{data}-{dset}.{kind}.round*.meta.json"))
                     for m in [re.search(r"round(\d+)\.", f)] if m})
    for n in rounds:
        base = os.path.join(runs_dir, f"{data}-{dset}.{kind}.round{n}")
        if not (os.path.exists(base + ".fp32.meta.json") and os.path.exists(base + ".sq8.meta.json")):
            continue
        mf, rf = arm_run(base + ".fp32")
        ms, rs = arm_run(base + ".sq8")
        why = arm_why("fp32", mf, rf) + arm_why("sq8", ms, rs)
        if not why and rf["layout"][0][2] != rs["layout"][0][2]:
            why.append(f"the arms differ in storage (mapped fp32 {rf['layout'][0][2]}, sq8 {rs['layout'][0][2]}): AUTO chose differently")
        out.append((n, why, rf, rs, mf))
    return out


def datasets(runs_dir):
    s = set()
    for f in glob.glob(os.path.join(runs_dir, "*.meta.json")):
        m = json.load(open(f))
        s.add((m["data"], m["set"], m["kind"], m["rows"]))
    return sorted(s)


def boot_ci(xs):
    rng = random.Random(SEED)
    meds = sorted(statistics.median(rng.choices(xs, k=len(xs))) for _ in range(BOOT))
    return meds[int(0.025 * BOOT)], meds[int(0.975 * BOOT) - 1]


def verdict(ratios):
    med = statistics.median(ratios)
    lo, hi = boot_ci(ratios)
    if med <= RATIO_LIMIT and hi < 1.0:
        v = "sq8 FASTER"
    elif med >= 1 / RATIO_LIMIT and lo > 1.0:
        v = "sq8 SLOWER"
    else:
        v = "no speed claim"
    return med, lo, hi, v


def report(out, mode):
    runs_dir = os.path.join(out, "runs")
    print(f"# sq8-72 {mode}\n")
    if mode == "smoke":
        print("SMOKE: a setup check, not a result. Validity only; no figure is printed.\n")
    print("## Pairs\n\n| data | set | kind | round | verdict of the pair |\n|---|---|---|---:|---|")
    cells = {}
    for data, dset, kind, rows in datasets(runs_dir):
        for n, why, rf, rs, _ in pairs_of(runs_dir, data, dset, kind):
            print(f"| {data} | {dset} | {kind} | {n} | {'clean' if not why else 'INVALID: ' + '; '.join(why)} |")
            if not why:
                cells.setdefault((data, dset, kind), []).append((rf, rs))
    if mode == "smoke":
        return
    print(f"\n## Speed at matched recall@10 (clean pairs needed: {MIN_PAIRS})\n")
    print("| data | set | kind | target | clean pairs | efs fp32 / sq8 | p50 us fp32 | p50 us sq8 | median ratio sq8/fp32 | 95% interval | verdict |\n|---|---|---|---|---:|---|---:|---:|---:|---|---|")
    for key, prs in sorted(cells.items()):
        for t in TARGETS:
            sts = {(rf["matched"][t]["status"], rs["matched"][t]["status"]) for rf, rs in prs}
            if len(prs) < MIN_PAIRS:
                print(f"| {key[0]} | {key[1]} | {key[2]} | {t} | {len(prs)} | - | - | - | - | - | NO VERDICT (fewer than {MIN_PAIRS} clean pairs) |")
                continue
            if sts != {("ok", "ok")}:
                print(f"| {key[0]} | {key[1]} | {key[2]} | {t} | {len(prs)} | - | - | - | - | - | NOT JUDGED (status {sorted(sts)}) |")
                continue
            ratios = [float(rs["matched"][t]["p50us"]) / float(rf["matched"][t]["p50us"]) for rf, rs in prs]
            med, lo, hi, v = verdict(ratios)
            f50 = statistics.median(float(rf["matched"][t]["p50us"]) for rf, _ in prs)
            s50 = statistics.median(float(rs["matched"][t]["p50us"]) for _, rs in prs)
            efs = f"{statistics.median(float(rf['matched'][t]['efHi']) for rf, _ in prs):.0f} / {statistics.median(float(rs['matched'][t]['efHi']) for _, rs in prs):.0f}"
            print(f"| {key[0]} | {key[1]} | {key[2]} | {t} | {len(prs)} | {efs} | {f50:.1f} | {s50:.1f} | {med:.3f} | {lo:.3f} to {hi:.3f} | {v} |")
    print("\n## Reported without a verdict (medians over clean pairs)\n")
    print("| data | set | kind | arm | search bytes MB | heap after build MB | RSS peak MB | build s | recall@10 at ef 100 | p99 us at 0.95 | p99 us at 0.99 |\n|---|---|---|---|---:|---:|---:|---:|---:|---:|---:|")
    for key, prs in sorted(cells.items()):
        for arm, idx in (("fp32", 0), ("sq8", 1)):
            rr = [p[idx] for p in prs]
            m = lambda k: statistics.median(r[k] for r in rr)  # noqa: E731
            p99 = lambda t: statistics.median(float(r["matched"][t]["p99us"]) for r in rr)  # noqa: E731
            print(f"| {key[0]} | {key[1]} | {key[2]} | {arm} | {m('searchBytes') / 1e6:.0f} | {m('heapAfterBuildMB'):.0f} | {m('rssPeakMB'):.0f} | {m('buildSeconds'):.0f} | {m('recall100'):.4f} | {p99('0.95'):.1f} | {p99('0.99'):.1f} |")


def main():
    cmd = sys.argv[1]
    if cmd == "clean-pairs":
        n = 0
        for data, dset, kind, _ in datasets(sys.argv[2]):
            if dset == sys.argv[3] and kind == sys.argv[4]:
                n = sum(1 for _, why, *_ in pairs_of(sys.argv[2], data, dset, kind) if not why)
        print(n)
    elif cmd == "report":
        report(sys.argv[2], sys.argv[3])
    else:
        sys.exit(2)


if __name__ == "__main__":
    main()
