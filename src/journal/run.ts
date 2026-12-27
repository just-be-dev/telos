// Durable runs: a run's journal says every request it made and every answer it got, so when its
// worker is lost another one runs the program again on those answers and goes on from there. This
// is blood/journal/run.blood for JavaScript, with the same guarantees (blood/journal/README.md) and
// the same bytes in the journal.

import { compiled, type CompiledModule } from "../compiled.ts";
import type { Value } from "../values.ts";
import {
  Program,
  TelosWasmError,
  type Execution,
  type Outstanding,
  type StartOptions,
  type Step,
} from "../wasm/runtime.ts";
import type { Tracer } from "../wasm/trace.ts";
import { checkDurable, CODEC_VERSION, quoted } from "./codec.ts";
import { JournalError } from "./error.ts";
import {
  decodeRecord,
  describe,
  encodeRecord,
  FORMAT,
  inputDigest,
  isRunId,
  showId,
  type Binding,
  type Header,
  type JournalRecord,
  type OperationId,
  type Outcome,
  type ProgramVersion,
} from "./record.ts";
import type { Store } from "./store.ts";
import { ReplayTracer } from "./trace.ts";

/** What the native journal pins too, so that a run can move between the two. */
const SEMANTICS = "telos-rust-pre-1";
const IMPLEMENTATION = "telos-journal 0.0.0";

export interface DurableOptions {
  /**
   * SHA-256 of the program, in hex: of its artifact (`digest(bytes)`). A compiled module knows its
   * own; a program that `loadArtifact` loaded needs it here.
   */
  readonly source?: string;
  /** Your build, such as a commit. A run goes on only under the build that started it. */
  readonly build?: string;
  readonly limits?: StartOptions["limits"];
  /** Trace the runs. What an earlier worker has traced isn't told again. */
  readonly tracer?: Tracer;
}

/** A program and what its journals are tied to. */
export interface DurableProgram {
  readonly program: Program;
  readonly version: ProgramVersion;
  readonly options: DurableOptions;
}

/** Make runs of `program` durable: a module that `telos compile --js` wrote, or a loaded program. */
export function durable(
  program: CompiledModule | Program,
  options: DurableOptions = {},
): DurableProgram {
  const loaded = program instanceof Program;
  const source = options.source ?? (loaded ? undefined : program.default.artifact);
  if (source === undefined || !/^[0-9a-f]{64}$/.test(source)) {
    throw new JournalError(
      "start",
      "a journal is tied to its program: give the SHA-256 of the artifact as `source`",
    );
  }
  return Object.freeze({
    program: loaded ? program : compiled(program),
    version: Object.freeze({
      source,
      semantics: SEMANTICS,
      implementation: options.build ?? IMPLEMENTATION,
      codec: CODEC_VERSION,
    }),
    options,
  });
}

/** The bindings of a run: how the host serves each effect it grants. */
export type Bindings = Readonly<Record<string, Binding>>;

/** An operation that a run waits on. */
export interface PendingOperation {
  /** `run/task/number`. It's the same however often the run is recovered, so send it along as an idempotency key. */
  readonly id: string;
  /** What an answer has to name: the `id` and the digest of the exact input. */
  readonly correlation: string;
  readonly effect: string;
  /** Its type arguments, if it has any. The journal doesn't hold them: a replay of the program gives them again. */
  readonly types?: ReadonlyArray<string>;
  readonly op: string;
  readonly args: ReadonlyArray<Value>;
  readonly binding: Binding;
  /** How many times `beginDispatch` is on record. If it's more than 0, the operation may have happened. */
  readonly attempts: number;
  /** Whether this worker found it in the journal, rather than asking it. */
  readonly recovered: boolean;
  /** In a traced run: its span. */
  readonly span?: number;
}

/** Where a run stands. */
export type Status =
  /** `operation`: the oldest one it waits on. `DurableRun.pending` has them all. */
  | { readonly status: "waiting"; readonly operation: PendingOperation }
  /** It has ended, and the outcome is in the journal. */
  | ({ readonly status: "finished" } & Outcome);

interface Waiting {
  readonly token: string;
  readonly op: OperationId;
  readonly input: string;
  readonly shown: PendingOperation;
}

