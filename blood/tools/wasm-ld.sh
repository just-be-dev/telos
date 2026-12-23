#!/bin/sh
# The linker for BLOOD_WASM_LD: an 8 MiB stack, as a native main thread has, so that sources and artifacts nested to the
# limits are read. The deepest artifact takes more than 4 MiB; with the default 1 MiB, about 200 levels overflow it.
# Addresses in the code are packed, not padded to five bytes. The linker refuses that beside names, which
# `blood build --symbols` keeps. WASM_LD names another wasm-ld.
case " $* " in *" --strip-all "*) set -- "$@" --compress-relocations ;; esac
exec "${WASM_LD:-wasm-ld}" "$@" -z stack-size=8388608
