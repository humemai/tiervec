#!/usr/bin/env bash
# REMOVE WHEN: the exact-scan-microbench-20261106 study is reported or dropped. prep.sh: UNTIMED. Extracts jvector-4.0.2 and its dependency jars from the pinned JVM wheel into $BASE/jars, copies temurin 21 and 25 out of their docker images into $BASE/jdk21 and $BASE/jdk25,
# compiles src/ScanBench.java with EACH jdk's compiler (--add-modules jdk.incubator.vector) into $BASE/classes<v>, writes $BASE/prep.txt. Through quiet_build only (it runs docker). Does nothing when prep.txt exists.
set -eu
H=$(cd "$(dirname "$0")" && pwd); . "$H/env.sh"
[ -e "$BASE/prep.txt" ] && { echo "prep.sh: $BASE/prep.txt exists, not redoing"; exit 0; }
echo "$JVM_SHA  $WHEEL_JVM" | sha256sum -c - || { echo "prep.sh: wheel sha256 differs"; exit 1; }
[ -s "$DATA/base.npy" ] && [ -s "$DATA/q.npy" ] || { echo "prep.sh: data missing in $DATA"; exit 1; }
mkdir -p "$JARS" "$BASE/x"; rm -rf "$BASE/x/w"; mkdir -p "$BASE/x/w"
( cd "$BASE/x/w" && unzip -q -o "$WHEEL_JVM" 'arcadedb/jars/jvector-*.jar' 'arcadedb/jars/agrona-*.jar' 'arcadedb/jars/slf4j-*.jar' 'arcadedb/jars/commons-math3-*.jar' 'arcadedb/jars/snakeyaml-*.jar' 'arcadedb/jars/lz4-java-*.jar' && cp arcadedb/jars/*.jar "$JARS/" )
ls "$JARS" | grep -q '^jvector-4\.0\.2\.jar$' || { echo "prep.sh: jvector 4.0.2 not in the wheel"; exit 1; }
for v in $JDKS; do
  d=$(JDKDIR "$v"); [ -x "$d/bin/java" ] && continue
  c=exact-scan-micro-jdk$v; docker rm -f "$c" > /dev/null 2>&1 || true
  docker create --name "$c" "eclipse-temurin:$v-jdk" > /dev/null && rm -rf "${d:?}" && docker cp "$c:/opt/java/openjdk" "$d" && docker rm "$c" > /dev/null
  [ -x "$d/bin/javac" ] || { echo "prep.sh: no compiler in $d"; exit 1; }
done
CP=$(ls "$JARS"/*.jar | tr '\n' ':')
for v in $JDKS; do
  d=$(JDKDIR "$v"); rm -rf "$BASE/classes$v"; mkdir -p "$BASE/classes$v"
  "$d/bin/javac" --add-modules jdk.incubator.vector -cp "$CP" -d "$BASE/classes$v" "$H/src/ScanBench.java" 2>&1 | grep -v '^Note:\|incubating\|^warning' || true
  [ -e "$BASE/classes$v/ScanBench.class" ] || { echo "prep.sh: compile failed for jdk $v"; exit 1; }
  echo "INFO jdk$v: $("$d/bin/java" -version 2>&1 | head -1)"
done
{ echo "prepared $(date -Is) on $(uname -r)"; ( cd "$JARS" && sha256sum jvector-*.jar agrona-*.jar ); sha256sum "$H/src/ScanBench.java"; for v in $JDKS; do "$(JDKDIR "$v")/bin/java" -version 2>&1 | head -1; done; } > "$BASE/prep.txt"
echo "PREP DONE $BASE"
