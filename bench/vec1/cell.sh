#!/usr/bin/env bash
# One step of the tiervec against vec1 head-to-head (humemai/tiervec#502). Called by the kit's run_ab.sh, or by hand:
#   cell.sh truth <ds> <size>               exact top-10 of the first NQ queries (once per data set and size), checked against the published truth
#   cell.sh arm <ds> <size> <rep> <arm>     one arm in one process: load, build, restart, sweep; writes JSON lines to its own file $H2H_OUT/<ds>-<size>-<arm>-r<rep>.jsonl
#   cell.sh build <ds> <size> <arm>         load and build one arm and keep its database in $H2H_WORK/cells/<ds>-<size>-<arm> (writes <ds>-<size>-<arm>-build.jsonl)
#   cell.sh search <ds> <size> <round> <arm> <state>   sweep the kept database of an arm in one process; state warm (the file read through first) or cold
#                                           (before every query the page cache of the file and SQLite's own cache are dropped); writes <ds>-<size>-<arm>-<state>-r<round>.jsonl
#   cell.sh evict <ds> <size> <arm>         drop the operating system's cached pages of a kept database (untimed, between arms)
#   cell.sh clean <ds> <size> <arm>         remove a kept database
# arm also: tv-own (tiervec with its own copy of the vectors; the other tiervec arms read the host table).
# ds: caselaw (1536 dimensions, L2, published truth) or wiki (768 dimensions, cosine: vec1 has no inner product; truth by brute force here).
# size: 100k, 1m, or smoke (20,000 rows, 50 queries). arm: vec1-opq, vec1-ivf, tv-over, tv-codes (see src/main.rs).
# Environment: H2H_BIN (the built binary), H2H_DATA (the vectors folder), H2H_WORK (scratch for databases and truth files), H2H_OUT (result folder),
# H2H_THREADS (default 8), H2H_NQ (default 1000), H2H_CACHE_KIB (default 262144).
set -euo pipefail
: "${H2H_BIN:?}" "${H2H_DATA:?}" "${H2H_WORK:?}" "${H2H_OUT:?}"
MODE="${1:?mode}"; DS="${2:?ds}"; SIZE="${3:?size}"
THREADS="${H2H_THREADS:-8}"; NQ="${H2H_NQ:-1000}"
case "$DS" in
  caselaw) BASE="$H2H_DATA/caselaw-1536/caselaw_base_prefix1M.bin"; QUERIES="$H2H_DATA/caselaw-1536/caselaw_query_embeddings.bin"; METRIC=l2; CODESIZE=64 ;;
  wiki)    BASE="$H2H_DATA/wiki-cohere-768/wikipedia_base_prefix1M.bin"; QUERIES="$H2H_DATA/wiki-cohere-768/wikipedia_query.bin"; METRIC=cosine; CODESIZE=48 ;;
  *) echo "unknown ds $DS" >&2; exit 2 ;;
esac
PUBLISHED=""
case "$SIZE" in
  100k)  N=100000;  [ "$DS" = caselaw ] && PUBLISHED="$H2H_DATA/caselaw-1536/caselaw_gt_100K.bin" ;;
  1m)    N=1000000; [ "$DS" = caselaw ] && PUBLISHED="$H2H_DATA/caselaw-1536/caselaw_gt_1M.bin" ;;
  smoke) N=20000; NQ=50 ;;
  *) echo "unknown size $SIZE" >&2; exit 2 ;;
