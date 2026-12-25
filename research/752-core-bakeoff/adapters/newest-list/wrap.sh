#!/usr/bin/env bash
# wrap.sh WRAPPER.so INNER.so OUT.so: a copy of the built wrapper under its own name, with the file OUT.so.inner that names the adapter inside.
set -euo pipefail
[ $# = 3 ] || { echo "usage: wrap.sh WRAPPER.so INNER.so OUT.so" >&2; exit 2; }
[ -f "$2" ] || { echo "wrap.sh: $2 does not exist" >&2; exit 1; }
mkdir -p "$(dirname "$3")"
cp "$1" "$3.new.$$"
# the adapter inside is another file: its checksum goes into this one (bytes after an ELF file are not read by the loader), so that a
# hash of this .so tells builds with different insides apart
printf '\nnewest-list inner sha256 %s\n' "$(sha256sum < "$2" | cut -d' ' -f1)" >> "$3.new.$$"
mv "$3.new.$$" "$3"
# relative to the folder of OUT, so that the pair can be moved together with the adapter inside
realpath --relative-to="$(dirname "$3")" "$2" > "$3.inner"
