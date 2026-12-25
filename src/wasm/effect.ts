// Effect API over the Telos runtime in Wasm ("telos-js/effect", also
// "telos-js/wasm/effect"): typed failures (src/failures.ts), the module as a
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
// Telos effects are interpreted by the Telos runtime; only host requests become
// Effects here.

import * as Context from "effect/Context";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as FiberMap from "effect/FiberMap";
import * as FiberSet from "effect/FiberSet";
import * as Layer from "effect/Layer";
import * as Queue from "effect/Queue";
import * as References from "effect/References";
import * as Schema from "effect/Schema";
import * as Semaphore from "effect/Semaphore";
import * as Scope from "effect/Scope";
import * as Tracer from "effect/Tracer";
import {
  HostFunctionFailed,
  TelosHostError,
  attemptExec,
  attemptLoad,
  type TelosRuntimeError,
  type TelosSyntaxError,
} from "../failures.ts";
import { TelosError } from "../errors.ts";
import type { Value } from "../values.ts";
import {
  TelosWasm as Instance,
  type Execution,
  type HostRequest,
  type Program,
  type Signature,
  type StartOptions,
  type Step,
  formatValue,
  handlerOf,
} from "./runtime.ts";
import {
  answerFor,
  type LoadAnswer,
  type ModuleAnswer,
  type ModuleGraph,
  type ModuleGraphOptions,
  type ModuleLoadRequest,
  type ModuleRequest,
  type ModuleResolveRequest,
  type ResolveAnswer,
  type SyncModuleLoader,
} from "./modules.ts";
import { HostContract } from "./contract.ts";
import type { TraceOptions, TracedEnd, TracedSpan, Tracer as TelosTracer } from "./trace.ts";
import { defaultTelosModule } from "./shared.ts";

export {
  HostFunctionFailed,
  TelosRuntimeError,
  TelosSyntaxError,
  type TelosFailure,
} from "../failures.ts";
export { TelosHostError };
export type { HostRequest, Program, Signature, StartOptions, Value };
export {
  ContractEffect,
  ContractEntry,
  ContractErrorDecl,
  ContractField,
  ContractOrigin,
  ContractType,
  ContractTypeDecl,
  HostContract,
} from "./contract.ts";
export { memoryModules, moduleDenied, moduleFailed } from "./modules.ts";
export type {
  LoadAnswer,
  LoadedModule,
  ModuleLoadRequest,
  ModuleRefusal,
  ModuleRequest,
  ModuleResolveRequest,
  ResolveAnswer,
} from "./modules.ts";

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

/**
 * Load a trusted checked artifact (`telos compile`, docs/artifacts.md) with no
 * parser or checker; it works in the full and the runtime-only module
 * (`layer(runtimeOnlyBytes)`). The program is freed when the scope closes. Fails
 * with `TelosRuntimeError` (code `artifact`) for bytes that are not an artifact,
 * another format version, damaged or over a decoding limit, and with
 * `TelosHostError` for a module built before `load_artifact`.
 */
export const loadArtifact = (
  artifact: Uint8Array,
): Effect.Effect<Program, TelosRuntimeError | TelosHostError, TelosWasm | Scope.Scope> =>
  Effect.gen(function* () {
    const telos = yield* TelosWasm;
    return yield* Effect.acquireRelease(
      attemptExec(() => telos.loadArtifact(artifact)),
      (program) => Effect.sync(() => program.dispose()),
    );
  });

/**
 * A module loader whose answers are Effects (spec §11.5): `resolve` maps a
 * specifier written in an importer (`null` for the entry) to a canonical module id,
 * `load` gives an id's source and origin. Either may refuse with `moduleFailed` or
 * `moduleDenied` (from "telos-js/wasm"); a failure of the Effect fails the load.
 */
export interface ModuleLoader<E = never, R = never> {
  readonly resolve: (request: ModuleResolveRequest) => Effect.Effect<ResolveAnswer, E, R>;
  readonly load: (request: ModuleLoadRequest) => Effect.Effect<LoadAnswer, E, R>;
}

/** A synchronous loader (`memoryModules`, a bundle) as an Effect loader. */
export const syncLoader = (loader: SyncModuleLoader): ModuleLoader =>
  Object.freeze({
    resolve: (request: ModuleResolveRequest) => Effect.sync(() => loader.resolve(request)),
    load: (request: ModuleLoadRequest) => Effect.sync(() => loader.load(request)),
  });

