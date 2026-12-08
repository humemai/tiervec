#!/usr/bin/env bash
# Writes the conformance set (docs/CONFORMANCE.md): conformance/generate.sh [OUT [COMMIT]]
# OUT is the directory that gets cases/ (default: this directory, which replaces the checked-in files). COMMIT is the commit written to
# the manifests (default: HEAD). Needs a JDK 21 or later and no Maven: the generator is compiled here from the sources of the library.
set -euo pipefail
root="$(cd "$(dirname "$0")/.." && pwd)"
out="${1:-$root/conformance}"
commit="${2:-$(git -C "$root" rev-parse HEAD)}"
classes="$(mktemp -d)"
trap 'rm -rf "$classes"' EXIT
javac -nowarn -Xlint:none --add-modules jdk.incubator.vector -d "$classes" -sourcepath "$root/java/src/main/java" \
  "$root/java/src/test/java/ai/humem/tiervec/Conformance.java"
# the scalar twin kernels: their summation order is the same on every machine, and Rust has it as SumOrder::Scalar
java -Xmx2g --add-modules jdk.incubator.vector -Dai.humem.tiervec.scalar=true -cp "$classes" ai.humem.tiervec.Conformance "$out" "$commit"
