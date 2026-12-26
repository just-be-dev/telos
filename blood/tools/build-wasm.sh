#!/bin/sh
# Builds the WebAssembly modules. scripts/build-wasm.sh calls this with the right Clang and copies what it makes:
#   tools/build-wasm.sh full      out/telos.wasm: everything
#   tools/build-wasm.sh runtime   out/telos-runtime.wasm: runs artifacts, without the parser or checker
#   tools/build-wasm.sh compiler  out/telos-compiler.wasm: compiles to JavaScript, without the interpreter
# Needs Blood, and Clang and wasm-ld 19 or newer (WASM_LD names the linker).
set -eu
cd "$(dirname "$0")/.."
mkdir -p out
export BLOOD_WASM_LD="$PWD/tools/wasm-ld.sh"
for flavor in "${@:-full}"; do
  case "$flavor" in
    full) root=wasm.full.full out=out/telos.wasm ;;
    runtime) root=wasm.abi.runtime out=out/telos-runtime.wasm ;;
    compiler) root=wasm.javascript.compiler out=out/telos-compiler.wasm ;;
    *) echo "usage: tools/build-wasm.sh [full|runtime|compiler]..." >&2; exit 2 ;;
  esac
  # The smallest build. With `--opt s` programs take about 15% less time, and the module is 19% larger with brotli.
  blood build "$root" --opt z --target wasm32-unknown-unknown --emit cdylib -o "$out"
done
