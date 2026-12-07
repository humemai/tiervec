"""Reads results/*.txt of tiervec-measure-20261112 and prints the tables of the README (scripted reporting, nothing is typed by hand).

usage: uv run python -I report.py [RESULTS_DIR]      (default: results/ beside this file)

Probe files (probe-jdk<V>-seed<S>.txt): per run and mode, the `RYW SUMMARY` line (probes, misses). Per mode, the pooled rate over the runs that reached
the target of 200,000 probes (a run below it is TRUNCATED and listed apart), with a normal 95 percent interval on the count (the count is about 188 to 636, so
the normal approximation is fine), and the reading rule of README section 4.1.
Bench files (bench-jdk<V>-run<N>.txt): per jdk and per line of `GraphTest bench`, the median, min and max over the runs.
"""
import math
import re
import statistics
import sys
from collections import defaultdict
from pathlib import Path

HERE = Path(__file__).resolve().parent
RES = Path(sys.argv[1]) if len(sys.argv) > 1 else HERE / "results"
TARGET = 200_000
CI_LOW, CI_HIGH = 1.2e-4, 4.0e-4  # docs/STATUS.md "Graph self-search recall": per probe, at 100,000 to 200,000 vectors, default ef
BAND_LOW, BAND_HIGH = CI_LOW / 2, CI_HIGH * 2  # README 4.1: a factor of 2 either side of the table's range

SUM = re.compile(r"^RYW SUMMARY mode=(\S+) jdk=(\S+) seed=(\d+) probes=(\d+) misses=(\d+) rate=\S+ inserts=(\d+) size=(\d+) .*elapsed=([\d.]+)s")


def probe_report():
    rows = []
    for p in sorted(RES.glob("probe-jdk*-seed*.txt")):
        m = re.match(r"probe-jdk(\d+)-seed(\d+)\.txt", p.name)
        if not m:
            continue
        jdk, seed = m.group(1), m.group(2)
        text = p.read_text(errors="replace")
        for line in text.splitlines():
            s = SUM.match(line)
            if s:
                rows.append((s.group(1), jdk, seed, int(s.group(4)), int(s.group(5)), float(s.group(8))))
    if not rows:
        print("probe: no result files")
        return
    print("== (1) graph self-search probe, per run (mode, jdk, seed, probes, misses, rate, elapsed s)")
    for r in sorted(rows):
        print(f"  {r[0]:34s} jdk{r[1]} seed{r[2]:>4s} probes={r[3]:>7d} misses={r[4]:>4d} rate={r[4] / max(1, r[3]):.2e} elapsed={r[5]:.0f}s{'  TRUNCATED' if r[3] < TARGET else ''}")
    print("== pooled per mode (runs that reached the target only)")
    by = defaultdict(lambda: [0, 0, 0])
    for mode, jdk, seed, probes, misses, el in rows:
        if probes >= TARGET:
            by[mode][0] += probes
            by[mode][1] += misses
            by[mode][2] += 1
    verdict_ok = True
    rates = {}
    for mode in sorted(by):
        pr, ms, runs = by[mode]
        rate = ms / pr
        half = 1.96 * math.sqrt(ms) / pr if ms else 0.0
        rates[mode] = rate
        inside = BAND_LOW <= rate <= BAND_HIGH
        verdict_ok &= inside
        print(f"  {mode:34s} runs={runs} probes={pr} misses={ms} rate={rate:.2e} (95% +-{half:.1e}) inside {BAND_LOW:.1e}..{BAND_HIGH:.1e}: {inside}")
    m4 = [k for k in rates if k.startswith("4-")]
    if m4 and len(rates) == 4:
        lowest = min(rates, key=rates.get)
        print(f"  mode 4 is the lowest: {lowest == m4[0]} (the rule wants False)")
        verdict_ok &= lowest != m4[0]
    print(f"  READING (README 4.1): {'CONSISTENT with the table' if verdict_ok and len(rates) == 4 else 'DIFFERS from the table, or incomplete'}")
    # determinism of the single-thread modes between the two JDKs, per seed (information)
    print("== single-thread modes: misses per seed on JDK 25 and JDK 21 (CI saw equal counts per seed in mode 4)")
    tab = defaultdict(dict)
    for mode, jdk, seed, probes, misses, el in rows:
        if mode.startswith(("3-", "4-")):
            tab[(mode, seed)][jdk] = misses
    for k in sorted(tab):
        v = tab[k]
        print(f"  {k[0]:34s} seed {k[1]:>4s}: jdk25={v.get('25')} jdk21={v.get('21')} equal={v.get('25') == v.get('21')}")


