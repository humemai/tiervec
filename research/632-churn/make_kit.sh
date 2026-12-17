#!/usr/bin/env bash
# Builds the folder of a kit of the churn study from a commit of humemai/tiervec: bash make_kit.sh <kit name> <commit> <target folder>
# (the folder that the Worker's study root holds). src/ is `git archive` of the commit (java/src/main, java/src/bench, and bench/vec1/vec1 as src/vec1),
# the other files are those of research/632-churn at that commit; SHA256SUMS covers all of them and run_ab.sh checks it before every claim.
set -euo pipefail
KIT="${1:?kit name, e.g. 20261217a}"; COMMIT="${2:?commit}"; TARGET="${3:?target folder}"
REPO="$(git rev-parse --show-toplevel)"
[ -d "$REPO/research/632-churn/kits/$KIT" ] || { echo "no kits/$KIT in research/632-churn" >&2; exit 2; }
[ ! -e "$TARGET" ] || { echo "$TARGET exists: a kit folder is never rebuilt in place" >&2; exit 2; }
git -C "$REPO" cat-file -e "$COMMIT^{commit}"
mkdir -p "$TARGET/src"
git -C "$REPO" archive "$COMMIT" java/src/main java/src/bench | tar -x -C "$TARGET" --strip-components=1
mkdir -p "$TARGET/src/vec1"
git -C "$REPO" archive "$COMMIT" bench/vec1/vec1 | tar -x -C "$TARGET/src/vec1" --strip-components=3
for f in run_ab.sh churn_sqlite.py prep_pool_bin.py summarize.py PREREG.md; do git -C "$REPO" show "$COMMIT:research/632-churn/$f" > "$TARGET/$f"; done
for f in config.env README.txt jars-bench.sha256 jars-arcadedb.sha256; do git -C "$REPO" show "$COMMIT:research/632-churn/kits/$KIT/$f" > "$TARGET/$f"; done
git -C "$REPO" rev-parse "$COMMIT" > "$TARGET/COMMIT"
chmod +x "$TARGET/run_ab.sh"
(cd "$TARGET" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs sha256sum > SHA256SUMS)
echo "kit $KIT at $TARGET: $(wc -l < "$TARGET/SHA256SUMS") files"
