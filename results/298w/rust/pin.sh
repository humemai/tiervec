#!/usr/bin/env bash
# night3-tv298w-rust: pin the kit to one tiervec commit. Exports rust/ of COMMIT (git archive, no worktree), builds the example with
# `cargo build --release --locked --example scan_below` into ~/build-scratch/night3, copies the binary there, and writes config.env and
# SHA256SUMS. It is a build: run it as `flock ~/build-scratch/heavy-N.lock flock -s -w 60 ~/build-scratch/laptop-timed.lock nice -n 19
# taskset -c 12-15 bash pin.sh COMMIT`, never while a timed study runs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
[ $# = 1 ] || { echo "usage: pin.sh COMMIT" >&2; exit 2; }
REPO=$HOME/repos/humemai/tiervec
B=$HOME/build-scratch/night3
export PATH="$HOME/.cargo/bin:$PATH"
full="$(git -C "$REPO" rev-parse --verify "$1^{commit}")"
short=${full:0:10}
src=$B/src-rust-$short bin=$B/scan_below-$short
rm -rf "$src"
mkdir -p "$src" "$B/target-rust"
git -C "$REPO" archive "$full" rust | tar -x -C "$src"
(cd "$src/rust" && CARGO_TARGET_DIR="$B/target-rust" cargo build --release --locked --example scan_below -j 4)
cp "$B/target-rust/release/examples/scan_below" "$bin.new"
mv "$bin.new" "$bin"
# the binary must know --walk-first (it refuses a value other than 0 or 1 before it reads anything)
if "$bin" --walk-first 2 >/dev/null 2>"$B/walk-first-probe.txt"; then echo "$bin accepted --walk-first 2" >&2; exit 2; fi
grep -q 'walk-first is 0 or 1' "$B/walk-first-probe.txt" || { echo "$bin of $full has no --walk-first" >&2; exit 2; }
rm -f "$B/walk-first-probe.txt"
cat >"$HERE/config.env.new" <<EOF
# night3-tv298w-rust: the pinned inputs of the Rust walk-first check (humemai/tiervec#298, PR #306). Written by pin.sh, sourced by run_ab.sh.
N1_TIERVEC_COMMIT=$full
N1_BIN=\$HOME/build-scratch/night3/scan_below-$short
N1_BIN_SHA256=$(sha256sum <"$bin" | cut -d' ' -f1)
N1_GRAPHS=\$HOME/build-scratch/tv12b/graphs
N1_SIFT=\$HOME/build-scratch/kits28-data/sift128-l2
N1_DBPEDIA=\$HOME/build-scratch/tv12b/data/dbpedia
N1_ROUNDS=10
N1_PASSES=2
N1_QUERIES=100
N1_SHARES=0.001,0.01,0.02,0.05,0.5
EOF
mv "$HERE/config.env.new" "$HERE/config.env"
rm -rf "$src"
(cd "$HERE" && sha256sum config.env run_ab.sh pin.sh analyze.py lanes_idle.py graphs.sha256 data.sha256 >SHA256SUMS.new && mv SHA256SUMS.new SHA256SUMS)
echo "pinned $full: $bin"
