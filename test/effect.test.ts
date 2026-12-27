import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import * as Telos from "telos-js/effect";
import { TelosError, Tuple, err, errorValue, formatValue, load, memoryModules, ok } from "telos-js";

const APPROVAL = readFileSync(new URL("../examples/approval.telos", import.meta.url), "utf8");
const atm = Telos.syncLoader(
  memoryModules({
    atm: readFileSync(new URL("../examples/atm.telos", import.meta.url), "utf8"),
  }),
);

class Denied extends Schema.TaggedError<Denied, { readonly brand: unique symbol }>()("Denied", {
  text: Schema.String,
}) {}

describe("Effect API", () => {
  it.effect("a syntax error is a typed TelosSyntaxError with a location", () =>
    Effect.gen(function* () {
      const error = yield* Effect.flip(Telos.load("fn main() -> Int { 1 +"));
      assert.strictEqual(error._tag, "TelosSyntaxError");
      assert.isDefined(error.loc);
      // The message matches the plain JS API.
      const thrown = yield* Effect.flip(Effect.try(() => load("fn main() -> Int { 1 +")));
      assert.instanceOf(thrown.cause, TelosError);
      assert.strictEqual(thrown.cause.message, error.message);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("failures can be recovered by tag", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const recovered = yield* Telos.call(program, "nope").pipe(
        Effect.catchTag("TelosHostError", (e) => Effect.succeed(`host: ${e.reason}`)),
      );
      assert.strictEqual(recovered, "host: No function named nope");
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("a missing capability fails before any script code runs", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const error = yield* Effect.flip(Telos.run(program, "ticket_review", ["x"], {}));
      assert.strictEqual(error._tag, "TelosHostError");
      assert.match(error.message, /requires Approval/);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("an answer of the wrong type is a TelosHostError", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const error = yield* Effect.flip(
        Telos.run(program, "ticket_review", ["x"], {
          Approval: { Wait: () => Effect.succeed(1) },
        }),
      );
      assert.strictEqual(error._tag, "TelosHostError");
      assert.match(error.message, /Expected Bool for answer to Approval\.Wait/);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("a runtime error in script code is a TelosRuntimeError", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(`
effect Ask =
    | Get -> Int

fn flow() -> Int requires Ask {
    let n = Ask.Get
    10 / (n - 3)
}
`);
      const error = yield* Effect.flip(
        Telos.run(program, "flow", [], { Ask: { Get: () => Effect.succeed(3n) } }),
      );
      assert.strictEqual(error._tag, "TelosRuntimeError");
      assert.match(error.reason, /Division by zero/);
      assert.isDefined(error.loc);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("runWith dispatches every request through one function", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const requests: Array<string> = [];
      const answer = yield* Telos.runWith(
        program,
        "ticket_review",
        ["go"],
        { capabilities: ["Approval"] },
        (r) =>
          Effect.sync(() => {
            requests.push(`${r.effect}.${r.op}(${r.args.map(formatValue).join(", ")})`);
            return false;
          }),
      );
      assert.strictEqual(formatValue(answer), "((100, 101), false)");
      assert.deepStrictEqual(requests, ['Approval.Wait("go")']);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("a step of a state machine suspends on a host effect answered by an Effect", () =>
    Effect.gen(function* () {
      const program = yield* Telos.loadModules("atm", atm);
      const answer = yield* Telos.run(program, "main", [], {
        Bank: {
          Authenticate: () => Effect.succeed(ok(9n)),
          Withdraw: (account, amount) => Effect.succeed(ok(new Tuple([account, amount]))),
        },
      });
      assert.strictEqual(formatValue(answer), "Ok((9, 50))");
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("a Telos Err answer keeps the machine's state; an Effect failure ends the run", () =>
    Effect.gen(function* () {
      const program = yield* Telos.loadModules("atm", atm);
      const answer = yield* Telos.run(program, "attempt", [], {
        Bank: {
          Authenticate: () => Effect.succeed(err(errorValue("BankError"))),
          Withdraw: () => Effect.die("the bank is not asked while Locked"),
        },
      });
      assert.strictEqual(formatValue(answer), "(Err(BankError), Err(NotAuthenticated))");
      const failure = yield* Effect.flip(
        Telos.run(program, "attempt", [], {
          Bank: {
            Authenticate: (pin) => Effect.fail(new Denied({ text: formatValue(pin) })),
            Withdraw: () => Effect.succeed(ok(0n)),
          },
        }),
      );
      assert.instanceOf(failure, Denied);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );
});
