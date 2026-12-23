#!/bin/sh
# Builds the modules that replace those of scripts/build-wasm.sh:
#   tools/build-wasm.sh full      out/telos.wasm: everything
#   tools/build-wasm.sh runtime   out/telos-runtime.wasm: runs artifacts, without the parser or checker
# Needs Blood, and Clang and wasm-ld 19 or newer (WASM_LD names the linker).
set -eu
cd "$(dirname "$0")/.."
mkdir -p out
export BLOOD_WASM_LD="$PWD/tools/wasm-ld.sh"
for flavor in "${@:-full}"; do
  case "$flavor" in
    full) root=wasm.full.full out=out/telos.wasm ;;
    runtime) root=wasm.abi.runtime out=out/telos-runtime.wasm ;;
    *) echo "usage: tools/build-wasm.sh [full|runtime]..." >&2; exit 2 ;;
  esac
  # The smallest build. With `--opt s` programs take about 15% less time, and the module is 19% larger with brotli.
  blood build "$root" --opt z --target wasm32-unknown-unknown --emit cdylib -o "$out"
done
