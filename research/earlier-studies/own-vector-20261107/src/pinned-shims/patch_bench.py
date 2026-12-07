"""patch_bench.py STAGED_HARNESS_DIR: the one source change of a pinned build (build-pinned.sh).

Edits the STAGED COPY of Bench.java (never the file in src/harness): every result row, and the header row, gets a column "sources" taken from the env var OWNVEC_SOURCES
(tiervec@<full sha>, set by pinned-env.sh) when it is set and not empty. Nothing else changes: same rows, same other columns. The anchors are the real bytes of Bench.java; each must
occur exactly once or nothing is written.
"""
import os
import sys

ANCHORS = [
    (
        '        if (tag != null && !tag.isEmpty()) r = cat(r, "harness", tag);\n',
        '        if (tag != null && !tag.isEmpty()) r = cat(r, "harness", tag);\n'
        '        final String pinSources = System.getenv("OWNVEC_SOURCES"); // pinned build: the library sources of this row\n'
        '        if (pinSources != null && !pinSources.isEmpty()) r = cat(r, "sources", pinSources);\n',
    ),
    (
        '"cmd", "header", "harness", "own-vector-20261107", ',
        '"cmd", "header", "harness", "own-vector-20261107", "sources", System.getenv().getOrDefault("OWNVEC_SOURCES", ""), ',
    ),
]


def main(argv):
    if len(argv) != 2:
        print("usage: patch_bench.py STAGED_HARNESS_DIR", file=sys.stderr)
        return 2
    path = os.path.join(argv[1], "Bench.java")
    with open(path, encoding="utf-8") as fh:
        src = fh.read()
    for old, _new in ANCHORS:
        n = src.count(old)
        if n != 1:
            print("patch_bench.py: anchor occurs %d times (need 1): %r" % (n, old), file=sys.stderr)
            return 1
    for old, new in ANCHORS:
        src = src.replace(old, new, 1)
    tmp = path + ".new"
    with open(tmp, "w", encoding="utf-8") as fh:
        fh.write(src)
    os.replace(tmp, path)
    print("patch_bench.py: Bench.java patched (%d anchors) in %s" % (len(ANCHORS), argv[1]))
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv))
