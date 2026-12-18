"""Generated tables of kit b: the smoke of kit a against the smoke of kit b (search latency per option), and the laptop check of the SQLite cache rule.
Usage: python -I compare.py smoke|waits|mem|cache <files>"""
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
elif mode == "waits":
    # kit b smoke against kit c smoke: the write latency of the DiskANN3 arms, and in kit c what part of it was a wait for the gate or the lock
    a = {(r["metric"], r["arm"]): r for r in rows(sys.argv[2])}
    b = {(r["metric"], r["arm"]): r for r in rows(sys.argv[3])}
    print("| metric | arm | class | latency p50 ms before | after | p99 ms before | after | max ms before | after | wait p99 ms after | wait max ms after | work p99 ms after |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|")
    for k in sorted(set(a) & set(b)):
        if not k[1].startswith(("dk", "tv")):
            continue
        for c in ("add", "update", "delete"):
            x, y = a[k][c], b[k][c]
            print(f"| {k[0]} | {k[1]} | {c} | {ms(x['p50_us'])} | {ms(y['p50_us'])} | {ms(x['p99_us'])} | {ms(y['p99_us'])} | {ms(x['max_us'])} | {ms(y['max_us'])} | {ms(y['wait_p99_us'])} | {ms(y['wait_max_us'])} | {ms(y['work_p99_us'])} |")
elif mode == "mem":
    # the memory record of kit c: SQLite page cache of every connection, RssAnon, and tiervec's own heap bytes
    mib = lambda v: "-" if v is None else f"{v / 1048576:.1f}"
    print("| metric | arm | record | RssAnon MiB | page cache main MiB | page cache background MiB | tiervec heap MiB |")
    print("|---|---|---|---|---|---|---|")
    for r in rows(sys.argv[2]):
        recs = [("after load", r["mem_load"])] + [(f"checkpoint {c['ckpt']}", c["mem"]) for c in r["checkpoints"][-1:]] + [("end", r["mem_end"])]
        for name, m in recs:
            print(f"| {r['metric']} | {r['arm']} | {name} | {m['rss_anon_kib'] / 1024:.1f} | {mib(m['cache_used_main_bytes'])} | {mib(m['cache_used_background_bytes'])} | {mib(m['tiervec_heap_bytes'])} |")
else:
    print("| arm | page cache MiB | memory map MiB | search p50 ms (static, 100 queries, 100,000 rows) | p99 ms | setting | recall | peak RSS MB | file-backed RSS MB |")
    print("|---|---|---|---|---|---|---|---|---|")
    for r in rows(sys.argv[2]):
        s = [x for x in r["sweep"] if x["setting"] == r["setting"]][0]
        print(f"| {r['arm']} | {r['cache_mib']} | {r['mmap_mib']} | {ms(s['p50_us'])} | {ms(s['p99_us'])} | {r['setting']} | {s['recall']:.3f} | {r['vmhwm_end_kib'] // 1024} | {r['rss_file_end_kib'] // 1024} |")
