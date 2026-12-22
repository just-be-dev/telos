#!/usr/bin/env bash
# Checks for the Rust workspace (crates/): format, lint, tests, docs, and a wasm32 build
# of the portable crates. Run it as `mise run check:rust`.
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
native_only=(telos-cli telos-bench telos-lsp)
wasm_excludes=()
for crate in "${native_only[@]+"${native_only[@]}"}"; do wasm_excludes+=(--exclude "$crate"); done

step() { printf '\n==> %s\n' "$*"; "$@"; }
# The runtime and the runtime-only host API run checked programs (telos-ir) and
# artifacts, and must not link the compile side: their normal dependencies may not
# reach the parser or the checker. Nor may the runtime-only Wasm module
# (telos-wasm without its `compiler` feature, scripts/build-wasm.sh runtime), which
# also must not link the `telos` facade or `telos-contract`.
runtime_closure() {
  local crate deps flags
  for crate in telos-runtime telos-embed telos-wasm; do
    flags=()
    [[ "$crate" == telos-wasm ]] && flags=(--no-default-features --target wasm32-unknown-unknown)
    deps="$(cargo tree -p "$crate" "${flags[@]+"${flags[@]}"}" -e normal --prefix none --format '{p}' --locked)"
    if grep -Eq '^telos(-syntax|-check|-modules|-contract)? ' <<<"$deps"; then
      echo "$crate depends on the compile side:" >&2
      grep -E '^telos(-syntax|-check|-modules|-contract)? ' <<<"$deps" >&2
      return 1
    fi
    echo "$crate${flags[0]:+ ${flags[0]}} closure: $(grep -Eo '^telos-[a-z-]+' <<<"$deps" | sort -u | tr '\n' ' ')"
  done
}

step cargo fmt --all --check
step runtime_closure
step cargo clippy --workspace --all-targets --locked -- -D warnings
step cargo test --workspace --locked
RUSTDOCFLAGS="-D warnings" step cargo doc --workspace --no-deps --locked
step cargo build --workspace "${wasm_excludes[@]+"${wasm_excludes[@]}"}" --lib --locked \
  --target wasm32-unknown-unknown