export interface LoadModulesOptions extends ModuleGraphOptions {
  /** The most loader Effects running at once (default: no limit). */
  readonly concurrency?: number;
}

/**
 * Load the program whose entry module is `entry`, asking `loader` to resolve and
 * read each module; the program is freed when the scope closes. Each request runs
 * in its own fiber as soon as it is issued; answers that settle together are
 * delivered in one batch. Fails with `TelosSyntaxError` when the graph does not
 * load or link (an unresolved, denied or unreadable module, an import cycle, a
 * syntax or check error in any module: the `TelosWasmError` the Promise API throws
 * carries the diagnostics and their modules' origins), or with the loader's error;
 * then, or when interrupted, the loader's other fibers are interrupted and the
 * graph is freed.
 */
export const loadModules = <E = never, R = never>(
  entry: string,
  loader: ModuleLoader<E, R>,
  options: LoadModulesOptions = {},
): Effect.Effect<Program, TelosSyntaxError | TelosRuntimeError | E, TelosWasm | Scope.Scope | R> =>
  Effect.gen(function* () {
    const telos = yield* TelosWasm;
    const graph = yield* Effect.acquireRelease(
      attemptLoad(() => telos.beginModules(entry, options)),
      (g) => Effect.sync(() => g.dispose()),
    );
    yield* driveModules(graph, loader, options.concurrency);
    return yield* Effect.acquireRelease(
      attemptLoad(() => graph.link()),
      (program) => Effect.sync(() => program.dispose()),
    );
  });

/** Answer `graph`'s requests with `loader` until none is pending. */
const driveModules = <E, R>(
  graph: ModuleGraph,
  loader: ModuleLoader<E, R>,
  concurrency: number | undefined,
): Effect.Effect<void, TelosSyntaxError | TelosRuntimeError | E, R> =>
  Effect.scoped(
    Effect.gen(function* () {
      const fibers = yield* FiberSet.make<void, never>();
      const settled = yield* Queue.unbounded<Exit.Exit<ModuleAnswer, E>>();
      const permits =
        concurrency === undefined ? undefined : yield* Semaphore.make(Math.max(1, concurrency));
      const started = new Set<number>();
      const ask = (request: ModuleRequest): Effect.Effect<ModuleAnswer, E, R> => {
        const answer: Effect.Effect<unknown, E, R> =
          request.kind === "resolve" ? loader.resolve(request) : loader.load(request);
        const asked = Effect.flatMap(answer, (a) => Effect.sync(() => answerFor(request, a)));
        return permits === undefined ? asked : permits.withPermit(asked);
      };
      while (graph.pending.length > 0) {
        for (const request of graph.pending) {
          if (started.has(request.ticket)) continue;
          started.add(request.ticket);
          yield* FiberSet.run(
            fibers,
            Effect.exit(ask(request)).pipe(Effect.flatMap((exit) => Queue.offer(settled, exit))),
          );
        }
        const next = yield* Queue.take(settled);
        const batch = [next, ...(yield* Queue.clear(settled))];
        const answers: Array<ModuleAnswer> = [];
        for (const exit of batch) {
          if (Exit.isFailure(exit)) return yield* Effect.failCause(exit.cause);
          answers.push(exit.value);
        }
        yield* attemptLoad(() => graph.answer(answers));
      }
    }),
  );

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

/** A host contract document did not decode: another format version, or not a contract. */
export class HostContractInvalid extends Schema.TaggedError<
  HostContractInvalid,
  { readonly brand: unique symbol }
>()("HostContractInvalid", { message: Schema.String, cause: Schema.Unknown }) {}

const decodeContract = Schema.decodeUnknownEffect(HostContract);

/**
 * Validate a host contract document (`telos inspect` output, parsed) against format
 * `telos.host-contract` version 1. Unknown fields are dropped.
 */
export const decodeHostContract = (
  document: unknown,
): Effect.Effect<HostContract, HostContractInvalid> =>
  Effect.mapError(
    decodeContract(document),
    (cause) => new HostContractInvalid({ message: cause.message, cause }),
  );

/**
 * The program's host contract (docs/host-contract.md): every function of the entry
 * module, or the named `entries`, decoded with `HostContract`. Fails with
 * `TelosHostError` for a name that is not a function of the entry module, for a
 * disposed program (after its scope closed) and for a module built before the
 * `contract` operation; with `HostContractInvalid` when the module's document is
 * not version 1.
 */
