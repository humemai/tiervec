# Score patch for the T21 rerun (NOT applied; the script is unchanged)

Why: `own-vector-t21-warm-control-20261108.py` reads only `results/mixed.jsonl` (tags `fix6`, `fix6w`). The rerun writes `results-t21-rerun-c2t500/mixed.jsonl` under the tag `own-vector-20261107-fix6w-c2t500-rerun`, so the script needs one more input. Its `status()` is right for 5 runs only (at 10 runs, 5 above and 5 below both pass its "at least 4"), so the patch adds `rerun_status()` with a cutoff `RERUN_FRAC` = 0.8 (8 of 10), which is a PROPOSAL: the rule gives no cutoff for 10 runs. Pre-register it before the queue line starts.

Effect: without the rerun file the output is byte-identical to today (checked by `cmp` on a patched copy). With it, one section is appended: the first 5 runs, the rerun alone, the pooled 15, and the verdict computed on the rerun alone with c2t2000-warm unchanged.

Tested on a patched copy in the scratchpad with a fake rerun file built from the first five c2t500-warm rows (copied as reps 1 to 5 and 6 to 10): ratios 1.89 2.59 1.75 5.26 5.58 came back for every copy, 5 rows gave `none (fewer than 10 valid runs)`, 10 rows gave `split` and `refuted, still weak`.

Apply (from `research/`): `sed -n '/^```diff$/,/^```$/p' ../repros/own-vector-20261107/t21-rerun/score-patch.md | sed '1d;$d' | patch own-vector-t21-warm-control-20261108.py`; then run it as before: `uv run --no-project python -I own-vector-t21-warm-control-20261108.py`.

```diff
--- a/own-vector-t21-warm-control-20261108.py
+++ b/own-vector-t21-warm-control-20261108.py
@@ -24,6 +24,10 @@
 import tier_p99_report as P  # noqa: E402  (GC log parser and clock calibration only)
 
 TAG_COLD, TAG_WARM = "own-vector-20261107-fix6", "own-vector-20261107-fix6w"
+# T21 rerun of c2t500-warm (t21-rerun/run_rerun.sh): its own results file and tag, so the first five runs are never overwritten
+RERUN_RESULTS = "~/build-scratch/own-vector-20261107/results-t21-rerun-c2t500/mixed.jsonl"
+TAG_RERUN = "own-vector-20261107-fix6w-c2t500-rerun"
+RERUN_FRAC = 0.8  # PROPOSAL, not in the rule: the rule's 4 of 5 scaled to 10 runs (8 of 10). Pre-register it BEFORE the queue line starts.
 TURNS, IPT, QN = 300, 20, 3000
 FIRST10 = TURNS // 10  # turns 0 to 29
 WARM_TURNS = 150
@@ -47,9 +51,9 @@
 
 
 # ---------------------------------------------------------------------------------------------- files
-def load_rows(ds, tag):
+def load_rows(ds, tag, path=None):
     best, n, keys = {}, 0, set()
-    for line in open(RESULTS, encoding="utf-8"):
+    for line in open(path or RESULTS, encoding="utf-8"):
         if not line.startswith("{"):
             continue
         try:
@@ -218,6 +222,39 @@
     return out
 
 
+def rerun_status(ratios):
+    """status of a rerun of 10 or more runs: the rule's 4 of 5 scaled by RERUN_FRAC (status() above is only right for 5 runs: at 10 runs 5 above and 5 below both pass its 'at least 4')"""
+    n = len(ratios)
+    if n < 10:
+        return "short"
+    need = math.ceil(RERUN_FRAC * n)
+    up = sum(1 for r in ratios if r > 2.0)
+    return "above" if up >= need else "below" if n - up >= need else "split"
+
+
+def rerun_section(S):
+    best, n, _ = load_rows("sift128", TAG_RERUN, RERUN_RESULTS)
+    runs = [analyse_run("c2t500", True, row) for (a, _rep), row in sorted(best.items(), key=lambda kv: kv[0][1]) if a == "c2t500-warm"]
+    first, R = S[("sift128", "c2t500-warm")], summarise(runs)
+    out = ["", "### T21 rerun of sift128 c2t500-warm (%d rows tagged %s; cutoff at 10 runs: %d on one side, a PROPOSAL, see t21-rerun/README.md)" % (n, TAG_RERUN, math.ceil(RERUN_FRAC * 10)),
+           "| runs | valid | ratio per run | median ratio | runs above 2.0x | status at the cutoff | slow in first 10% of turns |", "|---|---|---|---|---|---|---|"]
+    for lab, x in (("first 5 runs (fix6w)", first), ("rerun, fresh JVMs", R), ("pooled, first 5 plus rerun", summarise(first["runs"] + runs))):
+        out.append("| %s | %d of %d | %s | %s | %d | %s | %s |" % (lab, x["valid"], x["n"], " ".join("%.2f" % r for r in x["ratios"]), f(x["median_ratio"], 2), x["up"], rerun_status(x["ratios"]), share_txt(x)))
+    voids = ["r%s: %s" % (r["rep"], "; ".join(r["bad"])) for r in runs if r["bad"]]
+    w0 = S[("sift128", "c2t2000-warm")]
+    c1, c2 = rerun_status(R["ratios"]) == "below", R["share"] is None or R["share"] < SHARE_LIMIT
+    other = w0["status"] == "below" and (w0["share"] is None or w0["share"] < SHARE_LIMIT)
+    out.append("- void runs in the rerun: %s; c2t2000-warm (first 5 runs, unchanged): conditions %s" % (" / ".join(voids) or "none", "met" if other else "NOT met"))
+    if R["valid"] < 10:
+        v = "none (fewer than 10 valid runs in the rerun)"
+    elif c1 and c2 and other:
+        v = "holds (the rerun replaces the split c2t500-warm of the first five; conditions (1) and (2) met in both deciding arms)"
+    else:
+        v = "refuted, %s (rerun status %s, condition (1) %s, condition (2) %s)" % ("still weak" if rerun_status(R["ratios"]) == "split" else "no longer weak", rerun_status(R["ratios"]), "met" if c1 else "NOT met", "met" if c2 else "NOT met")
+    out.append("- verdict by the rule with the rerun alone (the rule does not say whether the first five count; the pooled row is description only): " + v)
+    return out
+
+
 def parse_report(path):
     out, verdict = {}, None
     for line in open(path, encoding="utf-8"):
@@ -321,6 +358,8 @@
             return "%d of %d" % (k, len(names))
         allnames = [b + suf for b in ARMS for suf in ("", "-warm")]
         out.append("| %s | %s | %s | %s | %s |" % (ds, eq(wrep, allnames), eq(crep, list(ARMS)), verdicts[ds], wverdict))
+    if os.path.exists(RERUN_RESULTS):
+        out += rerun_section(S)
     print("\n".join(out))
 
 
```
