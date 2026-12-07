# REMOVE WHEN: the exact-vs-graph-agent-memory-20261101 study (README.md here) is reported or dropped. Sourced by prep.sh, run_one.sh, run_ab.sh, dry.sh, release.sh. Needs $H = this folder.
# RE-PINNED 2026-11-06 (README amendment, tools/repin_pair.sh): pair merged-wheels-pair-release-26.11.1 (bindings 2f28a328be, engine a3a5d12457), native sha256 3baccb356e5b48425c7d1c7d6f916b3a646a8429cf82ae595bcecdb9e30c8c54, jvm sha256 fb88664af2e9a52f0a8099e7b0e3d2bceb03437c1658f4c7fc825777b0db8934; SRC = ~/build-scratch/merged-wheels-pair-release-26.11.1. Older comment lines describe the earlier pins (history).
# WRITTEN 2026-11-01, NOT RUN. Pin = the matched dev pair dd45b53947 + e353330c5c (../matched-pair-dd45b53947-e353330c5c-20261101/README.md; SHA256SUMS of the pair directory): native `arcadedb` and `arcadedb-jvm`, both 26.11.1.dev0, `import arcadedb`, Python 3.12,
# through `uv run --no-project --with <wheel file> --with numpy python -I` (never pip, uv pip, uv venv, bare python3). One OUT per package: the package is chosen by WHEELFILE (default: the native wheel).
NATIVE_WHEEL=~/build-scratch/native-release-26.11.1/dist/arcadedb-26.11.1-py3-none-manylinux_2_28_x86_64.whl
JVM_WHEEL=~/build-scratch/merged-wheels-pair-release-26.11.1/jvm/arcadedb_jvm-26.11.1-py3-none-manylinux_2_28_x86_64.whl
NATIVE_SHA=3baccb356e5b48425c7d1c7d6f916b3a646a8429cf82ae595bcecdb9e30c8c54
JVM_SHA=fb88664af2e9a52f0a8099e7b0e3d2bceb03437c1658f4c7fc825777b0db8934
WHEEL=26.11.1
WHEELFILE=${WHEELFILE:-$NATIVE_WHEEL}
ENGINE_BUILD=a3a5d12457   # the build number in SQL `SELECT version()` must start with this (am_exact.py checks it, on both packages)
[ -s "$WHEELFILE" ] || { echo "env.sh: wheel file missing: $WHEELFILE" >&2; return 1 2>/dev/null || exit 1; }
case $(basename "$WHEELFILE") in arcadedb_jvm-*) PKG=jvm; WANT_SHA=$JVM_SHA;; arcadedb-*) PKG=native; WANT_SHA=$NATIVE_SHA;; *) echo "env.sh: cannot tell the package kind (jvm|native) of $WHEELFILE" >&2; return 1 2>/dev/null || exit 1;; esac
PY=${PY:-3.12}
UVFLAGS=${UVFLAGS---offline}      # timed runs are offline: the uv cache must hold both wheels' dependencies (prep.sh runs once online, UVFLAGS="" there, and warms the cache for both wheels)
UVRUN=(uv run --no-project); [ -n "$UVFLAGS" ] && UVRUN+=($UVFLAGS); UVRUN+=(--python "$PY" --with "$WHEELFILE" --with numpy python -I)
BASE=${BASE:-$HOME/build-scratch/exact-vs-graph-20261106-rel}   # disk, not /tmp
PREP=${PREP:-$BASE/prep}                                    # PREP/data (insert stream, query set, plan, truth pieces), PREP/db/<unit>-<variant> (prebuilt, never opened by a timed run, copied per run)
WORK=${WORK:-$BASE/work}                                    # per-run database copy, deleted after the run
OLDPREP=${OLDPREP:-/nonexistent-no-old-engine-dbs}   # 2026-11-06: NOT the old study's prep any more. Its inf databases were built by engine e353330c5c; the release study builds every graph on a3a5d12457 (copy_old in prep.sh returns 1 when this dir is missing, so prep builds them). Was: $HOME/build-scratch/agent-memory-20261029/prep, whose n10000-inf and n100000-inf databases were copied, not rebuilt (prep.sh checks them against its db.pins)
DATA768=${DATA768:-$HOME/build-scratch/vector-quant-screen/data/dbpedia-openai3-768-100000}      # base.npy (100000 x 768, COSINE, unit norm), q.npy (1000 held-out queries)
DATA1536M=${DATA1536M:-$HOME/build-scratch/vector-quant-screen/data/dbpedia-openai3-1536-1000000}  # base.npy (999000 x 1536): the source of the insert stream (rows 100000.., never preloaded)
export AM_DATA768=$DATA768 AM_DATA1536M=$DATA1536M AM_PKG=$PKG
export AM_WALLCAP=${AM_WALLCAP:-10800} AM_QPT=${AM_QPT:-4} AM_EF=${AM_EF:-100} AM_POLL=${AM_POLL:-10} AM_HEAP=${AM_HEAP:-4g} AM_WHEEL=$WHEEL AM_ENGINE_BUILD=$ENGINE_BUILD AM_INSBASE=100000 AM_M=${AM_M:-1000}
UNITS=${UNITS:-"n10000 n30000 n100000"}     # unit = N0 preloaded vectors; n2000 is the dry-run world only
# Arms (README "Arms"): G = LSM_VECTOR graph, explicit build_graph_now() at idle every AM_M = 1000 turns, automatic rebuild off; X = exact scan, NO vector index on the type; Z = G again (A/A).
arms_of() { if [ -n "${ARMS_ONLY:-}" ]; then echo "${ARMS_ONLY//,/ }"; else echo "G X Z"; fi; }
# T per unit: bounded by the cost of the exact arm (README "Estimate"); T_OVERRIDE is for probes. Explicit builds at turns 1000 (and 2000 at n10000): (T - 1) / M of them.
turns_of() { if [ -n "${T_OVERRIDE:-}" ]; then echo "$T_OVERRIDE"; return; fi; case $1 in n100000) echo 1100;; n30000) echo 1500;; n10000) echo 2500;; n2000) echo "${SMOKE_T:-1500}";; *) echo 2500;; esac; }
ext_of() { echo 0; }                         # no automatic rebuild runs in any arm, so there is no rebuild to wait for after turn T
variant_of() { case $1 in X) echo none;; *) echo inf;; esac; }       # prebuilt database variant: inf = LSM_VECTOR with mutationsBeforeRebuild 1e9 (graph built by CREATE INDEX), none = rows only, no index
mbr_of() { case $1 in none) echo -1;; inf) echo 1000000000;; esac; }  # argument of `am_exact.py build` (-1 = no index)
variants_of() { local a; for a in $(arms_of "$1"); do variant_of "$a"; done | sort -u; }
# Rounds: n10000 and n30000 rounds 0..10 (round 0 dropped, 10 clean pairs), cap 16; n100000 rounds 0..4 (3 clean pairs, enough only for a factor >= 2 claim, README "Rule"), cap 8. Env NROUNDS / MAXR / NROUNDS_N100000 / MAXR_N100000 override (dry runs).
rounds_of() { case $1 in n100000) echo "${NROUNDS_N100000:-4}";; *) echo "${NROUNDS:-10}";; esac; }
cap_of() { local r; case $1 in n100000) r=${MAXR_N100000:-8};; *) r=${MAXR:-16};; esac; local n; n=$(rounds_of "$1"); [ "$r" -lt "$n" ] && r=$n; echo "$r"; }
