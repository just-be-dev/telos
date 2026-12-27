// What the devtools keep of each run: a timeline to look at (page.js), and a recording that
// `telos debug --replay` goes through step by step. A run is deterministic once its answers
// are known, so a recording is the program, what it was started with and every answer.

import {
  TelosWasmError,
  decodeValue,
  encodeValue,
  formatValue,
  type Limits,
  type RelatedPlace,
} from "../wasm/runtime.ts";
import type { TracedEnd, TracedSpan, Tracer } from "../wasm/trace.ts";
import {
  watchRuns,
  type LoadedModules,
  type OpeningRun,
  type RunWatcher,
  type WatchedRun,
} from "../wasm/watch.ts";
import type { Value } from "../values.ts";

/** How many runs are kept, how many spans of each, and how long a value is shown. */
const MAX_RUNS = 100;
const MAX_SPANS = 5000;
const MAX_SHOWN = 2000;

/** What the host did to a run while it waited, in order (docs/devtools.md, "Recordings"). */
export type Delivery =
  | {
      /** Answers that arrived together. */
      readonly answers: ReadonlyArray<{
        /** The number of the request, from 0 in the order they were made. */
        readonly request: number;
        /** `Effect.Op`, to notice a program that has changed. */
        readonly op: string;
        readonly answer: unknown;
      }>;
    }
  | { readonly cancel: number; readonly failed: boolean };

/** Everything a run depends on, as JSON. Values are as in docs/wasm-protocol.md. */
export interface Recording {
  readonly format: "telos.recording";
  readonly version: 1;
  readonly entry: string;
  readonly args: ReadonlyArray<unknown>;
  readonly capabilities: ReadonlyArray<string>;
  readonly limits?: Limits;
  readonly deliveries: ReadonlyArray<Delivery>;
  /** Unless the program was loaded without them: from an artifact, or compiled to JavaScript. */
  readonly modules?: LoadedModules;
}

/** An operation or a forked task, for the timeline. Times are in ms from the run's start. */
export interface TimelineSpan {
  readonly id: number;
  /** 0 is the run. */
  readonly parent: number;
  readonly kind: "operation" | "task";
  readonly name: string;
  readonly task: string;
  /** What answers it: `host`, `impl Cached`. Empty for a task. */
  readonly by: string;
  /** The arguments, as Telos writes them. */
  readonly args: string;
  readonly start: number;
  end?: number;
  outcome?: TracedEnd["outcome"];
  value?: string;
}

export interface TimelineRun {
  readonly id: number;
  readonly entry: string;
  readonly args: string;
  /** What diagnostics call the main file, or "" if the sources aren't known. */
  readonly file: string;
  /** ms since 1970. */
  readonly startedAt: number;
  status: "running" | "done" | "failed" | "cancelled" | "abandoned";
  duration?: number;
  /** What it returned. */
  value?: string;
  /** Why it failed: the diagnostic with its line, and the places that led to it. */
  error?: string;
  related?: ReadonlyArray<string>;
  readonly spans: Array<TimelineSpan>;
  /** Spans that were too many to keep. */
  dropped: number;
}

const clip = (text: string): string =>
  text.length > MAX_SHOWN ? `${text.slice(0, MAX_SHOWN)}...` : text;
const show = (values: ReadonlyArray<Value>): string => clip(values.map(formatValue).join(", "));

/** A host's own value as Telos writes it. */
const shown = (value: unknown): string =>
  formatValue(decodeValue(JSON.parse(JSON.stringify(encodeValue(value)))));

const placeOf = ({ origin, line, col }: RelatedPlace): string =>
  line === undefined ? "" : `${origin === undefined ? "" : `${origin}:`}${line}:${col ?? 1}`;

/** One run: its timeline, and what a recording of it needs. */
class Watched implements WatchedRun {
  readonly shown: TimelineRun;
  readonly tracer: Tracer<Both>;
  readonly #run: OpeningRun;
  readonly #modules: LoadedModules | undefined;
  readonly #tell: () => void;
  readonly #args: ReadonlyArray<unknown>;
  readonly #deliveries: Array<Delivery> = [];
  readonly #from = performance.now();
  /** The open ones, by their number. */
  readonly #spans = new Map<number, TimelineSpan>();

  constructor(
    id: number,
    run: OpeningRun,
    modules: LoadedModules | undefined,
    tracer: Tracer | undefined,
    tell: () => void,
  ) {
    this.#run = run;
    this.#modules = modules;
    this.#tell = tell;
    this.#args = run.args.map(encodeValue);
    this.tracer = this.#tracer(tracer);
    this.shown = {
      id,
      entry: run.entry,
      args: clip(run.args.map(shown).join(", ")),
      file: modules?.sources.find((s) => s.id === modules.entry)?.origin ?? "",
      startedAt: Date.now(),
      status: "running",
      spans: [],
      dropped: 0,
    };
  }

  recording(): Recording {
    const { entry, capabilities, limits } = this.#run;
    return {
      format: "telos.recording",
      version: 1,
      entry,
      args: this.#args,
      capabilities,
      ...(limits === undefined ? {} : { limits }),
      deliveries: this.#deliveries,
      ...(this.#modules === undefined ? {} : { modules: this.#modules }),
    };
  }

  #now(): number {
    return performance.now() - this.#from;
  }

