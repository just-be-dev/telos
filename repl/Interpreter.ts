// The interpreter worker as an Effect service. The page never touches the
// Worker directly: it asks this service for one step at a time. A step that
// outlives its timeout, a crashing worker and an interrupted step (Stop) all
// end with the worker terminated and a fresh one started with the session's
// definitions, so a runaway program can never freeze the page.
import { Context, Effect, Layer, Schema } from "effect";
import type { Definition } from "./engine.ts";
import type { ToWorker } from "./protocol.ts";
import { FromWorkerSchema, type Reply } from "./schema.ts";

/** One request to the worker, without the id this service assigns. */
export const Step = Schema.Union([
  Schema.Struct({ type: Schema.Literal("submit"), input: Schema.String }),
  Schema.Struct({ type: Schema.Literal("answer"), text: Schema.String }),
  Schema.Struct({ type: Schema.Literal("choose"), index: Schema.Finite }),
  Schema.Struct({ type: Schema.Literal("cancel") }),
]);
export type Step = typeof Step.Type;

export class StepTimedOut extends Schema.TaggedError<
  StepTimedOut,
  { readonly brand: unique symbol }
>()("Repl.StepTimedOut", {
  ms: Schema.Finite,
}) {}

export class WorkerCrashed extends Schema.TaggedError<
  WorkerCrashed,
  { readonly brand: unique symbol }
>()("Repl.WorkerCrashed", {
  message: Schema.String,
}) {}

export type StepFailure = StepTimedOut | WorkerCrashed;

export interface Interface {
  /** Run one step. Fails when it times out or the worker crashes; either way the worker is restarted. */
  readonly step: (step: Step, timeoutMs: number) => Effect.Effect<Reply, StepFailure>;
  /** Terminate the worker and start a fresh one with `defs` (default: the last known definitions). */
  readonly restart: (defs?: ReadonlyArray<Definition>) => Effect.Effect<void>;
}

export class Interpreter extends Context.Service<Interpreter, Interface>()("telos/Interpreter") {}

const decodeReply = Schema.decodeUnknownOption(FromWorkerSchema);

/** BOUNDARY: `spawn` creates the Worker; the real one loads worker.js next to the page. */
export const layer = (spawn: () => Worker): Layer.Layer<Interpreter> =>
  Layer.effect(
    Interpreter,
    Effect.gen(function* () {
      let defs: ReadonlyArray<Definition> = [];
      let nextId = 1;

      const start = (): Worker => {
        const fresh = spawn();
        fresh.postMessage({ type: "restore", defs } satisfies ToWorker);
        return fresh;
      };
      let worker = start();

      const restart = (keep?: ReadonlyArray<Definition>): Effect.Effect<void> =>
        Effect.sync(() => {
          worker.terminate();
          if (keep !== undefined) defs = keep;
          worker = start();
        });

      yield* Effect.addFinalizer(() => Effect.sync(() => worker.terminate()));

      const step = Effect.fn("Interpreter.step")(function* (request: Step, timeoutMs: number) {
        const id = nextId++;
        const run = Effect.callback<Reply, WorkerCrashed>((resume) => {
          const target = worker;
          const onMessage = (event: MessageEvent): void => {
            const reply = decodeReply(event.data);
            if (reply._tag === "None" || reply.value.id !== id) return;
            cleanup();
            resume(Effect.succeed(reply.value));
          };
          const onError = (event: ErrorEvent): void => {
            event.preventDefault();
            cleanup();
            resume(Effect.fail(new WorkerCrashed({ message: `Worker crashed: ${event.message}` })));
          };
          const cleanup = (): void => {
            target.removeEventListener("message", onMessage);
            target.removeEventListener("error", onError);
          };
          target.addEventListener("message", onMessage);
          target.addEventListener("error", onError);
          target.postMessage({ ...request, id } satisfies ToWorker);
          return Effect.sync(cleanup);
        });
        const reply = yield* run.pipe(
          Effect.timeoutOrElse({
            duration: timeoutMs,
            orElse: () => Effect.fail(new StepTimedOut({ ms: timeoutMs })),
          }),
          Effect.tapError(() => restart()),
        );
        defs = reply.defs;
        return reply;
      });

      return Interpreter.of({ step, restart });
    }),
  );

/** The real worker: worker.js beside the page, as an ES module. */
export const browserLayer: Layer.Layer<Interpreter> = layer(
  () => new Worker("worker.js", { type: "module" }),
);
