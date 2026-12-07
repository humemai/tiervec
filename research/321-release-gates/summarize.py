"""Print one line per run of the gate result files: python -I research/321-release-gates/summarize.py [results/321/runs ...]

Reads gates.tsv of every run folder (columns run, gate, check, value, op, bar, status) and prints the counts of PASS, FAIL and NOT-RUN and the
checks that failed, so that no number has to be copied by hand. It exits 1 when a run folder lacks one of its four files or a gates.tsv row is
malformed. With no argument it reads results/321/runs and results/331/runs of the repository."""
import csv
import sys
from collections import Counter
from pathlib import Path

NEED = ("gates.tsv", "result.txt", "lane-usage.json", "lane-evidence.json")
STATUS = {"PASS", "FAIL", "NOT-RUN"}


def main(roots):
    bad = 0
    print("kit\tclaim\tPASS\tFAIL\tNOT-RUN\tfailed checks")
    for root in roots:
        for gates in sorted(root.glob("*/*/gates.tsv")):
            d = gates.parent
            missing = [n for n in NEED if not (d / n).is_file()]
            if missing:
                print(f"{d}: missing {missing}", file=sys.stderr)
                bad += 1
            rows = list(csv.DictReader(gates.open(newline=""), delimiter="\t"))
            if not rows or any(r["status"] not in STATUS for r in rows):
                print(f"{gates}: malformed rows", file=sys.stderr)
                bad += 1
                continue
            n = Counter(r["status"] for r in rows)
            failed = ", ".join(f"{r['gate']}.{r['check']}={r['value']}" for r in rows if r["status"] == "FAIL")
            print(f"{d.parent.name}\t{d.name}\t{n['PASS']}\t{n['FAIL']}\t{n['NOT-RUN']}\t{failed}")
    return 1 if bad else 0


if __name__ == "__main__":
    here = Path(__file__).resolve().parents[2]
    args = [Path(a) for a in sys.argv[1:]] or [here / "results/321/runs", here / "results/331/runs"]
    sys.exit(main(args))