export const contract = (
  program: Program,
  entries?: ReadonlyArray<string>,
): Effect.Effect<HostContract, TelosHostError | HostContractInvalid> =>
  attemptExec(() => program.contract(entries)).pipe(
    Effect.catchTag("TelosRuntimeError", (e) => Effect.die(e)),
    Effect.flatMap(decodeHostContract),
  );

/**
 * What the spans of a run hold beside names, handlers, tasks and outcomes: nothing by
 * default. `values: true` adds arguments and answers, `skip` leaves effects out.
 *
 *   Effect.provideService(program, Telos.Tracing, { skip: ["Counter"] })
 *
 * There is nothing to turn on: a run is traced when the app has a tracer (docs/tracing.md).
 */
export const Tracing = Context.Reference<TraceOptions>("telos-js/effect/Tracing", {
  defaultValue: () => ({}),
});

/** An operation or a task of a Telos program that did not end well, as its span's exit. */
export class TelosSpanFailed extends Schema.TaggedError<
  TelosSpanFailed,
  { readonly brand: unique symbol }
>()("TelosSpanFailed", { message: Schema.String }) {}

const attributesOf = (span: TracedSpan): Record<string, unknown> => ({
  "telos.task": span.task,
  ...(span.kind === "operation" ? { "telos.handler": span.by } : {}),
  ...(span.kind === "operation" && span.args !== undefined
    ? { "telos.args": span.args.map(formatValue) }
    : {}),
});

const exitOf = ({ outcome, error }: TracedEnd): Exit.Exit<void, TelosSpanFailed> => {
  switch (outcome) {
    case "ok":
    case "abandoned":
      return Exit.void;
    case "cancelled":
      return Exit.interrupt();
    case "error":
      return Exit.fail(new TelosSpanFailed({ message: error ?? "an error" }));
    case "defect":
      return Exit.die(new TelosSpanFailed({ message: error ?? "a defect" }));
  }
};

/** Run `self` with `span` as the parent of the spans it makes. */
const under =
  (span: Tracer.Span) =>
  <A, E, R>(self: Effect.Effect<A, E, R>): Effect.Effect<A, E, R> =>
    Effect.updateContext(self, (context: Context.Context<R>): Context.Context<R> =>
      Context.add(context, Tracer.ParentSpan, span),
    );

interface Placed {
  readonly id: number;
  readonly span: Tracer.Span;
}

/** The spans of one run, made by the app's own tracer under the run's span. */
interface RunSpans {
  readonly tracer: TelosTracer<Placed>;
  /** The open spans of the operations the host answers, by id. */
  readonly asked: ReadonlyMap<number, Tracer.Span>;
}

/**
 * The spans to make under `root`, or none when nobody would see them: the app has no
 * tracer, it turned tracing off, or it does not sample this trace.
 */
const spansUnder = (root: Tracer.Span): Effect.Effect<RunSpans | undefined> =>
  Effect.gen(function* () {
    if ((yield* Tracer.Tracer) === Tracer.nativeTracer || !root.sampled) return undefined;
    const options = yield* Tracing;
    const timed = yield* References.TracerTimingEnabled;
    const runSync = Effect.runSyncWith(yield* Effect.context());
    const now = Effect.clockWith((clock) => Effect.sync(() => clock.currentTimeNanosUnsafe()));
    const asked = new Map<number, Tracer.Span>();
    const tracer: TelosTracer<Placed> = {
      ...options,
      start(traced, parent) {
        if (parent === undefined) return { id: traced.id, span: root };
        const span = runSync(
          Effect.makeSpan(traced.name, {
            parent: parent.span,
            attributes: attributesOf(traced),
          }),
        );
        if (traced.kind === "operation" && traced.by === "host") asked.set(traced.id, span);
        return { id: traced.id, span };
      },
      end({ id, span }, end) {
        // The run's own span ends with the Effect that runs it.
        if (span === root) return;
        asked.delete(id);
        if (end.outcome === "abandoned") span.attribute("telos.outcome", end.outcome);
        if (end.value !== undefined) span.attribute("telos.answer", formatValue(end.value));
        span.end(timed ? runSync(now) : 0n, exitOf(end));
      },
    };
    return { tracer, asked };
  });

/** Run `use` in a span named for the entry, with the spans to make in it. */
const traced = <A, E, R>(
  entry: string,
  use: (spans: RunSpans | undefined) => Effect.Effect<A, E, R>,
): Effect.Effect<A, E, R> =>
  Effect.useSpan(entry, { attributes: { "telos.entry": entry } }, (root) =>
    Effect.flatMap(spansUnder(root), use).pipe(under(root)),
  );

