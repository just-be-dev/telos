// Runs a compiled artifact of examples/approval.telos in the runtime-only Wasm
// module, which has no parser or checker (docs/artifacts.md), through the Effect
// API. The same calls work on the full module; only loading differs.
//   mise run example:artifact:wasm
// or by hand:
//   telos compile examples/approval.telos --out target/artifacts/approval.telosc
//   mise run build:wasm:runtime
//   node examples/run-artifact.ts target/artifacts/approval.telosc
import { readFileSync } from "node:fs";
import * as Console from "effect/Console";
import * as Effect from "effect/Effect";
import { formatValue } from "telos-js";
import * as Telos from "telos-js/effect";
import { RUNTIME_WASM_PATH, readWasm } from "telos-js/wasm/node";

const path = process.argv[2] ?? "target/artifacts/approval.telosc";
const artifact = readFileSync(path);

const main = Effect.gen(function* () {
  const program = yield* Telos.loadArtifact(artifact);
  yield* Console.log(`loaded ${path} (${artifact.length} bytes): ${program.functions.join(", ")}`);
  yield* Console.log("main() =", formatValue(yield* Telos.call(program, "main")));

  // A host effect, granted by providing a handler, exactly as for a source program.
  const answer = yield* Telos.run(program, "ticket_review", ["ship it"], {
    Approval: {
      Wait: (text) => Console.log("host asked to approve", formatValue(text)).pipe(Effect.as(true)),
    },
  });
  yield* Console.log('ticket_review("ship it") =', formatValue(answer));

  // Grants are checked at run time as for source: no handler, no Approval.
  const missing = yield* Telos.run(program, "ticket_review", ["ship it"], {}).pipe(
    Effect.catchTag("TelosHostError", (e) => Effect.succeed(e.reason)),
  );
  yield* Console.log("without Approval:", missing);

  // Damaged bytes are refused before the runtime sees a program.
  const damaged = artifact.map((byte, i) => (i === artifact.length - 1 ? byte ^ 0x40 : byte));
  const refused = yield* Telos.loadArtifact(damaged).pipe(
    Effect.as("loaded"),
    Effect.catchTag("TelosRuntimeError", (e) => Effect.succeed(e.message)),
  );
  yield* Console.log("damaged artifact:", refused);
});

await Effect.runPromise(
  main.pipe(Effect.scoped, Effect.provide(Telos.layer(readWasm(RUNTIME_WASM_PATH)))),
);
