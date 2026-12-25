# shellcheck shell=bash
# The engines of the database test and how each is connected; sourced by kit.sh and the kit's run_ab.sh. `engine_args NAME` sets ARGS.
# The settings of the libraries are PARAMS_<name> if set: take them from the library test's pick before a timed run.
# Needs: adapters (the folder of the bake-off's adapters) and CARGO_TARGET_DIR.
ENGINES_ALL="none tiervec-own tiervec-common faiss qdrant diskann3 diskann3-store vec1"
engine_args() {
  local rust="$CARGO_TARGET_DIR/adapter/release" tv='{"graph.sq8":true,"graph.sq8Only":true,"mergeMode":"INSERT"}'
  local d3='{"repr":"scalar","bits":8,"rerank":"none","R":28,"max_degree":32,"L_build":100,"alpha":1.2,"scalar_std":2.0}'
  case $1 in
    none) ARGS=(--mode none) ;;
    tiervec-own) ARGS=(--mode own --params "${PARAMS_tiervec:-$tv}") ;;
    tiervec-common) ARGS=(--mode common --adapter "$rust/libbk_tiervec.so" --params "${PARAMS_tiervec:-$tv}") ;;
    faiss) ARGS=(--mode common --adapter "$adapters/faiss/build/libbk_faiss.so"
      --params "${PARAMS_faiss:-{\"index\":\"hnswsq\",\"M\":16,\"rerank_k\":0,\"ef_construction\":200\}}") ;;
    qdrant) ARGS=(--mode common --adapter "$rust/libbk_qdrant.so" --params "${PARAMS_qdrant:-{\"m\":16,\"quantization\":\"tq8only\",\"rescore\":false\}}") ;;
    diskann3) ARGS=(--mode common --adapter "$rust/libbk_diskann3.so" --params "${PARAMS_diskann3:-$d3}") ;;
    # its redo log is off: saves go through the common way
    diskann3-store) ARGS=(--mode common --adapter "$rust/libbk_diskann3_store.so" --params "${PARAMS_diskann3:-$d3}") ;;
    vec1) ARGS=(--mode vec1 --params "${PARAMS_vec1:-{\"index\":\"flat\"\}}") ;;
    *) echo "unknown engine $1" >&2; return 2 ;;
  esac
}
