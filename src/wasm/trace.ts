// Tracing a run from the host (docs/tracing.md). The runtime tells the adapter when
// each operation and each forked task starts and ends, whether the host or a handler
// in the program answers it, and a `Tracer` turns that into the spans of the
// host's own tracing library. A program needs no change to be traced.
//
//   program.traceWith({
//     start: (span, parent) => tracer.startSpan(span.name, {}, contextOf(parent)),
//     end: (span) => span.end(),
//   });

import type { Value } from "../values.ts";
import type { Decode, JsonValue } from "./runtime.ts";

/** The run of an entry: the root of its trace. */
export interface TracedRun {
  readonly kind: "run";
  readonly id: 0;
  /** The entry's name. */
  readonly name: string;
  readonly task: "0";
}

/** One operation, from its request to its answer. */
export interface TracedOperation {
  readonly kind: "operation";
  /** From 1, in program order; the same in every replay of the run. */
  readonly id: number;
  /** `Effect.Op`. */
  readonly name: string;
  /** The path of the task that requests it (`"0"` is the entry's own). */
  readonly task: string;
  readonly effect: string;
  /** The type arguments of a generic effect, if the host answers it: `["Int"]` for `Store<Int>`. */
  readonly types?: ReadonlyArray<string>;
  readonly op: string;
  /** What answers it: `host`, `impl name` or `actor name`. */
  readonly by: string;
  /** Only for a tracer that asks for `values`. */
  readonly args?: ReadonlyArray<Value>;
}

/** A forked task, or the owner task of an actor. */
export interface TracedTask {
  readonly kind: "task";
  readonly id: number;
  /** `task 0.1`, or `actor name`. */
  readonly name: string;
  readonly task: string;
  readonly actor?: string;
}

export type TracedSpan = (TracedRun | TracedOperation | TracedTask) & {
  /**
   * Only in a durable run that goes on after its worker was lost (`telos-js/journal`): that worker
   * started this span already, under the same `id`, and it is still open.
   */
  readonly replayed?: true;
};

/**
 * How a span ended. `error`: answered with an `Err`, or left by an expected error.
 * `defect`: a defect ended it. `abandoned`: its handler finished without resuming, or
 * the host gave the run up, so nobody got an answer.
 */
export interface TracedEnd {
  readonly outcome: "ok" | "error" | "defect" | "cancelled" | "abandoned";
  /** The error's constructor or the defect's code: a name, never program data. */
  readonly error?: string;
  /** The answer or the error. Only for a tracer that asks for `values`. */
  readonly value?: Value;
}

/** What to report, beside every operation's name, handler, task and outcome. */
export interface TraceOptions {
  /** Report arguments, answers and errors too (default: no; they can hold secrets). */
  readonly values?: boolean;
  /** Effects whose operations are left out: chatty ones, such as a state cell's. */
  readonly skip?: ReadonlyArray<string>;
}

/**
 * Turns what happens in a run into spans of the host's own kind, `S`. The adapter
 * calls it synchronously, as things happen, so its clock is right; it must not throw.
 */
export interface Tracer<S = unknown> extends TraceOptions {
  /** A span starts. `parent` is what `start` returned for the span around it; none for a run. */
  start(span: TracedSpan, parent: S | undefined): S;
  end(span: S, end: TracedEnd): void;
  /**
   * Run a request's handler as part of its span, so that spans the handler makes are
   * children of it (OpenTelemetry's `context.with`). Without it the handler just runs.
   */
  within?<A>(span: S, handler: () => A): A;
}

/** The wire form (docs/wasm-protocol.md). */
export type JsonTraceEvent =
  | {
      readonly start: number;
      readonly parent: number;
      readonly task: string;
      readonly effect?: string;
      readonly types?: ReadonlyArray<string>;
      readonly op?: string;
      readonly by?: string;
      readonly actor?: string;
      readonly args?: ReadonlyArray<JsonValue>;
    }
  | {
      readonly end: number;
      readonly outcome: TracedEnd["outcome"];
      readonly error?: string;
      readonly value?: JsonValue;
    };

/** @internal One run's spans, from its events to a tracer. */
export class RunTrace {
  readonly #tracer: Tracer;
  /** Started and not ended, by id: the run first, then in order of their start. */
  readonly #open = new Map<number, unknown>();

  readonly #decode: Decode;

  constructor(tracer: Tracer, entry: string, decode: Decode) {
    this.#tracer = tracer;
    this.#decode = decode;
    this.#start({ kind: "run", id: 0, name: entry, task: "0" }, undefined);
  }

  #start(span: TracedSpan, parent: unknown): void {
    this.#open.set(span.id, this.#tracer.start(Object.freeze(span), parent));
  }

  tell(events: ReadonlyArray<JsonTraceEvent> | undefined): void {
    for (const e of events ?? []) {
      if ("start" in e) {
        // An actor may still work on a call whose caller was cancelled: that goes under the run.
        this.#start(
          spanOf(this.#decode, e),
          this.#open.get(this.#open.has(e.parent) ? e.parent : 0),
        );
      } else {
        this.#end(e.end, {
          outcome: e.outcome,
          ...(e.error === undefined ? {} : { error: e.error }),
          ...(e.value === undefined ? {} : { value: this.#decode(e.value) }),
        });
      }
    }
  }

  #end(id: number, end: TracedEnd): void {
    if (!this.#open.has(id)) return;
    const span = this.#open.get(id);
    this.#open.delete(id);
    this.#tracer.end(span, Object.freeze(end));
  }

  /** The run is over: what is still open ends with it, the newest first. */
  finish(end: TracedEnd): void {
    for (const id of [...this.#open.keys()].reverse()) {
      this.#end(id, id === 0 ? end : { outcome: end.outcome === "ok" ? "abandoned" : end.outcome });
    }
  }

  /** Run the handler of the request whose span is `id`. */
  within<A>(id: number | undefined, handler: () => A): A {
    if (id === undefined || !this.#open.has(id) || this.#tracer.within === undefined) {
      return handler();
    }
    return this.#tracer.within(this.#open.get(id), handler);
  }
}

function spanOf(decode: Decode, e: Extract<JsonTraceEvent, { start: number }>): TracedSpan {
  const { start: id, task } = e;
  if (e.effect === undefined || e.op === undefined) {
    const name = e.actor === undefined ? `task ${task}` : `actor ${e.actor}`;
    return { kind: "task", id, name, task, ...(e.actor === undefined ? {} : { actor: e.actor }) };
  }
  return {
    kind: "operation",
    id,
    name: `${e.effect}.${e.op}`,
    task,
    effect: e.effect,
    ...(e.types === undefined ? {} : { types: Object.freeze(e.types) }),
    op: e.op,
    by: e.by ?? "host",
    ...(e.args === undefined ? {} : { args: Object.freeze(e.args.map((v) => decode(v))) }),
  };
}
