// The Effect driver: run one workflow execution to its answer, answering each
// host request with an Effect. The execution is a scoped resource: whatever
// ends the run (an answer, a typed failure, a defect, interruption), a still
// suspended execution is unwound.

import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as Cause from "effect/Cause";
import * as Result from "effect/Result";
import type { Execution, HostRequest } from "./execution.ts";
import { hostRequest } from "./execution.ts";
import {
  HostFunctionFailed,
  TelosHostError,
  attemptExec,
  toTelosError,
  type TelosRuntimeError,
} from "./failures.ts";
import type { Value } from "./values.ts";

/** Answers one host request. */
export type Answer<E, R> = (request: HostRequest) => Effect.Effect<unknown, E, R>;

/**
 * Open an execution, then step it, answering each suspension with `answer`.
 * Fails with a runtime or host failure from the interpreter or the `E` of `answer`.
 */
export const driveExecution = <E, R>(
  open: () => Execution,
  answer: Answer<E, R>,
): Effect.Effect<Value, TelosRuntimeError | TelosHostError | E, R> =>
  Effect.acquireUseRelease(
    attemptExec(open),
    (execution) =>
      Effect.gen(function* () {
        let step = yield* attemptExec(() => execution.begin());
        while (step.status === "suspended") {
          const value = yield* answer(hostRequest(step.request));
          step = yield* attemptExec(() => execution.resume(value));
        }
        return step.value;
      }),
    (execution) => Effect.sync(() => execution.abort()),
  );

/** A JS host handler table: `handlers[Effect][Op](...args)`, sync or async. */
export type HostFunctions = Readonly<Record<string, Readonly<Record<string, unknown>>>>;

/** Answer requests with JS functions; a throw or rejection becomes `HostFunctionFailed`. */
export const answerWithFunctions =
  (handlers: HostFunctions): Answer<TelosHostError | HostFunctionFailed, never> =>
  ({ effect, op, args }) => {
    const fn = handlers[effect]?.[op];
    if (typeof fn !== "function") {
      const reason = `Host provides ${effect} but has no function for ${effect}.${op}`;
      return Effect.fail(new TelosHostError({ message: reason, reason }));
    }
    return Effect.tryPromise({
      try: async (): Promise<unknown> => {
        const result: unknown = await fn(...args);
        return result;
      },
      catch: (thrown) => new HostFunctionFailed({ thrown }),
    });
  };

/**
 * The Promise-based `Program#run`: same results as before the port. Telos
 * failures reject with a `TelosError`; a host function's own error is
 * rethrown unchanged.
 */
export async function runHostFunctions(
  open: () => Execution,
  handlers: HostFunctions,
): Promise<Value> {
  const exit = await Effect.runPromiseExit(driveExecution(open, answerWithFunctions(handlers)));
  if (Exit.isSuccess(exit)) return exit.value;
  const found = Cause.findError(exit.cause);
  if (Result.isSuccess(found)) {
    const failure = found.success;
    throw failure._tag === "HostFunctionFailed" ? failure.thrown : toTelosError(failure);
  }
  throw Cause.squash(exit.cause);
}
