#!/usr/bin/env bash
# Builds the arms of the comparison of issue #71 (research/71-rust-pilot/PLAN.md) into OUT and records their versions, flags, sizes, and
# SHA-256 in OUT/build.tsv:
#
#   pilot71.jar      the library and the Java harness (java/src/main/java, harness/java), compiled by the JDK of TEMURIN_HOME; arm J runs it
#   pilot71-native   a native image of Pilot71Driver with the Vector API, built by GRAALVM_HOME (GraalVM Community), as docs/DESIGN.md says: arm N
#   pilot71-oracle   the same with ORACLE_GRAALVM_HOME (Oracle GraalVM), only when that variable is set: arm O
#   pilot71-rust     rust/examples/pilot71.rs, release profile, the toolchain of rust/rust-toolchain.toml: arms R and Z
#
# No arm gets profile-guided optimization, -march or -C target-cpu flags: RUSTFLAGS must be unset, and the image builder gets only the flags
# below. Usage: TEMURIN_HOME=... GRAALVM_HOME=... [ORACLE_GRAALVM_HOME=...] build.sh OUT
set -euo pipefail

out="${1:?usage: build.sh OUT}"
: "${TEMURIN_HOME:?set TEMURIN_HOME to a Temurin 25 JDK}"
: "${GRAALVM_HOME:?set GRAALVM_HOME to GraalVM Community}"
if [ -n "${RUSTFLAGS:-}" ] || [ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]; then
  echo "build.sh: RUSTFLAGS is set; the plan allows no build flags beyond the release profile" >&2
  exit 1
fi
here="$(cd "$(dirname "$0")" && pwd)"
root="$(git -C "$here" rev-parse --show-toplevel)"
mkdir -p "$out"
out="$(cd "$out" && pwd)"
image_flags=(--no-fallback --add-modules jdk.incubator.vector -H:+VectorAPISupport)

rm -rf "$out/classes"
mkdir -p "$out/classes"
git -C "$root" ls-files 'java/src/main/java/*.java' 'research/71-rust-pilot/harness/java/*.java' | sed "s|^|$root/|" > "$out/sources.txt"
"$TEMURIN_HOME/bin/javac" --add-modules jdk.incubator.vector -d "$out/classes" @"$out/sources.txt"
rm -f "$out/pilot71.jar"
"$TEMURIN_HOME/bin/jar" --create --file "$out/pilot71.jar" -C "$out/classes" . -C "$root/java/src/main/resources" .

(cd "$root/rust" && cargo build --release --locked --example pilot71)
cp "$root/rust/target/release/examples/pilot71" "$out/pilot71-rust"

image() {
  local home="$1" name="$2" start
  start=$(date +%s)
  "$home/bin/native-image" -cp "$out/pilot71.jar" "${image_flags[@]}" -o "$out/$name" ai.humem.tiervec.Pilot71Driver
  echo "build.sh: $name built in $(($(date +%s) - start)) s"
}
image "$GRAALVM_HOME" pilot71-native
if [ -n "${ORACLE_GRAALVM_HOME:-}" ]; then image "$ORACLE_GRAALVM_HOME" pilot71-oracle; fi

{
  printf 'git_commit\t%s\n' "$(git -C "$root" rev-parse HEAD)"
  printf 'git_changed_files\t%s\n' "$(git -C "$root" status --porcelain --untracked-files=no | wc -l)"
  printf 'built_utc\t%s\n' "$(date -u +%Y-%m-%dT%H:%M:%SZ)"
  printf 'machine\t%s\n' "$(uname -m)"
  printf 'java_bin\t%s\n' "$TEMURIN_HOME/bin/java"
  printf 'temurin\t%s\n' "$("$TEMURIN_HOME/bin/java" -version 2>&1 | tr '\n' ' ')"
  printf 'graalvm\t%s\n' "$("$GRAALVM_HOME/bin/native-image" --version | tr '\n' ' ')"
  if [ -n "${ORACLE_GRAALVM_HOME:-}" ]; then
    printf 'oracle_graalvm\t%s\n' "$("$ORACLE_GRAALVM_HOME/bin/native-image" --version | tr '\n' ' ')"
  fi
  printf 'native_image_flags\t%s\n' "${image_flags[*]}"
  printf 'rustc\t%s\n' "$(cd "$root/rust" && rustc -V)"
  printf 'cargo_profile\trelease (rust/Cargo.toml), no RUSTFLAGS\n'
  for f in pilot71.jar pilot71-native pilot71-oracle pilot71-rust; do
    if [ -f "$out/$f" ]; then
      printf 'sha256 %s\t%s\n' "$f" "$(sha256sum "$out/$f" | cut -d' ' -f1)"
      printf 'bytes %s\t%s\n' "$f" "$(stat -c %s "$out/$f")"
    fi
  done
} > "$out/build.tsv"
cat "$out/build.tsv"
