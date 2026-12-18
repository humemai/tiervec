#!/usr/bin/env bash
# Builds the folder of the kit of the memory study from three commits of humemai/tiervec:
#   bash make_kit.sh <kit name> <commit before #717> <commit with #717> <commit of the peak branch> <target folder>
# src-<label>/ is `git archive` of the rust/ of each commit; the program rust/examples/mem703.rs of the third commit is copied into all three (the older commits do not
# have it); the other files are those of research/703-memory at the third commit. SHA256SUMS covers all of them and run_ab.sh checks it before every claim.
set -euo pipefail
KIT="${1:?kit name}"; A="${2:?commit before}"; B="${3:?commit with 717}"; C="${4:?commit of the peak branch}"; TARGET="${5:?target folder}"
REPO="$(git rev-parse --show-toplevel)"
[ ! -e "$TARGET" ] || { echo "$TARGET exists: a kit folder is never rebuilt in place" >&2; exit 2; }
mkdir -p "$TARGET"
for lc in "before:$A" "with717:$B" "new:$C"; do
  l="${lc%%:*}"; c="${lc#*:}"
  git -C "$REPO" cat-file -e "$c^{commit}"
  mkdir -p "$TARGET/src-$l"
  git -C "$REPO" archive "$c" rust | tar -x -C "$TARGET/src-$l"
  git -C "$REPO" show "$C:rust/examples/mem703.rs" > "$TARGET/src-$l/rust/examples/mem703.rs"
  git -C "$REPO" rev-parse "$c" > "$TARGET/src-$l/COMMIT"
done
git -C "$REPO" show "$C:research/703-memory/run_ab.sh" > "$TARGET/run_ab.sh"
for f in config.env README.md; do git -C "$REPO" show "$C:research/703-memory/kits/$KIT/$f" > "$TARGET/$f"; done
chmod +x "$TARGET/run_ab.sh"
(cd "$TARGET" && find . -type f ! -name SHA256SUMS | LC_ALL=C sort | xargs sha256sum > SHA256SUMS)
echo "kit $KIT at $TARGET: $(wc -l < "$TARGET/SHA256SUMS") files"
