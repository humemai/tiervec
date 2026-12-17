#!/usr/bin/env bash
# Builds the folder of a kit of the Rust against Java study from a commit of humemai/tiervec: bash make_kit.sh <kit name> <commit> <target folder>
# (the folder that the Worker's study root holds). src/ is `git archive` of the commit: java/src/main, rust/ as src/rust and bench/vec1 as src/bench/vec1 (the path dependency ../../rust of the latter stays valid), and the Java
# driver as src/Cmp639.java; the other files are those of research/639-rust-vs-java at that commit. SHA256SUMS covers all of them and run_ab.sh
# checks it before every claim.
set -euo pipefail
KIT="${1:?kit name, e.g. 20261217a}"; COMMIT="${2:?commit}"; TARGET="${3:?target folder}"
REPO="$(git rev-parse --show-toplevel)"
S=research/639-rust-vs-java
git -C "$REPO" cat-file -e "$COMMIT^{commit}"
git -C "$REPO" cat-file -e "$COMMIT:$S/kits/$KIT/config.env" || { echo "no kits/$KIT in $S at $COMMIT" >&2; exit 2; }
[ ! -e "$TARGET" ] || { echo "$TARGET exists: a kit folder is never rebuilt in place" >&2; exit 2; }
mkdir -p "$TARGET"
git -C "$REPO" archive "$COMMIT" java/src/main rust bench/vec1 | tar -x -C "$TARGET" --transform 's,^java/src/main,src/main,;s,^rust,src/rust,;s,^bench/vec1,src/bench/vec1,'
git -C "$REPO" show "$COMMIT:java/src/bench/java/ai/humem/tiervec/Cmp639.java" > "$TARGET/src/Cmp639.java"
for f in run_ab.sh summarize.py PREREG.md; do git -C "$REPO" show "$COMMIT:$S/$f" > "$TARGET/$f"; done
for f in config.env README.txt; do git -C "$REPO" show "$COMMIT:$S/kits/$KIT/$f" > "$TARGET/$f"; done
git -C "$REPO" rev-parse "$COMMIT" > "$TARGET/COMMIT"
chmod +x "$TARGET/run_ab.sh"
(cd "$TARGET" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs sha256sum > SHA256SUMS)
echo "kit $KIT at $TARGET: $(wc -l < "$TARGET/SHA256SUMS") files"
