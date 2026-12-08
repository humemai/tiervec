#!/usr/bin/env bash
# Prints the test classes of one shard of the fast tests, as a comma-separated list for `mvn -Dtest=...` (Surefire reads simple class names).
# usage: test-shard.sh <shard, 0-based> <number of shards>
# The classes are the ones Surefire runs by default (Test*.java, *Test.java, *Tests.java, *TestCase.java), sorted by name and dealt out one
# by one, so every class is in exactly one shard and a new test class lands in a shard without a change here.
set -euo pipefail
shard="$1"
shards="$2"
cd "$(dirname "$0")/../.."
find java/src/test/java \( -name 'Test*.java' -o -name '*Test.java' -o -name '*Tests.java' -o -name '*TestCase.java' \) -print \
  | sed -E 's#.*/##; s#\.java$##' | LC_ALL=C sort \
  | awk -v s="$shard" -v n="$shards" '(NR - 1) % n == s { printf "%s%s", sep, $0; sep = "," } END { printf "\n" }'