  answered(answers: Parameters<WatchedRun["answered"]>[0]): void {
    this.#deliveries.push({
      answers: answers.map(({ token, op, answer }) => ({
        request: numberOf(token),
        op,
        answer: encodeValue(answer),
      })),
    });
  }

  cancelled(token: string, failed: boolean): void {
    this.#deliveries.push({ cancel: numberOf(token), failed });
  }

  returned(value: Value): void {
    this.shown.value = show([value]);
  }

  failed(error: unknown): void {
    this.shown.status = "failed";
    this.shown.duration ??= this.#now();
    this.shown.error = error instanceof Error ? error.message : String(error);
    if (error instanceof TelosWasmError) {
      const [first] = error.diagnostics;
      this.shown.error = first?.rendered ?? error.message;
      this.shown.related = (first?.related ?? []).map((r) =>
        [placeOf(r), r.text ?? "", r.message].filter((t) => t !== "").join("  "),
      );
    }
    this.#tell();
  }

  // --- its tracer ---

  /** Also tells `theirs`, the app's own tracer, exactly what it asked for. */
  #tracer(theirs: Tracer | undefined): Tracer<Both> {
    const skipped = (span: TracedSpan): boolean =>
      span.kind === "operation" && theirs?.skip?.includes(span.effect) === true;
    return {
      values: true,
      start: (span, parent) => {
        this.#started(span, parent?.id ?? 0);
        // What happens inside a skipped operation goes under the span around it.
        if (theirs === undefined || skipped(span)) {
          return { id: span.id, told: false, span: parent?.span };
        }
        const seen = theirs.values === true ? span : withoutArgs(span);
        return { id: span.id, told: true, span: theirs.start(seen, parent?.span) };
      },
      end: (both, end) => {
        this.#ended(both.id, end);
        if (!both.told) return;
        const { value: _, ...bare } = end;
        theirs?.end(both.span, theirs.values === true ? end : Object.freeze(bare));
      },
      ...(theirs?.within === undefined
        ? {}
        : {
            within: <A>(both: Both, handler: () => A): A =>
              both.told && theirs.within !== undefined
                ? theirs.within(both.span, handler)
                : handler(),
          }),
    };
  }

  #started(span: TracedSpan, parent: number): void {
    if (span.kind === "run") return this.#tell();
    if (this.shown.spans.length === MAX_SPANS) {
      this.shown.dropped += 1;
      return;
    }
    const { id, kind, task } = span;
    const name =
      span.kind === "operation" && span.types !== undefined
        ? `${span.effect}<${span.types.join(", ")}>.${span.op}`
        : span.name;
    const by = span.kind === "operation" ? span.by : "";
    const args = span.kind === "operation" ? show(span.args ?? []) : "";
    const shown: TimelineSpan = { id, parent, kind, name, task, by, args, start: this.#now() };
    this.#spans.set(id, shown);
    this.shown.spans.push(shown);
    this.#tell();
  }

  #ended(id: number, end: TracedEnd): void {
    if (id === 0) {
      if (this.shown.status === "running") {
        const { outcome } = end;
        this.shown.status =
          outcome === "ok" || outcome === "error"
            ? "done"
            : outcome === "defect"
              ? "failed"
              : outcome;
      }
      this.shown.duration ??= this.#now();
      return this.#tell();
    }
    const span = this.#spans.get(id);
    if (span === undefined) return;
    span.end = this.#now();
    span.outcome = end.outcome;
    if (end.value !== undefined) span.value = show([end.value]);
    else if (end.error !== undefined) span.value = end.error;
    this.#spans.delete(id);
    this.#tell();
  }
}

interface Both {
  readonly id: number;
  /** Whether the app's own tracer has a span for it; else `span` is that of the one around it. */
  readonly told: boolean;
  readonly span: unknown;
}

function withoutArgs(span: TracedSpan): TracedSpan {
  if (span.kind !== "operation") return span;
  const { args: _, ...bare } = span;
  return Object.freeze(bare);
}

/** The number in a token, `<execution>:<n>`. */
const numberOf = (token: string): number => Number(token.slice(token.indexOf(":") + 1));

/** Records the runs of every program in the process, from `start` to `stop`. */
export class Recorder implements RunWatcher {
  readonly #runs = new Map<number, Watched>();
  readonly #modules = new WeakMap<object, LoadedModules>();
  readonly #listeners = new Set<(run: TimelineRun) => void>();
  #before: RunWatcher | undefined;
  #count = 0;
  /** The newest that was kept: an older one that is gone doesn't come back. */
  #kept = 0;

  start(): this {
    this.#before = watchRuns(this);
    return this;
  }

  stop(): void {
    watchRuns(this.#before);
  }

  /** The newest last. They change while they run. */
  get runs(): ReadonlyArray<TimelineRun> {
    return [...this.#runs.values()].map((r) => r.shown);
  }

  /** For `telos debug --replay`. A run that still goes is recorded up to now. */
  recording(id: number): Recording | undefined {
    return this.#runs.get(id)?.recording();
  }

  /** Hear of each change of a run. Returns how to stop. */
  subscribe(listener: (run: TimelineRun) => void): () => void {
    this.#listeners.add(listener);
    return () => this.#listeners.delete(listener);
  }

  loaded(program: object, modules: LoadedModules): void {
    this.#modules.set(program, modules);
  }

  open(run: OpeningRun, tracer: Tracer | undefined): WatchedRun {
    const modules = this.#modules.get(run.program);
    const id = (this.#count += 1);
    const watched = new Watched(id, run, modules, tracer, () => {
      // The first it tells is that it started. One that is refused doesn't.
      if (!this.#runs.has(id) && this.#kept < id) this.#keep(id, watched);
      for (const listener of this.#listeners) listener(watched.shown);
    });
    return watched;
  }

  #keep(id: number, run: Watched): void {
    this.#kept = id;
    this.#runs.set(id, run);
    const [oldest] = this.#runs.keys();
    if (this.#runs.size > MAX_RUNS && oldest !== undefined) this.#runs.delete(oldest);
  }
}
