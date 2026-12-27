#!/usr/bin/env bash
# Builds the engine in host/ and runs it on rules.telos, or on the script given:
#   examples/engine/run.sh [FILE.telos [SECONDS]]
# Blood takes a package from a folder of the same workspace, so this makes one in target/engine: the engine, and Telos beside it.
set -euo pipefail
script=$(realpath "${1:-$(dirname "$0")/rules.telos}")
cd "$(dirname "$0")/../.."
to=target/engine
rm -rf "$to/game" "$to/telos"
mkdir -p "$to/telos"
cp -r examples/engine/host "$to/game"
git ls-files -z blood | tar --null -T - -cf - | tar -xf - -C "$to/telos"
cd "$to"
echo 'Workspace { members: ["game", "telos/blood"] }' > workspace.blood
{ blood pkg lock && blood pkg fetch && blood build game.main --dev -o engine; } > /dev/null
./engine "$script" "${@:2}"
