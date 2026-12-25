// Host-defined module loading (spec §11.5, docs/module-loading.md) for JS hosts.
//
// The module asks and the host answers: `resolve` maps a specifier written in an
// importer (`null` for the entry) to the host's canonical module id, and `load`
// gives the source of an id with the origin diagnostics name. Two specifiers the host
// maps to one id are one module. Nothing here reads files or fetches URLs: a browser
// host that wants the network calls `fetch` in its own loader.
//
//   const program = telos.loadModulesSync("main", memoryModules({ main, "util/strings": strings }));
//   const program = await telos.loadModules("main", {
//     resolve: ({ importer, specifier }) => specifier,
//     load: async ({ module }, { signal }) => {
//       const url = new URL(`${module}.telos`, base);
//       const response = await fetch(url, { signal });
//       return response.ok
//         ? { origin: url.href, text: await response.text() }
//         : moduleFailed(`HTTP ${response.status}`);
//     },
//   }, { signal });
//
// This module is Effect-free; src/wasm/effect.ts drives the same graph with Effects.

import { TelosError } from "../errors.ts";
import type { CheckReport, Diagnostic, Program, TelosWasm } from "./runtime.ts";
import { watcher, type LoadedModules } from "./watch.ts";

/** Where an import is written: the span in its importer's own source. */
export interface ImportSite {
  /** Byte offsets into the importer's UTF-8 source. */
  readonly start: number;
  readonly end: number;
  /** 1-based line and UTF-16 column. */
  readonly line: number;
  readonly col: number;
}

/** Map `specifier`, written in `importer` (`null` for the entry), to a module id. */
export interface ModuleResolveRequest {
  readonly kind: "resolve";
  /** The request's ticket; the answer carries it back. */
  readonly ticket: number;
  /** The importing module's canonical id; `null` for the entry. */
  readonly importer: string | null;
  /**
   * What the import names, as written but without quotes: `counters/local`, a URL, any
   * text. Only the loader gives it a meaning.
   */
  readonly specifier: string;
  readonly at?: ImportSite;
}

/** Read the source of the module `module` (a canonical id the host gave). */
export interface ModuleLoadRequest {
  readonly kind: "load";
  readonly ticket: number;
  readonly module: string;
}

export type ModuleRequest = ModuleResolveRequest | ModuleLoadRequest;

/** A module's source and where it came from (a path or URL; diagnostics name it). */
export interface LoadedModule {
  readonly origin: string;
  readonly text: string;
}

/**
 * The host does not answer with a module: `failed` (not found, unreadable: reported
 * as `unresolved-module` or `module-load-failed`) or `denied` (policy: the host will
 * not let this program import it; reported as `module-denied`). Either way the
 * diagnostic is at the import that needed the module and quotes `reason`.
 */
export interface ModuleRefusal {
  readonly refused: "failed" | "denied";
  readonly reason: string;
}

/** The module does not exist or cannot be read. */
export const moduleFailed = (reason: string): ModuleRefusal =>
  Object.freeze({ refused: "failed", reason });

/** The host will not let the program import the module. */
export const moduleDenied = (reason: string): ModuleRefusal =>
  Object.freeze({ refused: "denied", reason });

/** A canonical module id, or a refusal. */
export type ResolveAnswer = string | ModuleRefusal;
export type LoadAnswer = LoadedModule | ModuleRefusal;

/** A loader that answers at once: from memory, a bundle, a synchronous file read. */
export interface SyncModuleLoader {
  resolve(request: ModuleResolveRequest): ResolveAnswer;
  load(request: ModuleLoadRequest): LoadAnswer;
}

/** What an asynchronous loader is given besides the request. */
export interface LoaderContext {
  /** Aborted when the load is cancelled or fails; pass it on to `fetch`. */
  readonly signal: AbortSignal;
}

/** A loader that may answer later. Requests run concurrently. */
export interface ModuleLoader {
  resolve(
    request: ModuleResolveRequest,
    context: LoaderContext,
  ): ResolveAnswer | PromiseLike<ResolveAnswer>;
  load(request: ModuleLoadRequest, context: LoaderContext): LoadAnswer | PromiseLike<LoadAnswer>;
}