BUILD = re.compile(r"BENCH n=(\d+) dim=(\d+) threads=(\d+) build=([\d.]+)s \((\d+) inserts/s\) bytesHeld=([\d.]+) MB")
QUERY = re.compile(r"BENCH n=(\d+) ef=(\d+)\s+recall@10=([\d.]+) p50=(\d+) us p99=(\d+) us")
SEAL = re.compile(r"BENCH sealed in (\d+) ms, bytes ([\d.]+) MB")
SQUERY = re.compile(r"BENCH sealed n=(\d+) ef=(\d+)\s+recall@10=([\d.]+) p50=(\d+) us p99=(\d+) us")


def bench_report():
    vals = defaultdict(lambda: defaultdict(list))  # (jdk) -> label -> [values]
    runs = defaultdict(set)
    for p in sorted(RES.glob("bench-jdk*-run*.txt")):
        m = re.match(r"bench-jdk(\d+)-run(\d+)\.txt", p.name)
        if not m:
            continue
        jdk, run = m.group(1), m.group(2)
        text = p.read_text(errors="replace")
        if not re.search(r"^RESULT checks=\d+ failures=0", text, re.M):
            print(f"bench: {p.name} has no clean RESULT line, skipped")
            continue
        runs[jdk].add(run)
        test = ""
        for line in text.splitlines():
            if line.startswith("TEST "):
                test = line[5:].strip()
                continue
            b = BUILD.search(line)
            if b:
                lab = f"{test}: n={b.group(1)} threads={b.group(3)}"
                vals[jdk][lab + " build s"].append(float(b.group(4)))
                vals[jdk][lab + " inserts/s"].append(float(b.group(5)))
                vals[jdk][lab + " bytesHeld MB"].append(float(b.group(6)))
                continue
            q = QUERY.search(line)
            if q:
                lab = f"{test}: n={q.group(1)} ef={q.group(2)}"
                vals[jdk][lab + " recall@10"].append(float(q.group(3)))
                vals[jdk][lab + " p50 us"].append(float(q.group(4)))
                vals[jdk][lab + " p99 us"].append(float(q.group(5)))
                continue
            s = SEAL.search(line)
            if s:
                vals[jdk][f"{test}: seal ms"].append(float(s.group(1)))
                continue
            sq = SQUERY.search(line)
            if sq:
                lab = f"{test}: sealed n={sq.group(1)} ef={sq.group(2)}"
                vals[jdk][lab + " recall@10"].append(float(sq.group(3)))
                vals[jdk][lab + " p50 us"].append(float(sq.group(4)))
                vals[jdk][lab + " p99 us"].append(float(sq.group(5)))
    if not vals:
        print("bench: no result files")
        return
    print("== (2) GraphTest bench: median [min .. max] over the clean runs")
    for jdk in sorted(vals):
        print(f"-- jdk {jdk}: {len(runs[jdk])} runs ({','.join(sorted(runs[jdk]))})")
        for lab in vals[jdk]:
            v = vals[jdk][lab]
            print(f"  {lab:70s} n={len(v)} median={statistics.median(v):.4g} [{min(v):.4g} .. {max(v):.4g}]")
    if "25" in vals and "21" in vals:
        print("== jdk 25 over jdk 21, ratio of medians where both ran (README 4.2: a ratio of 1.3 or more with disjoint ranges is called directional, else no difference is claimed)")
        for lab in vals["25"]:
            if lab in vals["21"] and (lab.endswith(" build s") or lab.endswith(" p50 us") or lab.endswith(" inserts/s")):
                a, b = vals["25"][lab], vals["21"][lab]
                disjoint = max(a) < min(b) or max(b) < min(a)
                print(f"  {lab:70s} ratio={statistics.median(a) / statistics.median(b):.2f} ranges disjoint={disjoint}")


if __name__ == "__main__":
    probe_report()
    bench_report()
