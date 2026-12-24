"""Generated tables of kit b: the smoke of kit a against the smoke of kit b (search latency per option), and the laptop check of the SQLite cache rule.
Usage: python -I compare.py smoke|waits|mem|cache <files>, or tail735 <folder> (tiervec#735)"""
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
elif mode == "tail735":
    # tiervec#735: the arm tvt before (origin/main) and after (the branch), one result line per file; the files are named before-<mix>-<metric>.jsonl and after-<...>
    # usage: compare.py tail735 <results folder> ; prints the latency table, then the time of the parts of a search
    import os

    folder = sys.argv[2]
    lines = {}
    for name in sorted(os.listdir(folder)):
        if name.endswith(".jsonl") and name.split("-")[0] in ("before", "after"):
            which, mix, metric = name[: -len(".jsonl")].split("-")
            lines[(mix, metric, which)] = rows(os.path.join(folder, name))[0]
    print("| mix | metric | build | search work p50 ms | search work p99 ms | search p99 ms (from due) | slowest search ms | slowest operation ms | operations over 1 s | lowest recall@10 | ops done |")
    print("|---|---|---|---|---|---|---|---|---|---|---|")
    for (mix, metric, which), r in sorted(lines.items()):
        s = r["search"]
        worst = max(r[k]["sched_max_us"] for k in ("search", "add", "update", "delete"))
        over = sum(r[k]["over_1s"] for k in ("search", "add", "update", "delete"))
        rec = min(c["recall"] for c in r["checkpoints"])
        print(f"| {mix} | {metric} | {which} | {ms(s['work_p50_us'])} | {ms(s['work_p99_us'])} | {ms(s['sched_p99_us'])} | {ms(s['sched_max_us'])} | {ms(worst)} | {over} | {rec:.3f} | {r['ops_done']} |")
    print()
    print("Time of the parts of a search, microseconds, mean over the searches of the stream. `tail_read` includes the build of the flat index in the after rows (one pass); `begin` and `end` are the savepoint and what the parts leave. `misses` are page cache misses of the main connection per search.")
    print()
    print("| mix | metric | build | searches | group | total | tail_read | flat_build | hidden | segments | graph | flat_scan | begin + end | misses |")
    print("|---|---|---|---|---|---|---|---|---|---|---|---|---|---|")
    for (mix, metric, which), r in sorted(lines.items()):
        p = r.get("profile")
        if not p:
            continue
        for grp, label in (("p50_and_below", "median and below"), ("slowest_1pct", "slowest 1%"), ("all", "all")):
            g = p[grp]
            print(f"| {mix} | {metric} | {which} | {g['n']} | {label} | {g['total_us']:.0f} | {g['tail_read_us']:.0f} | {g['flat_build_us']:.0f} | {g['hidden_us']:.0f} | {g['segments_us']:.0f} | {g['graph_us']:.0f} | {g['flat_scan_us']:.0f} | {g['begin_us'] + g['end_us']:.0f} | {g['misses']:.1f} |")
    print()
    print("Demand on one core by the searches: searches per second times the mean elapsed time of a search (all searches, waits included), at the rate of the mix (200 operations per second).")
    print()
    print("| mix | metric | build | searches per second | mean time of a search ms | demand on one core (elapsed time) |")
    print("|---|---|---|---|---|---|")
    share = {"read": 0.8, "write": 0.11}
    for (mix, metric, which), r in sorted(lines.items()):
        p = r.get("profile")
        if not p:
            continue
        per_s = 200 * share[mix]
        mean = p["all"]["total_us"] / 1000
        print(f"| {mix} | {metric} | {which} | {per_s:.0f} | {mean:.2f} | {per_s * mean / 1000:.2f} |")
elif mode == "write735":
    # the cost of the extra manifest update per host write (tiervec#735): the work time of add, update and delete, build A (argv 2) against build B (argv 3),
    # one result line each; the work time has the waits for the gate and the lock taken out
    x, y = rows(sys.argv[2])[0], rows(sys.argv[3])[0]
    print("| class | n A | n B | work p50 us A | B | work p99 us A | B | bytes written per changed row A | B |")
    print("|---|---|---|---|---|---|---|---|---|")
    for c in ("add", "update", "delete"):
        print(f"| {c} | {x[c]['n']} | {y[c]['n']} | {x[c]['work_p50_us']} | {y[c]['work_p50_us']} | {x[c]['work_p99_us']} | {y[c]['work_p99_us']} | {x[c]['bytes_per_op']} | {y[c]['bytes_per_op']} |")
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
