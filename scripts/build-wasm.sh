#!/usr/bin/env bash
# Builds the Telos runtime as a Wasm module for JS hosts, from the Blood sources in
# blood/ (blood/tools/build-wasm.sh). Writes target/wasm/telos.wasm (outside dist/,
# which is the public site) and prints its size and SHA-256.
#   mise run build:wasm          (or: scripts/build-wasm.sh)
#   mise run build:wasm:runtime  (or: scripts/build-wasm.sh runtime)
# `runtime` builds the runtime-only module instead (loads trusted artifacts, links no
# parser or checker) and writes target/wasm/telos-runtime.wasm.
# Needs the pinned Blood, and Clang and wasm-ld 19 or newer: $CLANG_DIR (a directory
# with `clang`) and $WASM_LD choose them, else the newest installed ones are used.
set -euo pipefail
cd "$(dirname "$0")/.."

# A new version can break the port: change it with .github/workflows.
blood_version=0.0.19

flavor="${1:-full}"
case "$flavor" in
  full) name=telos.wasm ;;
  runtime) name=telos-runtime.wasm ;;
  *)
    echo "usage: scripts/build-wasm.sh [full|runtime]" >&2
    exit 2
    ;;
esac

need() {
  echo "scripts/build-wasm.sh: $1" >&2
  exit 1
}

export PATH="$PATH:$HOME/.blood/bin"
found="$(blood --version 2>/dev/null || true)"
[[ "$found" == "blood $blood_version "* || "$found" == "blood $blood_version" ]] ||
  need "needs Blood $blood_version, found ${found:-none}: https://github.com/anomalyco/blood#install"

# The major version of a Clang or LLD, 0 when it does not run.
major() { "$1" --version 2>/dev/null | sed -nE '1s/^[^0-9]*([0-9]+)\..*/\1/p' | grep . || echo 0; }

# Homebrew keeps LLVM off PATH; Debian and Ubuntu add the version to the name.
brew_llvm="$(ls -d /opt/homebrew/opt/llvm/bin 2>/dev/null || true)"
brew_lld="$(ls -d /opt/homebrew/opt/lld/bin 2>/dev/null || true)"
newest() { # newest NAME DIR: the newest NAME, NAME-<version> or DIR/NAME of version 19 or later
  local best="" best_major=18 candidate v
  for candidate in "$1" "$1"-{19..30} ${2:+"$2/$1"}; do
    v="$(major "$candidate")"
    if ((v > best_major)); then best="$candidate" best_major="$v"; fi
  done
  [[ -n "$best" ]] && command -v "$best"
}

if [[ -z "${CLANG_DIR:-}" ]]; then
  clang="$(newest clang "$brew_llvm")" || need "needs Clang 19 or newer (apt install clang-20, brew install llvm)"
  mkdir -p target/wasm/bin
  ln -sf "$clang" target/wasm/bin/clang
  CLANG_DIR="$PWD/target/wasm/bin"
fi
if [[ -z "${WASM_LD:-}" ]]; then
  WASM_LD="$(newest wasm-ld "$brew_lld")" || need "needs wasm-ld 19 or newer (apt install lld-20, brew install lld)"
fi
export WASM_LD PATH="$CLANG_DIR:$PATH"

# The packages of blood/package.lock, checked against its hashes; quick once they are there.
(cd blood && blood pkg fetch >&2)
blood/tools/build-wasm.sh "$flavor" >&2

out="target/wasm/$name"
mkdir -p target/wasm
cp "blood/out/$name" "$out"
bytes="$(wc -c <"$out" | tr -d ' ')"
sha="$(shasum -a 256 "$out" | cut -d' ' -f1)"
printf '%s  %s bytes  sha256 %s  (blood %s)\n' "$out" "$bytes" "$sha" "$blood_version"