export interface ModuleGraphOptions {
  /** The most distinct modules the graph may hold (default 4096). */
  readonly maxModules?: number;
}

export interface LoadModulesOptions extends ModuleGraphOptions {
  /** Cancels the load: in-flight loader calls see it aborted and the graph is freed. */
  readonly signal?: AbortSignal;
  /** The most loader calls in flight at once (default: no limit). */
  readonly concurrency?: number;
}

/** One answer as the protocol carries it (`graph_answer`). */
export type ModuleAnswer =
  | { readonly ticket: number; readonly module: string }
  | { readonly ticket: number; readonly origin: string; readonly text: string }
  | { readonly ticket: number; readonly failed: string }
  | { readonly ticket: number; readonly denied: string };

const isRefusal = (answer: unknown): answer is ModuleRefusal =>
  typeof answer === "object" &&
  answer !== null &&
  "refused" in answer &&
  (answer.refused === "failed" || answer.refused === "denied") &&
  "reason" in answer &&
  typeof answer.reason === "string";

const isLoaded = (answer: unknown): answer is LoadedModule =>
  typeof answer === "object" &&
  answer !== null &&
  "origin" in answer &&
  typeof answer.origin === "string" &&
  "text" in answer &&
  typeof answer.text === "string";

const describe = (request: ModuleRequest): string =>
  request.kind === "resolve"
    ? `resolve ${JSON.stringify(request.specifier)}${request.importer === null ? "" : ` in ${request.importer}`}`
    : `load ${request.module}`;

/**
 * The protocol answer for a loader's `answer` to `request`. Throws a host
 * `TelosError` for an answer of the wrong shape (a bug in the loader).
 */
export function answerFor(request: ModuleRequest, answer: unknown): ModuleAnswer {
  const { ticket } = request;
  if (isRefusal(answer)) {
    return answer.refused === "denied"
      ? { ticket, denied: answer.reason }
      : { ticket, failed: answer.reason };
  }
  if (request.kind === "resolve" && typeof answer === "string" && answer !== "") {
    return { ticket, module: answer };
  }
  if (request.kind === "load" && isLoaded(answer)) {
    return { ticket, origin: answer.origin, text: answer.text };
  }
  const expected =
    request.kind === "resolve" ? "a module id (a non-empty string)" : "{ origin, text } (strings)";
  throw new TelosError(
    "host",
    `The module loader's answer to ${describe(request)} is not ${expected} or a refusal (moduleFailed, moduleDenied)`,
  );
}

const isThenable = (value: unknown): value is PromiseLike<unknown> =>
  typeof value === "object" &&
  value !== null &&
  "then" in value &&
  typeof value.then === "function";

/** What `graph_link` answers: the program's handle and its `load` fields. */
interface LinkedInfo {
  readonly program: number;
  readonly effects: ReadonlyArray<string>;
  readonly functions: ReadonlyArray<string>;
  readonly diagnostics: ReadonlyArray<Diagnostic>;
  readonly modules: ReadonlyArray<string>;
}

/**
 * A module graph being loaded in the instance: the low-level protocol for hosts
 * with their own scheduling (a bundler, a worker pool). Read `pending`, answer any
 * of them (in any order, in batches, across awaits), and `link` once nothing is
 * pending. `loadModules` and `loadModulesSync` drive one for you. Dispose a graph
 * you give up on; linking consumes it.
 */
export class ModuleGraph {
  readonly #telos: TelosWasm;
  #id: number | null;
  #pending: ReadonlyArray<ModuleRequest>;
  /** What was answered, for a watcher (watch.ts). */
  readonly #answered: Array<readonly [ModuleRequest, ModuleAnswer]> | undefined;

  /** @internal Use `TelosWasm#beginModules`. */
  constructor(telos: TelosWasm, id: number, pending: ReadonlyArray<ModuleRequest>) {
    this.#telos = telos;
    this.#id = id;
    this.#pending = freezeRequests(pending);
    this.#answered = watcher() === undefined ? undefined : [];
    telos.track(this, "graph_drop", "graph", id);
  }

