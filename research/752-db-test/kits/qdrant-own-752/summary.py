"""One row per counted run: the longest writer stalls, what was written per changed row, and how the opens went.

"longest write" is timed by the harness around the whole write call, the same way for both engines: compare that one. The two columns of the
engine's own clock time different work (common: the save call and the log trim; qdrant-own: commit and index beside a flush).
"""

import json
import pathlib
import sys

CHECKS = ("ids_missing", "ids_extra", "ids_repeated", "result_ids_repeated", "vectors_stale")
OPENS = ("committed_rows_wrong", "rows_not_committed", "deleted_returned")


def row(path):
    line = json.loads(pathlib.Path(path).read_text().splitlines()[-1])
    stream, stats = line["stream"], line["engine_stats"]
    changed = sum(stream[k]["n"] for k in ("add", "update", "delete"))
    opens = [line["open_after_close"], *line.get("kill", [])]
    checked = [o["index_check"] for o in opens if o.get("index_check")]
    wrong = sum(c[k] for c in checked for k in CHECKS) if checked else "n/a"
    return [
        pathlib.Path(path).parent.name,
        stats.get("flush_max_s", stats.get("save_max_s")),
        max(stream[k]["work_max_us"] for k in ("add", "update", "delete")) / 1e6,
        stats.get("save_writer_max_s", "n/a"),
        stats.get("writer_max_beside_flush_s", "n/a"),
        max(stream[k]["sched_max_us"] for k in ("add", "update", "delete")) / 1e6,
        round(stream["phase"]["write_bytes"] / changed),
        line["size"]["disk_total_bytes"],
        round(line["recall_min"], 4),
        sorted({o["source"] for o in opens}),
        wrong,
        *(sum(o[k] for o in opens) for k in OPENS),
    ]


print("| run | flush or save max s | longest write s | writer in save s (own clock) | write beside flush s (own clock) | slowest write on schedule s | bytes written per changed row | disk bytes | lowest recall | opens | index errors | wrong rows | rows not committed | deleted returned |")
print("|---" * 14 + "|")
for p in sorted(sys.argv[1:]):
    print("| " + " | ".join(str(x) for x in row(p)) + " |")