/** The records of a journal, their bytes, and which one comes next. A live run has none left. */
class History {
  readonly records: ReadonlyArray<JournalRecord>;
  readonly bytes: ReadonlyArray<Uint8Array>;
  /** After the header. */
  next = 1;
  constructor(bytes: ReadonlyArray<Uint8Array> = []) {
    this.bytes = bytes;
    this.records = bytes.map(decodeRecord);
  }
  get left(): boolean {
    return this.next < this.records.length;
  }
  /** The next record and its number, which is now accounted for. */
  take(): readonly [number, JournalRecord] | null {
    const record = this.records[this.next];
    return record === undefined ? null : [this.next++, record];
  }
  diverge(n: number, replayed: string): JournalError {
    const record = this.records[n];
    const recorded = record === undefined ? "nothing" : describe(record);
    return new JournalError(
      "divergence",
      `replay diverged at record ${n}: history has ${recorded}, re-execution produced ${replayed}; nothing was dispatched`,
    );
  }
}

/** Whether `record` is what the journal has as `bytes`. One that no journal can hold is not. */
function inJournal(record: JournalRecord, bytes: Uint8Array | undefined): boolean {
  try {
    const made = encodeRecord(record);
    return made.length === bytes?.length && made.every((x, i) => x === bytes[i]);
  } catch (error) {
    if (error instanceof JournalError && error.kind === "not-durable") return false;
    throw error;
  }
}

/** Check that a finished journal is one header, records of its run and one outcome. They aren't run. */
function checkWhole(h: History, run: string): void {
  h.records.forEach((r, n) => {
    if (n === 0) return;
    const ops =
      r.record === "together"
        ? [...r.answers.map((a) => a.op), ...r.delivered]
        : "op" in r
          ? [r.op]
          : [];
    if (r.record === "header" || ops.some((op) => op.run !== run)) {
      throw h.diverge(n, `a record of run ${run}`);
    }
    if (h.records[n - 1]?.record === "terminal") throw h.diverge(n, "the end of the run");
  });
}

/** The number of a request in its execution: the end of its token. */
const indexOf = (token: string): number => Number(token.slice(token.indexOf(":") + 1));

const byName = (bindings: Bindings): Header["bindings"] =>
  Object.entries(bindings)
    .map(([effect, { version, class: kind }]) => ({ effect, version, class: kind }))
    .toSorted((a, b) => (a.effect < b.effect ? -1 : 1));

const capitals = { observation: "Observation", command: "Command", wait: "Wait" } as const;

const showBindings = (bindings: Header["bindings"]): string =>
  bindings.map((b) => `${b.effect}@${b.version} (${capitals[b.class]})`).join(", ");

function checkPin(field: string, recorded: string, current: string): void {
  if (recorded === current) return;
  throw new JournalError(
    "version",
    `journal pins ${field} ${recorded}, but this host runs ${current}; continue with the original version or migrate explicitly`,
  );
}

/** How a run ended that `e` ended. A limit ends this worker's execution but not the run, so that is no outcome of it (§10.5). */
function outcomeOf(e: TelosWasmError): Outcome {
  if (e.failure === "limit") {
    const why = `the worker reached its memory limit: ${e.reason}; recover the run with a higher one`;
    throw new JournalError("limit", why, { cause: e });
  }
  const kind = e.phase === "host" ? "host" : e.code === "unsupported" ? "unsupported" : "defect";
  return { outcome: "failed", kind, code: e.code, message: e.reason };
}

/** `f`, whose refusal by the runtime is told as a `kind` of its own. */
function refusable<A>(f: () => A, otherwise: (message: string) => JournalError): A {
  try {
    return f();
  } catch (error) {
    if (error instanceof TelosWasmError) throw otherwise(error.reason);
    throw error;
  }
}

export interface StartRun {
  /** The run's own ID: 1 to 128 letters, digits, `-`, `_` and `.`. */
  readonly run: string;
  readonly entry?: string;
  readonly args?: ReadonlyArray<unknown>;
  readonly bindings: Bindings;
}

