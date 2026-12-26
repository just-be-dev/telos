// The host side of `open` in agent.telos: keeps a conversation in stores that only grow, and goes on with it
// whoever was lost. The log has one record for each step. Each step has a journal of its own, which only
// matters until the step is in the log.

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
import { RecordValue } from "../../src/wasm/runtime.ts";
import { MODEL, type Sent } from "./host.ts";

/** Answers the operations of an effect. After its arguments each gets a `Sent`. */
export type Handlers = Readonly<Record<string, (...args: ReadonlyArray<never>) => unknown>>;

/** An entry of agent.telos in the JSON of its codec: its name, and what it holds. */
export interface Entry {
  readonly Heard?: readonly [id: string, text: string];
  readonly Said?: { readonly text: string; readonly thinking: string };
  readonly Done?: readonly [id: string, answer: unknown];
  readonly Spent?: Readonly<
    Record<"input" | "output" | "cache_read" | "cache_write" | "dollars", number>
  >;
  readonly Stopped?: string;
  readonly Ended?: string;
  readonly [other: string]: unknown;
}

/** What a step added to the log. */
export interface Commit {
  /** The artifact of the program that did it. */
  readonly program: string;
  readonly entries: ReadonlyArray<Entry>;
  /** Later steps only need the log from here. */
  readonly whole: boolean;
  /** Whether there's another step to do. */
  readonly again: boolean;
}

export interface Message {
  readonly id: string;
  readonly text: string;
  /** `now`: at the next step (unless it says otherwise). `later`: once the agent has answered. */
  readonly when?: "now" | "later";
}

/** A person stopped the run that was under way then. It's in the inbox, so a crash doesn't undo it. */
interface Stop {
  readonly id: string;
  readonly stop: true;
}

/** What `watch` hears of the step under way. None of it is stored, but for `added`. */
export type Event =
  /** An operation goes out. With an `id` that was there before, what it wrote starts over. */
  | {
      readonly type: "sent";
      readonly id: string;
      readonly attempt: number;
      readonly operation: PendingOperation;
    }
  | { readonly type: "wrote"; readonly id: string; readonly piece: string }
  | { readonly type: "answered"; readonly id: string }
  /** Nobody wants its answer any more. */
  | { readonly type: "withdrawn"; readonly id: string }
  | { readonly type: "added"; readonly step: number; readonly commit: Commit };

export type Standing =
  /** It has answered, or given up, and the next message goes on. */
  | { readonly status: "rest" }
  /** `pause` stopped it between two steps. */
  | { readonly status: "paused" }
  /** The step waits for answers that don't come from a handler, such as a person's. */
  | { readonly status: "waiting"; readonly operations: ReadonlyArray<PendingOperation> }
  /** It can't go on by itself. `settle`, `giveUp` or another program can help. */
  | { readonly status: "held"; readonly reason: string; readonly operation?: PendingOperation };

export interface ConversationOptions {
  /** The store of a name, always the same one: `log`, `inbox`, and `step-3.0` for each step. */
  readonly stores: (name: string) => Store;
  /** The program for new steps. */
  readonly program: DurableProgram;
  /** The ones before it, for a step that was under way when the program changed. */
  readonly older?: ReadonlyArray<DurableProgram>;
  /** What answers the effects of the program. An effect that is missing here waits for `settle`. */
  readonly host: Readonly<Record<string, Handlers>>;
  /** An effect that isn't here is a command: it isn't sent twice. */
  readonly bindings?: Bindings;
  /**
   * Finds out what became of a command that may have been sent before its worker was lost, by its id.
   * `undefined`: nobody can tell.
   */
  readonly find?: (operation: PendingOperation) => Promise<Value | undefined> | Value | undefined;
  /** Asked before each step. */
  readonly pause?: () => boolean;
  /** Hears what the worker does while it does it, such as the text of the model as it's written. */
  readonly watch?: (event: Event) => void;
}

/** How often an operation is sent that never comes back. It may be what ends the process. */
const TRIES = 3;
const INTERRUPTED = "Interrupted@agent";

/** The operations that `go` answers by itself, from the inbox. */
const SIGNALS = "Signals@agent";

