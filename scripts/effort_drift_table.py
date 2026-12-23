"""Print the tables of results/effort-810 from the run files (`uv run scripts/effort_drift_table.py`; `--steps` for every step)."""

import json
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent / "results" / "effort-810"
BEAMS = ("80", "120", "160", "240", "320", "480", "640")


def steps() -> list[dict]:
    out = []
    for name in ("wikipedia", "caselaw"):
        for line in (ROOT / f"{name}.ndjson").read_text().splitlines():
            out.append({"data": name, **json.loads(line)})
    return out


def main() -> None:
    rows = steps()
    # [queries of the first topics, of the other topics, weighted by the live rows of each]
    at = lambda r, key: r["recall"][str(r[key])]  # noqa: E731
    if "--steps" in sys.argv:
        print(
            "| data | change | share changed | rows | carried effort | fresh effort | recall at carried | recall at fresh |"
        )
        print("|---|---|---:|---:|---:|---:|---:|---:|")
        for r in rows:
            print(
                f"| {r['data']} | {r['scenario']} | {r['share']:.2f} | {r['rows']:,} | {r['carried']} | {r['fresh']} "
                f"| {at(r, 'carried')[2]:.4f} | {at(r, 'fresh')[2]:.4f} |"
            )
        return
    print(
        "| share changed, up to | steps | lowest recall at the carried effort | largest loss against a fresh measurement | fresh effort chosen |"
    )
    print("|---:|---:|---:|---:|---|")
    for limit in (0.05, 0.1, 0.2, 0.3, 0.5, 1.0):
        s = [r for r in rows if r["share"] <= limit + 1e-9]
        low = min(at(r, "carried")[2] for r in s)
        loss = max(at(r, "fresh")[2] - at(r, "carried")[2] for r in s)
        fresh = ", ".join(str(e) for e in sorted({r["fresh"] for r in s}))
        print(f"| {limit:.2f} | {len(s)} | {low:.4f} | {loss:.4f} | {fresh} |")
    other = min(at(r, "carried")[1] for r in rows if r["out_part"] == 0)
    held = min(at(r, "carried")[1] for r in rows if r["out_part"] > 0)
    carried = ", ".join(f"{d} {e}" for d, e in sorted({(r["data"], r["carried"]) for r in rows}))
    print(f"\nCarried effort: {carried}.")
    print(
        f"Lowest recall of the queries about the other topics: {held:.4f} with such rows in the segment, {other:.4f} with none."
    )


if __name__ == "__main__":
    main()
