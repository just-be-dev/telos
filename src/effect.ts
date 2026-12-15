// Effect API of the TypeScript reference ("telos-js/reference/effect"). Same
// engine as the Promise API in src/program.ts, with typed failures in the error
// channel. Hosts use "telos-js/effect" (the Rust runtime, src/wasm/effect.ts):
//
//   import * as Telos from "telos-js/reference/effect";
//
//   const answer = Effect.gen(function* () {
//     const program = yield* Telos.load(source);
//     return yield* Telos.run(program, "flow", [], {
//       Approval: { Wait: (text) => Effect.succeed(true) },
//     });
//   });
//
// Telos effects (operations, handlers) are interpreted by the Telos runtime,
// not mapped onto Effect services; only host requests become Effects here.

import * as Effect from "effect/Effect";
import { driveExecution, type Answer } from "./driver.ts";
import type { HostRequest } from "./execution.ts";
import {
  TelosHostError,
  attemptLoad,
  attemptExec,
  type TelosRuntimeError,
  type TelosSyntaxError,
} from "./failures.ts";
import { load as loadSync, type Program, type Signature } from "./program.ts";
import type { Value } from "./values.ts";

export {
  HostFunctionFailed,
  TelosRuntimeError,
  TelosSyntaxError,
  type TelosFailure,
} from "./failures.ts";
export { TelosHostError };
export type { Answer, HostRequest, Program, Signature, Value };

/** Parse a script and build its declarations. */
export const load = (
  source: string,
): Effect.Effect<Program, TelosSyntaxError | TelosRuntimeError> =>
  attemptLoad(() => loadSync(source));

/** Describe an entry's contract. Fails if there is no such function. */
export const signature = (
  program: Program,
  name: string,
): Effect.Effect<Signature, TelosHostError> =>
  // Only host failures are possible: no script code runs.
  Effect.catchTag(
    attemptExec(() => program.signature(name)),
    "TelosRuntimeError",
    (e) => Effect.die(e),
  );

/** Call an eager entry point. */
export const call = (
  program: Program,
  name: string,
  args: ReadonlyArray<unknown> = [],
): Effect.Effect<Value, TelosRuntimeError | TelosHostError> =>
  attemptExec(() => program.call(name, ...args));

/**
 * Host handlers: `handlers[Effect][Op](...args)` returns an Effect with the
 * operation's answer. The effects in the table are the capabilities the host
 * grants.
 */
export type Handlers<E, R> = Readonly<
  Record<string, Readonly<Record<string, (...args: Array<Value>) => Effect.Effect<unknown, E, R>>>>
>;

/**
 * Execute the workflow `name(...args)` to its answer. Each operation that
 * reaches the host runs the matching handler; its failure fails the run and
 * unwinds the execution. Interrupting the run also unwinds it.
 */
export const run = <E = never, R = never>(
  program: Program,
  name: string,
  args: ReadonlyArray<unknown>,
  handlers: Handlers<E, R>,
): Effect.Effect<Value, TelosRuntimeError | TelosHostError | E, R> =>
  runWith<E | TelosHostError, R>(
    program,
    name,
    args,
    Object.keys(handlers),
    ({ effect, op, args: opArgs }) => {
      const fn = handlers[effect]?.[op];
      if (fn === undefined) {
        const reason = `Host provides ${effect} but has no function for ${effect}.${op}`;
        return Effect.fail(new TelosHostError({ message: reason, reason }));
      }
      return fn(...opArgs);
    },
  );

/**
 * Lower-level driver: grant `capabilities` and answer every host request with
 * one function, for hosts that dispatch requests themselves (a queue, a UI).
 */
export const runWith = <E, R>(
  program: Program,
  name: string,
  args: ReadonlyArray<unknown>,
  capabilities: ReadonlyArray<string>,
  answer: Answer<E, R>,
): Effect.Effect<Value, TelosRuntimeError | TelosHostError | E, R> =>
  driveExecution(() => program.open(name, args, capabilities), answer);
