"""Generated tables of kit b: the smoke of kit a against the smoke of kit b (search latency per option), and the laptop check of the SQLite cache rule.
Usage: python -I compare.py smoke results/smoke-a.jsonl results/smoke-b.jsonl | python -I compare.py cache results/cache-check-laptop.jsonl"""
import json
import sys


def rows(p):
    return [json.loads(line) for line in open(p) if line.startswith("{")]


def ms(us):
    return f"{us / 1000:.2f}"


mode = sys.argv[1]
if mode == "smoke":
    a = {(r["metric"], r["arm"]): r for r in rows(sys.argv[2])}
    b = {(r["metric"], r["arm"]): r for r in rows(sys.argv[3])}
    print("| metric | arm | kernel before | kernel after | search p50 ms before | after | search p99 ms before | after | recall min before | after |")
    print("|---|---|---|---|---|---|---|---|---|---|")
    for k in sorted(set(a) | set(b)):
        x, y = a.get(k), b.get(k)

        def f(r, key):
            return "-" if r is None else ms(r["search"][key])

        def rec(r):
            return "-" if r is None or not r["checkpoints"] else f"{min(c['recall'] for c in r['checkpoints']):.3f}"

        print(f"| {k[0]} | {k[1]} | {x['kernel'] if x and 'kernel' in x else 'not recorded'} | {y['kernel'] if y else '-'} | {f(x, 'p50_us')} | {f(y, 'p50_us')} | {f(x, 'p99_us')} | {f(y, 'p99_us')} | {rec(x)} | {rec(y)} |")
else:
    print("| arm | page cache MiB | memory map MiB | search p50 ms (static, 100 queries, 100,000 rows) | p99 ms | setting | recall | peak RSS MB | file-backed RSS MB |")
    print("|---|---|---|---|---|---|---|---|---|")
    for r in rows(sys.argv[2]):
        s = [x for x in r["sweep"] if x["setting"] == r["setting"]][0]
        print(f"| {r['arm']} | {r['cache_mib']} | {r['mmap_mib']} | {ms(s['p50_us'])} | {ms(s['p99_us'])} | {r['setting']} | {s['recall']:.3f} | {r['vmhwm_end_kib'] // 1024} | {r['rss_file_end_kib'] // 1024} |")
