// The jobs of an actor (`start` in lib/actor), for the object of actors.ts. Each is a durable run (src/journal): what it asked
// and was answered is stored, so after a crash it goes on from there.

import { TelosError } from "../../src/errors.ts";
import {
  decodeRecord,
  DurableRun,
  JournalError,
  StoreConflict,
  type Bindings,
  type DurableProgram,
  type PendingOperation,
  type Store,
} from "../../src/journal/index.ts";
import { parseJson, printJson } from "../../src/remote.ts";
import { err, errorValue, Tuple, UNIT, Variant, type Value } from "../../src/values.ts";
import { RecordValue, type HostFunctions } from "../../src/wasm/runtime.ts";

/** What the host of a job's effect gets after the arguments. */
export interface Sent {
  /** The id that the job was started with. */
  readonly job: string;
  /** The same one if it's sent again after a crash. It's no other request's, so a provider can tell by it. */
  readonly id: string;
  /** From 1. */
  readonly attempt: number;
  /** Aborted when nobody wants the answer any more. */
  readonly signal: AbortSignal;
}

export interface JobOptions {
  /** The function that takes a `Work`. */
  readonly work: string;
  /**
   * What to do about a request that a crash left without an answer. An `observation` is sent again, three times at most. A
   * `command` isn't, and the job gets an `Interrupted` if that's one of its answers. That's what an effect is that isn't here. A
   * `wait` is for what the object itself knows: it's answered at once, before anything else is sent.
   */
  readonly bindings?: Bindings;
  /** Finds out what became of such a command. `undefined`: nobody can tell. */
  readonly find?: (operation: PendingOperation) => Promise<Value | undefined> | Value | undefined;
}

/** What the jobs need of their object. */
interface Home {
  readonly storage: ObjectStorage;
  /** The object's id, which is part of the id of every request. */
  readonly id: string;
  readonly program: DurableProgram;
  readonly options: JobOptions;
  readonly effects: () => HostFunctions;
  readonly history: {
    readonly Length: () => bigint;
    readonly Entries: (from: number | bigint, to: number | bigint) => ReadonlyArray<Value>;
  };
  /** Stores the message that a job gave. Called in a transaction. */
  readonly done: (operation: string, args: string) => void;
  /** Stores a message to another actor. Called in a transaction. */
  readonly send: (actor: string, name: string, operation: string, args: string) => void;
  /** Stores that a job was given up. Called in a transaction. */
  readonly failed: (job: string, args: string, reason: string) => void;
  /** Goes on with what's stored. */
  readonly next: () => void;
}

/** A job, as it's stored under its id. */
interface Row {
  readonly number: number;
  readonly job: string;
  /** How often it had to begin anew. */
  readonly tries: number;
  /** How often its object was lost before the job came to wait for something. */
  readonly lost: number;
  /** It only waits, until then. */
  readonly until?: number;
}

/** What an actor's message does to its jobs, in this order. */
export type Order =
  | { readonly start: string; readonly job: string }
  | { readonly cancel: string }
  | { readonly notify: string; readonly source: string; readonly text: string };

const JOB = "job:";
/** The number of the last job, and of the last text for one. */
const NUMBER = "jobs";
/** Everything that's stored of a job besides its row. */
const OF = "work:";
const TRIES = 3;
/** Seconds after the first and the second time that a request failed. */
const PAUSES = [2, 10];

const WAIT = "Wait";
const ACTORS = "Actors@actor";
const HISTORY = "History@actor";
/** An `Interrupted` of lib/actor, of lib/agent or of the program itself. */
const INTERRUPTED = ["Interrupted@actor", "Interrupted@agent", "Interrupted"];

const padded = (n: number): string => String(n).padStart(16, "0");
const reasonOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

/** The job can't go on, whatever comes. */
class GivenUp extends TelosError {}

/** One that is under way here. */
interface Running {
  readonly number: number;
  readonly stop: AbortController;
  /** When the first `Sleep` of the job is over. */
  due: number;
  /** Has it look at what's stored again. */
  nudge: () => void;
}

