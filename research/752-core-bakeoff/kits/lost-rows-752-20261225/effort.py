"""The effort that the final kit's runs of one candidate chose: effort.py RESULTS ADAPTER PARAMS THREADS ROWS COMMIT DRIVER ADAPTERS.

Runs are matched by what they ran (adapter, params, threads, rows, tiervec's commit), not by their names. Only a run that the final kit
counts (RAN) and made with the present pins (LINE) is read. The main 100k aging runs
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


def made_with(line, driver, adapters):
    """Whether a run's LINE has the present pins. The final kit's main runs of tiervec name no adapters commit."""
    words = f" {line.strip()} "
    return f" driver {driver} " in words and (" adapters " not in words or f" adapters {adapters} " in words)


def counted(ran):
    """The final kit also writes RAN for a failed run: only "result" is one that it takes a figure from."""
    return ran.is_file() and ran.read_text().strip() == "result"


def main():
    results, name, params, threads, rows, commit, driver, adapters = sys.argv[1:9]
    want = plain(json.loads(params))
    found = {}
    for path in sorted(pathlib.Path(results).glob("*/result.jsonl")):
        folder = path.parent
        if (
            not counted(folder / "RAN")
            or not (folder / "LINE").is_file()
            or not made_with((folder / "LINE").read_text(), driver, adapters)
        ):
            continue
        for text in path.read_text().splitlines():
            line = json.loads(text)
            adapter = line.get("adapter", {})
            if adapter.get("name") != name or plain(line.get("params", {})) != want:
                continue
            if line.get("threads") != int(threads) or line.get("n") != int(rows) or not line.get("setting"):
                continue
            if commit and not (adapter.get("commit") and commit.startswith(adapter["commit"])):
                continue
            found.setdefault(rank(path.parent.name), []).append((line["setting"], path.parent.name))
    if not found:
        sys.exit(f"no run of {name} {params} threads {threads} rows {rows} {commit} under {results}")
    best = found[min(found)]
    print(statistics.median_low([s for s, _ in best]), ",".join(run for _, run in best))


if __name__ == "__main__":
    main()
