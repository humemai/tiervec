#!/usr/bin/env bash
# run-pinned.sh <Bench args...>: run.sh against a pinned build. PINNED=<sha12> is required (see pinned-env.sh: CLASSES, OWNVEC_SOURCES, OWNVEC_RESULTS), everything else is run.sh (same JVM, flags, caps, env: XMX, MEMMAX, TIMEOUT).
# run.sh already takes its class path from CLASSES, so this file only sets the environment and calls it; run.sh itself is unchanged.
set -euo pipefail
HERE=$(cd "$(dirname "$0")" && pwd)
[ -n "${PINNED:-}" ] || { echo "run-pinned.sh: PINNED=<sha12> is required (the build is made by build-pinned.sh)" >&2; exit 2; }
[ "${1:-}" != smoke ] || { echo "run-pinned.sh: run.sh smoke is the default build's self-test; use test-pinned.sh" >&2; exit 2; }
# shellcheck source=pinned-env.sh
. "$HERE/pinned-env.sh"
exec bash "$HERE/run.sh" "$@"
