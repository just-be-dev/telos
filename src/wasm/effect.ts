// Effect API over the Rust runtime in Wasm ("telos-js/effect", also
// "telos-js/wasm/effect"): the same operations and typed failures as src/effect.ts
// (the TypeScript reference, "telos-js/reference/effect"), with the module as a
// service and programs as scoped resources.
//
//   import * as Telos from "telos-js/effect";
//
//   const answer = Effect.gen(function* () {
//     const program = yield* Telos.load(source);          // disposed with the scope
//     return yield* Telos.run(program, "flow", [], {
//       Approval: { Wait: (text) => Effect.succeed(true) },
//     });
//   }).pipe(Effect.scoped, Effect.provide(Telos.layerDefault));
//
// `layerDefault` uses the platform's default module (Node and Bun read it from
// disk; in a browser, after `initTelos` from "telos-js"); `layer(bytes)` takes
// the module explicitly and works everywhere.
//
// Telos effects are interpreted by the Rust runtime; only host requests become
// Effects here.

import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Layer from "effect/Layer";
import * as Schema from "effect/Schema";
import type * as Scope from "effect/Scope";
import {
  HostFunctionFailed,
  TelosHostError,
  attemptExec,
  attemptLoad,
  type TelosRuntimeError,
  type TelosSyntaxError,
} from "../failures.ts";
import type { Value } from "../values.ts";
import {
  TelosWasm as Instance,
  type Execution,
  type HostRequest,
  type Program,
  type Signature,
  type StartOptions,
  type Step,
} from "./runtime.ts";
import { defaultTelosModule } from "./shared.ts";

export {
  HostFunctionFailed,
  TelosRuntimeError,
  TelosSyntaxError,
  type TelosFailure,
} from "../failures.ts";
export { TelosHostError };
export type { HostRequest, Program, Signature, StartOptions, Value };

/** One instance of the Telos Wasm module. */
export class TelosWasm extends Context.Service<TelosWasm, Instance>()("telos-js/wasm/TelosWasm") {}

/** Compile and instantiate the module from its bytes (or a compiled module). */
export const layer = (module: BufferSource | WebAssembly.Module): Layer.Layer<TelosWasm> =>
  Layer.effect(
    TelosWasm,
    Effect.promise(() => Instance.instantiate(module)),
  );

/** There is no default module here (a browser before `initTelos`), or it would not load. */
export class TelosWasmUnavailable extends Schema.TaggedError<
  TelosWasmUnavailable,
  { readonly brand: unique symbol }
>()("TelosWasmUnavailable", { message: Schema.String, cause: Schema.Unknown }) {}

/**
 * A new instance of the platform's default module: on Node and Bun the module
 * file (see "telos-js/wasm/node"), in a browser the module given to `initTelos`.
 */
export const layerDefault: Layer.Layer<TelosWasm, TelosWasmUnavailable> = Layer.effect(
  TelosWasm,
  Effect.try({
    try: () => Instance.instantiateSync(defaultTelosModule()),
    catch: (cause) =>
      new TelosWasmUnavailable({
        message: cause instanceof Error ? cause.message : String(cause),
        cause,
      }),
  }),
);

/**
 * Parse, check and build a script. The program is freed when the scope closes.
 * Fails with `TelosSyntaxError` for a syntax error or a checker rejection (its
 * diagnostics are on the `TelosWasmError` the Promise API throws).
 */
export const load = (
  source: string,
): Effect.Effect<Program, TelosSyntaxError | TelosRuntimeError, TelosWasm | Scope.Scope> =>
  Effect.gen(function* () {
    const telos = yield* TelosWasm;
    return yield* Effect.acquireRelease(
      attemptLoad(() => telos.load(source)),
      (program) => Effect.sync(() => program.dispose()),
    );
  });

/** Describe an entry's contract. Fails if there is no such function. */
export const signature = (
  program: Program,
  name: string,
): Effect.Effect<Signature, TelosHostError> =>
  Effect.catchTag(
    attemptExec(() => program.signature(name)),
    "TelosRuntimeError",
    (e) => Effect.die(e),
  );

