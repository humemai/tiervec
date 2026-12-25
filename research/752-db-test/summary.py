#!/usr/bin/env python3
"""Table of `dbtest run` result lines. Refuses to mix harness versions or groups (size, stream, settings)."""

import json
import sys

GROUP = ("version", "n", "ops", "seed", "mix", "rate", "threads", "sync", "metric", "save_every", "sqlite", "pool")


def rss(rest):
    return rest["rss_mb"]


def row(r, base):
    s, ph, b = r["stream"], r["stream"]["phase"], r["build"]["phase"]
    rb = (r.get("rebuild_under_load") or {}).get("phase") or {}
    reopen = (r.get("open_after_close") or {}).get("phase") or {}
    own = r["driver"]["rss_mb"]  # the benchmark's own memory before the engine opens
    out = {
        "rest MB": rss(r["rest"]) - own,
        "build peak MB": b["rss_peak_mb"] - own,
        "writes peak MB": ph["rss_peak_mb"] - own,
        "rebuild peak MB": rb["rss_peak_mb"] - own if rb else "n/a",
        "reopen peak MB, whole process": reopen.get("rss_peak_mb"),
        "cgroup peak MB": ph["cgroup_peak_mb"],
        "CPU user+sys s": ph["cpu_user_s"] + ph["cpu_system_s"] - ph["cpu_checks_s"],
        "disk MB": r["size"]["disk_total_bytes"] / 1e6,
        "written MB": ph["write_bytes"] / 1e6,
    }
    if base is not None:
        for k, v in base.items():
            if out.get(k) is not None and v is not None:
                out[k] = f"{out[k]:.0f} (+{out[k] - v:.0f})"
    for k, name in (("add", "add"), ("update", "upd"), ("delete", "del"), ("search", "search")):
        x = s[k]
        out[f"{name} p50/p99/max ms"] = "/".join(f"{x[f'sched_{q}_us'] / 1000:.1f}" for q in ("p50", "p99", "max"))
    none = r["mode"] == "none"
    out["recall min"] = "n/a" if none else f"{r['recall_min']:.3f}"
    vis = r.get("visibility") or {}
    out["visibility misses"] = "n/a" if none else sum(sum(v.values()) for k, v in vis.items() if isinstance(v, dict))
    checks = r.get("checks") or {}
    opens = [o for o in [r.get("open_after_close"), *(r.get("kill") or [])] if o]
    lost = sum(o["committed_rows_wrong"] + o["rows_not_committed"] if "rows_not_committed" in o else o["committed_rows_wrong"] for o in opens)
    out["stopped early"] = f"YES at {s['ops_done']}" if s["aborted"] else "no"
    out["meets limits"] = "n/a" if none else ("yes" if r["meets_limits"] else "NO")
    out["rollback, mixed txn"] = "n/a" if none else ("ok" if checks and all(checks.values()) else "FAILED")
    out["opens: rows wrong or deleted returned"] = "n/a" if none else lost + sum(o["deleted_returned"] for o in opens)
    return {k: (f"{v:.0f}" if isinstance(v, float) else v) for k, v in out.items()}


def main(paths):
    rows = [json.loads(x) for p in paths for x in open(p) if x.strip()]
    groups = {tuple(r.get(k) for k in GROUP) for r in rows}
    if len(groups) != 1:
        sys.exit("refused: lines of different versions or groups: " + "; ".join(str(dict(zip(GROUP, g))) for g in groups))
    print(dict(zip(GROUP, next(iter(groups)))))
    baseline = next((r for r in rows if r["mode"] == "none"), None)
    base = None
    if baseline:
        own = baseline["driver"]["rss_mb"]
        ph = baseline["stream"]["phase"]
        base = {
            "rest MB": rss(baseline["rest"]) - own,
            "build peak MB": baseline["build"]["phase"]["rss_peak_mb"] - own,
            "writes peak MB": ph["rss_peak_mb"] - own,
            "CPU user+sys s": ph["cpu_user_s"] + ph["cpu_system_s"] - ph["cpu_checks_s"],
            "disk MB": baseline["size"]["disk_total_bytes"] / 1e6,
            "written MB": ph["write_bytes"] / 1e6,
        }
    table = [row(r, None if r is baseline else base) for r in rows]
    print("\n| measure | " + " | ".join(r["engine"] for r in rows) + " |")
    print("|---" * (len(rows) + 1) + "|")
    for k in table[0]:
        print(f"| {k} | " + " | ".join(str(t[k]) for t in table) + " |")


if __name__ == "__main__":
    main(sys.argv[1:])
