#!/usr/bin/env bash
# tiervec#12 timed runs: prepare the data sets and build one graph per data set and size (shared lock, nice). Resumes: finished outputs are kept.
set -euo pipefail
export PATH="$HOME/.local/bin:$PATH"
KIT=$HOME/build-scratch/tv12
LOCK=$HOME/build-scratch/laptop-timed.lock
SIFT=$HOME/build-scratch/kits28-data/sift128-l2
JAVA=$KIT/jdk25/bin/java
cd "$KIT/wt"
if [ ! -f "$KIT/data/dbpedia/meta.properties" ]; then
    flock -s "$LOCK" nice uv run --python 3.12 scripts/prep_real_dataset.py "$KIT/shards" "$KIT/data/dbpedia" --limit 101000
fi
sha256sum "$KIT"/data/dbpedia/vectors.f32 "$KIT"/data/dbpedia/queries.f32 "$SIFT"/vectors.f32 "$SIFT"/queries.f32 | tee "$KIT/data/data.sha256"
mkdir -p "$KIT/graphs" "$KIT/logs"
for rows in 10000 100000; do
    for set in sift128 dbpedia768 dbpedia1536; do
        graph=$KIT/graphs/$set-$rows.tvg
        [ -f "$graph.ok" ] && continue
        case $set in
        sift128) args=(--data "$SIFT") ;;
        dbpedia768) args=(--data "$KIT/data/dbpedia" --dim 768) ;;
        *) args=(--data "$KIT/data/dbpedia") ;;
        esac
        rm -f "$graph"
        echo "$(date +%T) build $set $rows"
        flock -s "$LOCK" nice "$JAVA" -Xmx3g --add-modules jdk.incubator.vector -cp "$KIT/classes" ai.humem.tiervec.FilterRange \
            "${args[@]}" --rows "$rows" --queries 200 --graph "$graph" --build-only true --out "$KIT/logs/build-$set-$rows" >"$KIT/logs/build-$set-$rows.log" 2>&1
        grep -q '^GRAPH ' "$KIT/logs/build-$set-$rows.log"
        touch "$graph.ok"
    done
done
echo "$(date +%T) prep done"
