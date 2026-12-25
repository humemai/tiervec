"""The effort that the final kit's runs of one candidate chose: effort.py RESULTS LIB PARAMS THREADS ROWS COMMIT.

Runs are matched by what they ran (library, params, threads, rows, tiervec's commit), not by their names. The main 100k aging runs
come first, then the main write runs, then the settings runs; the median of the first group that has a run. Prints "<effort> <labels>".
"""

import json
import pathlib
import re
import statistics
import sys


def rank(folder):
    if re.search(r"-100k-aging-[pe]-r[1-5]$", folder):
        return 0
    if re.search(r"-100k-write-[pe]-r[1-5]$", folder):
        return 1
    return 2 if "-aging-" in folder else 3


def plain(params):
    return {k: v for k, v in params.items() if k != "capacity_hint"}


def main():
    results, lib, params, threads, rows, commit = sys.argv[1:7]
    want = plain(json.loads(params))
    found = {}
    for path in sorted(pathlib.Path(results).glob("*/result.jsonl")):
        for text in path.read_text().splitlines():
            line = json.loads(text)
            adapter = line.get("adapter", {})
            if not adapter.get("name", "").startswith(lib) or plain(line.get("params", {})) != want:
                continue
            if line.get("threads") != int(threads) or line.get("n") != int(rows) or not line.get("setting"):
                continue
            if commit and not (adapter.get("commit") and commit.startswith(adapter["commit"])):
                continue
            found.setdefault(rank(path.parent.name), []).append((line["setting"], path.parent.name))
    if not found:
        sys.exit(f"no run of {lib} {params} threads {threads} rows {rows} {commit} under {results}")
    best = found[min(found)]
    print(statistics.median_low([s for s, _ in best]), ",".join(name for _, name in best))


if __name__ == "__main__":
    main()
