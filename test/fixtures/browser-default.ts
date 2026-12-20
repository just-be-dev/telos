// Run by test/default-entry.test.ts as `node --conditions=browser`: the default
// entry where there is no default module, before and after `initTelos`.
import { readFileSync } from "node:fs";
import * as Effect from "effect/Effect";
import * as Telos from "telos-js";
import * as TelosEffect from "telos-js/effect";

const outcome: Record<string, unknown> = {};
try {
  Telos.load("fn main() -> Int { 1 }");
  outcome["before"] = "loaded";
} catch (error) {
  outcome["before"] = error instanceof Error ? error.name : String(error);
}
outcome["layer"] = await Effect.runPromise(
  Effect.scoped(Effect.flatMap(TelosEffect.load("fn main() -> Int { 1 }"), () => Effect.void)).pipe(
    Effect.provide(TelosEffect.layerDefault),
    Effect.as("loaded"),
    Effect.catchTag("TelosWasmUnavailable", (e) => Effect.succeed(e._tag)),
    Effect.orDie,
  ),
);
const bytes = readFileSync(
  process.env["TELOS_WASM"] ?? new URL("../../target/wasm/telos.wasm", import.meta.url),
);
await Telos.initTelos(new Response(bytes));
outcome["after"] = String(Telos.load("fn main() -> Int { 41 + 1 }").call("main"));
console.log(JSON.stringify(outcome));
