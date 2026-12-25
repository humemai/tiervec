# shellcheck shell=bash
# The engines of the database test and how each is connected; sourced by kit.sh and the kit's run_ab.sh. `engine_args NAME` sets ARGS.
# Each engine's params and threads are one line of engines.tsv (name, params, threads; tabs): the library test's picks, written and checked by
# picks.py.
# ENGINES_FILE names another file. Needs: adapters (the folder of the bake-off's adapters) and CARGO_TARGET_DIR.
ENGINES_ALL="none tiervec-own tiervec-own-grow tiervec-common tiervec-common-grow faiss qdrant diskann3 diskann3-own diskann3-store faiss-list diskann3-list vec1"
engine_args() {
  local rust="$CARGO_TARGET_DIR/adapter/release" file="${ENGINES_FILE:-$engines_dir/engines.tsv}" line params threads so
  line="$(awk -F '\t' -v n="$1" '$1 == n' "$file")"
  [ -n "$line" ] || { echo "no line for $1 in $file" >&2; return 2; }
  IFS=$'\t' read -r _ params threads <<< "$line"
  case $1 in
    none) ARGS=(--mode none) ;;
    # tiervec's own way twice, one line each in engines.tsv: sealed segments (mergeMode INSERT), and one graph that grows (GROW)
    tiervec-own | tiervec-own-grow) ARGS=(--mode own) ;;
    tiervec-common | tiervec-common-grow) so="$rust/libbk_tiervec.so" ;;
    faiss) so="$adapters/faiss/build/libbk_faiss.so" ;;
    qdrant) so="$rust/libbk_qdrant.so" ;;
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
    none | tiervec-own | tiervec-own-grow | diskann3-own | vec1) ;;
    *) ARGS=(--mode common --adapter "$so") ;;
  esac
  ARGS+=(--params "$params" --threads "$threads")
}
