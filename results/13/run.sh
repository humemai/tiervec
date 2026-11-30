#!/usr/bin/env bash
# tiervec#13: the build peak against the estimate. Not timed. Needs JDK 25 on the PATH.
# Usage: run.sh MAIN_CLASSES OUT_DIR KIND   (KIND: seal, merge, rebuild, rebuild-held)
set -euo pipefail
classes=$1 out=$2 kind=$3
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "$out/gc" "$out/probe"
javac -d "$out/probe" --add-modules jdk.incubator.vector -cp "$classes" "$here/harness/ai/humem/tiervec/BuildPeak.java"
J=(java --add-modules jdk.incubator.vector -XX:ActiveProcessorCount=4 -cp "$classes:$out/probe")
: > "$out/peak-$kind.txt"
: > "$out/cap-$kind.txt"
for shape in "128 0" "384 0" "768 0" "384 1"; do
    read -r dim sq8 <<< "$shape"
    for rows in 100 1000 2000 10000 50000; do
        id="$kind-d$dim-q$sq8-n$rows"
        # the live peak: Serial GC that leaves no dead space behind, so that the heap in use after a full collection is the live objects
        line=$("${J[@]}" -XX:+UseSerialGC -XX:MarkSweepDeadRatio=0 -Xmx3g "-Xlog:gc:file=$out/gc/$id-sample.log" ai.humem.tiervec.BuildPeak "$kind" "$rows" "$dim" "$sq8" sample | grep '^PEAK')
        echo "$line" | tee -a "$out/peak-$kind.txt"
        [ "$rows" -ge 10000 ] || continue
        estimate=$(sed -E 's/.* estimate=([0-9]+).*/\1/' <<< "$line")
        base=$(sed -E 's/.* base=([0-9]+).*/\1/' <<< "$line")
        # the default collector (G1) with a heap of what is held before the build plus a multiple of the estimate
        for percent in 100 125 150 175 200; do
            mib=$(( (base + estimate * percent / 100 + 1048575) / 1048576 ))
            code=0
            timeout 600 "${J[@]}" "-Xmx${mib}m" -XX:+ExitOnOutOfMemoryError "-Xlog:gc:file=$out/gc/$id-cap$percent.log" \
                ai.humem.tiervec.BuildPeak "$kind" "$rows" "$dim" "$sq8" run > "$out/last.log" 2>&1 || code=$?
            if [ "$code" = 0 ]; then result=ok
            elif grep -q 'OutOfMemoryError' "$out/last.log"; then result=oom
            elif [ "$code" = 124 ]; then result=timeout
            else result="exit$code"; fi
            echo "CAP kind=$kind rows=$rows dim=$dim sq8=$sq8 percent=$percent xmxMiB=$mib result=$result" | tee -a "$out/cap-$kind.txt"
        done
    done
done
rm -rf "$out/probe" "$out/last.log"
