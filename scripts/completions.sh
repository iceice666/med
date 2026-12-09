#!/bin/sh
# Write the shell completions of target/release/med (or of the med given)
# to target/completions: med.bash, _med (zsh) and med.fish, which the
# packages carry. cargo packager runs this before packaging, after the
# build (see crates/med/Cargo.toml).
# Usage: scripts/completions.sh [path/to/med]
set -eu
root="$(cd "$(dirname "$0")/.." && pwd)"
med="${1:-$root/target/release/med}"
[ -x "$med" ] || { echo "no med at $med: cargo build -p med --release first" >&2; exit 1; }
out="$root/target/completions"
mkdir -p "$out"
"$med" completions bash > "$out/med.bash"
"$med" completions zsh > "$out/_med"
"$med" completions fish > "$out/med.fish"
