#!/usr/bin/env bash
# Builds the Telos runtime as a Wasm module for JS hosts: crates/telos-wasm for
# wasm32-unknown-unknown (profile wasm-release in Cargo.toml), with the pinned toolchain and the locked
# Cargo.lock. Writes target/wasm/telos.wasm (outside dist/, which is the public
# site) and prints its size and SHA-256.
#   mise run build:wasm          (or: scripts/build-wasm.sh)
#   mise run build:wasm:runtime  (or: scripts/build-wasm.sh runtime)
# `runtime` builds the runtime-only module instead (telos-wasm without its default
# `compiler` feature: loads trusted artifacts, links no parser or checker) and
# writes target/wasm/telos-runtime.wasm. It builds in target/wasm-runtime-build, so
# switching between the two does not rebuild either.
# No wasm-bindgen, wasm-opt or WASI: the module imports nothing.
set -euo pipefail
cd "$(dirname "$0")/.."

toolchain="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
export RUSTUP_TOOLCHAIN="$toolchain"
if ! rustup target list --toolchain "$toolchain" --installed 2>/dev/null | grep -qx wasm32-unknown-unknown; then
  rustup toolchain install "$toolchain" --profile minimal --target wasm32-unknown-unknown
fi

# Paths in panic messages would make the bytes depend on where the checkout and the
# Cargo registry live; remap them so every checkout builds the same module. rustc
# applies the last matching remap, so the checkout (which may sit under $HOME) comes
# last, by its physical path (macOS /tmp is /private/tmp).
# With the rust-src component installed, rustc names standard-library sources by
# their path in the toolchain instead of /rustc/<commit>; map them back so the
# module is the same with or without rust-src and wherever rustup lives.
cargo_home="${CARGO_HOME:-$HOME/.cargo}"
rust_src="$(rustc --print sysroot)/lib/rustlib/src/rust"
rustc_commit="$(rustc -vV | sed -n 's/^commit-hash: //p')"
export RUSTFLAGS="${RUSTFLAGS:-} --remap-path-prefix=$rust_src=/rustc/$rustc_commit --remap-path-prefix=$cargo_home=/cargo --remap-path-prefix=$PWD=/telos --remap-path-prefix=$(pwd -P)=/telos"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-target}"

flavor="${1:-full}"
case "$flavor" in
  full)
    features=()
    out=target/wasm/telos.wasm
    ;;
  runtime)
    features=(--no-default-features)
    out=target/wasm/telos-runtime.wasm
    # Cargo names the cdylib the same for both feature sets: build apart.
    export CARGO_TARGET_DIR="$CARGO_TARGET_DIR/wasm-runtime-build"
    ;;
  *)
    echo "usage: scripts/build-wasm.sh [full|runtime]" >&2
    exit 2
    ;;
esac

cargo build -p telos-wasm ${features[@]+"${features[@]}"} --profile wasm-release --locked --target wasm32-unknown-unknown

mkdir -p "$(dirname "$out")"
cp "$CARGO_TARGET_DIR/wasm32-unknown-unknown/wasm-release/telos_wasm.wasm" "$out"
bytes="$(wc -c <"$out" | tr -d ' ')"
sha="$(shasum -a 256 "$out" | cut -d' ' -f1)"
printf '%s  %s bytes  sha256 %s  (rustc %s)\n' "$out" "$bytes" "$sha" "$toolchain"
