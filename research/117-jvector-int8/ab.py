#!/usr/bin/env python3
"""ab.py ROUNDS.jsonl [--metric NAME] [--higher-is-better] [--noise FILE] [--own PID[,PID]] [--keep-other-bench]: the standard laptop A/B decision (HUNT-PLAN, 2026-10-08).

Input: one JSON object per measurement, written by the A/B driver as it runs, arms interleaved A B A B on the SAME cores:
    {"round": 3, "arm": "A", "value": 20.88, "pkg_c": 84, "throttle": 0}
`value` is the metric (lower is better unless --higher-is-better); `pkg_c` (x86_pkg_temp at the start of the run) and `throttle`
(core_throttle_count delta on the timed cores during the run) are optional but expected. `throttle_ms` (core_throttle_total_time_ms delta summed
over the timed cores) is preferred over `throttle` when both arms carry it (see the THROTTLE RULE in main: arms whose throttled share of their own wall time differs by more than 1 point are dropped). Round 0 is dropped as warm-up.
`ncores` (optional, the number of throttle counters `throttle_ms` sums; a `throttle_cores` list works too) scales that share to a 2-core equivalent: share = throttle_ms / (wall_ms * ncores / 2), so
the 1-point threshold means the same per core whether a study times 2 cores or 6 (2026-10-25). A round without it counts as 2 cores, exactly as before, and a THROTTLE drop says so.

Rounds may carry "t0" and "t1" (UTC epoch seconds, start and end of the run). With --noise FILE (tools/laptop_noise.py's log),
every round whose [t0 - 5 s, t1 + 5 s] overlaps a sample marked noisy (the user's video call, foreign CPU over half a core, the
camera open) is dropped before pairing, and the output names them.

COLLISION (2026-10-23): a round whose [t0 - 5 s, t1 + 5 s] overlaps a sample with `timed_trees` >= 2 (tools/laptop_noise.py: two separate busy
process trees pinned inside the timed cores 6,7, i.e. another timed job beside this one) is dropped as "collision", the output prints
`COLLISION: k round(s) overlapped another timed job`, and the VERDICT line becomes `VERDICT: WEAK ...` whatever the surviving pairs say:
a study with any collision is not reportable (rerun it alone; scorers look for COLLISION / VERDICT: WEAK). Samples without the field (older
sampler, mini_noise.py) are "unknown", never a collision; the output says how many rounds had no such sample.

OTHER BENCHMARK (2026-10-23, made strict 2026-10-26): java, mvn, docker and python are benchmark work everywhere, so a second benchmark on other cores (10-11, 4-5 while the timed lane
is 6-7) was never noise. The sampler records `other_bench_cores` (CPU of benchmark-class processes outside the timed cores that are not part of a timed tree, with
`other_bench_roots`); a round overlapping a sample with other_bench_cores > 0.5 (the foreign-CPU threshold) counts as overlapped by other benchmark load.
STRICT RULE (2026-10-26, DECISIONS "ab.py drops pairs overlapped by other benchmark load"; the user: "it's important that we get good numbers"): a pair where EITHER arm
overlapped such load is dropped as a pair, exactly like a TEMP drop: `pair: dropped round K (OTHER-BENCH: arm A overlapped other benchmark load on non-timed cores [...])`,
counted in `dropped N [...]` and in `dropped by reason: OTHER-BENCH n`, and the output still prints `OTHER-BENCH: k round(s) overlapped ...` (k counts rounds, round 0 included).
Unlike a collision this does not force the verdict WEAK; the study stays reportable on the pairs that remain, and the scorers' own rule (>= 10 clean pairs per figure) decides
whether that is enough. Before 2026-10-26 the overlapped ARM was dropped at row level (`noise: dropped round K arm X (OTHER-BENCH ...)`, its pair then printed as unpaired):
the clean-pair count is the same, only the pair-level reason line and the `dropped by reason` entry are new.
`--keep-other-bench` (only for re-scoring old studies side by side with the strict rule) does NOT drop anything for this reason: the overlapped rounds stay in their pairs, the
OTHER-BENCH line still names them and says they were kept. Never quote a number made with that flag. Samples without the field are unknown (never a drop).

OWN PROCESSES (2026-10-25): a study that runs a server container beside its client has TWO process trees on the timed cores by design (the container's
containerd-shim root and the client's bash root), so the sampler's `timed_trees` >= 2 can fire on the study itself: driver-hotpath-laptop-20261023@ab2 lost its
round 0 to its own `drvhot-arcadedb` container (the previous study's container had been destroyed a minute earlier, `docker events`). A round (or the command line,
`--own PID[,PID]` for the whole file) may declare `own_pids`: the pids of the roots that belong to the study itself (the container's shim pid:
`ps -o ppid= -p $(docker inspect -f '{{.State.Pid}}' NAME)`). Those roots are not counted: the round collides only when two roots OTHER than the declared ones
overlap it, so a foreign job still collides. Rounds without the field behave as before.

EVERY DROP PRINTS ITS REASON (2026-10-25). Rounds dropped by the noise log print `noise: dropped round K arm X (REASON)` as before. Pairs dropped afterwards print
`pair: dropped round K (THROTTLE ...)` or `(TEMP ...)`, and `dropped by reason: ...` sums them. TEMP = the two arms started more than 5 C apart (pkg_c is the
temperature at the start of each run). A run of a few seconds heats the package by about 10 C, so in a back-to-back pair the arm that runs second starts hotter
than the first and TEMP drops the pair every time (driver-hotpath ab2: 18 of 20 pairs, silent before this note): such a driver must cool the package to the first
arm's start temperature before the second arm (driver-hotpath run_ab.sh does since ab3). A round with only one arm left is `unpaired` and says why (the other arm was dropped above, or never ran).

Output: the median of the PER-ROUND ratios B/A (time) or A/B (rate), so >1 means B is worse; a bootstrap 95% interval of that median
(10,000 resamples, seed 1); a two-sided exact sign test on the pairs; and the pairs dropped because their two arms differ in throttle
count or by more than 5 C, or because an arm overlapped other benchmark load (OTHER-BENCH). VERDICT: "B better" / "B worse" only when the interval excludes 1.0 and at least 7 clean pairs remain,
otherwise "no detectable difference" (or "too few clean pairs"). Quote the interval, never a single percentage.
"""
import bisect, json, math, random, statistics, sys