/**
 * One worker on a run. Its calls take turns, so it doesn't matter if one comes while another is
 * still being stored. Once a call fails with `store`, `codec` or `divergence` the worker is out:
 * drop it, and `recover` the run from the store.
 */
export class DurableRun {
  readonly #header: Header;
  readonly #store: Store;
  readonly #tracer: ReplayTracer | undefined;
  /** Replaying to check: the run has to account for every record, and nothing is added. */
  readonly #readOnly: boolean;
  /** None once the run has ended or this worker is out. */
  #execution: Execution | null = null;
  #committed: number;
  /** Why this worker is out. */
  #out: string | null = null;
  /** Each task's next operation number. */
  readonly #seqs = new Map<string, number>();
  /** How many requests of the execution are in the journal. */
  #issued = 0;
  /** In the order they were asked. */
  #pending: Array<Waiting> = [];
  /** What the execution withdrew since its requests were last journaled. */
  #gone: Array<Outstanding> = [];
  #withdrawn: Array<PendingOperation> = [];
  /** What the host sees. It changes only when a call is through. */
  #status: Status = { status: "finished", outcome: "cancelled" };
  #shown: ReadonlyArray<PendingOperation> = [];
  #turn: Promise<unknown> = Promise.resolve();

  private constructor(
    program: DurableProgram,
    store: Store,
    header: Header,
    committed: number,
    readOnly: boolean,
  ) {
    this.#store = store;
    this.#header = header;
    this.#committed = committed;
    this.#readOnly = readOnly;
    const { tracer } = program.options;
    if (tracer !== undefined) this.#tracer = new ReplayTracer(tracer, committed > 1);
  }

  // --- opening ---------------------------------------------------------------------------