const bytes = (value: unknown): Uint8Array => new TextEncoder().encode(JSON.stringify(value));
const texts = async (store: Store): Promise<ReadonlyArray<string>> =>
  (await store.records()).map((record) => new TextDecoder().decode(record));
const parsed = async <A>(store: Store): Promise<ReadonlyArray<A>> =>
  (await texts(store)).map((text): A => JSON.parse(text));

/** The entries in the text of a commit, for the program. In JavaScript 1.0 would become 1, which is an Int. */
function entriesOf(commit: string): ReadonlyArray<Value> {
  const held = (value: Value): ReadonlyArray<Value> =>
    value instanceof Variant && Array.isArray(value.fields[0]) ? value.fields[0] : [];
  return held(parseJson(commit)).flatMap((member) =>
    member instanceof Tuple && member.items[0] === "entries" ? held(member.items[1]) : [],
  );
}

/** What `open` of agent.telos gave. */
function added(value: Value): { next: Variant; whole: boolean; entries: ReadonlyArray<Value> } {
  const { next, whole, entries } = value instanceof RecordValue ? value.fields : {};
  if (next instanceof Variant && Array.isArray(entries)) {
    return { next, whole: whole === true, entries };
  }
  throw new TelosError("host", "Expected what `open` of agent.telos gives");
}

/** The ids of the messages in a `Turn`. */
function heardOf(turn: unknown): ReadonlyArray<string> {
  const heard = turn instanceof RecordValue ? turn.fields["heard"] : undefined;
  if (!Array.isArray(heard)) return [];
  return heard.map((one) => String(one instanceof RecordValue ? one.fields["id"] : ""));
}

/** One worker on a conversation. Of two workers only one can add each step to the log. */
export class Conversation {
  readonly #options: ConversationOptions;
  /** The step that this worker is at, and the artifact that runs it. */
  #run: DurableRun | undefined;
  #source = "";
  /** The ids of the messages that the step got. */
  #during: ReadonlyArray<string> = [];
  /** What was sent and has no answer yet, by its id. */
  readonly #sent = new Map<string, { readonly stop: AbortController; written: string }>();
  #going: Promise<Standing> | undefined;
  /** Ends the wait of `#finish`, to look at the inbox. */
  #wake: () => void = () => undefined;

  constructor(options: ConversationOptions) {
    this.#options = options;
  }

  log(): Promise<ReadonlyArray<Commit>> {
    return parsed(this.#options.stores("log"));
  }

  /** Leave a message. One whose `id` was there before is dropped. */
  tell(message: Message): Promise<void> {
    return this.#leave(message);
  }

  /**
   * Stop the run that is under way, also in the middle of a step. Calls without an answer count as
   * interrupted. What waited in the inbox stays there until the next message. At rest this does nothing.
   */
  stop(id: string): Promise<void> {
    return this.#leave({ id, stop: true });
  }

  /** Look at the inbox again. Needed if another process put something there. */
  wake(): void {
    this.#wake();
  }

  async #leave(message: Message | Stop): Promise<void> {
    const inbox = this.#options.stores("inbox");
    for (;;) {
      // oxlint-disable no-await-in-loop -- until nobody else gets in between
      const before = await parsed<Message | Stop>(inbox);
      if (before.some(({ id }) => id === message.id)) break;
      try {
        await inbox.append(before.length, bytes(message));
        break;
      } catch (error) {
        if (!(error instanceof StoreConflict)) throw error;
      }
      // oxlint-enable no-await-in-loop
    }
    this.wake();
  }

  /** Go on until there's nothing to do, or nothing without somebody else. */
  async go(): Promise<Standing> {
    while (this.#going !== undefined) {
      this.wake();
      // oxlint-disable-next-line no-await-in-loop -- one after the other
      await this.#going.catch(() => undefined);
    }
    this.#going = this.#on();
    try {
      return await this.#going;
    } finally {
      this.#going = undefined;
    }
  }

