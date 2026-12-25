"""Tables of the update test from the result lines of `run_kit.sh` (one JSON object per run). Usage: uv run python -I analyze.py results.jsonl [more.jsonl ...]"""
import json
import statistics
import sys
from collections import defaultdict

runs = []
for p in sys.argv[1:]:
    for line in open(p):
        line = line.strip()
        if line.startswith("{"):
            runs.append(json.loads(line))

def ms(us): return f"{us/1000:.1f}"
def mb(b): return f"{b/1e6:.0f}"
def slowest(r):
    return max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete")), max(r[k]["max_us"] for k in ("search", "add", "update", "delete"))

groups = defaultdict(list)
for r in runs:
    groups[(r.get("metric", "cos"), r["n"], r["mix"], r["arm"] + (" max" if r.get("rate") == 0 else ""))].append(r)

def med(xs):
    xs = [x for x in xs if x is not None]
    return statistics.median(xs) if xs else None

print("## Limits of #723 need 2 (200 operations per second; recall@10 >= 0.95 to the end; search p99 <= 100 ms; slowest operation <= 1 s)\n")
print("Latency is from the scheduled start of each operation (a late operation counts the wait); `service` is the time of the call itself. Median over repetitions where there is more than one; `reps` says how many.\n")
print("| metric | n | mix | arm | reps | stream done | ops/s | recall min | recall end | search p50 / p99 ms (from schedule) | search p50 / p99 ms (service) | slowest op ms (sched / service) | verdict |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|---|")
for (metric, n, mix, arm), rs in sorted(groups.items()):
    r = rs[0]
    rmin = med([min(c["recall"] for c in x["checkpoints"]) if x["checkpoints"] else None for x in rs])
    rend = med([x["checkpoints"][-1]["recall"] if x["checkpoints"] else None for x in rs])
    sp99 = med([x["search"]["sched_p99_us"] for x in rs]); sp50 = med([x["search"]["sched_p50_us"] for x in rs])
    svp50 = med([x['search']['p50_us'] for x in rs]); svp99 = med([x['search']['p99_us'] for x in rs])
    sl = med([slowest(x)[0] for x in rs]); sv = med([slowest(x)[1] for x in rs])
    done = f"{med([x['ops_done'] for x in rs]):.0f}/{r['ops']}"
    no_rate = arm.endswith(" max")  # no fixed rate: the latency limits are limits at 200 operations a second, so they do not apply
    ab = any(x["aborted_at_op"] for x in rs) and not no_rate
    ops = med([x["achieved_ops_s"] for x in rs])
    fails = []
    if ab: fails.append("falls behind 200/s")
    if any(x["violations_deleted_returned"] for x in rs): fails.append("returned deleted rows")
    if any(x["probe_not_found"] for x in rs): fails.append("new row not found at once")
    if rmin is None: fails.append("no checkpoint reached")
    elif rmin < 0.95: fails.append(f"recall {rmin:.3f}")
    if not no_rate and sp99 > 100_000: fails.append("search p99")
    if not no_rate and sl > 1_000_000: fails.append("slowest op")
    verdict = "misses: " + ", ".join(fails) if fails else "meets all"
    if no_rate:
        verdict = "no fixed rate, latency not judged; " + (verdict if fails else "meets the other limits")
    print(f"| {metric} | {n} | {mix} | {arm} | {len(rs)} | {done} | {ops:.0f} | {"-" if rmin is None else f"{rmin:.3f}"} | {"-" if rend is None else f"{rend:.3f}"} | {ms(sp50)} / {ms(sp99)} | {ms(svp50)} / {ms(svp99)} | {ms(sl)} / {ms(sv)} | {verdict} |")

print("\n## Per operation (service time, ms), cost and size\n")
print("| metric | n | mix | arm | add p50 / p99 / max | update p50 / p99 / max | delete p50 / p99 / max | bytes written per changed row (kB) | CPU s per 1,000 ops (all threads) | file MB after load / end | peak RSS MB | probe not found | deleted rows returned |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|---|")
for (metric, n, mix, arm), rs in sorted(groups.items()):
    x = rs[0]
    f = lambda k: f"{ms(x[k]['p50_us'])} / {ms(x[k]['p99_us'])} / {ms(x[k]['max_us'])}"
    print(f"| {metric} | {n} | {mix} | {arm} | {f('add')} | {f('update')} | {f('delete')} | {x['bytes_written_per_changed_row']/1000:.0f} | {x['cpu_s_per_1000_ops']:.1f} | {mb(x['size_after_load'])} / {mb(x['size_end'])} | {max(x['rss_max_stream_kib'], x['vmhwm_end_kib'])/1024:.0f} | {x['probe_not_found']}/{x['probe_checked']} | {x['violations_deleted_returned']} |")

