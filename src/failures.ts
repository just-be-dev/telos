// Typed failures for the Effect API. The synchronous API throws `TelosError`;
// at the Effect boundary each kind becomes its own tagged error, so a caller
// sees in the type which failures an operation can produce and can recover
// with `Effect.catchTag`.

import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import { TelosError } from "./errors.ts";

const Location = Schema.Struct({ line: Schema.Int, col: Schema.Int });

const failureFields = {
  /** Same text as `TelosError#message`, including the location suffix. */
  message: Schema.String,
  /** The message without the location. */
  reason: Schema.String,
  loc: Schema.optional(Location),
};

/** The source was rejected before it ran: it does not parse, or the checker refused it (`load`). */
export class TelosSyntaxError extends Schema.TaggedError<
  TelosSyntaxError,
  { readonly brand: unique symbol }
>()("TelosSyntaxError", failureFields) {}

/** Script code failed while loading declarations or executing. */
export class TelosRuntimeError extends Schema.TaggedError<
  TelosRuntimeError,
  { readonly brand: unique symbol }
>()("TelosRuntimeError", failureFields) {}

/** The host broke the embedding contract: unknown entry, bad argument or answer, missing capability, reused token. */
export class TelosHostError extends Schema.TaggedError<
  TelosHostError,
  { readonly brand: unique symbol }
>()("TelosHostError", failureFields) {}

export type TelosFailure = TelosSyntaxError | TelosRuntimeError | TelosHostError;

/** A JS host function passed to `Program#run` threw or rejected; `thrown` is what it threw. */
export class HostFunctionFailed extends Schema.TaggedError<
  HostFunctionFailed,
  { readonly brand: unique symbol }
>()("HostFunctionFailed", { thrown: Schema.Unknown }) {}

export function fromTelosError(error: TelosError): TelosFailure {
  const fields = {
    message: error.message,
    reason: error.reason,
    ...(error.loc ? { loc: { line: error.loc.line, col: error.loc.col } } : {}),
  };
  switch (error.kind) {
    case "syntax":
      return new TelosSyntaxError(fields);
    case "runtime":
      return new TelosRuntimeError(fields);
    case "host":
      return new TelosHostError(fields);
  }
}

// The `attempt` helpers run a synchronous core operation. A thrown
// `TelosError` of an expected kind becomes a typed failure; anything else is
// a bug in the interpreter and becomes a defect. They catch directly instead
// of composing `Effect.catchTag`, because the run driver calls one per step.

/** Loading: the host contract is not involved yet. */
export const attemptLoad = <A>(
  f: () => A,
): Effect.Effect<A, TelosSyntaxError | TelosRuntimeError> =>
  Effect.suspend(() => {
    try {
      return Effect.succeed(f());
    } catch (error) {
      if (!(error instanceof TelosError)) return Effect.die(error);
      const failure = fromTelosError(error);
      return failure._tag === "TelosHostError" ? Effect.die(failure) : Effect.fail(failure);
    }
  });

/** Calls and executions: no parser runs, so a syntax failure would be a bug. */
export const attemptExec = <A>(f: () => A): Effect.Effect<A, TelosRuntimeError | TelosHostError> =>
  Effect.suspend(() => {
    try {
      return Effect.succeed(f());
    } catch (error) {
      if (!(error instanceof TelosError)) return Effect.die(error);
      const failure = fromTelosError(error);
      return failure._tag === "TelosSyntaxError" ? Effect.die(failure) : Effect.fail(failure);
    }
  });
