#!/usr/bin/env bash
# Builds the wrapper and the two adapters it is tested over, runs the tests of this folder and every conformance check of the driver.
# FAISS_SO must be a built libbk_faiss.so (../faiss/README.md), POOL and QUERIES the .bin files of the bake-off, TARGET a build directory.
set -euo pipefail
: "${FAISS_SO:?}" "${POOL:?}" "${QUERIES:?}" "${TARGET:?}"
here=$(cd "$(dirname "$0")" && pwd)
out=$TARGET/so
mkdir -p "$out" "$TARGET/work"
(cd "$here/../diskann3-store" && cargo build --release --locked --target-dir "$TARGET/diskann3-store")
(cd "$here/../.." && cargo build --release --locked --target-dir "$TARGET/driver")
cd "$here"
build() { # features, name
  cargo build --release --locked --target-dir "$TARGET/list" --features "$1"
  cp "$TARGET/list/release/libbk_newest_list.so" "$out/$2.so"
}
build "by-source" wrapper-plain
build "filtered,by-source" wrapper-full
build "by-source,test-panic" wrapper-panic
disk=$TARGET/diskann3-store/release/libbk_diskann3_store.so
bash wrap.sh "$out/wrapper-full.so" "$FAISS_SO" "$out/libbk_faiss_list.so"
bash wrap.sh "$out/wrapper-plain.so" "$disk" "$out/libbk_diskann3_list.so"
bash wrap.sh "$out/wrapper-panic.so" "$disk" "$out/libbk_panic_list.so"
WRAP_FAISS=$out/libbk_faiss_list.so WRAP_DISKANN=$out/libbk_diskann3_list.so WRAP_PANIC=$out/libbk_panic_list.so TEST_DIR=$TARGET/work \
  cargo test --release --locked --target-dir "$TARGET/list" -- --nocapture --test-threads 1
for so in "$out/libbk_faiss_list.so:{\"index\":\"hnswsq\",\"M\":16,\"rerank_k\":0,\"ef_construction\":200}" \
  "$out/libbk_diskann3_list.so:{\"R\":28,\"max_degree\":32,\"L_build\":100,\"capacity_hint\":10000}"; do
  for limit in 500 7; do
    params=${so#*:}
    "$TARGET/driver/release/bakeoff" conformance --adapter "${so%%:*}" --params "${params%\}},\"list_limit\":$limit}" --work "$TARGET/work"
  done
done
