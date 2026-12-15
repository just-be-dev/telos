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
import * as Exit from "effect/Exit";
import * as FiberMap from "effect/FiberMap";
import * as Layer from "effect/Layer";
import * as Queue from "effect/Queue";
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
  withWithdrawn,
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
 * execution (cleanup runs once). Interrupting the run also unwinds it. Once the
 * run forks tasks (§9), each outstanding request's handler runs in its own fiber;
 * a request the runtime withdraws has its handler interrupted.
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
 * host request with one function. Every outstanding request is answered in its
 * own fiber as soon as it is issued; answers that complete together are delivered
 * in one scheduler check (`completeTogether`, §9.5.2), and a request the runtime
 * withdraws (its task was cancelled, another alternative of its `Wait` won) has
 * its fiber interrupted and its late answer dropped. The execution is a scoped
 * resource: whatever ends the run (a handler failure, an interruption), a still
 * suspended execution is cancelled and its cleanup run, the requests its releases
 * make answered by the same function; if one of those fails, the rest of the
 * cleanup is abandoned (§10.4). The cleanup runs uninterruptibly, as any release
 * does.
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
        const first = yield* attemptExec(() => execution.run());
        const step = yield* drive(execution, answer, first);
        if (step.status === "cancelled") {
          const reason = "The run was cancelled";
          return yield* new TelosHostError({ message: reason, reason });
        }
        return step.value;
      }),
    (execution) => cleanUp(execution, answer),
  );

interface Answered<E> {
  readonly token: string;
  readonly exit: Exit.Exit<unknown, E>;
}

/**
 * Answer outstanding requests until the run is no longer suspended. Each request
 * gets a fiber, keyed by its token; the loop delivers what has settled (all of it
 * together), steps, interrupts the fibers of withdrawn requests and forks the new
 * ones. The first handler failure fails the drive; its other fibers are
 * interrupted when its scope closes.
 */
const drive = <E, R>(
  execution: Execution,
  answer: Answer<E, R>,
  first: Exclude<Step, { status: "paused" }>,
): Effect.Effect<
  Exclude<Step, { status: "paused" | "suspended" }>,
  TelosRuntimeError | TelosHostError | E,
  R
> =>
  Effect.scoped(
    Effect.gen(function* () {
      const fibers = yield* FiberMap.make<string>();
      const settled = yield* Queue.unbounded<Answered<E>>();
      const inFlight = new Set<string>();
      let step = first;
      for (;;) {
        for (const { token } of step.withdrawn ?? []) {
          inFlight.delete(token);
          yield* FiberMap.remove(fibers, token);
        }
        if (step.status !== "suspended") return step;
        const outstanding = yield* attemptExec(() => execution.outstanding());
        for (const { token, request } of outstanding) {
          if (inFlight.has(token)) continue;
          inFlight.add(token);
          yield* FiberMap.run(
            fibers,
            token,
            Effect.exit(answer(request)).pipe(
              Effect.flatMap((exit) => Queue.offer(settled, { token, exit })),
            ),
          );
        }
        const next = yield* Queue.take(settled);
        const rest = yield* Queue.clear(settled);
        const batch = [next, ...rest].filter((a) => inFlight.has(a.token));
        const failed = batch.find((a) => Exit.isFailure(a.exit));
        if (failed !== undefined && Exit.isFailure(failed.exit)) {
          return yield* Effect.failCause(failed.exit.cause);
        }
        const answers = batch.flatMap((a) =>
          Exit.isSuccess(a.exit) ? [{ token: a.token, answer: a.exit.value }] : [],
        );
        for (const a of answers) inFlight.delete(a.token);
        step = yield* attemptExec(() => {
          const only = answers.length === 1 ? answers[0] : undefined;
          const withdrawn =
            only !== undefined
              ? execution.complete(only.token, only.answer)
              : answers.length > 1
                ? execution.completeTogether(answers).withdrawn
                : [];
          return withWithdrawn(withdrawn, execution.run());
        });
      }
    }),
  );

/** Cancel a still suspended `execution`, answer its cleanup's requests, free it. */
const cleanUp = <E, R>(execution: Execution, answer: Answer<E, R>): Effect.Effect<void, never, R> =>
  Effect.gen(function* () {
    const pending = execution.pending();
    if (pending === null) return;
    const first = yield* attemptExec(() => execution.cancel(pending.token));
    yield* drive(execution, answer, first);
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