/** Call an entry with no host requirements. */
export const call = (
  program: Program,
  name: string,
  args: ReadonlyArray<unknown> = [],
): Effect.Effect<Value, TelosRuntimeError | TelosHostError> =>
  traced(name, (spans) =>
    attemptExec(() => {
      if (spans === undefined || program.signature(name).requirements.length > 0) {
        return program.call(name, ...args);
      }
      const execution = program.open(name, args, { tracer: spans.tracer });
      const step = execution.run();
      if (step.status === "done") return step.value;
      execution.dispose();
      throw new TelosError("host", `${name} did not run to its end`);
    }),
  );

/** Host handlers: `handlers[Effect][Op](...args)` returns an Effect with the answer. */
export type Handlers<E, R> = Readonly<
  Record<string, Readonly<Record<string, (...args: Array<Value>) => Effect.Effect<unknown, E, R>>>>
>;

/** Answers one host request. */
export type Answer<E, R> = (request: HostRequest) => Effect.Effect<unknown, E, R>;

/**
 * Execute the workflow `name(...args)` to its answer. Each operation that reaches
 * the host runs the matching handler; its failure fails the run and unwinds the
 * execution (cleanup runs once, also for an acquire that began: it is finished first). Interrupting the run also unwinds it. Once the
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
      const table = handlers[req.effect];
      const fn = handlerOf(table, req.op);
      if (fn === undefined) {
        const reason = `Host provides ${req.effect} but has no function for ${req.effect}.${req.op}`;
        return Effect.fail(new TelosHostError({ message: reason, reason }));
      }
      return fn.apply(table, [...req.args]);
    },
  );

const startOptions = (options: StartOptions | ReadonlyArray<string>): StartOptions =>
  isCapabilityList(options) ? { capabilities: options } : options;

const isCapabilityList = (
  options: StartOptions | ReadonlyArray<string>,
): options is ReadonlyArray<string> => Array.isArray(options);

/**
 * Lower-level driver: start with `options` (capabilities, limits; a bare list of
 * capabilities is accepted too) and answer every
 * host request with one function. Every outstanding request is answered in its
 * own fiber as soon as it is issued; answers that complete together are delivered
 * in one scheduler check (`completeTogether`, §9.5.2), and a request the runtime
 * withdraws (its task was cancelled, another alternative of its `Wait` won) has
 * its fiber interrupted and its late answer dropped. The execution is a scoped
 * resource: whatever ends the run (a handler failure, an interruption), a still
 * suspended execution is cancelled and its cleanup run, the requests its releases
 * make answered by the same function; if one of those fails, the rest of the
 * cleanup is abandoned (§10.4). An acquire that began is finished, with the fibers
 * that answer it, and then released (§9.7). The cleanup runs uninterruptibly, as any
 * release does.
 */
export const runWith = <E, R>(
  program: Program,
  name: string,
  args: ReadonlyArray<unknown>,
  options: StartOptions | ReadonlyArray<string>,
  answer: Answer<E, R>,
): Effect.Effect<Value, TelosRuntimeError | TelosHostError | E, R> =>
  traced(name, (spans) =>
    Effect.acquireUseRelease(
      Effect.gen(function* () {
        const execution = yield* attemptExec(() =>
          program.open(name, args, {
            ...startOptions(options),
            ...(spans === undefined ? {} : { tracer: spans.tracer }),
          }),
        );
        return { execution, answering: yield* makeAnswering<E>() };
      }),
      ({ execution, answering }) =>
        Effect.gen(function* () {
          const step = yield* drive(execution, answer, spans, answering);
          if (step.status === "cancelled") {
            const reason = "The run was cancelled";
            return yield* new TelosHostError({ message: reason, reason });
          }
          return step.value;
        }),
      ({ execution, answering }) => cleanUp(execution, answer, spans, answering),
    ),
  );

interface Answered<E> {
  readonly token: string;
  readonly exit: Exit.Exit<unknown, E>;
}

/** The requests whose answers are being made. Their fibers can outlive a cancellation of the run. */
interface Answering<E> {
  readonly scope: Scope.Closeable;
  readonly fibers: FiberMap.FiberMap<string>;
  readonly settled: Queue.Queue<Answered<E>>;
  readonly inFlight: Set<string>;
  /** Requests that won't have an answer. */
  readonly failed: Array<string>;
}

