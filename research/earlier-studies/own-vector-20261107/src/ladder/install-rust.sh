#!/usr/bin/env bash
# install-rust.sh: install the Rust toolchain that the Rust smoke test needs (README, "Rust smoke: rule T22").
# STATUS 2026-11-08: ALREADY DONE. rustc 1.99.1 and cargo 1.99.1 are installed under ~/.cargo and ~/.rustup (the user approved the download, the
# coordinator ran the install) and the gate marker rust-toolchain.ok exists. This file stays as documentation of the install route; it exits at once
# when ~/.cargo/bin/cargo exists, so running it again is harmless.
# NOT run by any queue line and NOT run by the session that wrote it: it downloads from static.rust-lang.org, which the user must approve first.
# No sudo. Everything lands in ~/.rustup and ~/.cargo (--no-modify-path: no shell profile is touched). The installer is fetched over https and its
# published sha256 (rustup-init.sha256, next to it on the same host) is checked BEFORE it runs. Profile minimal = rustc, cargo, rust-std, no docs.
# The toolchain itself is downloaded by rustup-init from the same host and checked by rustup against the signed manifest hashes.
# After a successful run the user creates the queue gate by hand:
#   echo "<cargo --version> installed $(date -Is) with the user permission" > ~/build-scratch/measure-queue/rust-toolchain.ok
set -euo pipefail
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}" CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
if [ -x "$CARGO_HOME/bin/cargo" ]; then
  echo "cargo is already installed: $("$CARGO_HOME/bin/cargo" --version)"
  exit 0
fi
URL=https://static.rust-lang.org/rustup/dist/x86_64-unknown-linux-gnu
mkdir -p "$HOME/build-scratch"
WORK="$(mktemp -d "$HOME/build-scratch/rust-install.XXXXXX")"
trap 'rm -rf "$WORK"' EXIT
curl --proto '=https' --tlsv1.2 -fsSL -o "$WORK/rustup-init" "$URL/rustup-init"
curl --proto '=https' --tlsv1.2 -fsSL -o "$WORK/rustup-init.sha256" "$URL/rustup-init.sha256"
want="$(awk '{print $1; exit}' "$WORK/rustup-init.sha256")"
got="$(sha256sum "$WORK/rustup-init" | awk '{print $1}')"
if [ -z "$want" ] || [ "$want" != "$got" ]; then
  echo "SHA256 MISMATCH: published '$want', downloaded '$got'. Nothing was run." >&2
  exit 1
fi
echo "rustup-init sha256 verified: $got"
chmod +x "$WORK/rustup-init"
"$WORK/rustup-init" -y --profile minimal --default-toolchain stable --no-modify-path
"$CARGO_HOME/bin/cargo" --version
"$CARGO_HOME/bin/rustc" --version