print("\n## Recall at the checkpoints (tenths of the stream); written/n = rows added or updated so far over the starting size\n")
for (metric, n, mix, arm), rs in sorted(groups.items()):
    x = rs[0]
    print(f"- {metric} {n} {mix} {arm}: " + ", ".join(f"{c['recall']:.3f} (w/n {c['written_over_n']:.2f}, idle p99 {ms(c['idle_p99_us'])} ms)" for c in x["checkpoints"]))

print("\n## Static: recall and search latency per setting after the load (100 queries, no writes; setting = L for DiskANN3, ef for tiervec, nprobe for vec1)\n")
print("| metric | n | arm | setting | recall@10 | p50 ms | p99 ms |")
print("|---|---|---|---|---|---|---|")
seen = set()
for (metric, n, mix, arm), rs in sorted(groups.items()):
    base = arm.split("@")[0].split(" ")[0]
    if (metric, n, base) in seen: continue
    seen.add((metric, n, base))
    for s in rs[0]["sweep"]:
        print(f"| {metric} | {n} | {base} | {s['setting']} | {s['recall']:.3f} | {ms(s['p50_us'])} | {ms(s['p99_us'])} |")

print("\n## Rows touched per operation in the DiskANN3 adapter (counted at the provider calls; 0 where the option has no such counter)\n")
print("| metric | n | mix | arm | op | neighbour-list rows read | neighbour-list rows written | vector reads | bytes written per op (kB) |")
print("|---|---|---|---|---|---|---|---|---|")
for (metric, n, mix, arm), rs in sorted(groups.items()):
    if arm.split(" ")[0] not in ("dk", "dk2", "dkn"):
        continue
    x = rs[0]
    for k in ("search", "add", "update", "delete"):
        o = x[k]
        if o["n"]:
            print(f"| {metric} | {n} | {mix} | {arm} | {k} | {o['nbr_reads_per_op']:.1f} | {o['nbr_writes_per_op']:.1f} | {o['vec_reads_per_op']:.1f} | {o['bytes_per_op']/1000:.0f} |")

print("\n## Search latency per tenth of the operations done (service p50 / p99 ms; from the schedule p99 ms), a slow growth shows here, also for a run that stopped\n")
print("| metric | n | mix | arm | kernel | tenth 1 | 2 | 3 | 4 | 5 | 6 | 7 | 8 | 9 | 10 |")
print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
for (metric, n, mix, arm), rs in sorted(groups.items()):
    x = rs[0]
    t = x.get("search_by_tenth")
    if not t:
        continue
    cells = [f"{ms(c['p50_us'])} / {ms(c['p99_us'])} ({ms(c['sched_p99_us'])})" if c["n"] else "-" for c in t]
    print(f"| {metric} | {n} | {mix} | {arm} | {x.get('kernel', '-')} | " + " | ".join(cells) + " |")

print("\n## Waits of the main thread's writes, apart from the work (ms): for the write gate and SQLite's write lock together; the background thread's holds of the gate\n")
print("| metric | n | mix | arm | add wait p50 / p99 / max | update wait p50 / p99 / max | delete wait p50 / p99 / max | add work p50 / p99 / max | background: kind, holds, hold p99 / max ms, passes |")
print("|---|---|---|---|---|---|---|---|---|")
for (metric, n, mix, arm), rs in sorted(groups.items()):
    x = rs[0]
    if "wait_p99_us" not in x["add"]:
        continue
    w = lambda k: f"{ms(x[k]['wait_p50_us'])} / {ms(x[k]['wait_p99_us'])} / {ms(x[k]['wait_max_us'])}"
    bg = x.get("bg")
    bgs = "-" if not bg else f"{bg['kind']}, {bg.get('holds', 0)}, {ms(bg.get('hold_p99_us', 0))} / {ms(bg.get('hold_max_us', 0))}, {bg.get('passes', '-')}"
    print(f"| {metric} | {n} | {mix} | {arm} | {w('add')} | {w('update')} | {w('delete')} | {ms(x['add']['work_p50_us'])} / {ms(x['add']['work_p99_us'])} / {ms(x['add']['work_max_us'])} | {bgs} |")
