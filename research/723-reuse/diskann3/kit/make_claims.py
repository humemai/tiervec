"""Writes claims.tsv of the kit: one row per claim with the estimate of cpu cores, memory (GB), disk (GB), hours, and the timed flag.
The estimates come from the laptop runs of the program (busy laptop, not results): peak RSS at 100k per arm, hours = operations / rate + load.
Usage: python -I make_claims.py out.tsv"""
import sys

# `make_claims.py out.tsv STUDY tv735 [cache-tests]` writes the claims of the kit of tiervec#735: the tiervec arm at 100,000 rows, both mixes, both
# distances, and what it needs. Three runs of one claim are three queueings of the same name, one after another (they share a work folder).
STUDY = "reuse-723-20261220e"
TV735 = len(sys.argv) > 3 and sys.argv[3] == "tv735"
if len(sys.argv) > 2:
    STUDY = sys.argv[2]
RATE = 200
OPS = {("write", "100k"): 150000, ("read", "100k"): 625000, ("write", "1m"): 600000, ("read", "1m"): 600000}
ROWS = {"100k": 1e5, "1m": 1e6}
# peak RSS GB at 100k (laptop observation), growth to 1M about 10x the data part plus the process
RSS100 = {"dk": 0.3, "dk2": 0.3, "dkn": 0.3, "tv": 1.6, "tvt": 1.9, "tvd": 1.9, "vec1": 0.1, "vec1a": 0.1, "vec1b": 0.1, "vec1x": 0.3, "scan": 0.3}
RSS1M = {"dk": 1.5, "dk2": 1.5, "dkn": 1.5, "tv": 9.0, "tvt": 10.0, "tvd": 10.0, "vec1": 0.5, "vec1a": 0.5, "vec1b": 0.5, "vec1x": 3.2, "scan": 3.2}
CPU = {"dk": 3, "dk2": 3, "dkn": 3, "tv": 3, "tvt": 3, "tvd": 3, "vec1": 3, "vec1a": 3, "vec1b": 3, "vec1x": 3, "scan": 3}  # every timed claim needs 3 physical cores (run_ab.sh refuses fewer): a stream thread, background work, vec1 nthread 2
# hours to load one template of DiskANN3 (serial inserts, ~19 ms each on a busy laptop) and of the other arms (bulk)
LOAD_DK = {"100k": 0.5, "1m": 12.0}
LOAD_OTHER = {"100k": 0.1, "1m": 1.0}
FILE_GB100 = {"dk": 0.9, "dk2": 1.7, "dkn": 0.9, "tv": 1.1, "tvt": 1.2, "tvd": 1.2, "vec1": 0.9, "vec1a": 0.9, "vec1b": 0.9, "vec1x": 0.9, "scan": 0.9}

rows = []
def add(out, cpu, mem, disk, hours, timed, after="", note="", wave=0):
    assert len(out) <= 30, out
    rows.append((STUDY, out, cpu, mem, disk, round(hours, 2), "true" if timed else "false", after, note, wave))

if TV735:
    add("build", 3, 4, 8, 0.4, False, wave=1, note="cargo build --release --locked of the program, with vec1.c and bundled SQLite")
    add("smoke", 3, 2, 2, 0.2, False, "build", "tv and tvt, cosine and L2, 3,000 rows, 2,000 operations; check_smoke.py asserts scored rows, kernels, the pin and the waits", 2)
    if len(sys.argv) > 4 and sys.argv[4] == "cache-tests":
        add("cache-tests", 3, 3, 2, 0.3, False, "build", "tests of what a search keeps: rollback, savepoint, other connection and process, older snapshot, drop, reopen, random stream against a cold handle", 2)
    names = []
    for metric in ("cos", "l2"):
        for mix in ("write", "read"):
            add(f"truth-{mix}-100k-{metric}", 4, 3, 1, 0.1, False, "smoke", "exact answers of the checkpoints of the stream", 3)
            add(f"truth-max-{mix}-100k-{metric}", 4, 3, 1, 0.1, False, "smoke", "exact answers of the 20,000-operation stream of the max claims", 3)
    for metric in ("cos", "l2"):
        for mix in ("write", "read"):
            hours = OPS[(mix, "100k")] / RATE / 3600 + LOAD_OTHER["100k"] + 0.15
            add(f"tvt-{mix}-100k-{metric}", 3, 4.0, 1.6, hours, True, f"truth-{mix}-100k-{metric}",
                "paced at 200 ops/s; tiervec SQLite adapter, maintenance on its own thread and connection under the write gate, its CPU counted", 5)
            add(f"max-tvt-{mix}-100k-{metric}", 3, 4.0, 1.6, 0.15 + (0.25 if mix == "write" else 0.2), True, f"truth-max-{mix}-100k-{metric}",
                "the stream unpaced (rate 0), 20,000 operations, recall at the end: the rate this option sustains", 4)
    add("summary", 1, 1, 1, 0.05, False, ",".join(r[1] for r in rows if r[1].startswith(("tvt-", "max-tvt-"))), "tables of every claim folder of the kit (analyze.py)", 8)
    with open(sys.argv[1], "w") as f:
        f.write("study\tout\tcpu\tmemory_gb\tdisk_gb\test_hours\ttimed\tafter\tnote\twave\tcore_type\n")
        for r in rows:
            core = "P" if r[6] == "true" or r[1] in ("smoke", "cache-tests") else "any"
            f.write("\t".join(str(x) for x in r) + "\t" + core + "\n")
    print(len(rows), "claims")
    sys.exit(0)