export class Jobs {
  readonly #home: Home;
  readonly #running = new Map<string, Running>();
  /** The last job from before this life of the object. */
  readonly #old: number;
  /** The same for all jobs, so that a handler can keep something for the next request. */
  #effects: HostFunctions | undefined;

  constructor(home: Home) {
    this.#home = home;
    this.#old = home.storage.kv.get<number>(NUMBER) ?? 0;
  }

  get #host(): HostFunctions {
    return (this.#effects ??= this.#home.effects());
  }

  // --- in the transaction of a message

  store(orders: ReadonlyArray<Order>): void {
    const { kv } = this.#home.storage;
    for (const order of orders) {
      if ("start" in order) {
        this.#forget(order.start);
        const row: Row = { number: this.#number(), job: order.job, tries: 0, lost: 0 };
        kv.put(JOB + order.start, row);
      } else if ("cancel" in order) this.#forget(order.cancel);
      else {
        const row = kv.get<Row>(JOB + order.notify);
        if (row === undefined) continue;
        const note = `${OF}${padded(row.number)}:note:${padded(this.#number())}`;
        kv.put(note, [order.source, order.text]);
        const { until: _, ...awake } = row;
        kv.put(JOB + order.notify, awake);
      }
    }
  }

  /** Starts one again that was given up. */
  again(id: string, job: string): boolean {
    const { kv } = this.#home.storage;
    if (kv.get(JOB + id) !== undefined) return false;
    const row: Row = { number: this.#number(), job, tries: 1, lost: 0 };
    kv.put(JOB + id, row);
    return true;
  }

  forgetAll(): void {
    const { kv } = this.#home.storage;
    for (const [key] of Array.from(kv.list({ prefix: JOB }))) this.#forget(key.slice(JOB.length));
  }

  #forget(id: string): void {
    const { kv } = this.#home.storage;
    const row = kv.get<Row>(JOB + id);
    if (row === undefined) return;
    kv.delete(JOB + id);
    this.#clear(`${OF}${padded(row.number)}:`);
  }

  #clear(prefix: string): void {
    const { kv } = this.#home.storage;
    for (const [key] of Array.from(kv.list({ prefix }))) kv.delete(key);
  }

