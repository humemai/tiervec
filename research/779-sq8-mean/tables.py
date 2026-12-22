# Writes README.md, with every number in it taken from raw/*.tsv. Run from the repository root:
#   uv run --no-project python -I research/779-sq8-mean/tables.py
import contextlib
import csv
import io
import sys
import subprocess
from pathlib import Path

RAW = Path(__file__).resolve().parent / "raw"
SETS = ["wiki-cohere-768", "caselaw-1536"]
EFS = [20, 40, 80, 160, 320, 640]


def rows(name):
    with open(RAW / name) as f:
        return list(csv.DictReader(f, delimiter="\t"))


def table(head, body):
    print("| " + " | ".join(head) + " |")
    print("|" + "|".join("---" if i == 0 else "---:" for i in range(len(head))) + "|")
    for line in body:
        print("| " + " | ".join(line) + " |")
    print()


def offline():
    print("### Offline: exact scan over the codes (no graph)\n")
    for s in SETS:
        r = rows(f"offline-{s}.tsv")
        print(f"**{s}**: {int(r[0]['rows']):,} rows, {r[0]['queries']} queries\n")
        table(
            ["coding", "mean squared error", "recall@10, query not coded", "recall@10, query coded"],
            [[x["coding"], x["error"], x["recall_query_float"], x["recall_query_coded"]] for x in r],
        )
    print("### Offline: the same rows coded again and again, each time about another mean\n")
    for head, suffix in (
        ("Coded again about the mean of a random half of the rows, a new one each round:", "recode"),
        ("Coded again about the kept mean, that of all rows:", "recode-kept"),
    ):
        print(f"{head}\n")
        a, b = (rows(f"offline-{s}-{suffix}.tsv") for s in SETS)
        table(
            ["codings"] + [f"{s}: {k}" for s in SETS for k in ("error", "recall@10")],
            [
                [x["codings"], x["error"], x["recall_query_float"], y["error"], y["recall_query_float"]]
                for x, y in zip(a, b)
            ],
        )


def graph():
    print("### Graph: recall@10 at equal `ef`, flag off and on (mean of 3 seeds)\n")
    for s in SETS:
        r = rows(f"graph-{s}.tsv")
        seeds = sorted({x["seed"] for x in r})
        assert seeds == ["1", "2", "3"], seeds

        def get(build, mode, centered, ef, key):
            v = [
                float(x[key])
                for x in r
                if (x["build"], x["mode"], x["centered"], x["ef"]) == (build, mode, centered, str(ef))
            ]
            assert len(v) == 3, (s, build, mode, centered, ef, len(v))
            return sum(v) / 3

        print(f"**{s}**: {int(r[0]['rows']):,} rows, {r[0]['queries']} queries, cosine, `M` 16, `efConstruction` 200\n")
        for build, label in (
            ("fp32", "graph built on fp32 (the in-memory tiers)"),
            ("codes", "graph built on the codes (the SQLite adapter)"),
        ):
            print(f"{label[0].upper() + label[1:]}:\n")
            body = []
            for ef in EFS:
                line = [str(ef)]
                for mode in ("sq8 with rescore", "sq8Only"):
                    for c in ("false", "true"):
                        line.append(f"{get(build, mode, c, ef, 'recall'):.4f}")
                    line.append(
                        " / ".join(f"{get(build, mode, c, ef, 'code_distances'):.0f}" for c in ("false", "true"))
                    )
                body.append(line)
            table(
                [
                    "ef",
                    "rescore, off",
                    "rescore, on",
                    "code distances, off / on",
                    "sq8Only, off",
                    "sq8Only, on",
                    "code distances, off / on",
                ],
                body,
            )


INTRO = """# 8-bit codes about the mean of a segment (#779)

**Result:** subtracting the mean of a segment before SQ8 coding (`graph.sq8Centered`) helps the index without a rescore (`graph.sq8Only`) and does nothing measurable for the walk that rescores in fp32. {headline}

{facts}

Limits: two sets, both cosine, {rows} rows, one segment, untimed, on a shared laptop. Dot and L2 are covered by tests of the distances, not by a recall measurement. The offline scan ranks a row by the squared distance to its decoded form (`2 q.r - |r|^2`), and the library's cosine code score is `q.r`, so the offline recall columns are not the library's recall; the graph tables use the library's scorer. The graph builds here have no fp16 copy, so they do not take the path of #642, where the codes are made from fp16 rows. The graph builds ran with 4 threads, so two runs of a seed give two graphs. Three other model families of screen S33 (`gte-small` among them) ran as screen S48 on GitHub runners, below.

Merges under `graph.sq8Only`: the rows exist as codes alone, so a merge that rebuilds codes them about the mean of its largest input, the mean that most of them were coded about. In the last offline table that keeps the error where one coding left it; with a new mean each round (drawn there from a random half of the rows, more drift than like data gives) it grows. The rows of the smaller inputs are coded a second time, once. The cost is that the kept mean is not updated while merges build from codes, so rows that differ from the older data are coded about its mean; how much that loses on drifting data was not measured. Where the vectors exist (fp32, fp16, a host column, the SQLite adapter) a merge that rebuilds takes a new mean from them.

Files: `offline.py` (step 1), `measure.sh` and the ignored test `measure779` in `rust/src/sq8mean_tests.rs` (the graph runs), `raw/`, `tables.py` (writes this file).
"""