add("build", 3, 4, 8, 0.4, False, wave=1, note="cargo build --release --locked of the program, with vec1.c and bundled SQLite")
add("smoke", 3, 2, 2, 0.4, False, "build", "every option x cosine and L2, 3,000 rows, 2,000 operations; check_smoke.py asserts scored rows, kernels, the pin and the waits of every option", 2)
add("tests", 3, 2, 2, 0.3, False, "build", "rollback, savepoint, reopen, 12 SIGKILL rounds on 1,500 rows, cosine and L2; the write gate test (passes on the gate, must fail on the sweep of kit b)", 2)
for metric in ("cos", "l2"):
    add(f"sweep-exact-{metric}", 3, 4, 6, 1.0, True, "smoke", "exact scan and untrained vec1, 10k to 800k rows: where p99 passes 100 ms", 7)
    for size in ("100k", "1m"):
        for mix in ("write", "read"):
            add(f"truth-{mix}-{size}-{metric}", 4, 3 if size == "100k" else 8, 1 if size == "100k" else 4, 0.1 if size == "100k" else 0.6, False, "smoke",
                "exact answers of the checkpoints of the stream (shared by every arm of this mix, size, distance)", 3)
            if size == "100k":
                add(f"truth-max-{mix}-{size}-{metric}", 4, 3, 1, 0.1, False, "smoke", "exact answers of the 20,000-operation stream of the max claims", 3)
        for arm in ("dk", "dk2"):
            add(f"tpl-{arm}-{size}-{metric}", 1, 1 if size == "100k" else 3, FILE_GB100[arm] * (1 if size == "100k" else 10), LOAD_DK[size], False, "smoke",
                "slow serial load of DiskANN3, saved once and copied by the claims of this arm (dkn reads the dk template)" if arm == "dk" else "slow serial load of DiskANN3 with its own vector table", 3)
        for mix in ("write", "read"):
            ops = OPS[(mix, size)]
            for arm in RSS100:
                load = LOAD_OTHER[size]
                if arm in ("dk", "dk2"):
                    load = 0.2 if size == "100k" else 1.5  # copy of the template
                hours = ops / RATE / 3600 + load + (0.15 if size == "100k" else 0.8)  # stream + load + checkpoints and probes
                # the page cache holds the whole database (config.env), so the file is in the memory of the claim
                mem = (RSS100 if size == "100k" else RSS1M)[arm] + FILE_GB100[arm] * (1 if size == "100k" else 10) * (0.65 if arm in ("tv", "tvt", "tvd") else 1.0)
                disk = FILE_GB100[arm] * (1 if size == "100k" else 10) * 1.3
                tpl = {"dk": "dk", "dk2": "dk2", "dkn": "dk"}.get(arm)
                after = f"truth-{mix}-{size}-{metric}" + (f",tpl-{tpl}-{size}-{metric}" if tpl else "")
                add(f"{arm}-{mix}-{size}-{metric}", CPU[arm], round(mem * 1.3 + 0.5, 1), round(disk, 1), hours, True, after,
                    "paced at 200 ops/s; background work (tvt maintain, dk sweep) on its own thread and connection under the write gate, its CPU counted", 5 if size == "100k" else 6)
                if size == "100k":
                    mhours = (0.15 + 0.25 + (0.3 if arm in ("dk", "dk2", "dkn") else 0.0)) if mix == "write" else (0.15 + 0.2)
                    add(f"max-{arm}-{mix}-{size}-{metric}", CPU[arm], round(mem * 1.3 + 0.5, 1), round(disk, 1), mhours, True,
                        f"truth-max-{mix}-{size}-{metric}" + (f",tpl-{tpl}-{size}-{metric}" if tpl else ""),
                        "the stream unpaced (rate 0), 20,000 operations, recall at the end: the rate this option sustains", 4)
add("summary", 1, 1, 1, 0.05, False, ",".join(r[1] for r in rows if r[1] not in ("build", "smoke", "tests") and not r[1].startswith(("truth-", "tpl-", "sweep-"))), "tables of every claim folder of the kit (analyze.py)", 8)
with open(sys.argv[1], "w") as f:
    f.write("study\tout\tcpu\tmemory_gb\tdisk_gb\test_hours\ttimed\tafter\tnote\twave\tcore_type\n")
    for r in rows:
        # timed claims and the smoke run on the performance cores (the kit picks them from sysfs, run_ab.sh); the rest takes any core
        core = "P" if r[6] == "true" or r[1] in ("smoke", "tests") else "any"
        f.write("\t".join(str(x) for x in r) + "\t" + core + "\n")
print(len(rows), "claims")
