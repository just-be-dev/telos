// Runs examples/approval.telos through the Effect API, on the Rust runtime
// compiled to Wasm (telos-js/wasm/effect; the module: see src/wasm/node.ts).
//   node examples/run-effect.ts
import { readFileSync } from "node:fs";
import * as Console from "effect/Console";
import * as Effect from "effect/Effect";
import { formatValue } from "telos-js/wasm";
import * as Telos from "telos-js/wasm/effect";
import { readWasm } from "telos-js/wasm/node";

const source = readFileSync(new URL("./approval.telos", import.meta.url), "utf8");

const main = Effect.gen(function* () {
  const program = yield* Telos.load(source);
  yield* Console.log("main() =", formatValue(yield* Telos.call(program, "main")));

  // The host grants Approval by providing a handler; each request is an Effect.
  const answer = yield* Telos.run(program, "ticket_review", ["ship it"], {
    Approval: {
      Wait: (text) => Console.log("host asked to approve", formatValue(text)).pipe(Effect.as(true)),
    },
  });
  yield* Console.log('ticket_review("ship it") =', formatValue(answer));

  // Typed failures: recover from a host-contract failure by its tag.
  const missing = yield* Telos.run(program, "ticket_review", ["ship it"], {}).pipe(
    Effect.catchTag("TelosHostError", (e) => Effect.succeed(e.reason)),
  );
  yield* Console.log("without Approval:", missing);
});

Effect.runPromise(main.pipe(Effect.scoped, Effect.provide(Telos.layer(readWasm())))).catch(
  (error: unknown) => {
    console.error(error);
    process.exitCode = 1;
  },
);
