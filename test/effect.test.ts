import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Schema from "effect/Schema";
import * as Telos from "telos-js/effect";
import { TelosError, Tuple, err, errorValue, formatValue, load, ok } from "telos-js";

const APPROVAL = readFileSync(new URL("../examples/approval.telos", import.meta.url), "utf8");
const ATM = readFileSync(new URL("../examples/atm.telos", import.meta.url), "utf8");

class Denied extends Schema.TaggedError<Denied, { readonly brand: unique symbol }>()("Denied", {
  text: Schema.String,
}) {}

describe("Effect API", () => {
  it.effect("load and call an eager entry", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const answer = yield* Telos.call(program, "main");
      assert.strictEqual(formatValue(answer), "((10, 11), (12, 13))");
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("run answers host operations with Effects", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const seen: Array<string> = [];
      const answer = yield* Telos.run(program, "ticket_review", ["ship it"], {
        Approval: {
          Wait: (text) =>
            Effect.sync(() => {
              seen.push(formatValue(text));
              return true;
            }),
        },
      });
      assert.strictEqual(formatValue(answer), "((100, 101), true)");
      assert.deepStrictEqual(seen, ['"ship it"']);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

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

  it.effect("a handler's own typed failure fails the run unchanged", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const exit = yield* Effect.exit(
        Telos.run(program, "ticket_review", ["ship it"], {
          Approval: { Wait: (text) => Effect.fail(new Denied({ text: formatValue(text) })) },
        }),
      );
      assert.isTrue(Exit.isFailure(exit));
      const error = yield* Effect.flip(exit);
      assert.instanceOf(error, Denied);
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
      const answer = yield* Telos.runWith(program, "ticket_review", ["go"], ["Approval"], (r) =>
        Effect.sync(() => {
          requests.push(`${r.effect}.${r.op}(${r.args.map(formatValue).join(", ")})`);
          return false;
        }),
      );
      assert.strictEqual(formatValue(answer), "((100, 101), false)");
      assert.deepStrictEqual(requests, ['Approval.Wait("go")']);
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.live("interrupting a run while the host is answering ends it", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(APPROVAL);
      const exit = yield* Effect.exit(
        Telos.run(program, "ticket_review", ["x"], { Approval: { Wait: () => Effect.never } }).pipe(
          Effect.timeout("10 millis"),
        ),
      );
      assert.isTrue(Exit.isFailure(exit));
    }).pipe(Effect.provide(Telos.layerDefault)),
  );

  it.effect("a machine clause suspends on a host effect answered by an Effect", () =>
    Effect.gen(function* () {
      const program = yield* Telos.load(ATM);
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
      const program = yield* Telos.load(ATM);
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

describe("Promise API (Program#run, implemented with the Effect driver)", () => {
  it("resolves with the workflow's answer", async () => {
    const program = load(APPROVAL);
    const answer = await program.run("ticket_review", ["ok"], {
      Approval: { Wait: async () => true },
    });
    assert.instanceOf(answer, Tuple);
    assert.strictEqual(formatValue(answer), "((100, 101), true)");
  });

  it("rethrows a host function's error unchanged", async () => {
    const program = load(APPROVAL);
    const boom = new Error("boom");
    let caught: unknown;
    try {
      await program.run("ticket_review", ["ok"], {
        Approval: {
          Wait: () => {
            throw boom;
          },
        },
      });
    } catch (e) {
      caught = e;
    }
    assert.strictEqual(caught, boom);
  });

  it("rejects with a TelosError for a missing host function", async () => {
    const program = load(APPROVAL);
    let caught: unknown;
    try {
      await program.run("ticket_review", ["ok"], { Approval: {} });
    } catch (e) {
      caught = e;
    }
    assert.instanceOf(caught, TelosError);
    if (caught instanceof TelosError) {
      assert.strictEqual(caught.kind, "host");
      assert.strictEqual(
        caught.message,
        "Host provides Approval but has no function for Approval.Wait",
      );
    }
  });
});