  #number(): number {
    const { kv } = this.#home.storage;
    const number = (kv.get<number>(NUMBER) ?? 0) + 1;
    kv.put(NUMBER, number);
    return number;
  }

  // --- after it

  /** Ends the jobs that were cancelled and goes on with the others. When to look again: `rescue` for one that's under way. */
  next(rescue: number): number {
    const { kv } = this.#home.storage;
    const now = Date.now();
    const rows = new Map(
      Array.from(kv.list<Row>({ prefix: JOB }), ([key, row]) => [key.slice(JOB.length), row]),
    );
    for (const [id, { number, stop }] of this.#running) {
      if (rows.get(id)?.number !== number) stop.abort();
    }
    let wake = Infinity;
    for (const [id, { until = 0, number }] of rows) {
      const running = this.#running.get(id);
      wake = Math.min(wake, until > now ? until : Math.min(rescue, running?.due ?? Infinity));
      if (until > now) continue;
      if (running?.number === number) running.nudge();
      // One that was cancelled ends first.
      else if (running === undefined) void this.#go(id, number);
    }
    return wake;
  }

  async #go(id: string, number: number): Promise<void> {
    const stop = new AbortController();
    const running: Running = { number, stop, due: Infinity, nudge: () => undefined };
    this.#running.set(id, running);
    try {
      await this.#work(id, running);
    } catch (error) {
      if (!running.stop.signal.aborted) this.#giveUp(id, number, error);
    }
    this.#running.delete(id);
    this.#home.next();
  }

  /** The row of a job, unless it was cancelled. */
  #row(id: string, number: number): Row | undefined {
    const row = this.#home.storage.kv.get<Row>(JOB + id);
    return row?.number === number ? row : undefined;
  }

  #change(id: string, number: number, change: Partial<Row>): void {
    const row = this.#row(id, number);
    if (row !== undefined) this.#home.storage.kv.put(JOB + id, { ...row, ...change });
  }

  #giveUp(id: string, number: number, error: unknown): void {
    const { storage, failed } = this.#home;
    const row = this.#row(id, number);
    if (row === undefined) return;
    console.error(`gave up on the job ${id}:`, error);
    storage.transactionSync(() => {
      this.#forget(id);
      failed(id, row.job, reasonOf(error));
    });
  }

  async #work(id: string, running: Running): Promise<void> {
    const { storage, done } = this.#home;
    const { number, stop } = running;
    const row = this.#row(id, number);
    if (row === undefined) return;
    if (number <= this.#old) {
      // It may be what ended the object.
      if (row.lost >= TRIES) throw new GivenUp("host", `its object was lost ${row.lost} times`);
      this.#change(id, number, { lost: row.lost + 1 });
    }
    // If the job ends the object, that must be on disk, and the message that started it.
    await storage.sync();
    const journal = new Journal(storage, `${OF}${padded(number)}:`, row.tries);
    const run = await this.#open(id, row, journal);
    // It has begun anew, so `next` comes again.
    if (run === undefined) return;
    if ((this.#row(id, number)?.lost ?? 0) > 0) this.#change(id, number, { lost: 0 });
    const ended = new Promise<void>((resolve) => {
      stop.signal.addEventListener("abort", () => resolve(), { once: true });
    });
    const answering = new Map<string, Answering>();
    try {
      while (run.status.status === "waiting" && !stop.signal.aborted) {
        const nudged = new Promise<void>((resolve) => (running.nudge = resolve));
        // oxlint-disable no-await-in-loop -- an answer can bring new requests
        if (await this.#answerAtOnce(id, run, journal, stop.signal)) continue;
        let until = Infinity;
        for (const operation of run.pending) {
          if (operation.effect === WAIT) {
            until = Math.min(until, journal.due(operation.id) ?? Infinity);
          } else if (!answering.has(operation.id)) {
            const here = new AbortController();
            const promise = this.#answer(run, operation, id, here.signal);
            // If one fails the job is given up, and nobody listens to the others.
            promise.catch(() => undefined);
            answering.set(operation.id, { stop: here, promise });
          }
        }
        const wanted = run.pending.flatMap((o) => answering.get(o.id)?.promise ?? []);
        // Also not if the object starts again.
        if (wanted.length === 0 && this.#row(id, number)?.until !== until) {
          this.#change(id, number, { until });
        }
        if (until !== running.due) {
          running.due = until;
          queueMicrotask(this.#home.next);
        }
        await Promise.race([nudged, ended, ...wanted]);
        // oxlint-enable no-await-in-loop
        for (const withdrawn of run.takeWithdrawn()) {
          answering.get(withdrawn.id)?.stop.abort();
          answering.delete(withdrawn.id);
        }
      }
    } finally {
      for (const { stop: here } of answering.values()) here.abort();
      if (run.status.status === "waiting") await run.release();
    }
    if (stop.signal.aborted || run.status.status === "waiting") return;
    const { operation, args } = messageOf(run.status);
    storage.transactionSync(() => {
      if (this.#row(id, number) === undefined) return;
      this.#forget(id);
      done(operation, args);
    });
  }

  /** Starts the job, or goes on with it. `undefined`: another program did the first part, so it begins anew. */
  async #open(id: string, row: Row, journal: Journal): Promise<DurableRun | undefined> {
    const { program, options, storage } = this.#home;
    const { requirements } = program.program.signature(options.work);
    const host = this.#host;
    const bindings = Object.fromEntries(
      requirements.map((effect) => {
        const own = effect === WAIT || effect === ACTORS || effect === HISTORY;
        if (!own && !Object.hasOwn(host, effect)) {
          throw new GivenUp("host", `nothing answers ${effect}`);
        }
        const binding = { version: "v1", class: own ? "wait" : "command" } as const;
        return [effect, options.bindings?.[effect] ?? binding];
      }),
    );
    if (journal.records().length === 0) {
      const work = new RecordValue({ job: parseJson(row.job), lost: row.tries > 0 });
      const run = `${this.#home.id}.${row.number}.${row.tries}`;
      return DurableRun.start(program, journal, {
        run,
        entry: options.work,
        args: [work],
        bindings,
      });
    }
    try {
      return await DurableRun.recover(program, journal, { bindings });
    } catch (error) {
      if (!(error instanceof JournalError) || error.kind !== "version") throw error;
      storage.transactionSync(() => {
        this.#clear(journal.prefix);
        this.#change(id, row.number, { tries: row.tries + 1, lost: 0 });
      });
      return undefined;
    }
  }

  /** Answers the first request that only needs what's stored. */
  async #answerAtOnce(
    job: string,
    run: DurableRun,
    journal: Journal,
    signal: AbortSignal,
  ): Promise<boolean> {
    const { storage, send } = this.#home;
    for (const { id, effect, op, args, binding, correlation } of run.pending) {
      let answer: Value | undefined;
      let also = (): void => undefined;
      if (effect === WAIT && op === "Sleep") {
        if (journal.dueIn(id, Number(args[0])) <= Date.now()) answer = UNIT;
      } else if (effect === WAIT) {
        const note = journal.noteFrom(String(args[0]));
        answer = note?.text;
        also = () => void storage.kv.delete(note?.key ?? "");
      } else if (effect === ACTORS && op === "Send") {
        const [actor, name, operation, json = UNIT] = args;
        answer = UNIT;
        also = () => send(String(actor), String(name), String(operation), printJson(json));
      } else if (effect === HISTORY) {
        const { Length, Entries } = this.#home.history;
        answer = op === "Length" ? Length() : Entries(Number(args[0]), Number(args[1]));
      } else if (binding.class === "wait") {
        const sent: Sent = { job, id, attempt: 1, signal };
        const handler = this.#host[effect]?.[op];
        if (typeof handler === "function") {
          // oxlint-disable-next-line no-await-in-loop -- only the first
          answer = await Reflect.apply(handler, undefined, [...args, sent]);
        }
      }
      if (answer === undefined) continue;
      // oxlint-disable-next-line no-await-in-loop -- only the first
      await journal.with(id, also, () => run.answer(correlation, answer));
      // It's on its way from here on.
      if (effect === ACTORS) this.#home.next();
      return true;
    }
    return false;
  }

  /** Has the host answer a request, or finds out what became of it. */
  async #answer(
    run: DurableRun,
    operation: PendingOperation,
    job: string,
    signal: AbortSignal,
  ): Promise<void> {
    const { id, effect, op, args, binding, correlation } = operation;
    const wanted = (): PendingOperation | undefined => run.pending.find((o) => o.id === id);
    const answer = async (value: unknown): Promise<void> => {
      if (wanted() !== undefined && !signal.aborted) await run.answer(correlation, value);
    };
    const handler = this.#host[effect]?.[op];
    if (typeof handler !== "function") {
      throw new GivenUp("host", `nothing answers ${effect}.${op}`);
    }
    let failure: unknown;
    for (let { attempts } = operation; ; attempts++) {
      // oxlint-disable no-await-in-loop -- one try after the other
      if (wanted() === undefined || signal.aborted) return undefined;
      if (attempts > 0 && binding.class !== "observation") {
        if (effect === ACTORS) return answer(err(errorValue("Abandoned")));
        const found = await this.#home.options.find?.(operation);
        if (found !== undefined) return answer(found);
        for (const name of INTERRUPTED) {
          try {
            return await answer(err(errorValue(name)));
          } catch (error) {
            if (!(error instanceof JournalError) || error.kind !== "refused") throw error;
          }
        }
        throw new GivenUp("host", `${effect}.${op} may have been done, and it can't say so`);
      }
      if (attempts >= TRIES) {
        const times = `${effect}.${op} was sent ${attempts} times`;
        const why = failure === undefined ? "it was never answered" : reasonOf(failure);
        throw new GivenUp("host", `${times}: ${why}`);
      }
      const pause = PAUSES[attempts - 1];
      if (pause !== undefined && failure !== undefined) {
        await new Promise((resolve) => setTimeout(resolve, pause * 1000));
      }
      if (wanted() === undefined || signal.aborted) return undefined;
      const attempt = await run.beginDispatch(correlation);
      const sent: Sent = { job, id, attempt, signal };
      let value: unknown;
      try {
        value = await Reflect.apply(handler, undefined, [...args, sent]);
      } catch (error) {
        console.error(`${effect}.${op} of the job ${job}:`, error);
        failure = error;
        continue;
      }
      return answer(value);
      // oxlint-enable no-await-in-loop
    }
  }
}

