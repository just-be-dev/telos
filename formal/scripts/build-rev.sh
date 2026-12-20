#!/usr/bin/env bash
# Build the `telos` CLI of another revision without touching the working tree or git's
# worktree list: `git archive` into target/formal/rev/<sha>[-<patch>], optionally apply
# a patch (a seeded mutation), build. All such builds share one target directory
# (target/formal/build), so dependencies compile once; the binary is copied next to
# its sources. Prints the binary's path.
#
#   formal/scripts/build-rev.sh REV [PATCH]
set -euo pipefail
root="$(git rev-parse --show-toplevel)"
rev="$(git -C "$root" rev-parse --short=7 "$1")"
patch="${2:-}"
name="$rev"
if [ -n "$patch" ]; then
  name="$rev-$(basename "$patch" .patch)"
fi
src="$root/target/formal/rev/$name"
bin="$src/telos"
if [ ! -x "$bin" ] || { [ -n "$patch" ] && [ "$patch" -nt "$bin" ]; }; then
  rm -rf "$src"
  mkdir -p "$src"
  git -C "$root" archive "$rev" | tar -x -C "$src"
  if [ -n "$patch" ]; then
    patch -s -p1 -d "$src" < "$patch"
  fi
  # One build at a time: the target directory is shared. The extracted tree's
  # mise.toml is the repository's own, so mise may use it.
  export MISE_TRUSTED_CONFIG_PATHS="$root/target/formal/rev${MISE_TRUSTED_CONFIG_PATHS:+:$MISE_TRUSTED_CONFIG_PATHS}"
  (cd "$src" && CARGO_TARGET_DIR="$root/target/formal/build" cargo build -q --locked -p telos-cli >&2 \
    && cp "$root/target/formal/build/debug/telos" "$bin")
fi
echo "$bin"
