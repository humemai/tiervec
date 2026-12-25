# shellcheck shell=bash
# The engines of the database test and how each is connected; sourced by kit.sh and the kit's run_ab.sh. `engine_args NAME` sets ARGS.
# Each engine's params and threads are one line of engines.tsv (name, params, threads; tabs): the library test's picks, written and checked by
# picks.py.
# ENGINES_FILE names another file. Needs: adapters (the folder of the bake-off's adapters) and CARGO_TARGET_DIR.
# tiervec is one graph that grows (the -grow names). With SEGTWO_SHA set, a second tiervec commit is built beside it into SEGTWO_TARGET_DIR
# (the -segtwo names: sealed segments). The same with VAMANA_SHA and VAMANA_TARGET_DIR (the -vamana names: one flat graph with DiskANN3's
# link rule)
ENGINES_ALL="none tiervec-own-grow tiervec-common-grow faiss qdrant diskann3 diskann3-store faiss-list diskann3-list vec1${SEGTWO_SHA:+ tiervec-own-segtwo tiervec-common-segtwo}${VAMANA_SHA:+ tiervec-own-vamana tiervec-common-vamana}"
# It sets ENGINE_BIN too: the harness to run.
engine_args() {
  local target="$CARGO_TARGET_DIR"
  [[ "$1" != *-segtwo ]] || target="${SEGTWO_TARGET_DIR:?the second tiervec commit is not built}"
  [[ "$1" != *-vamana ]] || target="${VAMANA_TARGET_DIR:?the Vamana tiervec commit is not built}"
  ENGINE_BIN="$target/release/dbtest"
  local rust="$target/adapter/release" file="${ENGINES_FILE:-$engines_dir/engines.tsv}" line params threads so
  line="$(awk -F '\t' -v n="$1" '$1 == n' "$file")"
  [ -n "$line" ] || { echo "no line for $1 in $file" >&2; return 2; }
  IFS=$'\t' read -r _ params threads <<< "$line"
  if [ "$params" = @vamana ]; then
    params="$(awk -F '\t' -v n="${VAMANA_SETTING:-v64a11}" '$1 == n { print $3 }' "$(dirname "${BASH_SOURCE[0]}")/picks/vamana.tsv")"
    [ -n "$params" ] || { echo "VAMANA_SETTING=${VAMANA_SETTING:-} is not a row of picks/vamana.tsv" >&2; return 2; }
  fi
  case $1 in
    none) ARGS=(--mode none) ;;
    # tiervec's own way, and through the common way, one line each in engines.tsv
    tiervec-own-grow | tiervec-own-segtwo | tiervec-own-vamana) ARGS=(--mode own) ;;
    tiervec-common-grow | tiervec-common-segtwo | tiervec-common-vamana) so="$rust/libbk_tiervec.so" ;;
    faiss) so="$adapters/faiss/build/libbk_faiss.so" ;;
    qdrant | qdrant-own) so="$rust/libbk_qdrant.so" ;;
    diskann3) so="$rust/libbk_diskann3.so" ;;
    # its redo log is off unless the params say otherwise: saves go through the common way
    diskann3-store) so="$rust/libbk_diskann3_store.so" ;;
    # an exact list of the newest rows in front of the adapter (newest-list); kit.sh build makes these copies, each naming the one inside
    faiss-list) so="$rust/list/libbk_faiss_list.so" ;;
    diskann3-list) so="$rust/list/libbk_diskann3_list.so" ;;
    # DiskANN3's native way (src/dann): codes and links in tables of the database
    diskann3-own) ARGS=(--mode own-diskann3) ;;
    vec1) ARGS=(--mode vec1) ;;
    *) echo "unknown engine $1" >&2; return 2 ;;
  esac
  case $1 in
    none | tiervec-own-grow | tiervec-own-segtwo | tiervec-own-vamana | diskann3-own | vec1) ;;
    qdrant-own) ARGS=(--mode qdrant-own --adapter "$so") ;;
    *) ARGS=(--mode common --adapter "$so") ;;
  esac
  ARGS+=(--params "$params" --threads "$threads")
}
