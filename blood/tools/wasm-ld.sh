#!/bin/sh
# The linker for BLOOD_WASM_LD: an 8 MiB stack, as a native main thread has, so that sources and artifacts nested to the
# limits are read. The deepest artifact takes more than 4 MiB; with the default 1 MiB, about 200 levels overflow it.
# WASM_LD names another wasm-ld.
exec "${WASM_LD:-wasm-ld}" "$@" -z stack-size=8388608
