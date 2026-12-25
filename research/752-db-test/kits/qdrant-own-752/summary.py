"""One row per counted run: the longest writer stalls, what was written per changed row, and how the opens went."""

import json
import pathlib
import sys

CHECKS = ("ids_missing", "ids_extra", "ids_repeated", "result_ids_repeated", "vectors_stale")


def row(path):
    line = json.loads(pathlib.Path(path).read_text().splitlines()[-1])
    stream, stats = line["stream"], line["engine_stats"]
    changed = sum(stream[k]["n"] for k in ("add", "update", "delete"))
    opens = [line["open_after_close"], *line.get("kill", [])]
    wrong = sum(o["index_check"][k] for o in opens if o.get("index_check") for k in CHECKS)
    return [
        pathlib.Path(path).parent.name,
        stats.get("flush_max_s", stats.get("save_max_s")),
        stats.get("writer_max_beside_flush_s", stats.get("save_writer_max_s")),
        stats.get("writer_max_no_flush_s"),
        max(stream[k]["sched_max_us"] for k in ("add", "update", "delete")) / 1e6,
        round(stream["phase"]["write_bytes"] / changed),
        line["size"]["disk_total_bytes"],
        round(line["recall_min"], 4),
        sorted({o["source"] for o in opens}),
        wrong,
    ]


print("| run | flush or save max s | writer max beside it s | writer max without s | slowest write on schedule s | bytes written per changed row | disk bytes | lowest recall | opens | index errors |")
print("|---|---|---|---|---|---|---|---|---|---|")
for p in sorted(sys.argv[1:]):
    print("| " + " | ".join(str(x) for x in row(p)) + " |")
