#!/usr/bin/env bash
# The kit: `kit.sh build` compiles the harness and the adapters; `kit.sh run OUT` runs the baseline, tiervec both ways,
# and FAISS, each in its own control group, and writes the table to OUT/table.md.
# `kit.sh build` needs FAISS_ROOT for FAISS (default under ~/build-scratch). `kit.sh parity OUT` (after build) checks recall against the library driver at 20,000 rows. `run` is long: it belongs on a quiet host, not in a build slot.
# Environment: POOL and QUERIES (big-ann style fp32 files; POOL needs at least N rows plus the stream's adds), N (100000), OPS (20000),
# KILLS (3), SYNC (normal|full), ENGINES (all of engines.sh), MEM (the cgroup's limit, 6G), CARGO_TARGET_DIR.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd)"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$here/target}"
faiss="$here/../752-core-bakeoff/adapters/faiss"
tiervec="$CARGO_TARGET_DIR/adapter/release/libbk_tiervec.so"
adapters="$here/../752-core-bakeoff/adapters"
# shellcheck source=engines.sh
engines_dir="$here"
. "$here/engines.sh"
build() {
  local x
  for x in tiervec qdrant diskann3 diskann3-store; do
    # from its own folder: that is where cargo finds the CPU level (x86-64-v3) the library test builds with
    (cd "$adapters/$x" && cargo build --release --locked --target-dir "$CARGO_TARGET_DIR/adapter")
  done
  bash "$faiss/fetch.sh"
  bash "$faiss/build-deps.sh"
  make -C "$faiss"
  list by-source "$CARGO_TARGET_DIR/adapter/release/libbk_diskann3_store.so" libbk_diskann3_list.so
  list filtered,by-source "$faiss/build/libbk_faiss.so" libbk_faiss_list.so
  (cd "$here" && cargo build --release --locked)
}
# the harness and tiervec's adapter alone: the second tiervec commit of a kit
build_tiervec() {
  (cd "$adapters/tiervec" && cargo build --release --locked --target-dir "$CARGO_TARGET_DIR/adapter")
  (cd "$here" && cargo build --release --locked)
}
# list FEATURES INNER NAME: newest-list with the functions that the inner adapter has, copied to its own name beside the file that names INNER
list() {
  (cd "$adapters/newest-list" && cargo build --release --locked --target-dir "$CARGO_TARGET_DIR/adapter" --features "$1")
  bash "$adapters/newest-list/wrap.sh" "$CARGO_TARGET_DIR/adapter/release/libbk_newest_list.so" "$2" "$CARGO_TARGET_DIR/adapter/release/list/$3"
}
run() {
  local out n="${N:-100000}" bin="$CARGO_TARGET_DIR/release/dbtest"
  mkdir -p "$1"; out="$(cd "$1" && pwd)"
  local common=(--pool "${POOL:?}" --queries "${QUERIES:?}" --truth-dir "$out/truth" --n "$n" --ops "${OPS:-20000}" --mix write)
  # the exact answers belong to these inputs: another pool or size needs another OUT
  local inputs="$POOL $(stat -c %s "$POOL") $QUERIES $(stat -c %s "$QUERIES") $n ${OPS:-20000}"
  [ ! -f "$out/inputs" ] || [ "$(cat "$out/inputs")" = "$inputs" ] || { echo "$out holds answers of other inputs" >&2; exit 2; }
  echo "$inputs" > "$out/inputs"
  [ -f "$out/truth/key.json" ] || "$bin" gen "${common[@]}" > "$out/gen.log" 2>&1
  local lines=() failed=0
  for e in ${ENGINES:-$ENGINES_ALL}; do
    engine_args "$e" || exit 2
    local args=("${ARGS[@]}")
    [ "$e" = none ] || args+=(--kills "${KILLS:-3}")
    rm -f "$out/$e.jsonl"
    echo "## $e"
    uv run --no-project python "$here/crosscheck.py" "$out/$e.jsonl" "${MEM:-6G}" \
      "$ENGINE_BIN" run "${common[@]}" --sync "${SYNC:-normal}" --engine "$e" --dir "$out/db" --out "$out/$e.jsonl" "${args[@]}" 2>&1 | tee "$out/$e.log" | tail -9 || failed=1
    rm -rf "$out/db"
    [ -s "$out/$e.jsonl" ] && lines+=("$out/$e.jsonl")
  done
  uv run --no-project python "$here/summary.py" "${lines[@]}" | tee "$out/table.md"
  return $failed
}
# The library driver and this harness, same pool, queries, parameters, rows, stream, and effort: their recall must agree (not timed).
# MIX=aging takes the aging pool of the same N, OPS and SETTLE and runs that stream in both.
parity() {
  local out n="${N:-20000}" ops="${OPS:-4000}" mix="${MIX:-write}" effort="${EFFORT:-96}" bin="$CARGO_TARGET_DIR/release/dbtest"
  local lib="$CARGO_TARGET_DIR/driver/release/bakeoff" fa="$faiss/build/libbk_faiss.so"
  local tv='{"graph.sq8":true,"graph.sq8Only":true,"mergeMode":"INSERT"}' fs='{"index":"hnswsq","M":16,"rerank_k":0,"ef_construction":200}'
  (cd "$here/../752-core-bakeoff" && cargo build --release --locked --target-dir "$CARGO_TARGET_DIR/driver")
  mkdir -p "$1"; out="$(cd "$1" && pwd)"
  local pool="${POOL:?}" stream=(--n "$n" --ops "$ops" --seed "${SEED:-1}" --mix "$mix" --metric cos)
  if [ "$mix" = aging ]; then
    stream+=(--settle-ops "${SETTLE:-3000}")
    "$bin" aging-pool --pool "$POOL" --out "$out/aging-pool.bin" --n "$n" --ops "$ops" --settle-ops "${SETTLE:-3000}" --seed "${SEED:-1}" > "$out/pool.log" 2>&1
    pool="$out/aging-pool.bin"
  fi
  local same=(--pool "$pool" --queries "${QUERIES:?}" "${stream[@]}")
  local ranges=(--min-dead-share 0)
  "$lib" gen "${same[@]}" "${ranges[@]}" --out "$out/lib-truth.bin" > "$out/lib-gen.log" 2>&1
  "$bin" gen "${same[@]}" --truth-dir "$out/truth" > "$out/gen.log" 2>&1
  local e so p mode
  for e in tiervec faiss; do
    if [ "$e" = tiervec ]; then so="$tiervec" p="$tv"; else so="$fa" p="$fs"; fi
    rm -rf "$out/work" "$out/$e.lib.jsonl"; mkdir -p "$out/work"
    "$lib" run "${same[@]}" "${ranges[@]}" --truth "$out/lib-truth.bin" --adapter "$so" --params "$p" --threads 2 --effort "$effort" --label "$e" \
      --work "$out/work" --out "$out/$e.lib.jsonl" > "$out/$e.lib.log" 2>&1
  done
  for e in tiervec-own tiervec-common faiss; do
    case $e in
      tiervec-own) mode=(--mode own) ;;
      tiervec-common) mode=(--mode common --adapter "$tiervec" --params "$tv") ;;
      faiss) mode=(--mode common --adapter "$fa" --params "$fs") ;;
    esac
    rm -rf "$out/$e.jsonl" "$out/db"
    "$bin" run "${same[@]}" --truth-dir "$out/truth" --effort "$effort" --first-build no --rebuild no --engine "$e" --dir "$out/db" \
      --out "$out/$e.jsonl" "${mode[@]}" > "$out/$e.log" 2>&1
  done
  # DiskANN3's native way against our provider as a library, same params
  p="$(awk -F '\t' '$1 == "diskann3-own" { print $2 }' "$here/engines.tsv")"
  rm -rf "$out/work" "$out/db" "$out/diskann3.lib.jsonl" "$out/diskann3-own.jsonl"; mkdir -p "$out/work"
  "$lib" run "${same[@]}" "${ranges[@]}" --truth "$out/lib-truth.bin" --adapter "$CARGO_TARGET_DIR/adapter/release/libbk_diskann3_store.so" \
    --params "$p" --threads 2 \
    --effort "$effort" --label diskann3 --work "$out/work" --out "$out/diskann3.lib.jsonl" > "$out/diskann3.lib.log" 2>&1
  "$bin" run "${same[@]}" --truth-dir "$out/truth" --effort "$effort" --first-build no --rebuild no --engine diskann3-own --dir "$out/db" \
    --out "$out/diskann3-own.jsonl" --mode own-diskann3 --params "$p" > "$out/diskann3-own.log" 2>&1
  rm -rf "$out/db" "$out/work" "$out/aging-pool.bin"
  uv run --no-project python "$here/parity.py" "$out" diskann3-own=diskann3 tiervec-own=tiervec tiervec-common=tiervec faiss=faiss $([ "$mix" != aging ] || echo --aging) | tee "$out/parity.md"
}
case "${1:-}" in
  build) build ;;
  build-tiervec) build_tiervec ;;
  run) run "${2:?usage: kit.sh run OUT}" ;;
  parity) parity "${2:?usage: kit.sh parity OUT}" ;;
  *) echo "usage: kit.sh build | build-tiervec | parity OUT | run OUT" >&2; exit 2 ;;
esac