  get #handle(): number {
    if (this.#id === null) {
      throw new TelosError("host", "This module graph was linked or disposed");
    }
    return this.#id;
  }

  /** The outstanding requests, oldest first. */
  get pending(): ReadonlyArray<ModuleRequest> {
    return this.#pending;
  }

  /** True once linked or disposed. */
  get closed(): boolean {
    return this.#id === null;
  }

  /**
   * Answer some of the outstanding requests, all or none: each answer must name a
   * distinct outstanding ticket and fit its kind (else a host `TelosWasmError`,
   * code `bad-module-answer`). Returns the requests now outstanding.
   */
  answer(answers: ReadonlyArray<ModuleAnswer>): ReadonlyArray<ModuleRequest> {
    const { pending } = this.#telos.request<{ pending: ReadonlyArray<ModuleRequest> }>(
      "graph_answer",
      { graph: this.#handle, answers },
    );
    for (const answer of this.#answered === undefined ? [] : answers) {
      const request = this.#pending.find((r) => r.ticket === answer.ticket);
      if (request !== undefined) this.#answered?.push([request, answer]);
    }
    this.#pending = freezeRequests(pending);
    return this.#pending;
  }

  /**
   * Link the graph and load the program, as `TelosWasm#load` does one source. The
   * graph is consumed. Throws `TelosWasmError`: failure "module" for graph errors
   * (`unresolved-module`, `module-denied`, `module-load-failed`, `import-cycle`,
   * a syntax or name error in a module), else as `load`. Each diagnostic names the
   * module it is in (`origin`) and is located within that module's source.
   */
  link(): Program {
    const graph = this.#consume();
    const linked = this.#telos.request<LinkedInfo>("graph_link", { graph });
    const program = this.#telos.adopt(linked.program, linked);
    if (this.#answered !== undefined) watcher()?.loaded(program, modulesOf(this.#answered));
    return program;
  }

  /**
   * Check the linked graph without loading it, as `TelosWasm#check` does one source. The graph is
   * consumed. An error that keeps it from linking is in the report, as `rejected`.
   */
  check(): CheckReport {
    return this.#telos.request("check", { graph: this.#consume() });
  }

  /** The handle, for its last use. */
  #consume(): number {
    const graph = this.#handle;
    this.#telos.untrack(this);
    this.#id = null;
    this.#pending = Object.freeze([]);
    return graph;
  }

  /** Free the graph; `true` if it was still open. */
  dispose(): boolean {
    if (this.#id === null) return false;
    const graph = this.#consume();
    if (!this.#telos.trapped) this.#telos.request("graph_drop", { graph });
    return true;
  }

  [Symbol.dispose](): void {
    this.dispose();
  }
}

/** The modules of a graph, from what its host answered. */
function modulesOf(answered: ReadonlyArray<readonly [ModuleRequest, ModuleAnswer]>): LoadedModules {
  let entry = "";
  const imports: Array<readonly [string, string, string]> = [];
  const sources: Array<LoadedModules["sources"][number]> = [];
  for (const [request, answer] of answered) {
    if (request.kind === "resolve" && "module" in answer) {
      if (request.importer === null) entry = answer.module;
      else imports.push([request.importer, request.specifier, answer.module]);
    } else if (request.kind === "load" && "text" in answer) {
      sources.push({ id: request.module, origin: answer.origin, text: answer.text });
    }
  }
  return { entry, imports, sources };
}

const freezeRequests = (requests: ReadonlyArray<ModuleRequest>): ReadonlyArray<ModuleRequest> =>
  Object.freeze(
    requests.map((r) =>
      Object.freeze(r.kind === "resolve" && r.at ? { ...r, at: Object.freeze(r.at) } : r),
    ),
  );

/** Drive `graph` with a synchronous loader, then `end` it. */
export function driveSync<A>(
  graph: ModuleGraph,
  loader: SyncModuleLoader,
  end: (graph: ModuleGraph) => A,
): A {
  try {
    let pending = graph.pending;
    while (pending.length > 0) {
      pending = graph.answer(
        pending.map((request) => {
          const answer: unknown =
            request.kind === "resolve" ? loader.resolve(request) : loader.load(request);
          if (isThenable(answer)) {
            throw new TelosError(
              "host",
              `The module loader answered ${describe(request)} with a promise; use loadModules for an asynchronous loader`,
            );
          }
          return answerFor(request, answer);
        }),
      );
    }
    return end(graph);
  } finally {
    graph.dispose();
  }
}

const abortError = (signal: AbortSignal): unknown =>
  signal.reason ?? new DOMException("The module load was aborted", "AbortError");

/**
 * Drive `graph` with a loader that may answer later, then link it. Every request is
 * asked as soon as it is issued (up to `concurrency` at once); answers that settle
 * together are delivered in one batch. A loader that throws or rejects fails the
 * load with that error; aborting `signal` fails it with the signal's reason. Either
 * way in-flight loader calls see their signal aborted and the graph is freed.
 */
export async function driveAsync(
  graph: ModuleGraph,
  loader: ModuleLoader,
  options: LoadModulesOptions = {},
): Promise<Program> {
  const outer = options.signal;
  const concurrency = Math.max(1, options.concurrency ?? Number.POSITIVE_INFINITY);
  const controller = new AbortController();
  const context: LoaderContext = { signal: controller.signal };
  const started = new Set<number>();
  const ready: Array<ModuleAnswer> = [];
  let inFlight = 0;
  let failure: { readonly error: unknown } | undefined;
  let wake: (() => void) | undefined;
  const notify = (): void => {
    const w = wake;
    wake = undefined;
    w?.();
  };
  const onAbort = (): void => {
    failure ??= { error: abortError(controller.signal) };
    notify();
  };
  if (outer !== undefined) {
    if (outer.aborted) {
      graph.dispose();
      throw abortError(outer);
    }
  }
  const forward = (): void => {
    if (outer !== undefined) controller.abort(abortError(outer));
  };
  outer?.addEventListener("abort", forward, { once: true });
  controller.signal.addEventListener("abort", onAbort, { once: true });
  const ask = (request: ModuleRequest): void => {
    started.add(request.ticket);
    inFlight += 1;
    void (async () => {
      try {
        const answer: unknown =
          request.kind === "resolve"
            ? await loader.resolve(request, context)
            : await loader.load(request, context);
        if (failure === undefined) ready.push(answerFor(request, answer));
      } catch (error) {
        failure ??= { error };
      } finally {
        inFlight -= 1;
        notify();
      }
    })();
  };
  try {
    for (;;) {
      if (failure !== undefined) throw failure.error;
      if (ready.length > 0) graph.answer(ready.splice(0));
      if (graph.pending.length === 0) break;
      for (const request of graph.pending) {
        if (inFlight >= concurrency) break;
        if (!started.has(request.ticket)) ask(request);
      }
      if (ready.length === 0 && failure === undefined) {
        await new Promise<void>((resolve) => {
          wake = resolve;
        });
      }
    }
    return graph.link();
  } catch (error) {
    if (!controller.signal.aborted) controller.abort(error);
    throw error;
  } finally {
    outer?.removeEventListener("abort", forward);
    graph.dispose();
  }
}

/**
 * A synchronous loader over modules in memory, keyed by logical path
 * (`counters/local`). A specifier is its own id, whoever imports it; a path that
 * is not there is `failed` ("not found"). `origin` names a module in diagnostics
 * (default `<path>.telos`).
 */
export function memoryModules(
  modules: Readonly<Record<string, string>>,
  options: { readonly origin?: (path: string) => string } = {},
): SyncModuleLoader {
  const table: ReadonlyMap<string, string> = new Map(Object.entries(modules));
  const origin = options.origin ?? ((path: string) => `${path}.telos`);
  return {
    resolve: ({ specifier }) => (table.has(specifier) ? specifier : moduleFailed("not found")),
    load: ({ module }) => {
      const text = table.get(module);
      return text === undefined ? moduleFailed("not found") : { origin: origin(module), text };
    },
  };
}