def main():
    args = sys.argv[1:]
    path = args[0]
    higher = "--higher-is-better" in args
    rows = [json.loads(l) for l in open(path) if l.strip()]
    collided, unknown, other = set(), set(), set()
    keep_other = "--keep-other-bench" in args   # re-scoring only: overlapped rounds stay in their pairs (default: the pair is dropped)
    other_arms = {}                             # (round, arm) -> the heavy roots; the pair of such a round is dropped below with reason OTHER-BENCH
    cli_own = {int(q) for q in args[args.index("--own") + 1].split(",") if q} if "--own" in args else set()
    root_pid = lambda q: int(q[q.rindex("(") + 1:-1])   # "containerd-shim(1641624)" -> 1641624
    if "--noise" in args:
        samples = [json.loads(l) for l in open(args[args.index("--noise") + 1]) if l.strip()]
        noisy = [r["ts"] for r in samples if r.get("noisy")]
        every = sorted(r["ts"] for r in samples)
        by_ts = sorted(samples, key=lambda x: x.get("ts", 0))   # window lookups by bisect: the log holds weeks of 5 s samples
        ts_key = [x.get("ts", 0) for x in by_ts]
        kept = []
        for r in rows:
            if "t0" in r and "t1" in r:
                win = by_ts[bisect.bisect_left(ts_key, r["t0"] - 5):bisect.bisect_right(ts_key, r["t1"] + 5)]
                own = cli_own | set(r.get("own_pids", []))
                def foreign_roots(x):   # the sample's timed roots minus the study's declared own ones; samples without the root list keep the sampler's count
                    if "timed_roots" not in x:
                        return ["?"] * (x.get("timed_trees") or 0)
                    return [q for q in x["timed_roots"] if root_pid(q) not in own]
                hit = [x for x in win if len(foreign_roots(x)) >= 2]
                if hit:
                    roots = sorted({q for x in hit for q in foreign_roots(x)})
                    print(f"noise: dropped round {r.get('round')} arm {r.get('arm')} (COLLISION: {len(roots)} timed trees at once {roots[:4]}{'; own roots not counted ' + str(sorted(own)) if own else ''})")
                    collided.add(int(r.get("round", 0)))
                    continue
                hit = [x for x in win if (x.get("other_bench_cores") or 0) > 0.5]
                if hit:
                    heavy = sorted({q for x in hit for q in x.get("other_bench_roots", [])})
                    other.add(int(r.get("round", 0)))
                    if not keep_other:
                        # STRICT (2026-10-26): the row stays so that its pair can be named and counted as dropped below; no other noise check applies to it
                        other_arms[(int(r.get("round", 0)), r.get("arm"))] = heavy
                        kept.append(r)
                        continue
                if win and not any("timed_trees" in x for x in win):
                    unknown.add(int(r.get("round", 0)))
            if "t0" in r and "t1" in r and not any(r["t0"] - 5 <= t <= r["t1"] + 5 for t in every):
                # the sampler was not running during this round, so its silence says nothing about the machine
                print(f"noise: dropped round {r.get('round')} arm {r.get('arm')} (no noise sample covers it)")
                continue
            if "t0" in r and "t1" in r and any(r["t0"] - 5 <= t <= r["t1"] + 5 for t in noisy):
                bad = [x for x in samples if x.get("noisy") and r["t0"] - 5 <= x["ts"] <= r["t1"] + 5]
                why = "camera or microphone open" if any(x.get("camera") for x in bad) else "machine slept" if any((x.get("slept_s") or 0) > 1.0 for x in bad) else \
                    "foreign CPU over half a core " + str(max((max(x.get("foreign", {}).values(), default=0) for x in bad), default=0)) if bad else "noisy sample"
                print(f"noise: dropped round {r.get('round')} arm {r.get('arm')} (NOISY: {why})")
                continue
            kept.append(r)
        rows = kept
    by_round = {}
    for r in rows:
        if int(r.get("round", 0)) == 0:
            continue
        by_round.setdefault(int(r["round"]), {})[r["arm"]] = r
    pairs, dropped, reasons, unpaired = [], [], {}, []
    for k in sorted(by_round):
        p = by_round[k]
        if "A" not in p or "B" not in p:
            unpaired.append(k)
            print(f"pair: round {k} unpaired (arm {'B' if 'A' in p else 'A'} missing: dropped above as noise, or never ran)")
            continue
        a, b = p["A"], p["B"]
        ob = [(arm, other_arms[(k, arm)]) for arm in ("A", "B") if (k, arm) in other_arms]
        if ob:
            # STRICT OTHER-BENCH RULE (2026-10-26): either arm overlapped other benchmark load -> the pair does not count, like TEMP
            heavy = sorted({q for _, h in ob for q in h})
            why = f"OTHER-BENCH: arm {' and '.join(arm for arm, _ in ob)} overlapped other benchmark load on non-timed cores {heavy[:3]}"
            dropped.append(k)
            reasons["OTHER-BENCH"] = reasons.get("OTHER-BENCH", 0) + 1
            print(f"pair: dropped round {k} ({why})")
            continue
        # THROTTLE RULE (2026-10-09, fixed before the pass it judges). When both arms record `throttle_ms` (the delta of
        # core_throttle_total_time_ms summed over the timed cores) and t0/t1, a pair is dropped only if the arms' throttled
        # time differs by more than 1% of the run's wall time: under sustained load the laptop's busy cores log a few
        # throttle EVENTS in nearly every run (0-15 on two cores at a 65 C start), so exact count equality kept 2 of 23
        # pairs although the arms were throttled for about the same time. Rounds without throttle_ms keep the old rule.
        # 2026-10-22: the rule compares each arm's throttled SHARE of its own wall time, not the absolute ms. On mini,
        # which throttles about 43% of the two timed cores' time in every run, an arm 24% slower (jvector-402 u402)
        # piles up proportionally more throttled ms at the same share, and the absolute rule dropped all 20 of its pairs.
        # For arms of equal length the two rules agree.
        # 2026-10-25: the share is per 2 timed cores. The 1-point threshold was set on the laptop lane (cores 6,7), where `throttle_ms` sums two
        # counters; on a study timed on 6 cores (native-scale on mini: 0,2,4,6,8,10) the same summed share is 3 times larger at the same
        # per-core throttling, so the rule dropped nearly every pair (big-t8: 0 clean pairs of 20, big-t1: 7). A round may record `ncores`
        # (or a `throttle_cores` list): the share is then throttle_ms / (wall_ms * ncores / 2), which for ncores = 2 is the old number to the last
        # bit. A round without it counts as 2 cores, today's behaviour, and the THROTTLE reason says so. Arms that record different ncores
        # are not comparable by share: the pair falls back to the same 2-core rule and the reason says that.
        if "throttle_ms" in a and "throttle_ms" in b and "t0" in a and "t1" in a and "t0" in b and "t1" in b:
            def timed_cores(r):
                n = r.get("ncores", r.get("throttle_cores"))
                n = len(n) if isinstance(n, (list, tuple)) else n
                return int(n) if isinstance(n, (int, float)) and n >= 1 else None
            na, nb = timed_cores(a), timed_cores(b)
            nc = na if na is not None and na == nb else 2
            share = lambda r: r["throttle_ms"] / (max(1.0, 1000.0 * (r["t1"] - r["t0"])) * nc / 2)
            mismatch = abs(share(a) - share(b)) > 0.01
            note = "" if nc != 2 or (na == 2 and nb == 2) else "; ncores not recorded, counted as 2" if na is None and nb is None else f"; ncores differ between arms (A {na}, B {nb}), counted as 2"
            per = f" per 2 of {nc} timed cores" if nc != 2 else ""
            why = f"THROTTLE: throttled share of wall time{per} A {share(a) * 100:.1f}% vs B {share(b) * 100:.1f}%, more than 1 point apart{note}"
        else:
            mismatch = a.get("throttle", 0) != b.get("throttle", 0)
            why = f"THROTTLE: throttle count A {a.get('throttle', 0)} vs B {b.get('throttle', 0)}"
        if not mismatch and abs(a.get("pkg_c", 0) - b.get("pkg_c", 0)) > 5:
            mismatch, why = True, f"TEMP: start temperature A {a.get('pkg_c', 0)} C vs B {b.get('pkg_c', 0)} C, more than 5 C apart"
        if mismatch:
            dropped.append(k)
            reasons[why.split(":")[0]] = reasons.get(why.split(":")[0], 0) + 1
            print(f"pair: dropped round {k} ({why})")
            continue
        ratio = (a["value"] / b["value"]) if higher else (b["value"] / a["value"])
        pairs.append(ratio)
    n = len(pairs)
    if collided:
        print(f"COLLISION: {len(collided)} round(s) overlapped another timed job {sorted(collided)}")
    elif unknown:
        print(f"collision check: unknown for {len(unknown)} round(s) (the noise samples there carry no timed_trees)")
    if other:
        print(f"OTHER-BENCH: {len(other)} round(s) overlapped other benchmark load on non-timed cores {sorted(other)}" + ("; KEPT in their pairs (--keep-other-bench: re-scoring only, not a reportable number)" if keep_other else ""))
    print(f"clean pairs {n}, dropped {len(dropped)} {dropped if dropped else ''}")
    if reasons:
        print("dropped by reason: " + ", ".join(f"{k} {v}" for k, v in sorted(reasons.items())))
    # a collision makes the whole study weak: the VERDICT line must not read as a result (scorers and people grep "VERDICT: B better/worse")
    verdict = (lambda t: print(f"VERDICT: WEAK, not reportable (COLLISION in {len(collided)} round(s); would read: {t})")) if collided else (lambda t: print(f"VERDICT: {t}"))
    if n < 7:
        verdict("too few clean pairs (need >= 7)")
        return
    med = statistics.median(pairs)
    rnd = random.Random(1)
    boots = sorted(statistics.median(rnd.choices(pairs, k=n)) for _ in range(10000))
    lo, hi = boots[249], boots[9749]
    worse = sum(1 for x in pairs if x > 1)
    better = sum(1 for x in pairs if x < 1)
    m = worse + better
    tail = sum(math.comb(m, i) for i in range(0, min(worse, better) + 1)) / 2 ** m if m else 1.0
    p = min(1.0, 2 * tail)
    print(f"median ratio B vs A {med:.3f}  95% CI [{lo:.3f}, {hi:.3f}]  (>1 = B worse)")
    print(f"sign test: B worse in {worse}, better in {better} of {n} pairs, p = {p:.3g}")
    if hi < 1.0:
        verdict(f"B better by {(1 - hi) * 100:.0f} to {(1 - lo) * 100:.0f} percent")
    elif lo > 1.0:
        verdict(f"B worse by {(lo - 1) * 100:.0f} to {(hi - 1) * 100:.0f} percent")
    else:
        verdict("no detectable difference")

if __name__ == "__main__":
    main()
