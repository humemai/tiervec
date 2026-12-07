#!/usr/bin/env bash
# pinned-env.sh: SOURCE it (. pinned-env.sh) with PINNED=<SHA12> (or <SHA12><suffix>, the name after harness-pinned-) to select a pinned build made by build-pinned.sh. It sets
#   CLASSES          $PINNED_BASE/harness-pinned-$PINNED/classes (run.sh, run-filter.sh and every test script read CLASSES)
#   OWNVEC_SOURCES   tiervec@<full sha> from PINNED-SOURCES.txt (Bench writes it as the column "sources" of every row and of the header row)
#   OWNVEC_RESULTS   $PINNED_BASE/results-pinned-$PINNED unless already set: rows of a pinned build never land in the old results/ files (their harness tags are shared with the old copies' rows)
# and refuses (return 2) when PINNED is unset or the directory has no PINNED-SOURCES.txt and classes. It builds nothing and writes nothing. A caller that must not build (suite.sh with PINNED) sources this instead of build.sh.
_pb=${PINNED_BASE:-~/build-scratch/own-vector-20261107}
if [ -z "${PINNED:-}" ]; then echo "pinned-env.sh: PINNED is not set" >&2; return 2; fi
case "$PINNED" in *[!A-Za-z0-9._-]*) echo "pinned-env.sh: PINNED must use letters, digits . _ - only: $PINNED" >&2; return 2;; esac
_pd=$_pb/harness-pinned-$PINNED
if [ ! -s "$_pd/PINNED-SOURCES.txt" ] || [ ! -s "$_pd/classes/com/humemai/vec/TieredIndex.class" ] || [ ! -s "$_pd/classes/com/humemai/vec/harness/Bench.class" ]; then
  echo "pinned-env.sh: no pinned build $_pd (run build-pinned.sh first: PINNED=<sha12> is the directory name after harness-pinned-)" >&2; return 2
fi
_ps=$(sed -n 's/^tiervec_sha: //p' "$_pd/PINNED-SOURCES.txt" | head -1)
case "$_ps" in
  *[!0-9a-f]*|'') echo "pinned-env.sh: bad tiervec_sha in $_pd/PINNED-SOURCES.txt" >&2; return 2;;
esac
[ "${#_ps}" = 40 ] || { echo "pinned-env.sh: bad tiervec_sha in $_pd/PINNED-SOURCES.txt" >&2; return 2; }
export CLASSES=$_pd/classes
export OWNVEC_SOURCES=tiervec@$_ps
export OWNVEC_RESULTS=${OWNVEC_RESULTS:-$_pb/results-pinned-$PINNED}
unset _pb _pd _ps
