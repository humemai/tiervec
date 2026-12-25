#!/usr/bin/env bash
# Fetches what the Lucene adapter needs, without root, into $LUCENE_DIR (default ~/build-scratch/bakeoff-third/lucene): the Eclipse Temurin JDK
# (GPLv2 with Classpath Exception) and the Lucene core jar from Maven Central (Apache-2.0), both at the versions and hashes in PIN. Never copied
# into this repository.
set -euo pipefail
HERE="$(cd "$(dirname "$0")" && pwd)"
# shellcheck disable=SC1091
source "$HERE/PIN"
DIR="${LUCENE_DIR:-$HOME/build-scratch/bakeoff-third/lucene}"
mkdir -p "$DIR/jars" "$DIR/dl"
if [ -n "${BK_JDK:-}" ]; then
  ln -sfn "$BK_JDK" "$DIR/jdk" # a JDK already on the host: nothing is downloaded
elif [ ! -x "$DIR/jdk/bin/javac" ] || ! "$DIR/jdk/bin/java" -version 2>&1 | grep -q "${TEMURIN_RELEASE#jdk-}"; then
  echo "$TEMURIN_SHA256  $DIR/dl/$TEMURIN_FILE" | sha256sum -c --quiet - 2>/dev/null || rm -f "$DIR/dl/$TEMURIN_FILE"
  [ -f "$DIR/dl/$TEMURIN_FILE" ] || curl -fsSL -o "$DIR/dl/$TEMURIN_FILE" "https://github.com/adoptium/temurin25-binaries/releases/download/${TEMURIN_RELEASE/+/%2B}/$TEMURIN_FILE"
  echo "$TEMURIN_SHA256  $DIR/dl/$TEMURIN_FILE" | sha256sum -c -
  rm -rf "$DIR/jdk" && mkdir -p "$DIR/jdk" && tar xzf "$DIR/dl/$TEMURIN_FILE" -C "$DIR/jdk" --strip-components=1
fi
J="$DIR/jars/lucene-core-$LUCENE_VERSION.jar"
echo "$LUCENE_CORE_SHA1  $J" | sha1sum -c --quiet - 2>/dev/null || rm -f "$J"
[ -f "$J" ] || curl -fsSL -o "$J" "https://repo1.maven.org/maven2/org/apache/lucene/lucene-core/$LUCENE_VERSION/lucene-core-$LUCENE_VERSION.jar"
echo "$LUCENE_CORE_SHA1  $J" | sha1sum -c -
echo "Lucene $LUCENE_VERSION and $TEMURIN_RELEASE in $DIR"
