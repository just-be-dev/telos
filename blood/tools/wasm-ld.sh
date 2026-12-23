#!/bin/sh
# The linker for BLOOD_WASM_LD: a 4 MiB stack, so that sources nested to the parser's limit are read.
# With the default 1 MiB, about 200 levels overflow it. WASM_LD names another wasm-ld.
exec "${WASM_LD:-wasm-ld}" "$@" -z stack-size=4194304
