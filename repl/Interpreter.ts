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
export type Step =
  | { readonly type: "submit"; readonly input: string }
  | { readonly type: "answer"; readonly text: string }
  | { readonly type: "choose"; readonly index: number }
  | { readonly type: "cancel" };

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

/** The slice of `Worker` this service uses, so tests can supply a fake. */
export interface WorkerLike {
  postMessage(message: ToWorker): void;
  addEventListener(type: "message", listener: (event: MessageEvent) => void): void;
  addEventListener(type: "error", listener: (event: ErrorEvent) => void): void;
  removeEventListener(type: "message", listener: (event: MessageEvent) => void): void;
  removeEventListener(type: "error", listener: (event: ErrorEvent) => void): void;
  terminate(): void;
}

export interface Interface {
  /** Run one step. Fails when it times out or the worker crashes; either way the worker is restarted. */
  readonly step: (step: Step, timeoutMs: number) => Effect.Effect<Reply, StepFailure>;
  /** Terminate the worker and start a fresh one with `defs` (default: the last known definitions). */
  readonly restart: (defs?: ReadonlyArray<Definition>) => Effect.Effect<void>;
}

export class Interpreter extends Context.Service<Interpreter, Interface>()("telos/Interpreter") {}

const decodeReply = Schema.decodeUnknownOption(FromWorkerSchema);

/** BOUNDARY: `spawn` creates the Worker; the real one loads worker.js next to the page. */
export const layer = (spawn: () => WorkerLike): Layer.Layer<Interpreter> =>
  Layer.effect(
    Interpreter,
    Effect.gen(function* () {
      let worker: WorkerLike | undefined;
      let defs: ReadonlyArray<Definition> = [];
      let nextId = 1;

      const start = (): WorkerLike => {
        const fresh = spawn();
        fresh.postMessage({ type: "restore", defs });
        worker = fresh;
        return fresh;
      };

      const restart = (keep?: ReadonlyArray<Definition>): Effect.Effect<void> =>
        Effect.sync(() => {
          worker?.terminate();
          if (keep !== undefined) defs = keep;
          start();
        });

      yield* Effect.addFinalizer(() => Effect.sync(() => worker?.terminate()));
      yield* Effect.sync(start);

      const step = Effect.fn("Interpreter.step")(function* (request: Step, timeoutMs: number) {
        const id = nextId++;
        const run = Effect.callback<Reply, WorkerCrashed>((resume) => {
          const target = worker ?? start();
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
          target.postMessage({ ...request, id });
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
