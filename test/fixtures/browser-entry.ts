// Bundled for the browser by test/default-entry.test.ts: the default entries
// through the package's own name, as an app would import them. The bundle must
// not contain the file-system loader (src/wasm/module.node.ts) or the TypeScript
// reference interpreter.
import * as Telos from "telos-js";
import * as Check from "telos-js/check";
import * as TelosEffect from "telos-js/effect";

export const entries = { Telos, Check, TelosEffect };
