#!/usr/bin/env bash
# topup-pin-check-20261113.sh (copy of ab-native/topup-pin-check-20261112.sh for the JVM wheel): read-only. Recomputes the pin string `run_ab.sh` writes to OUT/pins.txt (same code, same inputs) for the JVM wheel and compares it with ab-jvm/pins.txt,
# so the n100000 A/A top-up OUT starts on the SAME pin (wheel sha, engine, prepared databases, data, turns, M) as ab-native. Also checks the files run_ab.sh checks at start. Writes nothing.
set -u
H=$(cd "$(dirname "$0")/.." && pwd)
export WHEELFILE=${WHEELFILE:-~/build-scratch/merged-wheels-pair-release-26.11.1/jvm/arcadedb_jvm-26.11.1-py3-none-manylinux_2_28_x86_64.whl}
. "$H/env.sh" || exit 1
[ "$PKG" = jvm ] || { echo "not the JVM wheel"; exit 1; }
[ "$(sha256sum < "$WHEELFILE" | cut -d' ' -f1)" = "$WANT_SHA" ] && echo "wheel sha256 ok: $WANT_SHA" || { echo "wheel sha256 DIFFERS"; exit 1; }
( cd "$H" && sha256sum -c --quiet SHA256SUMS ) && echo "study SHA256SUMS ok" || { echo "study SHA256SUMS FAIL"; exit 1; }
for f in prep.txt db.pins data.sha256; do [ -s "$PREP/$f" ] && echo "present: $PREP/$f" || { echo "MISSING: $PREP/$f"; exit 1; }; done
[ "$( cd "$PREP/db" && find . -type f ! -name '*.lck' -printf '%P %s\n' | LC_ALL=C sort )" = "$(cat "$PREP/db.pins")" ] && echo "database files equal db.pins" || { echo "database files DIFFER from db.pins"; exit 1; }
for v in $(variants_of n100000); do [ -d "$PREP/db/n100000-$v" ] && echo "prepared database present: n100000-$v" || { echo "MISSING database n100000-$v"; exit 1; }; done
ID="pkg $PKG wheel $WHEEL $(sha256sum < "$WHEELFILE") engine $ENGINE_BUILD py $PY $(cat "$PREP/prep.txt" | tr '\n' ' ') $(sha256sum < "$PREP/db.pins") $(sha256sum < "$PREP/data.sha256") turns $(for u in $UNITS; do printf '%s=%s ' "$u" "$(turns_of "$u")"; done) M $AM_M"
if [ "$ID" = "$(cat "$H/ab-jvm/pins.txt")" ]; then echo "PIN EQUAL: the pin string of a new OUT equals ab-jvm/pins.txt"; else echo "PIN DIFFERS from ab-jvm/pins.txt"; diff <(printf '%s\n' "$ID") "$H/ab-jvm/pins.txt" | cut -c1-300; exit 1; fi
