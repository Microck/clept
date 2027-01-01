#!/bin/bash
# Builds the Blood core as a static library, core/out/<target>/libclept_core.a. On Windows, run it in
# Git Bash. docs/building.md says what it needs.
#
#   scripts/build-core.sh                           for this machine
#   scripts/build-core.sh x86_64-pc-windows-msvc    for Windows x64, from a Mac or Linux
#   scripts/build-core.sh aarch64-pc-windows-msvc   for Windows ARM64, from Windows x64, a Mac, or Linux
#
# Blood has no static library for Windows, only a DLL. The DLL's object files are ordinary ones
# though. So this lets Blood make them in an empty folder and archives them. Linking the DLL then
# fails, as the core needs functions that are in the Rust half. Delete that branch once
# `--emit staticlib` covers Windows: https://github.com/anomalyco/blood/issues/354
set -euo pipefail
cd "$(dirname "$0")/../core"

# Rust's own triples, which are also cargo's names for the targets.
case "$(uname -sm)" in
  "Darwin arm64") host=aarch64-apple-darwin ;;
  "Linux x86_64") host=x86_64-unknown-linux-gnu ;;
  "Linux aarch64") host=aarch64-unknown-linux-gnu ;;
  MINGW64*x86_64) host=x86_64-pc-windows-msvc ;;
  MINGW64*aarch64|MINGW64*arm64|MINGW64*ARM64|CLANGARM64*aarch64|CLANGARM64*arm64|CLANGARM64*ARM64) host=aarch64-pc-windows-msvc ;;
  *) echo "Blood does not run on $(uname -sm)" >&2; exit 1 ;;
esac
target=${1:-$host}
out=out/$target
mkdir -p "$out"

case "$target" in
  *-windows-msvc) ;;
  *) exec blood build clept --emit staticlib --target "$target" -o "$out/libclept_core.a" ;;
esac

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
blood build clept --emit cdylib --target "$target" --db "$work/db" -o "$work/clept.dll" > "$work/log" 2>&1 || true
# Any other error comes before all the object files are there.
if ! grep -q "native link failed" "$work/log"; then
  cat "$work/log" >&2
  exit 1
fi
# llvm-ar comes with Rust's llvm-tools component; a COFF archive needs one that knows the format.
ar=${LLVM_AR:-$(find "$(rustc --print sysroot)" -name 'llvm-ar*' | head -1)}
rm -f "$out/clept_core.lib"
"${ar:?set LLVM_AR, or run: rustup component add llvm-tools}" --format=coff rcs "$out/clept_core.lib" "$work"/db/k2-objects/*.o
echo "ok: built clept -> core/$out/clept_core.lib"
