// Support for code `telos bind --target effect-ts` generates
// ("telos-js/bind/effect"): the Effect flavour of "telos-js/bind". Options and
// results are Effect's `Option` and `Result`; an entry's `Result` and an
// operation's `Result` answer travel in the error channel; the contract check, a
// call and a run are Effects with typed failures. See docs/telos-bind.md#typescript-and-effect-ts.

import * as Effect from "effect/Effect";
import * as Option from "effect/Option";
import * as Result from "effect/Result";
import * as Schema from "effect/Schema";
import { TelosError } from "../errors.ts";
import { TelosHostError, TelosRuntimeError, attemptExec, fromTelosError } from "../failures.ts";
import type { Value } from "../values.ts";
import { runWith } from "../wasm/effect.ts";
import type { HostRequest, Program } from "../wasm/runtime.ts";
import {
  ContractMismatch as ContractMismatchError,
  checkContract,
  codec,
  isValid,
  mismatch,
  variant,
  variantOf,
  type Codec,
} from "./index.ts";

export * from "./index.ts";
export { TelosHostError, TelosRuntimeError };

/** `T?` as Effect's `Option`. */
export const option = <A>(item: Codec<A>): Codec<Option.Option<A>> =>
  codec(
    `${item.describe}?`,
    (u, p) => {
      if (!Option.isOption(u)) throw mismatch(p, "an Option", u);
      return Option.isSome(u)
        ? variant("Option", "Some", [item.encode(u.value, p)])
        : variant("Option", "None", []);
    },
    (v, p) => {
      const x = variantOf(v, ["Option"], p, `${item.describe}?`);
      return x.tag === "None" ? Option.none() : Option.some(item.decode(x.fields[0], p));
    },
  );

/** `Result<A, E>` as Effect's `Result` (`Success`, `Failure`). */
export const result = <A, E>(ok: Codec<A>, errors: Codec<E>): Codec<Result.Result<A, E>> =>
  codec(
    `Result<${ok.describe}, ${errors.describe}>`,
    (u, p) => {
      if (!Result.isResult(u)) throw mismatch(p, "a Result", u);
      return Result.isSuccess(u)
        ? variant("Result", "Ok", [ok.encode(u.success, p)])
        : variant("Result", "Err", [errors.encode(u.failure, p)]);
    },
    (v, p) => {
      const x = variantOf(v, ["Result"], p, "Ok or Err");
      return x.tag === "Ok"
        ? Result.succeed(ok.decode(x.fields[0], p))
        : Result.fail(errors.decode(x.fields[0], p));
    },
  );

/**
 * A schema for the host values of `c` (an error's field of a Telos type with no
 * Effect schema of its own): a value is valid when the codec accepts it.
 */
export const schema = <A>(c: Codec<A>): Schema.declare<A> =>
  Schema.declare((u: unknown): u is A => isValid(c, u), {
    expected: c.describe,
  });

/**
 * The program does not present the interface the binding was generated for (a
 * stale binding, or the wrong program): `differences` names each entry, effect,
 * type and error that differs.
 */
export class ContractMismatch extends Schema.TaggedError<
  ContractMismatch,
  { readonly brand: unique symbol }
>()("ContractMismatch", {
  message: Schema.String,
  differences: Schema.Array(Schema.String),
}) {}

/** Check `program` against the contract document the binding embeds. */
export const check = (
  program: Program,
  document: unknown,
): Effect.Effect<void, ContractMismatch | TelosHostError> =>
  Effect.suspend((): Effect.Effect<void, ContractMismatch | TelosHostError> => {
    try {
      checkContract(program, document);
      return Effect.void;
    } catch (error) {
      if (error instanceof ContractMismatchError) {
        return Effect.fail(
          new ContractMismatch({ message: error.message, differences: error.differences }),
        );
      }
      return Effect.fail(hostError(error));
    }
  });

const hostError = (error: unknown): TelosHostError => {
  if (error instanceof TelosError) {
    const failure = fromTelosError(error);
    if (failure._tag === "TelosHostError") return failure;
  }
  const reason = error instanceof Error ? error.message : String(error);
  return new TelosHostError({ message: reason, reason });
};

/** Encode or decode at the boundary: a mismatch is a `TelosHostError`. */
export const attemptHost = <A>(f: () => A): Effect.Effect<A, TelosHostError> =>
  Effect.suspend(() => {
    try {
      return Effect.succeed(f());
    } catch (error) {
      if (error instanceof TelosError) return Effect.fail(hostError(error));
      return Effect.die(error);
    }
  });

/** Call the entry `name`, which needs no host effects, and decode its answer. */
export const call = <A>(
  program: Program,
  name: string,
  encode: () => ReadonlyArray<Value>,
  decode: Codec<A>,
): Effect.Effect<A, TelosRuntimeError | TelosHostError> =>
  attemptHost(encode).pipe(
    Effect.flatMap((args) => attemptExec(() => program.call(name, ...args))),
    Effect.flatMap((v) => attemptHost(() => decode.decode(v, "result"))),
  );

/** Answers the requests of one effect. */
export type Dispatch<R> = (request: HostRequest) => Effect.Effect<Value, TelosHostError, R>;

/**
 * Run the entry `name` to its answer, answering each request with the dispatcher
 * of its effect (the capabilities granted are the dispatchers' keys). Interrupting
 * the run, or a dispatcher's failure, cancels it: its cleanup runs, the requests
 * its releases make answered by the same dispatchers (`runWith`).
 */
export const run = <A, R>(
  program: Program,
  name: string,
  encode: () => ReadonlyArray<Value>,
  dispatch: Readonly<Record<string, Dispatch<R>>>,
  decode: Codec<A>,
): Effect.Effect<A, TelosRuntimeError | TelosHostError, R> =>
  attemptHost(encode).pipe(
    Effect.flatMap((args) =>
      runWith(program, name, args, { capabilities: Object.keys(dispatch) }, (request) => {
        const d = Object.hasOwn(dispatch, request.effect) ? dispatch[request.effect] : undefined;
        if (d === undefined) {
          const reason = `No service was given for effect ${request.effect}`;
          return Effect.fail(new TelosHostError({ message: reason, reason }));
        }
        return d(request);
      }),
    ),
    Effect.flatMap((v) => attemptHost(() => decode.decode(v, "result"))),
  );

/** An entry's `Result`: its `Err` becomes the failure. */
export const fromResult = <A, E, E2, R>(
  self: Effect.Effect<Result.Result<A, E>, E2, R>,
): Effect.Effect<A, E | E2, R> => Effect.flatMap(self, Effect.fromResult);

/**
 * Answer an operation whose answer is a `Result`: the service's success is `Ok`,
 * its (typed) failure `Err`.
 */
export const answerResult = <A, E, R>(
  answer: Effect.Effect<A, E, R>,
): Effect.Effect<Result.Result<A, E>, never, R> => Effect.result(answer);

/** A request for an operation the binding does not know (the contract check rules it out). */
export const unknownOperation = (request: HostRequest): Effect.Effect<never, TelosHostError> => {
  const reason = `The bindings have no operation ${request.op} for effect ${request.effect} (run telos bind again)`;
  return Effect.fail(new TelosHostError({ message: reason, reason }));
};
