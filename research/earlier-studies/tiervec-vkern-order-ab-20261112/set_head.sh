#!/usr/bin/env bash
# REMOVE WHEN: humemai/tiervec#105 is merged or closed and the numbers are in it (README.md).
# set_head.sh FULL_HEAD_SHA: move arm B to a new head of PR 105 (the branch fix-forged-file-ulp was pushed again). Edits SHA_B in env.sh, the two B lines of PINS (the repo pin and the pr pin) and the env.sh line of SHA256SUMS,
# each through FILE.new + syntax check + mv (never in place), and refuses while run_ab.sh of this study runs or while any OUT of this folder holds a finished run (data measured at the old head is never pooled
# with the new head: a new head after a run is a NEW study, README point 8: new OUT, new README section). It does not touch README.md: edit the sha in section 2 by hand. The class directories are named by sha, so the next
# start of run_ab.sh builds the new arm B in its prep step (a new worktree and class directory under ~/build-scratch/tiervec-vkern-order-ab-20261112/); delete ident.env there first so that the identity is recorded again.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
NEW=${1:?full 40-character head sha}
[[ "$NEW" =~ ^[0-9a-f]{40}$ ]] || { echo "need a full 40-character sha" >&2; exit 2; }
for p in /proc/[0-9]*; do
  [ -r "$p/cmdline" ] || continue
  if tr '\0' ' ' < "$p/cmdline" 2> /dev/null | grep -q "$HERE/[r]un_ab.sh"; then echo "run_ab.sh of this study runs (pid ${p#/proc/}): not now" >&2; exit 3; fi
done
if ls "$HERE"/*/ab/*.meta 2> /dev/null | grep -qv "^$HERE/dry/"; then echo "an OUT of this study holds finished runs at the old head: a new head is a new study (new OUT, new README section), not an edit" >&2; exit 4; fi
OLD=$(sed -n 's/^SHA_B=\([0-9a-f]\{40\}\).*/\1/p' "$HERE/env.sh")
[ ${#OLD} = 40 ] || { echo "no SHA_B in env.sh" >&2; exit 5; }
sed -e "s/^SHA_B=$OLD/SHA_B=$NEW/" "$HERE/env.sh" > "$HERE/env.sh.new"
grep -q "^SHA_B=$NEW" "$HERE/env.sh.new" || { echo "env.sh edit did not apply" >&2; rm -f "$HERE/env.sh.new"; exit 6; }
bash -n "$HERE/env.sh.new"
sed -e "s/^repo humemai\/tiervec $OLD /repo humemai\/tiervec $NEW /" -e "s/^\(pr humemai\/tiervec#105 open \)[0-9a-f]*/\1${NEW:0:10}/" -e "s/^checked .*/checked $(date +%F)/" "$HERE/PINS" > "$HERE/PINS.new"
grep -q "^repo humemai/tiervec $NEW " "$HERE/PINS.new" && grep -q "open ${NEW:0:10}\$" "$HERE/PINS.new" || { echo "PINS edit did not apply" >&2; rm -f "$HERE/env.sh.new" "$HERE/PINS.new"; exit 7; }
{ grep -v ' env.sh$' "$HERE/SHA256SUMS"; ( cd "$HERE" && sha256sum env.sh.new | sed 's/ env.sh.new$/ env.sh/' ); } > "$HERE/SHA256SUMS.new"
grep -q ' env.sh$' "$HERE/SHA256SUMS.new" || { echo "SHA256SUMS edit did not apply" >&2; rm -f "$HERE/env.sh.new" "$HERE/PINS.new" "$HERE/SHA256SUMS.new"; exit 8; }
mv "$HERE/env.sh.new" "$HERE/env.sh" && mv "$HERE/PINS.new" "$HERE/PINS" && mv "$HERE/SHA256SUMS.new" "$HERE/SHA256SUMS"
echo "arm B is now $NEW (was $OLD); edit the sha in README.md section 2 by hand; rm ~/build-scratch/tiervec-vkern-order-ab-20261112/ident.env so that prep.sh records the new identity at the next start"