  async #on(): Promise<Standing> {
    for (;;) {
      // oxlint-disable no-await-in-loop -- one step after the other
      const log = await this.log();
      const journal = await this.#journal(log.length);
      if (journal.next === 0) {
        const { heard, again } = await this.#inbox(log);
        if (heard.length === 0 && !again) return { status: "rest" };
        if (this.#options.pause?.() === true) return { status: "paused" };
        await this.#start(log, journal.name(0), heard, false);
      } else {
        const refused = await this.#recover(journal.name(journal.next - 1));
        if (refused !== undefined) return refused;
      }
      try {
        const standing = await this.#finish(log.length);
        if (standing !== undefined) return standing;
      } catch (error) {
        // As if this worker was lost. The next `go` starts from the stores.
        this.#run = undefined;
        for (const { stop } of this.#sent.values()) stop.abort();
        this.#sent.clear();
        throw error;
      }
      // oxlint-enable no-await-in-loop
    }
  }

  /** Answer an operation that `go` was waiting for, or held at. Call `go` after it. */
  async settle(id: string, value: Value): Promise<void> {
    const log = await this.log();
    const journal = await this.#journal(log.length);
    if (journal.next > 0) await this.#recover(journal.name(journal.next - 1));
    const operation = this.#run?.pending.find((o) => o.id === id);
    if (operation === undefined) throw new TelosError("host", `${id} waits for nothing`);
    await this.#run?.answer(operation.correlation, value);
    this.#withdraw();
    this.wake();
  }

  /**
   * Give up the step that is under way. The model hears that its calls were interrupted, and the
   * program of today goes on. Nothing that was sent is taken back.
   */
  async giveUp(): Promise<void> {
    const log = await this.log();
    const journal = await this.#journal(log.length);
    if (journal.next === 0) return;
    const { heard } = await this.#inbox(log);
    await this.#start(log, journal.name(journal.next), heard, true);
  }

  // --- a step ----------------------------------------------------------------------------

  /** The journals of step `at`: a new one each time that the step was given up. */
  async #journal(at: number): Promise<{ next: number; name: (n: number) => string }> {
    const name = (n: number): string => `step-${at}.${n}`;
    let next = 0;
    // oxlint-disable-next-line no-await-in-loop -- the first one that isn't there
    while ((await this.#options.stores(name(next)).records()).length > 0) next++;
    return { next, name };
  }

  /**
   * What the inbox means for the step after `log`, or for the one that has heard `during`.
   *
   * A stop is for the run that was under way: it ends with the first message after the stop that somebody
   * heard. Until then the messages from before it wait.
   */
  async #inbox(
    log: ReadonlyArray<Commit>,
    during: ReadonlyArray<string> = [],
  ): Promise<{
    readonly stop: string | undefined;
    /** Whether somebody said something since the model's last reply. */
    readonly spoken: boolean;
    readonly heard: ReadonlyArray<Message>;
    readonly again: boolean;
  }> {
    const inbox = await parsed<Message | Stop>(this.#options.stores("inbox"));
    const entries = log.flatMap((commit) => commit.entries);
    const logged = new Set(entries.map((entry) => entry.Heard?.[0]));
    const known = (id: string): boolean => logged.has(id) || during.includes(id);
    const at = inbox.findLastIndex((left) => "stop" in left);
    const after = at < 0 || inbox.slice(at).some((left) => !("stop" in left) && known(left.id));
    const last = after ? undefined : inbox[at]?.id;
    const done = last !== undefined && entries.some((entry) => entry.Stopped === last);
    const again = log.at(-1)?.again === true;
    const stop = done || (!again && during.length === 0) ? undefined : last;

    const left = inbox.filter((m): m is Message => !("stop" in m) && !logged.has(m.id));
    const now = left.filter(({ when }) => when !== "later");
    const blocked = (m: Message): boolean => last !== undefined && inbox.indexOf(m) < at;
    // The calls that are open have to be cut short before anything is heard.
    if (stop !== undefined) return { stop, spoken: false, heard: [], again };
    const heard = again || !now.every(blocked) ? now : left.filter((m) => !blocked(m)).slice(0, 1);
    return { stop, spoken: now.length > 0, heard, again };
  }

  async #start(
    log: ReadonlyArray<Commit>,
    name: string,
    heard: ReadonlyArray<Message>,
    lost: boolean,
  ): Promise<void> {
    const from = Math.max(
      0,
      log.findLastIndex(({ whole }) => whole),
    );
    const commits = (await texts(this.#options.stores("log"))).slice(from, log.length);
    const turn = new RecordValue({
      log: commits.flatMap(entriesOf),
      heard: heard.map(({ id, text }) => new RecordValue({ id, text })),
      lost,
    });
    const { program, stores } = this.#options;
    const bindings = this.#bindings(program);
    this.#source = program.version.source;
    this.#during = heard.map(({ id }) => id);
    this.#run = await DurableRun.start(program, stores(name), {
      run: name,
      args: [turn],
      bindings,
    });
  }

  /** Go on with a step from its journal, with the program that began it. */
  async #recover(name: string): Promise<Standing | undefined> {
    if (this.#run?.run === name) return undefined;
    const { program, older = [], stores } = this.#options;
    const store = stores(name);
    const [first] = await store.records();
    const header = first === undefined ? undefined : decodeRecord(first);
    const source = header?.record === "header" ? header.program.source : "";
    const began = [program, ...older].find(({ version }) => version.source === source);
    if (began === undefined) {
      return { status: "held", reason: `the step under way needs the program ${source}` };
    }
    this.#source = source;
    this.#during = header?.record === "header" ? heardOf(header.args[0]) : [];
    try {
      this.#run = await DurableRun.recover(began, store, { bindings: this.#bindings(began) });
      return undefined;
    } catch (error) {
      if (!(error instanceof JournalError)) throw error;
      return { status: "held", reason: error.message };
    }
  }

  #bindings({ program }: DurableProgram): Bindings {
    const { bindings = {}, host } = this.#options;
    return Object.fromEntries(
      program.signature("main").requirements.map((effect) => [
        effect,
        bindings[effect] ?? {
          version: "v1",
          class: Object.hasOwn(host, effect) ? "command" : "wait",
        },
      ]),
    );
  }

