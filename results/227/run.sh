#!/usr/bin/env bash
# tiervec#227: the heap per tier against bytesHeld(), before and after the change. Not timed. Needs JDK 25 on the PATH.
# Usage: heap227.sh MAIN_CLASSES_BEFORE MAIN_CLASSES_AFTER OUT_DIR
set -euo pipefail
before=$1 after=$2 out=$3
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out/probe"
javac -d "$out/probe" --add-modules jdk.incubator.vector -cp "$after" "$here/harness/ai/humem/tiervec/TierHeap.java"
for side in before after; do
    classes=$before; [ "$side" = after ] && classes=$after
    J=(java --add-modules jdk.incubator.vector -XX:ActiveProcessorCount=4 -cp "$classes:$out/probe")
    : > "$out/$side.txt"
    for shape in "1000 0" "1000 20" "1000 200" "10000 0"; do
        read -r tiers rows <<< "$shape"
        "${J[@]}" -Xmx6g ai.humem.tiervec.TierHeap "$tiers" "$rows" 384 | tee -a "$out/$side.txt"
    done
    "${J[@]}" -Xmx3g ai.humem.tiervec.TierHeap 1000 0 384 histogram | tee "$out/histogram-$side.txt"
    # 2,000 rows, one sealed segment per tier: the size of a G1 region decides whether the vector array of a segment takes whole regions
    for gc in "-XX:G1HeapRegionSize=1m" "-XX:G1HeapRegionSize=4m" "-XX:G1HeapRegionSize=16m" "-XX:+UseSerialGC"; do
        echo "flags $gc" | tee -a "$out/$side.txt"
        "${J[@]}" -Xmx5g "$gc" ai.humem.tiervec.TierHeap 100 2000 384 | tee -a "$out/$side.txt"
    done
done
rm -rf "$out/probe"
