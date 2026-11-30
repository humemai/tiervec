# #13: the build peak against the estimate

The estimate is what a tier gives `HostEnv.acquireBuild` and adds to `bytesHeld()` before a background merge. This folder compares it with measured peaks. The code measured is commit `6c1fa22` plus the task log change of #227, which does not touch a build. Run [46323025993](https://github.com/humemai/tiervec/actions/runs/46323025993) on GitHub-hosted runners (4 vCPU), Temurin 25, one run per cell, not timed. Cosine, generated vectors, `M` 16, `efConstruction` 200, 4 build threads, no rate limit. 128, 384, and 768 dimensions, and 384 with SQ8.

## Result

| Build | Live peak / estimate, 10,000 and 50,000 rows | Live peak / estimate, 100 rows | Smallest G1 headroom that finished, share of the estimate |
| --- | --- | --- | --- |
| seal | 0.92 to 0.98 | 4.17 to 4.89 | 125% to 175% |
| merge | 0.79 to 0.94 | not caught (build too short) | 100% to 175% |
| rebuild, records created by the source | 1.23 to 1.43 | 3.88 to 5.19 | 150% to 175% |
| rebuild, host already holds the vectors | 0.88 to 0.97 | 4.09 to 5.11 | 125% to 150% |

- At 10,000 and 50,000 rows the live bytes of a seal or a merge stayed below the estimate.
- `rebuildFrom` over records that the source creates one by one holds every vector next to the graph and the sealed graph: three copies, and the estimate counts two.
- A graph is built in blocks of 1,024 slots, so one block (1.5 MiB at 384 dimensions) is allocated even for one row.
- Under G1 a build needs free heap above its live bytes.

Since #13 the estimate adds one block of the builder to every build and 4 bytes per dimension and row to a rebuild. Against it the highest live peak of these runs is 0.97 of the estimate (`summary.md`, computed from the same runs). The harness prints `estimatedBuildBytes` of the measured commit; a rebuild asks with `estimatedRebuildBytes` since #13.

## What the figures do not say

The live peak is sampled with full collections while the build runs, so it can only miss. At 100 to 2,000 rows a build can end between two samples, and a low figure there says nothing. The heap caps are `-Xmx` set to the heap in use before the build (read under the Serial collector) plus a share of the estimate, so the share also pays for G1's headroom on what was already held.

## Files

| File | What it holds |
| --- | --- |
| `summary.md` | Every cell, written by `summarize.py` |
| `runs/peak-*.txt`, `runs/cap-*.txt` | One line per sampled run and per capped run |
| `runs/env-*.txt` | The JDK and the runner of each job |
| `gc-logs.tar.gz` | The GC log of every run |
| `run.sh`, `harness/` | The script and the Java class, which sits in the library's package to read the estimate |

To compute the tables again, from this folder: `uv run --no-project python summarize.py`. To measure again: compile `src/main/java` into a directory and run `./run.sh CLASSES OUT KIND`.