interface Answering {
  readonly stop: AbortController;
  readonly promise: Promise<void>;
}

/** The message that `perform` gave. */
const messageOf = (
  status: Exclude<DurableRun["status"], { readonly status: "waiting" }>,
): { readonly operation: string; readonly args: string } => {
  if (status.outcome === "failed") throw new GivenUp("host", status.message);
  const value = status.outcome === "done" ? status.value : undefined;
  if (value instanceof Variant && value.tag === "Ok" && value.fields[0] instanceof Tuple) {
    const [operation, json = UNIT] = value.fields[0].items;
    return { operation: String(operation), args: printJson(json) };
  }
  const why = value instanceof Variant ? value.toString() : "it was cancelled";
  throw new GivenUp("host", `the job can't be read: ${why}`);
};

/** What's stored of one job, and the journal of its try. */
class Journal implements Store {
  readonly prefix: string;
  readonly #of: string;
  readonly #storage: ObjectStorage;
  /** What is stored together with the answer to a request. */
  #also: { readonly id: string; readonly run: () => void } | undefined;

  constructor(storage: ObjectStorage, of: string, tries: number) {
    this.#storage = storage;
    this.#of = of;
    this.prefix = `${of}try:${padded(tries)}:`;
  }

  records(): ReadonlyArray<Uint8Array> {
    const { kv } = this.#storage;
    return Array.from(kv.list<Uint8Array>({ prefix: `${this.prefix}journal:` }), ([, r]) => r);
  }