/** Call an entry with no host requirements. */
export const call = (
  program: Program,
  name: string,
  args: ReadonlyArray<unknown> = [],
): Effect.Effect<Value, TelosRuntimeError | TelosHostError> =>
  attemptExec(() => program.call(name, ...args));

/** Host handlers: `handlers[Effect][Op](...args)` returns an Effect with the answer. */
export type Handlers<E, R> = Readonly<
  Record<string, Readonly<Record<string, (...args: Array<Value>) => Effect.Effect<unknown, E, R>>>>
>;

/** Answers one host request. */
export type Answer<E, R> = (request: HostRequest) => Effect.Effect<unknown, E, R>;

/**
 * Execute the workflow `name(...args)` to its answer. Each operation that reaches
 * the host runs the matching handler; its failure fails the run and unwinds the
 * execution (cleanup runs once). Interrupting the run also unwinds it.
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
    { capabilities: Object.keys(handlers) },
    (req) => {
      const fn = handlers[req.effect]?.[req.op];
      if (fn === undefined) {
        const reason = `Host provides ${req.effect} but has no function for ${req.effect}.${req.op}`;
        return Effect.fail(new TelosHostError({ message: reason, reason }));
      }
      return fn(...req.args);
    },
  );

const startOptions = (options: StartOptions | ReadonlyArray<string>): StartOptions =>
  isCapabilityList(options) ? { capabilities: options } : options;

const isCapabilityList = (
  options: StartOptions | ReadonlyArray<string>,
): options is ReadonlyArray<string> => Array.isArray(options);

/**
 * Lower-level driver: start with `options` (capabilities, limits; a bare list of
 * capabilities as the reference's `runWith` takes is accepted too) and answer every
 * host request with one function. The execution is a scoped resource: whatever
 * ends the run (a handler failure, an interruption), a still suspended execution is
 * cancelled and its cleanup run, the requests its releases make answered by the
 * same function; if one of those fails, the rest of the cleanup is abandoned
 * (§10.4). The cleanup runs uninterruptibly, as any release does.
 */
export const runWith = <E, R>(
  program: Program,
  name: string,
  args: ReadonlyArray<unknown>,
  options: StartOptions | ReadonlyArray<string>,
  answer: Answer<E, R>,
): Effect.Effect<Value, TelosRuntimeError | TelosHostError | E, R> =>
  Effect.acquireUseRelease(
    attemptExec(() => program.open(name, args, startOptions(options))),
    (execution: Execution) =>
      Effect.gen(function* () {
        let step = yield* attemptExec(() => execution.run());
        while (step.status === "suspended") {
          const value = yield* answer(step.request);
          const token = step.token;
          step = yield* attemptExec(() => {
            execution.complete(token, value);
            return execution.run();
          });
        }
        if (step.status === "cancelled") {
          const reason = "The run was cancelled";
          return yield* new TelosHostError({ message: reason, reason });
        }
        return step.value;
      }),
    (execution) => cleanUp(execution, answer),
  );

/** Cancel a still suspended `execution`, answer its cleanup's requests, free it. */
const cleanUp = <E, R>(execution: Execution, answer: Answer<E, R>): Effect.Effect<void, never, R> =>
  Effect.gen(function* () {
    const pending = execution.pending();
    if (pending === null) return;
    let step: Exclude<Step, { status: "paused" }> = yield* attemptExec(() =>
      execution.cancel(pending.token),
    );
    while (step.status === "suspended") {
      const value = yield* answer(step.request);
      const token = step.token;
      step = yield* attemptExec(() => {
        execution.complete(token, value);
        return execution.run();
      });
    }
  }).pipe(Effect.ignore, Effect.ensuring(Effect.sync(() => execution.dispose())));

/** Answer requests with plain JS functions (sync or async), as `Program#run` does. */
export const answerWithFunctions =
  (
    handlers: Readonly<Record<string, Readonly<Record<string, unknown>>>>,
  ): Answer<TelosHostError | HostFunctionFailed, never> =>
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
