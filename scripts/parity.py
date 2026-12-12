#!/usr/bin/env python3
"""The parity table of docs/RUST-PARITY.md, checked against the results of the conformance cases (issue #418).

The table has one row per capability, with an id. A conformance case names the row it is about (`row` in its case.tsv). The Rust test
`rust/tests/conformance.rs` writes the outcome of every case (pass, or xfail: expected to fail today). From those results this script
derives the state of every row that has cases:

- every case passes: done
- some pass and some are expected to fail: partial
- none passes: the state written in the table, which must be missing or partial (done is wrong: a case of the row fails)

A row without cases keeps the state written in the table. The counts at the top of the page and the table of cases at the bottom are
generated from the table and the results.

    uv run scripts/parity.py --results rust/target/tmp/conformance-results.tsv           # check, exit 1 when the page is stale
    uv run scripts/parity.py --results rust/target/tmp/conformance-results.tsv --write   # rewrite the page

It uses the standard library only.
"""

import argparse
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PAGE = ROOT / "docs" / "RUST-PARITY.md"
DEFAULT_RESULTS = ROOT / "rust" / "target" / "tmp" / "conformance-results.tsv"
STATES = ("done", "partial", "missing")
COUNT_LINE = re.compile(r"^Count of \d+ capabilities: .*$", re.M)
CASES_START = "<!-- conformance-cases:start -->"
CASES_END = "<!-- conformance-cases:end -->"


def read_results(path):
    lines = path.read_text().splitlines()
    assert lines[0] == "case\trow\tstatus\tdetail", f"{path}: unexpected header"
    cases = []
    for line in lines[1:]:
        name, row, status, detail = (line.split("\t") + [""])[:4]
        cases.append({"case": name, "row": row, "status": status, "detail": detail})
    return cases


def parse_table(text):
    """The rows of the capability table: (line index, cells) for every row below the header that has an Id column."""
    lines = text.split("\n")
    rows, header = [], None
    for i, line in enumerate(lines):
        if line.startswith("| Area | Id |"):
            header = i
            continue
        if header is not None and i > header + 1:
            if not line.startswith("|"):
                break
            cells = [c.strip() for c in line.strip().strip("|").split(" | ")]
            rows.append((i, cells))
    assert header is not None and rows, "no capability table with an Id column in the page"
    return lines, rows


def derive(state, cases):
    """The state of a row from the outcomes of its cases, or an error text"""
    if not cases:
        return state, None
    statuses = {c["status"] for c in cases}
    if statuses - {"pass", "xfail"}:
        return (
            state,
            f"cases {sorted(c['case'] for c in cases if c['status'] not in ('pass', 'xfail'))} neither pass nor are listed as expected to fail",
        )
    if statuses == {"pass"}:
        return "done", None
    if statuses == {"xfail"}:
        return (state if state in ("missing", "partial") else "missing"), None
    return "partial", None


def cases_table(table_rows, results):
    out = ["| Row | Cases | Pass | Expected to fail |", "|---|---|---|---|"]
    by_row = {}
    for c in results:
        by_row.setdefault(c["row"], []).append(c)
    for _, cells in table_rows:
        rid = cells[1].strip("`")
        cs = by_row.get(rid)
        if not cs:
            continue
        passing = [c for c in cs if c["status"] == "pass"]
        failing = sorted(c["case"] for c in cs if c["status"] == "xfail")
        out.append(f"| `{rid}` | {len(cs)} | {len(passing)} | " + ", ".join(f"`{n}`" for n in failing) + " |")
    return "\n".join(out)


def render(text, results):
    lines, table_rows = parse_table(text)
    ids = [cells[1].strip("`") for _, cells in table_rows]
    assert len(ids) == len(set(ids)), "a row id is used twice"
    known = set(ids)
    errors = []
    for c in results:
        if c["row"] not in known:
            errors.append(f"case {c['case']}: row `{c['row']}` is not in the table")
    by_row = {}
    for c in results:
        by_row.setdefault(c["row"], []).append(c)
    counts = dict.fromkeys(STATES, 0)
    for i, cells in table_rows:
        area, rid_cell, capability, source, state, today = cells
        rid = rid_cell.strip("`")
        assert state in STATES, f"row {rid}: unknown state {state}"
        derived, error = derive(state, by_row.get(rid, []))
        if error:
            errors.append(f"row `{rid}`: {error}")
        cells[4] = derived
        counts[derived] += 1
        lines[i] = "| " + " | ".join(cells) + " |"
    total = sum(counts.values())
    n_pass = sum(c["status"] == "pass" for c in results)
    n_xfail = sum(c["status"] == "xfail" for c in results)
    count_line = (
        f"Count of {total} capabilities: {counts['done']} done, {counts['partial']} partial, {counts['missing']} missing. "
        f"Conformance cases: {len(results)}, of which Rust passes {n_pass} and is expected to fail {n_xfail}. "
        "The states of rows that have cases, these counts and the table of cases below are generated by `scripts/parity.py` from this table "
        "and from the results of the cases; CI fails when they are stale."
    )
    page = "\n".join(lines)
    assert COUNT_LINE.search(page), "no `Count of N capabilities` line"
    page = COUNT_LINE.sub(lambda _m: count_line, page, count=1)
    if CASES_START in page:
        head, rest = page.split(CASES_START, 1)
        tail = rest.split(CASES_END, 1)[1]
        page = head + CASES_START + "\n" + cases_table(table_rows, results) + "\n" + CASES_END + tail
    else:
        errors.append(f"the page has no {CASES_START} block")
    return page, errors


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("--results", type=Path, default=DEFAULT_RESULTS)
    ap.add_argument("--write", action="store_true", help="rewrite docs/RUST-PARITY.md instead of checking it")
    args = ap.parse_args()
    if not args.results.is_file():
        sys.exit(f"{args.results}: no results; run `cargo test --release --test conformance` in rust/ first")
    results = read_results(args.results)
    text = PAGE.read_text()
    page, errors = render(text, results)
    for e in errors:
        print("error:", e, file=sys.stderr)
    if errors:
        sys.exit(1)
    if page == text:
        print(f"{PAGE.relative_to(ROOT)} is current ({len(results)} cases)")
        return
    if args.write:
        PAGE.write_text(page)
        print(f"{PAGE.relative_to(ROOT)} rewritten")
        return
    import difflib

    sys.stderr.writelines(difflib.unified_diff(text.splitlines(True), page.splitlines(True), "page", "generated"))
    sys.exit("docs/RUST-PARITY.md is stale: run `uv run scripts/parity.py --write` after the Rust test and commit it")


if __name__ == "__main__":
    main()
