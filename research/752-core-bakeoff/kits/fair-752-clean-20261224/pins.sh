#!/usr/bin/env bash
# bash pins.sh <commit>: sets DRIVER_SHA and ADAPTERS_SHA of config.env to one merged commit and writes SHA256SUMS. Before the first run only.
# It refuses while settings.tsv (6 settings of each library at least) or versions.tsv (1 to 30 versions) is incomplete, README.txt still has a count to fill in, or the commit lacks what the
# kit needs.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"; cd "$HERE"
refuse() { echo "pins: $1" >&2; exit 2; }
sha="${1:-}"
[[ "$sha" =~ ^[0-9a-f]{40}$ ]] || refuse "usage: bash pins.sh <commit of 40 hex digits>"
! compgen -G "results/*/RAN" > /dev/null || refuse "runs exist here: the pins do not move"
for f in src/truth.rs adapters/check-cpu.sh adapters/diskann3-store/Cargo.toml; do
    git cat-file -e "$sha:research/752-core-bakeoff/$f" 2> /dev/null || refuse "$sha is not in this clone, or has no research/752-core-bakeoff/$f"
done
uv run --no-project python -I -B pick.py check settings.tsv || refuse "settings.tsv is refused"
for l in faiss qdrant diskann3 vsag rabitq; do
    n="$(awk -F'\t' -v l="$l" '$1 !~ /^#/ && $2 == l' settings.tsv | wc -l)"
    [ "$n" -ge "${KIT_PINS_MIN_SETTINGS:-6}" ] || refuse "settings.tsv has $n settings of $l, ${KIT_PINS_MIN_SETTINGS:-6} are needed"
done
versions=0
while IFS= read -r line || [ -n "$line" ]; do
    case "$line" in '' | '#'*) continue ;; esac
    IFS=$'\t' read -r name commit params design _ <<< "$line"
    [[ "$name" =~ ^[a-z0-9]+$ && "$commit" =~ ^[0-9a-f]{40}$ && "$params" == \{*\} && "${design:-}" =~ ^[a-z0-9]+(-[a-z0-9]+)*$ ]] || refuse "versions.tsv: incomplete line: $line"
    git cat-file -e "$commit:rust" 2> /dev/null || refuse "versions.tsv: $name: commit $commit is not in this clone"
    versions=$((versions + 1))
done < versions.tsv
grep -q "^base$(printf '\t')" versions.tsv || refuse "versions.tsv: no version base"
[ "$versions" -ge 1 ] && [ "$versions" -le 30 ] || refuse "versions.tsv: 1 to 30 versions, found $versions"
! grep -q '@[A-Z_]*@' README.txt || refuse "README.txt: fill in $(grep -o '@[A-Z_]*@' README.txt | tr '\n' ' ')"
sed -i "s/^DRIVER_SHA=.*/DRIVER_SHA=$sha/; s/^ADAPTERS_SHA=.*/ADAPTERS_SHA=$sha/" config.env
sha256sum README.txt config.env run_ab.sh data.py heat.py order.py pick.py pins.sh second.tsv settings.tsv summary.py warm.py > SHA256SUMS
echo "pins: DRIVER_SHA and ADAPTERS_SHA are $sha; SHA256SUMS written. Commit config.env and SHA256SUMS."
