#!/usr/bin/env bash
# Memory of three builds of tiervec at 1M rows (humemai/tiervec#703), one claim per run. The Worker starts it as `bash ./run_ab.sh` with OUT=<claim>:
#   build        untimed: cargo build --release --locked --example mem703 of each build in src-<label>/ (one target folder each)
#   smoke        untimed: every build on 20,000 rows of 768 floats; each must print a MEM703 line with every field, or the claim fails
#   mem-1m-rN    untimed: every build on 1,000,000 rows of 768 floats, one after another (the builds in an order rotated by N, so the order is not a confound)
#   summary      untimed: the table of the MEM703 lines of the claims in this folder
# The builds (BUILDS of config.env): `before` is main before #717 (a seal reads its tail into a Vec for each row), `with717` is main with it, `new` is the branch of the
# peak (the tail reads in place, the chunks of a tail stop doubling). mem703 gives peak and settled RssAnon, bytes in use (counting allocator), bytes that glibc keeps free
# (mallinfo2) and the seconds of the build; the rows are unit vectors made from the row number, the same for every build. The kit pins nothing about cores: 4 build threads.
# Environment from the Worker: HUMEM_HOST_CPU and HUMEM_HOST_MEMORY_GB (printed; the program sizes itself, it takes 4 threads and about 12 GB at its peak).
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
cd "$HERE"
OUT="${OUT:?OUT names the claim}"
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:$PATH"
sha256sum --quiet -c SHA256SUMS || { echo "the files differ from SHA256SUMS: rebuild the folder, never edit it" >&2; exit 2; }
set -a; . ./config.env; set +a
mkdir -p "$OUT" "$MEM703_WORK"
echo "cpu=${HUMEM_HOST_CPU:-unset} memory_gb=${HUMEM_HOST_MEMORY_GB:-unset} nproc=$(nproc) work=$MEM703_WORK builds=$MEM703_BUILDS"
for l in $MEM703_BUILDS; do echo "BUILD $l commit=$(cat "src-$l/COMMIT")"; done

run_build() { # label rows out
  local l="$1" rows="$2" out="$3" w="$MEM703_WORK/run-$1"
  rm -rf "$w"; mkdir -p "$w" "$out"
  "$MEM703_WORK/target-$l/release/examples/mem703" "$l" "$rows" "$MEM703_DIM" "$w" > "$out/$l.txt" 2> "$out/$l.err"
  rm -rf "$w" # the segment files of the run: 3 GB at 1M rows
  grep -q '^MEM703 ' "$out/$l.txt" || { echo "$l printed no MEM703 line" >&2; return 1; }
}

check_line() { # file: every field of the line is there and a number
  local f
  for f in segments addSeconds buildSeconds peakAnonMiB addedAnonMiB settledAnonMiB peakLiveMiB settledLiveMiB settledFreeMiB settledMappedMiB; do
    grep -Eq "^MEM703 .* $f=[0-9]+(\.[0-9]+)?( |$)" "$1" || { echo "$1: no $f" >&2; return 1; }
  done
}

case "$OUT" in
  build)
    for l in $MEM703_BUILDS; do
      (cd "src-$l/rust" && CARGO_TARGET_DIR="$MEM703_WORK/target-$l" cargo build --release --locked --example mem703) > "$OUT/cargo-$l.log" 2>&1
    done
    ;;
  smoke)
    for l in $MEM703_BUILDS; do run_build "$l" 20000 "$OUT"; check_line "$OUT/$l.txt"; done
    cat "$OUT"/*.txt
    ;;
  mem-1m-r[1-9])
    n="${OUT##*-r}"; set -- $MEM703_BUILDS; k=$(( (n - 1) % $# )); order=("${@:k+1}" "${@:1:k}")
    echo "order: ${order[*]}" | tee "$OUT/order.txt"
    for l in "${order[@]}"; do run_build "$l" 1000000 "$OUT"; check_line "$OUT/$l.txt"; done
    ;;
  summary)
    printf 'claim\tbuild\tbuildSeconds\tpeakAnonMiB\tsettledAnonMiB\tpeakLiveMiB\tsettledLiveMiB\tsettledFreeMiB\n' > summary.tsv
    for f in mem-*/*.txt; do
      [ -e "$f" ] || continue
      awk -v c="$(dirname "$f")" '/^MEM703 /{ for (i = 2; i <= NF; i++) { split($i, kv, "="); v[kv[1]] = kv[2] } printf "%s\t%s\t%s\t%s\t%s\t%s\t%s\t%s\n", c, v["label"], v["buildSeconds"], v["peakAnonMiB"], v["settledAnonMiB"], v["peakLiveMiB"], v["settledLiveMiB"], v["settledFreeMiB"] }' "$f" >> summary.tsv
    done
    cat summary.tsv
    ;;
  *) echo "unknown claim $OUT" >&2; exit 2 ;;
esac