  /** Answer what the step asks, all at the same time, and put its outcome in the log. */
  async #finish(at: number): Promise<Standing | undefined> {
    const run = this.#run;
    if (run === undefined) throw new TelosError("host", "There is no step under way");
    const answering = new Map<string, Promise<void>>();
    let held: Standing | undefined;
    while (run.status.status === "waiting") {
      const woken = new Promise<void>((resolve) => (this.#wake = resolve));
      // The signals come first: after a stop nothing new is sent.
      // oxlint-disable-next-line no-await-in-loop -- an answer can bring new operations
      if (await this.#signal(run)) continue;
      for (const operation of held === undefined ? run.pending : []) {
        const { id, binding } = operation;
        if (binding.class === "wait" || answering.has(id)) continue;
        const one = this.#answer(run, operation).then((standing) => {
          answering.delete(id);
          held ??= standing;
        });
        // If one fails this worker is out, and nobody listens to the others.
        one.catch(() => undefined);
        answering.set(id, one);
      }
      // One that was withdrawn may never come back.
      const wanted = run.pending.flatMap(({ id }) => answering.get(id) ?? []);
      if (wanted.length === 0) return held ?? { status: "waiting", operations: asked(run) };
      // oxlint-disable-next-line no-await-in-loop -- an answer can bring new operations
      await Promise.race([woken, ...wanted]);
    }
    const { status } = run;
    if (status.outcome !== "done") {
      return { status: "held", reason: status.outcome === "failed" ? status.message : "cancelled" };
    }
    const { next, whole, entries } = added(status.value);
    if (next.tag === "Hold") return { status: "held", reason: String(next.fields[0]) };
    const about = JSON.stringify({ program: this.#source, whole, again: next.tag === "Again" });
    const text = `${about.slice(0, -1)},"entries":[${entries.map(printJson).join(",")}]}`;
    this.#run = undefined;
    await this.#options.stores("log").append(at, new TextEncoder().encode(text));
    this.#options.watch?.({ type: "added", step: at, commit: JSON.parse(text) });
    return undefined;
  }

  /** Answer the first signal that's due. */
  async #signal(run: DurableRun): Promise<boolean> {
    const signals = run.pending.filter(({ effect }) => effect === SIGNALS);
    if (signals.length === 0) return false;
    const { stop, spoken } = await this.#inbox(await this.log(), this.#during);
    const due = signals.find(({ op }) => (op === "Halted" ? stop !== undefined : spoken));
    // An answer that came in between may have withdrawn it.
    if (due === undefined || !run.pending.some(({ id }) => id === due.id)) return false;
    const model = run.pending.find(({ effect }) => effect === MODEL);
    const written = this.#sent.get(model?.id ?? "")?.written ?? "";
    await run.answer(due.correlation, due.op === "Halted" ? new Tuple([stop, written]) : UNIT);
    this.#withdraw();
    return true;
  }

  /** Stop what the step doesn't want any more. */
  #withdraw(): void {
    for (const { id } of this.#run?.takeWithdrawn() ?? []) {
      const sent = this.#sent.get(id);
      if (sent === undefined) continue;
      this.#sent.delete(id);
      sent.stop.abort();
      this.#options.watch?.({ type: "withdrawn", id });
    }
  }

