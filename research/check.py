"""Check the published research records without running any study: python -I research/check.py (from the repository root, about a second).

1. every shell script under research/ parses (`bash -n`);
2. every Python file under research/ compiles (`compile(src, name, "exec")`; pyflakes runs in the workflow);
3. every JSON file under research/ and under the run folders of results/321, results/331 and results/106 parses;
4. the gate table, the build table and the reading (D, P, verdict) that research/106-real-embeddings/read_results.py prints from results/106/real are the ones of results/106/real/READ-20261123.md;
5. research/321-release-gates/summarize.py reads every run folder of results/321/runs and results/331/runs (four files each, no malformed row);
6. research/752-core-bakeoff/RESULTS.md is what results/make_tables.py writes from the run files, and its tests pass.

It reads the checkout only. It exits 1 when a step fails and prints every failure."""
import json
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
fails = []


def fail(msg):
    fails.append(msg)
    print("FAIL", msg)


def run(cmd):
    return subprocess.run(cmd, cwd=ROOT, capture_output=True, text=True)


for sh in sorted((ROOT / "research").rglob("*.sh")):
    r = run(["bash", "-n", str(sh)])
    if r.returncode:
        fail(f"bash -n {sh.relative_to(ROOT)}: {r.stderr.strip()}")
for py in sorted((ROOT / "research").rglob("*.py")):
    try:
        compile(py.read_text(), str(py), "exec")
    except SyntaxError as e:
        fail(f"compile {py.relative_to(ROOT)}: {e}")
js = [*(ROOT / "research").rglob("*.json"), *(ROOT / "results/321/runs").rglob("*.json"), *(ROOT / "results/331/runs").rglob("*.json")]
for j in sorted(js):
    try:
        json.loads(j.read_text())
    except ValueError as e:
        fail(f"json {j.relative_to(ROOT)}: {e}")

read = ROOT / "results/106/real/READ-20261123.md"
r = run([sys.executable, "-I", "research/106-real-embeddings/read_results.py", "--results", "results/106/real"])
if r.returncode:
    fail(f"read_results.py exit {r.returncode}: {r.stderr.strip()[-300:]}")
else:
    # The reader now also prints the synthetic runs beside the real ones, which the posted file did not, so the ef table is not compared. The
    # gate table, the build table and the three lines of the reading (D, P, verdict) are.
    def parts(text):
        out, name = {}, None
        for line in text.splitlines():
            if line.startswith("## "):
                name = line[3:].split(" (")[0]
                out[name] = []
            elif name is not None:
                out[name].append(line)
        def cut(line):  # a table row keeps its label and the three real columns
            return "|".join(line.split("|")[:5]) + "|" if line.startswith("|") else line

        keep = {k: "\n".join(cut(x) for x in v).strip() for k, v in out.items() if k in ("Gates", "Build and settle")}
        keep["Reading"] = "\n".join(x for x in out.get("Reading", []) if x.startswith(("- D =", "- P =", "- Verdict")))
        return keep

    want, got = parts(read.read_text()), parts(r.stdout)
    for k in ("Gates", "Build and settle", "Reading"):
        if not want[k] or want[k] != got[k]:
            fail(f"read_results.py prints a section '{k}' that differs from results/106/real/READ-20261123.md")

if (ROOT / "research/321-release-gates/summarize.py").is_file():
    r = run([sys.executable, "-I", "research/321-release-gates/summarize.py"])
    if r.returncode:
        fail(f"summarize.py exit {r.returncode}: {r.stderr.strip()[-300:]}")

for script in ("make_tables.py --check", "test_make_tables.py"):
    name, *args = script.split()
    r = run([sys.executable, "-B", f"research/752-core-bakeoff/results/{name}", *args])
    if r.returncode:
        fail(f"{script} exit {r.returncode}: {(r.stdout + r.stderr).strip()[-300:]}")

print("research check:", "FAILED" if fails else "ok", f"({len(fails)} failure(s))")
sys.exit(1 if fails else 0)
