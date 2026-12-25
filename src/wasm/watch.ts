// Where development tools look on (src/devtools, docs/devtools.md). They put a watcher in
// place, and every program of the process then tells it what it loads and runs. Without one
// a load or a run pays one look at a global.

import type { Value } from "../values.ts";
import type { Limits, TogetherAnswer } from "./runtime.ts";
import type { Tracer } from "./trace.ts";

/** The sources a program was loaded from, with what each import led to. */
export interface LoadedModules {
  /** The id of the entry. */
  readonly entry: string;
  /** Who imports, what the import says, and the id it means. */
  readonly imports: ReadonlyArray<readonly [importer: string, specifier: string, id: string]>;
  readonly sources: ReadonlyArray<{
    readonly id: string;
    /** What diagnostics call it. */
    readonly origin: string;
    readonly text: string;
  }>;
}

/** A run about to start. */
export interface OpeningRun {
  readonly program: object;
  readonly entry: string;
  readonly args: ReadonlyArray<unknown>;
  readonly capabilities: ReadonlyArray<string>;
  readonly limits?: Limits;
}

/** What a run tells, after the engine took each of these. */
export interface WatchedRun {
  /** Traces the run in place of the app's own tracer, which it tells too. */
  readonly tracer: Tracer;
  /** The host answered these requests together; `op` is `Effect.Op`. */
  answered(answers: ReadonlyArray<TogetherAnswer & { readonly op: string }>): void;
  cancelled(token: string, failed: boolean): void;
  returned(value: Value): void;
  failed(error: unknown): void;
}

export interface RunWatcher {
  loaded(program: object, modules: LoadedModules): void;
  open(run: OpeningRun, tracer: Tracer | undefined): WatchedRun;
}

// Not a variable of this module: an app may be bundled with its own copy of it.
const KEY = Symbol.for("telos.watcher");

export const watcher = (): RunWatcher | undefined => Reflect.get(globalThis, KEY);

/** Put `next` in place, or nothing; the one that was there. */
export function watchRuns(next: RunWatcher | undefined): RunWatcher | undefined {
  const last = watcher();
  Reflect.set(globalThis, KEY, next);
  return last;
}
