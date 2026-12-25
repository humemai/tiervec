#!/usr/bin/env bash
# tiervec #747: the setting to ship (codes only, centered, cosine, tailLimit 500, efConstruction 140): when a full rebuild keeps the mean
# of the shared codes, what keeping it costs in recall, and the memory of today's rebuild against the shared one.
# Untimed. 4 cores, at most 6 GB, 20 GB of disk in the kit folder. `bash run_ab.sh` runs every line of cases.txt, the smoke first, and
# stops at the first case that fails. results.txt gets one line a case.
set -euo pipefail
cd "$(dirname "$(readlink -f "$0")")"
export PATH="$HOME/.cargo/bin:$PATH" CARGO_BUILD_JOBS=4 TV_CODES=1
V=${KIT_POOL:-$HOME/build-scratch/mmdb-data/vectors/wiki-cohere-768}
sha256sum -c SHA256SUMS
rm -rf work && mkdir -p work/src work/data
tar -xf src.tar -C work/src
build() {
  (cd work/src/rust && CARGO_TARGET_DIR="$PWD/../../target" cargo build --release --locked --features sqlite-bundled --example loadmem747)
  cp work/target/release/examples/loadmem747 "work/$1"
}
build after
# "before" is main: its adapter, and the example without the lines that call what only the branch has
cp main-sqlite.rs work/src/rust/src/sqlite.rs
sed -i '/NEW-API/d' work/src/rust/examples/loadmem747.rs
build before
d=work/data
base="$V/wikipedia_base_prefix1M.bin"
queries="$V/wikipedia_query.bin"
: > results.txt
get() { awk -v k="$1" '$1 == k { print $2; exit }' work/last.txt; }
line() { grep -E "^($1) " work/last.txt | tr '\n' ' ' || true; }
die() { echo "FAILED $*" | tee -a results.txt >&2; exit 1; }
moving='SHARE|SHARE_MAX|SHARED_CODES|SHARED_MERGES|RECALL10_EF40|RECALL10_EF80|RECALL10_EF160'
mapfile -t cases < <(if [ $# -gt 0 ]; then printf '%s\n' "$@"; else cat cases.txt; fi)
for c in "${cases[@]}"; do
  read -r a b _ <<< "$c"
  case "$a" in
    smoke)
      # a share under the threshold (0.1) must share the codes, a share above it must not
      for want in "0.2 true" "2.0 false"; do
        read -r by shared <<< "$want"
        work/after --op shift --db $d/shift.db --base "$base" --rows 5000 --shift "$by" > work/last.txt
        echo "smoke shift $by: $(line "$moving")" | tee -a results.txt
        [ "$(get SHARED_CODES)" = "$shared" ] || die "smoke: shift $by gave SHARED_CODES $(get SHARED_CODES), not $shared"
        awk -v s="$(get SHARE)" -v shared="$shared" 'BEGIN { exit !(shared == "true" ? s > 0 && s < 0.1 : s > 0.1) }' \
          || die "smoke: shift $by gave the share $(get SHARE)"
      done
      ;;
    stream | shift)
      if [ "$a" = stream ]; then
        work/after --op stream --db $d/moving.db --base "$base" --rows 100000 --remean "$b" > work/last.txt
      else
        work/after --op shift --db $d/moving.db --base "$base" --rows 100000 --shift 2.0 --remean "$b" > work/last.txt
      fi
      [ -n "$(get RECALL10_EF160)" ] || die "$c: no recall"
      echo "$c: $(line "$moving")" | tee -a results.txt
      rm -f $d/moving.db* $d/shift.db*
      ;;
    *)
      if [ ! -f "$d/loaded-$a.db" ]; then
        rm -rf $d && mkdir -p $d
        work/after --op prepare --db $d/new.db --base "$base" --queries "$queries" --rows "$a" > work/last.txt
        work/after --op load --db $d/new.db > work/last.txt
        echo "$a load: $(line 'PEAK_RSS_MB|HELD_HEAP_MB')" | tee -a results.txt
        mv $d/new.db "$d/loaded-$a.db"
        mv $d/new.db.queries "$d/loaded-$a.db.queries"
        mv $d/new.db.truth "$d/loaded-$a.db.truth"
      fi
      rm -f $d/run.db*
      cp "$d/loaded-$a.db" $d/run.db
      cp "$d/loaded-$a.db.queries" $d/run.db.queries
      cp "$d/loaded-$a.db.truth" $d/run.db.truth
      case "$b" in
        before) work/before --op rebuild --db $d/run.db > work/last.txt ;;
        shared) work/after --op rebuild --db $d/run.db > work/last.txt ;;
        *) die "unknown case: $c" ;;
      esac
      [ "$(get MERGED)" = true ] || die "$c: no merge"
      [ -n "$(get PEAK_RSS_MB)" ] || die "$c: no peak"
      echo "$c: $(line 'SHARE|SHARED_CODES|PEAK_RSS_MB|PEAK_HEAP_MB|HELD_HEAP_MB|RECALL10_EF40|RECALL10_EF80|RECALL10_EF160')" | tee -a results.txt
      if [ "$b" = shared ]; then [ "$(get SHARED_CODES)" = true ] || die "$c: the codes were not shared"; fi
      ;;
  esac
done
rm -rf work/data work/target work/src
echo DONE | tee -a results.txt
