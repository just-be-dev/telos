#!/usr/bin/env bash
# Build the `telos` command of another revision without touching the working tree or git's
# worktree list: `git archive` into target/formal/rev/<sha>[-<patch>], optionally apply
# a patch (a seeded mutation), and build it there with Blood. Prints the binary's path.
# The revision must have the command in Blood (blood/cli/main.blood).
#
#   formal/scripts/build-rev.sh REV [PATCH]
set -euo pipefail
root="$(git rev-parse --show-toplevel)"
# Name the build after the last commit that changed the Blood sources, so other commits
# do not force a rebuild of every mutation.
rev="$(git -C "$root" rev-list -1 --abbrev-commit --abbrev=7 "$1" -- :/blood)"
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
  git -C "$root" archive "$rev" blood | tar -x -C "$src"
  if [ -n "$patch" ]; then
    patch -s -p1 -d "$src" < "$patch"
  fi
  # BUILD_TIMEOUT (seconds, default 900) bounds the build where `timeout` exists.
  limit=()
  if command -v timeout >/dev/null; then limit=(timeout "${BUILD_TIMEOUT:-900}"); fi
  (cd "$src/blood" && blood pkg fetch >&2 && "${limit[@]}" blood build telos.main -o "$bin" >&2 </dev/null)
fi
echo "$bin"
