"""Judge of the checkpoint226 kit (rules: PREREG.md). Subcommands (all print to stdout):
  run FILE TIERS           validity of one run: `clean` or `invalid: <reasons>`
  clean-count DIR ROWS TIERS  number of clean runs of one size in DIR (runs/)
  report OUT MODE          the verdict tables of a launch; MODE smoke prints validity only and no figure
The limits below are the ones of PREREG.md; a change is a new study."""
import glob
import json
import os
import statistics
import sys

CASES = ["unchangedOwn", "afterAdd", "unchangedAfterAdd", "closeA", "openA", "unchangedOpen", "afterAddOpen", "closeB"]
SIZES = [20, 200, 2000]
AA_LIMIT = 1.10  # odd against even tiers, p50 of every case, in one run
SPREAD_LIMIT = 1.25  # largest against smallest p50 of a case over the clean runs of a size
MIN_CLEAN = 3
BAR_MS = 20.0  # the bar of #165: checkpoint p50 plus close p50
BAR_PAIRS = {"after one add": ("afterAdd", "closeA"), "unchanged": ("unchangedAfterAdd", "closeA")}


def p(xs, q):
    a = sorted(xs)
    return a[int((len(a) - 1) * q)]


def load(path):
    return json.load(open(path))


def judge(r, tiers):
    why = []
    if not r.get("ok"):
        why.append("run did not finish")
    if r.get("tiers") != tiers:
        why.append(f"tiers {r.get('tiers')} != {tiers}")
    if r.get("throttleCoreMs", 1) != 0:
        why.append(f"core throttle grew by {r.get('throttleCoreMs')} ms")
    if r.get("throttlePackageMs", 1) != 0:
        why.append(f"package throttle grew by {r.get('throttlePackageMs')} ms")
    ns = r.get("nsByTier", {})
    for c in CASES:
        v = ns.get(c, [])
        if len(v) != tiers or len(v) < 2:
            why.append(f"{c}: {len(v)} samples")
            continue
        a, b = p(v[0::2], 0.5), p(v[1::2], 0.5)
        if max(a, b) > AA_LIMIT * min(a, b):
            why.append(f"A/A {c}: odd {a / 1e6:.3f} ms, even {b / 1e6:.3f} ms")
    return why


def runs_of(d, rows):
    out = []
    for f in sorted(glob.glob(os.path.join(d, f"r{rows}.run*.json"))):
        out.append((os.path.basename(f), load(f)))
    return out


def main():
    cmd = sys.argv[1]
    if cmd == "run":
        why = judge(load(sys.argv[2]), int(sys.argv[3]))
        print("clean" if not why else "invalid: " + "; ".join(why))
    elif cmd == "clean-count":
        n = 0
        for _, r in runs_of(sys.argv[2], sys.argv[3]):
            n += not judge(r, int(sys.argv[4]))
        print(n)
    elif cmd == "report":
        report(sys.argv[2], sys.argv[3])
    else:
        sys.exit(2)


def report(out, mode):
    runs_dir = os.path.join(out, "runs")
    print(f"# checkpoint226 {mode}\n")
    if mode == "smoke":
        print("SMOKE: a setup check, not a result. Validity only; no figure is printed.\n")
    tiers = int(os.environ["KIT_TIERS"])
    sizes = sorted({int(os.path.basename(f).split(".")[0][1:]) for f in glob.glob(os.path.join(runs_dir, "r*.run*.json"))})
    cells = {}
    print("## Runs\n\n| size | run | cpus | throttle core ms | throttle package ms | verdict |\n|---|---|---|---:|---:|---|")
    for s in sizes:
        for name, r in runs_of(runs_dir, s):
            why = judge(r, tiers)
            print(f"| {s} | {name.split('.')[1]} | {r.get('cpusAllowed')} | {r.get('throttleCoreMs')} | {r.get('throttlePackageMs')} | {'clean' if not why else 'INVALID: ' + '; '.join(why)} |")
            if not why:
                cells.setdefault(s, []).append(r)
    if mode == "smoke":
        return
    print("\n## Checkpoint, close and open, p50 and p99 in ms (median over clean runs)\n")
    print("| rows | case | clean runs | p50 | p99 | p50 largest/smallest | read |\n|---:|---|---:|---:|---:|---:|---|")
    read = {}
    for s in SIZES:
        rs = cells.get(s, [])
        for c in CASES:
            if not rs:
                print(f"| {s} | {c} | 0 | - | - | - | NOT READ |")
                continue
            p50s = [p(r["nsByTier"][c], 0.5) / 1e6 for r in rs]
            p99s = [p(r["nsByTier"][c], 0.99) / 1e6 for r in rs]
            spread = max(p50s) / min(p50s)
            ok = len(rs) >= MIN_CLEAN and spread <= SPREAD_LIMIT
            read[(s, c)] = (ok, statistics.median(p50s))
            if ok:
                print(f"| {s} | {c} | {len(rs)} | {statistics.median(p50s):.3f} | {statistics.median(p99s):.3f} | {spread:.2f} | read |")
            else:
                print(f"| {s} | {c} | {len(rs)} | - | - | {spread:.2f} | NOT READ |")
    print(f"\n## Bar of #165: checkpoint p50 plus close p50 at most {BAR_MS:.0f} ms\n")
    print("| rows | state | checkpoint p50 | close p50 | sum | verdict |\n|---:|---|---:|---:|---:|---|")
    for s in SIZES:
        for label, (cp, cl) in BAR_PAIRS.items():
            a, b = read.get((s, cp), (False, 0)), read.get((s, cl), (False, 0))
            if a[0] and b[0]:
                t = a[1] + b[1]
                print(f"| {s} | {label} | {a[1]:.3f} | {b[1]:.3f} | {t:.3f} | {'UNDER' if t <= BAR_MS else 'OVER'} |")
            else:
                print(f"| {s} | {label} | - | - | - | NOT READ |")


if __name__ == "__main__":
    main()
