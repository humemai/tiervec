#!/usr/bin/env bash
# tiervec#12, filterScanBelow 0.02: compile the commit in wt, and build one graph per data set and size and one tier of 8 segments per data set at
# 100,000 rows (shared lock, nice). Resumes: finished outputs are kept. The DBpedia set is the one of results/12/prep.sh.
set -euo pipefail
export PATH="$HOME/.local/bin:$PATH"
KIT=$HOME/build-scratch/tv12b
LOCK=$HOME/build-scratch/laptop-timed.lock
SIFT=$HOME/build-scratch/kits28-data/sift128-l2
JDK=$KIT/jdk25/bin
cd "$KIT/wt"
sha256sum "$KIT"/data/dbpedia/vectors.f32 "$KIT"/data/dbpedia/queries.f32 "$SIFT"/vectors.f32 "$SIFT"/queries.f32 >"$KIT/data/data.sha256"
diff <(awk '{print $1}' results/12/data.sha256) <(awk '{print $1}' "$KIT/data/data.sha256")
rm -rf "$KIT/classes"
mkdir -p "$KIT/classes" "$KIT/graphs" "$KIT/logs"
mapfile -t sources < <(find src/main/java src/bench/java -name '*.java' | LC_ALL=C sort)
flock -s "$LOCK" nice "$JDK/javac" -J-Xmx1g -d "$KIT/classes" --add-modules jdk.incubator.vector "${sources[@]}"
echo "$(date +%T) compiled $(git rev-parse HEAD)"
for rows in 10000 100000; do
    for set in sift128 dbpedia768 dbpedia1536; do
        case $set in
        sift128) args=(--data "$SIFT") ;;
        dbpedia768) args=(--data "$KIT/data/dbpedia" --dim 768) ;;
        *) args=(--data "$KIT/data/dbpedia") ;;
        esac
        for layout in single tier8; do
            graph=$KIT/graphs/$set-$rows.tvg segments=1
            if [ "$layout" = tier8 ]; then
                [ "$rows" = 100000 ] || continue
                graph=$KIT/graphs/tier8-$set-$rows segments=8
            fi
            [ -f "$graph.ok" ] && continue
            rm -rf "${graph:?}"
            echo "$(date +%T) build $layout $set $rows"
            flock -s "$LOCK" nice "$JDK/java" -Xmx3g --add-modules jdk.incubator.vector -cp "$KIT/classes" ai.humem.tiervec.FilterRange \
                "${args[@]}" --rows "$rows" --queries 200 --graph "$graph" --segments "$segments" --passes 1 --arms walk,below --build-only true \
                --out "$KIT/logs/build-$layout-$set-$rows" >"$KIT/logs/build-$layout-$set-$rows.log" 2>&1
            grep -qE '^(GRAPH|TIER) ' "$KIT/logs/build-$layout-$set-$rows.log"
            touch "$graph.ok"
        done
    done
done
echo "$(date +%T) prep done"