  append(index: number, record: Uint8Array): void {
    const { kv } = this.#storage;
    const key = `${this.prefix}journal:${padded(index)}`;
    if (kv.get(key) !== undefined) throw new StoreConflict(index);
    const also = this.#also;
    this.#storage.transactionSync(() => {
      kv.put(key, record);
      if (also === undefined) return;
      const made = decodeRecord(record);
      if (made.record !== "answered") return;
      const { run, task, seq } = made.op;
      if (`${run}/${task}/${seq}` === also.id) also.run();
    });
  }

  /** Has `also` happen in the write that stores the answer to `id`. */
  async with<A>(id: string, also: () => void, answer: () => Promise<A>): Promise<A> {
    this.#also = { id, run: also };
    try {
      return await answer();
    } finally {
      this.#also = undefined;
    }
  }

  /** When a `Sleep` is over. */
  due(id: string): number | undefined {
    return this.#storage.kv.get<number>(`${this.prefix}due:${id}`);
  }

  /** The same, for one that may have just begun. */
  dueIn(id: string, seconds: number): number {
    const before = this.due(id);
    if (before !== undefined) return before;
    const due = Date.now() + seconds * 1000;
    this.#storage.kv.put(`${this.prefix}due:${id}`, due);
    return due;
  }

  /** The first text from `source` that the job didn't get yet. */
  noteFrom(source: string): { readonly key: string; readonly text: string } | undefined {
    const notes = this.#storage.kv.list<readonly [string, string]>({ prefix: `${this.#of}note:` });
    for (const [key, [from, text]] of notes) if (from === source) return { key, text };
    return undefined;
  }
}