const makeAnswering = <E>(): Effect.Effect<Answering<E>> =>
  Effect.gen(function* () {
    const scope = yield* Scope.make();
    const fibers = yield* FiberMap.make<string>().pipe(Scope.provide(scope));
    const settled = yield* Queue.unbounded<Answered<E>>();
    return { scope, fibers, settled, inFlight: new Set<string>(), failed: [] };
  });

/**
 * Answer outstanding requests until the run is no longer suspended. Each request
 * gets a fiber, keyed by its token; the loop interrupts the fibers of requests that
 * are gone, forks the new ones, delivers what has settled (all of it together) and
 * steps. The first handler failure fails the drive; the other fibers go on.
 */
const drive = <E, R>(
  execution: Execution,
  answer: Answer<E, R>,
  spans: RunSpans | undefined,
  { fibers, settled, inFlight, failed }: Answering<E>,
): Effect.Effect<
  Exclude<Step, { status: "paused" | "suspended" }>,
  TelosRuntimeError | TelosHostError | E,
  R
> =>
  Effect.gen(function* () {
    for (;;) {
      const step = yield* attemptExec(() => execution.run());
      if (step.status !== "suspended") return step;
      const outstanding = yield* attemptExec(() => execution.outstanding());
      const open = new Set(outstanding.map((o) => o.token));
      for (const token of inFlight) {
        if (open.has(token)) continue;
        inFlight.delete(token);
        yield* FiberMap.remove(fibers, token);
      }
      for (const { token, request, span: id } of outstanding) {
        if (inFlight.has(token)) continue;
        inFlight.add(token);
        const span = id === undefined ? undefined : spans?.asked.get(id);
        const answered = answer(request);
        yield* FiberMap.run(
          fibers,
          token,
          Effect.exit(span === undefined ? answered : under(span)(answered)).pipe(
            Effect.flatMap((exit) => Queue.offer(settled, { token, exit })),
          ),
        );
      }
      const next = yield* Queue.take(settled);
      const rest = yield* Queue.clear(settled);
      const batch = [next, ...rest].filter((a) => inFlight.has(a.token));
      const failures = batch.filter((a) => Exit.isFailure(a.exit));
      const [first] = failures;
      if (first !== undefined && Exit.isFailure(first.exit)) {
        // The answers wait: the run may need them after its cancellation.
        for (const a of batch) {
          if (Exit.isSuccess(a.exit)) yield* Queue.offer(settled, a);
          else {
            inFlight.delete(a.token);
            failed.push(a.token);
          }
        }
        return yield* Effect.failCause(first.exit.cause);
      }
      const answers = batch.flatMap((a) =>
        Exit.isSuccess(a.exit) ? [{ token: a.token, answer: a.exit.value }] : [],
      );
      for (const a of answers) inFlight.delete(a.token);
      yield* attemptExec(() => execution.deliver(answers, failed));
    }
  });

/**
 * Cancel a still suspended `execution`, answer the requests it still makes, free it.
 * A second failure gives up on the cleanup, unless it only ends an acquire.
 */
const cleanUp = <E, R>(
  execution: Execution,
  answer: Answer<E, R>,
  spans: RunSpans | undefined,
  answering: Answering<E>,
): Effect.Effect<void, never, R> =>
  Effect.gen(function* () {
    let again = false;
    while (yield* attemptExec(() => execution.cancelAfter(answering.failed, again))) {
      again = true;
      const exit = yield* Effect.exit(drive(execution, answer, spans, answering));
      if (Exit.isSuccess(exit)) return;
    }
  }).pipe(
    Effect.ignore,
    Effect.ensuring(Scope.close(answering.scope, Exit.void)),
    Effect.ensuring(Effect.sync(() => execution.dispose())),
  );

/** Answer requests with plain JS functions (sync or async), as `Program#run` does. */
export const answerWithFunctions =
  (
    handlers: Readonly<Record<string, Readonly<Record<string, unknown>>>>,
  ): Answer<TelosHostError | HostFunctionFailed, never> =>
  ({ effect, op, args }) => {
    const table = handlers[effect];
    const fn = handlerOf(table, op);
    if (typeof fn !== "function") {
      const reason = `Host provides ${effect} but has no function for ${effect}.${op}`;
      return Effect.fail(new TelosHostError({ message: reason, reason }));
    }
    return Effect.tryPromise({
      try: async (): Promise<unknown> => {
        const result: unknown = await Reflect.apply(fn, table, args);
        return result;
      },
      catch: (thrown) => new HostFunctionFailed({ thrown }),
    });
  };
