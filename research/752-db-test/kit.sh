#!/usr/bin/env bash
# The kit: `kit.sh build` compiles the harness and the tiervec and FAISS adapters; `kit.sh run OUT` runs the baseline, tiervec both ways,
# and FAISS, each in its own control group, and writes the table to OUT/table.md. `run` is long: it belongs on a quiet host, not in a build slot.
# Environment: POOL and QUERIES (big-ann style fp32 files; POOL needs at least N rows plus the stream's adds), N (100000), OPS (20000),
# KILLS (3), SYNC (normal|full), ENGINES ("none tiervec-own tiervec-common faiss"), MEM (the cgroup's limit, 6G), CARGO_TARGET_DIR.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
faiss="$here/../752-core-bakeoff/adapters/faiss"
tiervec="$CARGO_TARGET_DIR/adapter/release/libbk_tiervec.so"
build() {
  cargo build --release --locked --manifest-path "$here/../752-core-bakeoff/adapters/tiervec/Cargo.toml" --target-dir "$CARGO_TARGET_DIR/adapter"
  bash "$faiss/fetch.sh" && bash "$faiss/build-deps.sh" && make -C "$faiss"
  (cd "$here" && cargo build --release --locked)
}
run() {
  local out n="${N:-100000}" bin="$CARGO_TARGET_DIR/release/dbtest"
  mkdir -p "$1"; out="$(cd "$1" && pwd)"
  local common=(--pool "${POOL:?}" --queries "${QUERIES:?}" --truth-dir "$out/truth" --n "$n" --ops "${OPS:-20000}" --mix write --tune-queries 200)
  [ -f "$out/truth/tune.json" ] || "$bin" gen "${common[@]}" > "$out/gen.log" 2>&1
  local lines=() failed=0
  for e in ${ENGINES:-none tiervec-own tiervec-common faiss}; do
    local args=(--kills "${KILLS:-3}")
    case $e in
      none) args=(--mode none) ;;
      tiervec-own) args+=(--mode own) ;;
      tiervec-common) args+=(--mode common --adapter "$tiervec" --params '{"graph.sq8":true,"graph.sq8Only":true,"mergeMode":"INSERT"}') ;;
      faiss) args+=(--mode common --adapter "$faiss/build/libbk_faiss.so" --params '{"index":"hnswsq","M":16,"rerank_k":0,"ef_construction":200}') ;;
      *) echo "unknown engine $e" >&2; exit 2 ;;
    esac
    rm -f "$out/$e.jsonl"
    echo "## $e"
    systemd-run --user --scope -q -p MemoryMax="${MEM:-6G}" -p MemorySwapMax=0 uv run --no-project python "$here/crosscheck.py" "$out/$e.jsonl" \
      "$bin" run "${common[@]}" --sync "${SYNC:-normal}" --engine "$e" --dir "$out/db" --out "$out/$e.jsonl" "${args[@]}" 2>&1 | tee "$out/$e.log" | tail -9 || failed=1
    rm -rf "$out/db"
    [ -s "$out/$e.jsonl" ] && lines+=("$out/$e.jsonl")
  done
  uv run --no-project python "$here/summary.py" "${lines[@]}" | tee "$out/table.md"
  return $failed
}
case "${1:-}" in
  build) build ;;
  run) run "${2:?usage: kit.sh run OUT}" ;;
  *) echo "usage: kit.sh build | run OUT" >&2; exit 2 ;;
esac