  /** Start a run on an empty journal, up to the first operation it waits on or its end. */
  static async start(
    program: DurableProgram,
    store: Store,
    options: StartRun,
  ): Promise<DurableRun> {
    const { run, entry = "main", args = [] } = options;
    if (!isRunId(run)) throw new JournalError("start", `${quoted(run)} is no run ID`);
    if ((await store.records()).length > 0) {
      throw new JournalError(
        "journal",
        `journal of run ${run} already has records; recover it instead`,
      );
    }
    const bindings = byName(options.bindings);
    const header = { format: FORMAT, run, program: program.version, entry, args, bindings };
    const r = new DurableRun(program, store, header, 0, false);
    const ended = r.#begin(program);
    return r.#exclusive(async () => {
      await r.#commit({ record: "header", ...header });
      await r.#launch(new History(), ended);
      return r;
    });
  }

  /**
   * Go on with the run in `store`: run the program again on the recorded answers, without asking the
   * host anything, up to the first operation that has none. A finished run gives its outcome.
   */
  static recover(
    program: DurableProgram,
    store: Store,
    options: { readonly bindings: Bindings },
  ): Promise<DurableRun> {
    return DurableRun.#open(program, store, options.bindings, false);
  }

  /** Run the whole journal again, a finished one too, and check every record. Adds nothing. */
  static verify(
    program: DurableProgram,
    store: Store,
    options: { readonly bindings: Bindings },
  ): Promise<DurableRun> {
    return DurableRun.#open(program, store, options.bindings, true);
  }

  static async #open(
    program: DurableProgram,
    store: Store,
    bindings: Bindings,
    readOnly: boolean,
  ): Promise<DurableRun> {
    const h = new History(await store.records());
    const header = h.records[0];
    if (header?.record !== "header") {
      throw new JournalError("journal", "journal has no header record");
    }
    const { version } = program;
    checkPin("journal format", header.format, FORMAT);
    checkPin("program source", header.program.source, version.source);
    checkPin("semantics", header.program.semantics, version.semantics);
    checkPin("implementation", header.program.implementation, version.implementation);
    checkPin("codec", String(header.program.codec), String(version.codec));
    checkPin("bindings", showBindings(header.bindings), showBindings(byName(bindings)));
    const r = new DurableRun(program, store, header, h.records.length, readOnly);
    const last = h.records.at(-1);
    if (!readOnly && last?.record === "terminal") {
      checkWhole(h, header.run);
      const { record: _, ...outcome } = last;
      r.#status = Object.freeze({ status: "finished", ...outcome });
      return r;
    }
    const ended = r.#begin(program);
    return r.#exclusive(async () => {
      await r.#launch(h, ended);
      return r;
    });
  }

  /** Create the execution; or the defect that ended it already, which is an outcome of the run. */
  #begin({ program, options }: DurableProgram): Outcome | null {
    const { entry, args, bindings } = this.#header;
    for (const a of args) checkDurable(a);
    try {
      this.#execution = program.open(entry, args, {
        capabilities: bindings.map((b) => b.effect),
        ...(options.limits === undefined ? {} : { limits: options.limits }),
        ...(this.#tracer === undefined ? {} : { tracer: this.#tracer }),
      });
      return null;
    } catch (error) {
      if (!(error instanceof TelosWasmError)) throw error;
      if (error.phase === "host") {
        throw new JournalError("start", `cannot start: ${error.reason}`, { cause: error });
      }
      return outcomeOf(error);
    }
  }

  // --- what a host sees ------------------------------------------------------------------

  get run(): string {
    return this.#header.run;
  }
  /** Where the run stood after the last call that succeeded. */
  get status(): Status {
    return this.#status;
  }
  /** Every operation the run waits on, in the order they were asked. Each is in the journal already. */
  get pending(): ReadonlyArray<PendingOperation> {
    return this.#shown;
  }
  /** How many records are in the journal. */
  get committed(): number {
    return this.#committed;
  }
  /**
   * The operations that this worker withdrew since the last call: their task was cancelled, or
   * another alternative of their `Wait` won. Stop what was started for them.
   */
  takeWithdrawn(): ReadonlyArray<PendingOperation> {
    return this.#withdrawn.splice(0);
  }

  /** Put on record that `correlation` is about to be sent. Send it after this. Gives the attempt's number, from 1. */
  beginDispatch(correlation: string): Promise<number> {
    return this.#exclusive(async () => {
      this.#writable();
      const w = this.#find(correlation);
      const attempt = w.shown.attempts + 1;
      await this.#commit({ record: "dispatched", op: w.op, attempt });
      this.#dispatched(w, attempt);
      this.#status = this.#waiting();
      return attempt;
    });
  }

  /**
   * Answer an operation, and run to the next one or the end. The answer is checked, then stored, then
   * given to the program. One that is refused changes nothing.
   */
  answer(correlation: string, value: unknown): Promise<Status> {
    return this.#exclusive(async () => {
      this.#writable();
      const w = this.#find(correlation);
      const x = this.#executing();
      checkDurable(value);
      const gone = refusable(
        () => x.complete(w.token, value),
        (m) => new JournalError("refused", `answer refused: ${m}`),
      );
      // The execution has the answer. Until that's stored it must not run.
      this.#gone.push(...gone);
      this.#drop(w);
      await this.#commit({ record: "answered", op: w.op, value });
      return this.#goOn();
    });
  }

  /**
   * Answer several operations that were ready at the same time. Of the alternatives of one `Wait` the
   * first in its list wins, and the others are withdrawn.
   */
  answerTogether(
    answers: ReadonlyArray<{ readonly correlation: string; readonly value: unknown }>,
  ): Promise<Status> {
    return this.#exclusive(async () => {
      this.#writable();
      if (answers.length === 0) return this.#status;
      const named = answers.map(({ correlation, value }) => {
        const w = this.#find(correlation);
        const { id } = w.shown;
        if (answers.filter((o) => o.correlation.startsWith(`${id}@`)).length > 1) {
          throw new JournalError("stale", `${id} is answered twice in one batch`);
        }
        return { w, value };
      });
      // Every answer needs a durable form before any is given.
      const given = named.map(({ w, value }) => {
        checkDurable(value);
        return { op: w.op, token: w.token, value, answer: value };
      });
      const x = this.#executing();
      const { delivered, withdrawn } = refusable(
        () => x.completeTogether(given),
        (m) => new JournalError("refused", `answer refused: ${m}`),
      );
      this.#gone.push(...withdrawn);
      await this.#commit({
        record: "together",
        answers: given,
        delivered: this.#delivered(delivered),
      });
      return this.#goOn();
    });
  }

  /**
   * Cancel the run at an operation, and run its cleanup. What that asks is journaled and answered like
   * anything else. While a release is running the operation stays pending, and the run unwinds once
   * it's answered.
   */
  cancel(correlation: string): Promise<Status> {
    return this.#exclusive(async () => {
      this.#writable();
      const w = this.#find(correlation);
      await this.#commit({ record: "cancelled", op: w.op });
      this.#cancelAt(w);
      return this.#goOn();
    });
  }

  /** Run `handler` as part of the operation's span, if the run is traced. */
  within<A>(operation: PendingOperation, handler: () => A): A {
    return this.#execution === null ? handler() : this.#execution.within(operation.span, handler);
  }

  /** Let go of the run, as if this worker was lost: no cleanup runs and nothing is stored. Another can recover it. */
  release(): Promise<void> {
    return this.#exclusive(() => {
      if (this.#execution !== null) this.#poison("the run was released");
      return Promise.resolve();
    });
  }

  // --- one call at a time ----------------------------------------------------------------

  /** Run `f` after the calls before it, then show the host where that left the run. */
  #exclusive<A>(f: () => Promise<A>): Promise<A> {
    const turn = this.#turn.then(async () => {
      try {
        return await f();
      } finally {
        this.#shown = Object.freeze(this.#pending.map((w) => w.shown));
      }
    });
    this.#turn = turn.catch(() => undefined);
    return turn;
  }

  #writable(): void {
    if (this.#out !== null) {
      throw new JournalError("poisoned", `${this.#out}; recover from the store`);
    }
    if (this.#readOnly) {
      throw new JournalError("journal", "a verifying replay does not accept answers");
    }
  }

  /** Only while something is pending. */
  #executing(): Execution {
    if (this.#execution === null) throw new JournalError("journal", "the run has no execution");
    return this.#execution;
  }

  /** The pending operation that `correlation` names. */
  #find(correlation: string): Waiting {
    const at = correlation.indexOf("@");
    const id = at < 0 ? correlation : correlation.slice(0, at);
    const stale = (why: string): JournalError => new JournalError("stale", `${id} ${why}`);
    const { run } = this.#header;
    if (at < 0) throw stale("is an operation's ID; an answer names its correlation");
    if (id.split("/")[0] !== run) throw stale(`belongs to another run; this is run ${run}`);
    const w = this.#pending.find((x) => x.shown.id === id);
    if (w === undefined) {
      throw stale(
        this.#pending.length === 0
          ? `is not pending: run ${run} waits on nothing`
          : `is not pending (already answered, withdrawn, cancelled or never issued); pending: ${this.#ids()}`,
      );
    }
    const input = correlation.slice(at + 1);
    if (input !== w.input) {
      throw new JournalError(
        "stale",
        `answer for ${id} names input ${input}, but the pending request's input is ${w.input}`,
      );
    }
    return w;
  }

  #ids(): string {
    return this.#pending.map((w) => w.shown.id).join(", ");
  }

  #drop(w: Waiting): void {
    this.#pending = this.#pending.filter((x) => x !== w);
  }

  #dispatched(w: Waiting, attempts: number): void {
    const shown = Object.freeze({ ...w.shown, attempts });
    this.#pending = this.#pending.map((x) => (x === w ? { ...w, shown } : x));
  }

  /** Stop waiting on the operations whose answers went in; which they are. */
  #delivered(tokens: ReadonlyArray<string>): ReadonlyArray<OperationId> {
    return tokens.flatMap((token) => {
      const w = this.#pending.find((x) => x.token === token);
      if (w === undefined) return [];
      this.#drop(w);
      return [w.op];
    });
  }

  #cancelAt(w: Waiting): void {
    try {
      // It stays pending only while a release has to finish first.
      if (this.#execution?.beginCancel(w.token) === "unwinding") this.#drop(w);
    } catch (error) {
      this.#poison();
      throw error instanceof TelosWasmError ? new JournalError("journal", error.reason) : error;
    }
  }

  #waiting(): Status {
    const [oldest] = this.#pending;
    if (oldest === undefined) {
      throw new JournalError("journal", "the run is suspended but no operation is pending");
    }
    return Object.freeze({ status: "waiting", operation: oldest.shown });
  }

  // --- the journal -----------------------------------------------------------------------

  /** The execution may be ahead of the journal, or the journal isn't its own: this worker must not go on. */
  #poison(why = "a journal append failed after the runtime advanced"): void {
    this.#out ??= why;
    this.#pending = [];
    const x = this.#execution;
    this.#execution = null;
    x?.abandon();
  }

  async #commit(record: JournalRecord): Promise<void> {
    const bytes = encodeRecord(record);
    if (this.#readOnly) throw new JournalError("journal", "a verifying replay reached new work");
    try {
      await this.#store.append(this.#committed, bytes);
    } catch (error) {
      this.#poison();
      const why = error instanceof Error ? error.message : String(error);
      throw new JournalError("store", `journal store: ${why}`, { cause: error });
    }
    this.#committed++;
  }

  /**
   * The execution made `record`: if the journal goes on, its next record has to be exactly that,
   * otherwise it's added. True if it was there.
   */
  async #settle(h: History, record: JournalRecord): Promise<boolean> {
    const next = h.take();
    if (next === null) {
      await this.#commit(record);
      return false;
    }
    const [n, recorded] = next;
    if (inJournal(record, h.bytes[n])) return true;
    let replayed = describe(record);
    // Only a request's arguments can differ without showing: a digest stands for them.
    if (replayed === describe(recorded)) replayed += " with other arguments";
    throw h.diverge(n, replayed);
  }

  async #goOn(): Promise<Status> {
    await this.#advance(new History());
    return this.#status;
  }

  async #launch(h: History, ended: Outcome | null): Promise<void> {
    if (ended === null) await this.#advance(h);
    else this.#status = await this.#finish(h, ended);
  }

  /** Run to the next operation without a recorded answer, or to the end. */
  async #advance(h: History): Promise<void> {
    try {
      this.#status = await this.#drive(h);
    } catch (error) {
      const full = error instanceof JournalError && error.kind === "limit";
      this.#poison(full ? "the worker reached its memory limit" : undefined);
      throw error;
    }
  }

  /**
   * After every call into the execution its new requests are journaled in the order they were made,
   * then what it withdrew. A replay makes the same calls at the same places, one for each recorded
   * answer, so it comes to the same records or it diverges.
   */
  async #drive(h: History): Promise<Status> {
    for (;;) {
      if (!h.left) this.#tracer?.live();
      const outcome = this.#run();
      // oxlint-disable-next-line no-await-in-loop -- one after the other is what a journal is
      await this.#journalEffects(h);
      if (outcome !== null) return this.#finish(h, outcome);
      if (!this.#replayOutcome(h)) {
        this.#tracer?.live();
        return this.#waiting();
      }
    }
  }

  /** Run until the execution waits on the host, or ends: how. */
  #run(): Outcome | null {
    const x = this.#executing();
    try {
      let step: Step;
      do {
        step = x.step();
        this.#gone.push(...(step.withdrawn ?? []));
      } while (step.status === "paused");
      if (step.status === "suspended") return null;
      return step.status === "done"
        ? { outcome: "done", value: step.value }
        : { outcome: "cancelled" };
    } catch (error) {
      if (!(error instanceof TelosWasmError)) throw error;
      this.#gone.push(...error.withdrawn);
      return outcomeOf(error);
    }
  }

  /** Give the execution the next recorded answer. False: the journal ends here. */
  #replayOutcome(h: History): boolean {
    const x = this.#executing();
    for (let next = h.take(); next !== null; next = h.take()) {
      const [n, r] = next;
      if (!h.left) this.#tracer?.live();
      const at = (op: OperationId): Waiting => {
        const w = this.#pending.find((p) => p.shown.id === showId(op));
        if (w === undefined) throw h.diverge(n, this.#expected());
        return w;
      };
      switch (r.record) {
        case "dispatched": {
          const w = at(r.op);
          const attempt = w.shown.attempts + 1;
          if (r.attempt !== attempt) {
            throw h.diverge(n, `dispatch ${attempt} of ${w.shown.id}`);
          }
          this.#dispatched(w, attempt);
          break;
        }
        case "answered": {
          const w = at(r.op);
          const gone = refusable(
            () => x.complete(w.token, r.value),
            (m) => h.diverge(n, `a request whose answer type refuses it (${m})`),
          );
          this.#gone.push(...gone);
          this.#drop(w);
          return true;
        }
        case "together": {
          const given = r.answers.map((a) => ({ token: at(a.op).token, answer: a.value }));
          const { delivered, withdrawn } = refusable(
            () => x.completeTogether(given),
            (m) => h.diverge(n, `a batch the runtime refuses (${m})`),
          );
          this.#gone.push(...withdrawn);
          const won = this.#delivered(delivered).map(showId).join(", ");
          if (won !== r.delivered.map(showId).join(", ")) {
            throw h.diverge(n, `a batch that delivered ${won}`);
          }
          return true;
        }
        case "cancelled":
          this.#cancelAt(at(r.op));
          return true;
        default:
          throw h.diverge(n, this.#expected());
      }
    }
    return false;
  }

  #expected(): string {
    return `an outcome of one of the pending operations (${this.#ids()})`;
  }

  /** Journal what the last call into the execution did. */
  async #journalEffects(h: History): Promise<void> {
    const gone = this.#gone.splice(0);
    const issued = [...gone, ...(this.#execution?.outstanding() ?? [])]
      .filter((o) => indexOf(o.token) >= this.#issued)
      .toSorted((a, b) => indexOf(a.token) - indexOf(b.token));
    // oxlint-disable-next-line no-await-in-loop -- in the order they were made
    for (const o of issued) await this.#journalRequest(h, o);
    for (const { token, task, request } of gone) {
      const w = this.#pending.find((x) => x.token === token);
      if (w === undefined) {
        throw new JournalError(
          "journal",
          `the runtime withdrew ${request.effect}.${request.op} of task ${task}, which was not pending`,
        );
      }
      this.#drop(w);
      // oxlint-disable-next-line no-await-in-loop -- in the order it happened
      const replayed = await this.#settle(h, { record: "withdrawn", op: w.op });
      if (!replayed) this.#withdrawn.push(w.shown);
    }
  }

  async #journalRequest(h: History, o: Outstanding): Promise<void> {
    const { effect, types, op: operation, args } = o.request;
    this.#issued = indexOf(o.token) + 1;
    const seq = this.#seqs.get(o.task) ?? 0;
    this.#seqs.set(o.task, seq + 1);
    const op = { run: this.#header.run, task: o.task, seq };
    const binding = this.#header.bindings.find((b) => b.effect === effect);
    if (binding === undefined) {
      throw new JournalError("not-durable", `${effect} has no durable binding`);
    }
    const input = await inputDigest(effect, operation, args).catch((error: unknown) => {
      const why = error instanceof Error ? error.message : String(error);
      throw new JournalError(
        "not-durable",
        `${effect}.${operation} (${showId(op)}) cannot be journaled: ${why}; bind it to an isolated host operation`,
      );
    });
    const { version, class: kind } = binding;
    const recovered = await this.#settle(h, {
      record: "request",
      op,
      effect,
      operation,
      binding: version,
      input,
      args,
    });
    const id = showId(op);
    const shown: PendingOperation = Object.freeze({
      id,
      correlation: `${id}@${input}`,
      effect,
      ...(types === undefined ? {} : { types }),
      op: operation,
      args,
      binding: Object.freeze({ version, class: kind }),
      attempts: 0,
      recovered,
      ...(o.span === undefined ? {} : { span: o.span }),
    });
    this.#pending.push({ token: o.token, op, input, shown });
  }

  /** Check or store the outcome before anyone hears of it. */
  async #finish(h: History, outcome: Outcome): Promise<Status> {
    this.#execution = null;
    this.#pending = [];
    if (!this.#readOnly || h.left) await this.#settle(h, { record: "terminal", ...outcome });
    const more = h.take();
    if (more !== null) throw h.diverge(more[0], "the end of the run");
    return Object.freeze({ status: "finished", ...outcome });
  }
}
