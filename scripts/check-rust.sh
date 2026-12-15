#!/usr/bin/env bash
# Checks for the Rust workspace (crates/): format, lint, tests, docs, and a wasm32 build
# of the portable crates. Run from anywhere: `mise run check:rust` or this script.
# --locked makes every step fail rather than change Cargo.lock.
set -euo pipefail
cd "$(dirname "$0")/.."

# Use the toolchain pinned in rust-toolchain.toml even when RUSTUP_TOOLCHAIN is set
# (mise sets it), and install its components and the wasm32 target if missing.
toolchain="$(sed -n 's/^channel = "\(.*\)"$/\1/p' rust-toolchain.toml)"
export RUSTUP_TOOLCHAIN="$toolchain"
if ! rustup component list --toolchain "$toolchain" --installed 2>/dev/null | grep -q '^clippy' ||
  ! rustup target list --toolchain "$toolchain" --installed 2>/dev/null | grep -qx wasm32-unknown-unknown; then
  rustup toolchain install "$toolchain" --profile minimal \
    --component rustfmt --component clippy --target wasm32-unknown-unknown
fi

# Crates that cannot build for wasm32-unknown-unknown (the native CLI) go here.
native_only=(telos-cli)
wasm_excludes=()
for crate in "${native_only[@]+"${native_only[@]}"}"; do wasm_excludes+=(--exclude "$crate"); done

step() { printf '\n==> %s\n' "$*"; "$@"; }
step cargo fmt --all --check
step cargo clippy --workspace --all-targets --locked -- -D warnings
step cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" step cargo doc --workspace --no-deps --locked
step cargo build --workspace "${wasm_excludes[@]+"${wasm_excludes[@]}"}" --lib --locked \
  --target wasm32-unknown-unknown
