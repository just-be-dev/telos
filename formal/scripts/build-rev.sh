#!/usr/bin/env bash
# Build the `telos` CLI of another revision without touching the working tree or git's
# worktree list: `git archive` into target/formal/rev/<sha>[-<patch>], optionally apply
# a patch (a seeded mutation), build. All such builds share one target directory
# (target/formal/build), so dependencies compile once and builds must not overlap (a
# lock directory enforces it); the binary is copied next to its sources. Prints the binary's path.
#
#   formal/scripts/build-rev.sh REV [PATCH]
set -euo pipefail
root="$(git rev-parse --show-toplevel)"
# Name the build after the last commit that changed anything outside formal/ and the
# mise tasks, so commits to this tool do not force a rebuild of every mutation.
rev="$(git -C "$root" rev-list -1 --abbrev-commit --abbrev=7 "$1" -- . ':!formal' ':!mise.toml')"
patch="${2:-}"
name="$rev"
if [ -n "$patch" ]; then
  name="$rev-$(basename "$patch" .patch)"
fi
src="$root/target/formal/rev/$name"
bin="$src/telos"
if [ ! -x "$bin" ] || { [ -n "$patch" ] && [ "$patch" -nt "$bin" ]; }; then
  # The cargo target directory is shared by all revision builds, so only one may run:
  # a lock directory makes a second invocation fail at once instead of racing.
  lock="$root/target/formal/build.lock"
  mkdir -p "$root/target/formal"
  if ! mkdir "$lock" 2>/dev/null; then
    echo "build-rev: another revision build holds $lock (pid $(cat "$lock/pid" 2>/dev/null || echo ?)); remove it if that process is gone" >&2
    exit 75
  fi
  echo $$ > "$lock/pid"
  trap 'rm -rf "$lock"' EXIT
  rm -rf "$src"
  mkdir -p "$src"
  git -C "$root" archive "$rev" | tar -x -C "$src"
  if [ -n "$patch" ]; then
    patch -s -p1 -d "$src" < "$patch"
  fi
  # The extracted tree's mise.toml is the repository's own, so mise may use it.
  export MISE_TRUSTED_CONFIG_PATHS="$root/target/formal/rev${MISE_TRUSTED_CONFIG_PATHS:+:$MISE_TRUSTED_CONFIG_PATHS}"
  # BUILD_TIMEOUT (seconds, default 900) bounds the build where `timeout` exists.
  limit=()
  if command -v timeout >/dev/null; then limit=(timeout "${BUILD_TIMEOUT:-900}"); fi
  (cd "$src" && CARGO_TARGET_DIR="$root/target/formal/build" \
    "${limit[@]}" cargo build -q --locked -p telos-cli >&2 </dev/null)
  cp "$root/target/formal/build/debug/telos" "$bin"
fi
echo "$bin"
