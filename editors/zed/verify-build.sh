#!/bin/sh
# Reproduces what Zed does with this extension's grammar, without Zed:
#   1. writes extension.toml (setup.sh),
#   2. checks the grammar out like Zed's extension builder (git init, remote
#      add, fetch --depth 1 <rev>, checkout) into a temporary directory,
#   3. compiles src/parser.c + src/scanner.c with wasi-sdk clang using Zed's
#      flags, and
#   4. checks that the module only imports what Tree-sitter's Wasm loader
#      provides (memory, table, memory/table bases: no libc functions), and
#   5. builds the same checked-out sources with `tree-sitter build --wasm` and
#      runs the fixture checks on that module with web-tree-sitter. (The
#      clang-only module from step 3 declares `libc.so` as a dylink
#      dependency, which Zed's native loader accepts but web-tree-sitter
#      cannot resolve, so it is inspected rather than loaded.)
#
# Needs a wasi-sdk: WASI_SDK_PATH, or the copy tree-sitter caches in
# ~/.cache/tree-sitter/wasi-sdk after `npm run wasm` in tree-sitter-telos.
set -eu

here=$(cd "$(dirname "$0")" && pwd)
root=$(git -C "$here" rev-parse --show-toplevel)
"$here/setup.sh" >/dev/null

repository=$(sed -n '/^\[grammars.telos\]/,$ s/^repository = "\(.*\)"/\1/p' "$here/extension.toml")
rev=$(sed -n 's/^rev = "\(.*\)"/\1/p' "$here/extension.toml")
path=$(sed -n 's/^path = "\(.*\)"/\1/p' "$here/extension.toml")

sdk=${WASI_SDK_PATH:-$HOME/.cache/tree-sitter/wasi-sdk}
clang="$sdk/bin/clang"
if [ ! -x "$clang" ]; then
  echo "error: no wasi-sdk clang at $clang (set WASI_SDK_PATH or run 'npm run wasm' in tree-sitter-telos once)" >&2
  exit 1
fi

work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
checkout="$work/grammars/telos"
mkdir -p "$checkout"

echo "checking out $repository @ $rev"
git init -q "$checkout"
git --git-dir "$checkout/.git" remote add origin "$repository"
git --git-dir "$checkout/.git" fetch -q --depth 1 origin "$rev"
(cd "$checkout" && git --git-dir "$checkout/.git" checkout -q "$rev")

src="$checkout/$path/src"
scanner=""
[ -f "$src/scanner.c" ] && scanner="$src/scanner.c"
echo "compiling with $clang"
# shellcheck disable=SC2086
"$clang" -fPIC -shared -Os -Wl,--export=tree_sitter_telos -Wl,--max-memory=4294967296 \
  -o "$work/grammars/telos.wasm" -I "$src" "$src/parser.c" $scanner
ls -l "$work/grammars/telos.wasm"

node --input-type=module - "$work/grammars/telos.wasm" <<'JS'
import { readFileSync } from "node:fs";
const mod = new WebAssembly.Module(readFileSync(process.argv[2]));
const allowed = new Set(["env.memory", "env.__indirect_function_table", "env.__memory_base", "env.__table_base"]);
const imports = WebAssembly.Module.imports(mod).map((i) => `${i.module}.${i.name}`);
const extra = imports.filter((i) => !allowed.has(i));
const exported = WebAssembly.Module.exports(mod).some((e) => e.name === "tree_sitter_telos");
console.log(`imports: ${imports.join(", ")}`);
if (extra.length || !exported) {
  console.error(`unexpected imports ${extra.join(", ")} or missing tree_sitter_telos export`);
  process.exit(1);
}
console.log("zed-style module: ok");
JS

ts="$root/tree-sitter-telos/node_modules/.bin/tree-sitter"
if [ ! -x "$ts" ]; then
  echo "error: run 'npm ci' in tree-sitter-telos first" >&2
  exit 1
fi
(cd "$checkout/$path" && "$ts" build --wasm -o "$work/cli.wasm" . >/dev/null)
node "$root/tree-sitter-telos/scripts/check-fixtures.mjs" "$work/cli.wasm"
