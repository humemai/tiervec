#!/usr/bin/env bash
# topup-pin-check-20261112.sh: read-only. Recomputes the pin string `run_ab.sh` writes to OUT/pins.txt (same code, same inputs) for the native wheel and compares it with ab-native/pins.txt,
# so the n500 A/A top-up OUT starts on the SAME pin (wheel sha, engine, prepared databases, data, turns, M) as ab-native. Also checks the files run_ab.sh checks at start. Writes nothing.
set -u
H=$(cd "$(dirname "$0")/.." && pwd); . "$H/env.sh" || exit 1
[ "$PKG" = native ] || { echo "not the native wheel"; exit 1; }
[ "$(sha256sum < "$WHEELFILE" | cut -d' ' -f1)" = "$WANT_SHA" ] && echo "wheel sha256 ok: $WANT_SHA" || { echo "wheel sha256 DIFFERS"; exit 1; }
( cd "$H" && sha256sum -c --quiet SHA256SUMS ) && echo "study SHA256SUMS ok" || { echo "study SHA256SUMS FAIL"; exit 1; }
for f in prep.txt db.pins data.sha256; do [ -s "$PREP/$f" ] && echo "present: $PREP/$f" || { echo "MISSING: $PREP/$f"; exit 1; }; done
[ "$( cd "$PREP/db" && find . -type f ! -name '*.lck' -printf '%P %s\n' | LC_ALL=C sort )" = "$(cat "$PREP/db.pins")" ] && echo "database files equal db.pins" || { echo "database files DIFFER from db.pins"; exit 1; }
for v in n500-inf n500-none; do [ -d "$PREP/db/$v" ] && echo "prepared database present: $v" || { echo "MISSING database $v"; exit 1; }; done
ID="pkg $PKG wheel $WHEEL $(sha256sum < "$WHEELFILE") engine $ENGINE_BUILD py $PY $(cat "$PREP/prep.txt" | tr '\n' ' ') $(sha256sum < "$PREP/db.pins") $(sha256sum < "$PREP/data.sha256") turns $(for u in $UNITS; do printf '%s=%s ' "$u" "$(turns_of "$u")"; done) M $AM_M"
if [ "$ID" = "$(cat "$H/ab-native/pins.txt")" ]; then echo "PIN EQUAL: the pin string of a new OUT equals ab-native/pins.txt"; else echo "PIN DIFFERS from ab-native/pins.txt"; diff <(printf '%s\n' "$ID") "$H/ab-native/pins.txt" | cut -c1-300; exit 1; fi