def facts():
    lines, heads = [], []
    for s in SETS:
        off = {x["coding"]: x for x in rows(f"offline-{s}.tsv")}
        a, b = off["one range per vector (today)"], off["mean subtracted, per vector"]
        heads.append(float(a["error"]) / float(b["error"]))
        r = rows(f"graph-{s}.tsv")

        def mean(build, mode, c, ef):
            v = [
                float(x["recall"])
                for x in r
                if (x["build"], x["mode"], x["centered"], x["ef"]) == (build, mode, c, str(ef))
            ]
            return sum(v) / len(v)

        gap = max(
            abs(mean(bd, "sq8 with rescore", "true", ef) - mean(bd, "sq8 with rescore", "false", ef))
            for bd in ("fp32", "codes")
            for ef in (10, *EFS)
        )
        lines.append(
            f"- **{s}**: coding error {a['error']} to {b['error']}; exact scan over the codes {a['recall_query_float']} to {b['recall_query_float']}. "
            f"`sq8Only` at `ef` 640 (fp32 build): {mean('fp32', 'sq8Only', 'false', 640):.4f} to {mean('fp32', 'sq8Only', 'true', 640):.4f}. "
            f"With the rescore, the largest change of the mean recall at any `ef` of either build is {gap:.4f}."
        )
    headline = f"The coding error of a vector falls {heads[0]:.1f} times on {SETS[0]} and {heads[1]:.1f} times on {SETS[1]}. Code distances per query at equal `ef` do not change."
    return headline, "\n".join(lines)


def screen():
    root = RAW.parents[2] / "results/screen/51151428345"
    arms = {"off": "fp32-only", "on": "fp32-only-centered"}
    out = []
    for name in ("gte-small", "mxbai-large", "minilm"):
        runs = sorted(root.glob(f"quant-sq8-centered-{name}-seed-*"))

        def curve(run, arm):
            with open(run / arm / "s33.tsv") as f:
                return list(csv.DictReader(f, delimiter="\t"))

        for flag, arm in arms.items():
            best, met = [], {0.95: 0, 0.99: 0}
            for run in runs:
                mine, base = curve(run, arm), curve(run, "fp32")
                best.append(max(float(r["recall"]) for r in mine))
                for target in met:
                    a = next((r for r in mine if float(r["recall"]) >= target), None)
                    b = next((r for r in base if float(r["recall"]) >= target), None)
                    met[target] += bool(a and b and float(a["codeDistances"]) <= 1.5 * float(b["codeDistances"]))
            span = f"{min(best):.4f} to {max(best):.4f}"
            out.append([name, flag, span, f"{met[0.95]} of {len(runs)}", f"{met[0.99]} of {len(runs)}"])
    print("## Screen S48: the bars of S33 on three other model families\n")
    print(
        "GitHub runners, run `51151428345` at commit `f9c1f066`, 3 seeds; the later change to merges does not touch these arms, which seal one "
        "segment. A bar is met when the arm reaches the recall at some `ef` with at most 1.5 times the code distances of the rescored walk "
        "without the mean. `sq8Only`, fp32 build:\n"
    )
    table(
        [
            "set",
            "mean subtracted",
            "largest recall@10, lowest to highest seed",
            "seeds meeting 0.95",
            "seeds meeting 0.99",
        ],
        out,
    )
    full = subprocess.run(
        [sys.executable, "-I", str(RAW.parent / "report_screen.py"), str(root)],
        check=True,
        capture_output=True,
        text=True,
    ).stdout
    print(f"<details><summary>Every arm and seed (`report_screen.py results/screen/51151428345`)</summary>\n\n{full}\n</details>\n")


def main():
    headline, lines = facts()
    n = int(rows(f"graph-{SETS[0]}.tsv")[0]["rows"])
    print(INTRO.format(headline=headline, facts=lines, rows=f"{n:,}"))
    graph()
    offline()
    screen()


buf = io.StringIO()
with contextlib.redirect_stdout(buf):
    main()
(RAW.parent / "README.md").write_text(buf.getvalue().rstrip() + "\n")