esac
TRUTH="$H2H_WORK/truth/$DS-$SIZE.bin"
mkdir -p "$H2H_OUT" "$H2H_WORK/truth"
case "$MODE" in
  truth)
    PUB=(); [ -n "$PUBLISHED" ] && PUB=(--published "$PUBLISHED")
    "$H2H_BIN" truth --data "$BASE" --queries "$QUERIES" --n "$N" --nq "$NQ" --metric "$METRIC" --threads "$THREADS" --out "$TRUTH" "${PUB[@]}" ;;
  arm)
    REP="${4:?rep}"; ARM="${5:?arm}"
    [ -s "$TRUTH" ] || { echo "no truth file $TRUTH: run the truth step first" >&2; exit 2; }
    WORKDIR="$H2H_WORK/cells/$DS-$SIZE-$ARM-r$REP"
    # a cell writes to a temp file of its own attempt and links it to its result file only when the cell succeeds; the link is atomic and never
    # replaces an earlier result, so a failed or concurrent attempt leaves no partial file and a rerun must first move the old result aside
    FINAL="$H2H_OUT/$DS-$SIZE-$ARM-r$REP.jsonl"
    [ -e "$FINAL" ] && { echo "$FINAL exists: move it aside to measure this cell again" >&2; exit 2; }
    PART=$(mktemp -- "$H2H_OUT/.$DS-$SIZE-$ARM-r$REP.XXXXXX.part")
    trap 'rm -f -- "$PART"' EXIT
    "$H2H_BIN" run --arm "$ARM" --label "$DS-$SIZE" --data "$BASE" --queries "$QUERIES" --truth "$TRUTH" --n "$N" --nq "$NQ" --metric "$METRIC" \
      --threads "$THREADS" --codesize "$CODESIZE" --rep "$REP" --cache-kib "${H2H_CACHE_KIB:-262144}" --work "$WORKDIR" --out "$PART"
    chmod "$(printf '%o' $(( 0666 & ~0$(umask) )))" -- "$PART"  # mktemp makes 0600; the result gets the mode the umask gives a new file
    if ! ln -- "$PART" "$FINAL"; then
      if [ -e "$FINAL" ]; then echo "$FINAL appeared during the run (another attempt of this cell): this result is not published" >&2
      else trap - EXIT; echo "could not link $PART to $FINAL (the result folder must allow hard links); the result is kept in $PART" >&2; fi
      exit 2
    fi
    rm -rf -- "${WORKDIR:?}" ;;
  build|search)
    if [ "$MODE" = build ]; then ARM="${4:?arm}"; REP=0; STATE=none; PHASE=build; NAME="$DS-$SIZE-$ARM-build"
    else REP="${4:?round}"; ARM="${5:?arm}"; STATE="${6:?state warm or cold}"; PHASE=search; NAME="$DS-$SIZE-$ARM-$STATE-r$REP"; fi
    [ -s "$TRUTH" ] || { echo "no truth file $TRUTH: run the truth step first" >&2; exit 2; }
    WORKDIR="$H2H_WORK/cells/$DS-$SIZE-$ARM"
    FINAL="$H2H_OUT/$NAME.jsonl"
    [ -e "$FINAL" ] && { echo "$FINAL exists: move it aside to measure this cell again" >&2; exit 2; }
    PART=$(mktemp -- "$H2H_OUT/.$NAME.XXXXXX.part")
    trap 'rm -f -- "$PART"' EXIT
    "$H2H_BIN" run --arm "$ARM" --label "$DS-$SIZE" --data "$BASE" --queries "$QUERIES" --truth "$TRUTH" --n "$N" --nq "$NQ" --metric "$METRIC" \
      --threads "$THREADS" --codesize "$CODESIZE" --rep "$REP" --cache-kib "${H2H_CACHE_KIB:-262144}" --work "$WORKDIR" --out "$PART" \
      --phase "$PHASE" --state "$STATE" ${H2H_SETTINGS:+--settings "$H2H_SETTINGS"}
    chmod "$(printf '%o' $(( 0666 & ~0$(umask) )))" -- "$PART"
    if ! ln -- "$PART" "$FINAL"; then
      if [ -e "$FINAL" ]; then echo "$FINAL appeared during the run (another attempt of this cell): this result is not published" >&2
      else trap - EXIT; echo "could not link $PART to $FINAL (the result folder must allow hard links); the result is kept in $PART" >&2; fi
      exit 2
    fi ;;
  evict)
    "$H2H_BIN" evict --path "$H2H_WORK/cells/$DS-$SIZE-${4:?arm}/db.sqlite" ;;
  clean)
    rm -rf -- "${H2H_WORK:?}/cells/$DS-$SIZE-${4:?arm}" ;;
  *) echo "unknown mode $MODE" >&2; exit 2 ;;
esac