  /** Send one operation, or find out what became of it. */
  async #answer(run: DurableRun, operation: PendingOperation): Promise<Standing | undefined> {
    try {
      return await this.#send(run, operation);
    } catch (error) {
      // It was withdrawn in the meantime, and nobody wants to know.
      const stale = error instanceof JournalError && error.kind === "stale";
      if (stale && !run.pending.some(({ id }) => id === operation.id)) return undefined;
      throw error;
    }
  }

  async #send(run: DurableRun, operation: PendingOperation): Promise<Standing | undefined> {
    const { id, effect, op, args, attempts, binding, correlation } = operation;
    const { find, host, watch } = this.#options;
    const wanted = (): boolean => run.pending.some((o) => o.id === id);
    if (attempts > 0 && binding.class === "command") {
      const found = await find?.(operation);
      if (!wanted()) return undefined;
      try {
        await run.answer(correlation, found ?? err(errorValue(INTERRUPTED)));
        this.#withdraw();
        return undefined;
      } catch (error) {
        if (!(error instanceof JournalError) || error.kind !== "refused") throw error;
        const reason = `${effect}.${op} may have been done, and it can't say so`;
        return { status: "held", reason, operation };
      }
    }
    if (attempts >= TRIES) {
      const reason = `${effect}.${op} was sent ${attempts} times and never answered`;
      return { status: "held", reason, operation };
    }
    const handler = host[effect]?.[op];
    if (handler === undefined) {
      return { status: "held", reason: `Nothing answers ${effect}.${op}`, operation };
    }
    const attempt = await run.beginDispatch(correlation);
    const here = { stop: new AbortController(), written: "" };
    this.#sent.set(id, here);
    watch?.({ type: "sent", id, attempt, operation });
    const sent: Sent = {
      id,
      attempt,
      signal: here.stop.signal,
      write: (piece) => {
        if (here.stop.signal.aborted || this.#sent.get(id) !== here) return;
        here.written += piece;
        watch?.({ type: "wrote", id, piece });
      },
    };
    let value: unknown;
    try {
      value = await Reflect.apply(handler, undefined, [...args, sent]);
    } catch (error) {
      // What fails after it was withdrawn failed because of that.
      if (here.stop.signal.aborted) return undefined;
      throw error;
    }
    if (!wanted()) return undefined;
    await run.answer(correlation, value);
    this.#sent.delete(id);
    watch?.({ type: "answered", id });
    this.#withdraw();
    return undefined;
  }
}

/** What the step waits for, but for the signals, which come from the inbox. */
const asked = (run: DurableRun): ReadonlyArray<PendingOperation> =>
  run.pending.filter(({ effect }) => effect !== SIGNALS);

/** Copy the first `steps` steps of a conversation. The plugins' states are in them. */
export async function fork(from: Store, to: Store, steps: number): Promise<void> {
  for (const [index, record] of (await from.records()).slice(0, steps).entries()) {
    // oxlint-disable-next-line no-await-in-loop -- a store takes them in order
    await to.append(index, record);
  }
}
