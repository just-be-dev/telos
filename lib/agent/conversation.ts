// The host side of conversation.telos: keeps a conversation in stores that only grow, and goes on with it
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
import { err, errorValue, Variant, type Value } from "../../src/values.ts";
import { RecordValue } from "../../src/wasm/runtime.ts";

/** Answers the operations of an effect. */
export type Handlers = Readonly<Record<string, (...args: ReadonlyArray<Value>) => unknown>>;

/** An entry of conversation.telos in the JSON of its codec: its name, and what it holds. */
export type Entry = Readonly<Record<string, ReadonlyArray<unknown>>>;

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
}

/** How often an operation is sent that never comes back. It may be what ends the process. */
const TRIES = 3;
const INTERRUPTED = "Interrupted@conversation";

const bytes = (value: unknown): Uint8Array => new TextEncoder().encode(JSON.stringify(value));
const parsed = async <A>(store: Store): Promise<ReadonlyArray<A>> =>
  (await store.records()).map((record): A => JSON.parse(new TextDecoder().decode(record)));

/** What `open` of conversation.telos gave. */
function added(value: Value): { next: Variant; whole: boolean; entries: ReadonlyArray<Value> } {
  const { next, whole, entries } = value instanceof RecordValue ? value.fields : {};
  if (next instanceof Variant && Array.isArray(entries)) {
    return { next, whole: whole === true, entries };
  }
  throw new TelosError("host", "Expected what `open` of conversation.telos gives");
}

/** One worker on a conversation. Of two workers only one can add each step to the log. */
export class Conversation {
  readonly #options: ConversationOptions;
  /** The step that this worker is at, and the artifact that runs it. */
  #run: DurableRun | undefined;
  #source = "";

  constructor(options: ConversationOptions) {
    this.#options = options;
  }

  log(): Promise<ReadonlyArray<Commit>> {
    return parsed(this.#options.stores("log"));
  }

  /** Leave a message. One whose `id` was there before is dropped. */
  async tell(message: Message): Promise<void> {
    const inbox = this.#options.stores("inbox");
    for (;;) {
      // oxlint-disable no-await-in-loop -- until nobody else gets in between
      const before = await parsed<Message>(inbox);
      if (before.some(({ id }) => id === message.id)) return;
      try {
        await inbox.append(before.length, bytes(message));
        return;
      } catch (error) {
        if (!(error instanceof StoreConflict)) throw error;
      }
      // oxlint-enable no-await-in-loop
    }
  }

  /** Go on until there's nothing to do, or nothing without somebody else. */
  async go(): Promise<Standing> {
    for (;;) {
      // oxlint-disable no-await-in-loop -- one step after the other
      const log = await this.log();
      const journal = await this.#journal(log.length);
      if (journal.next === 0) {
        const heard = await this.#unheard(log);
        if (heard.length === 0 && log.at(-1)?.again !== true) return { status: "rest" };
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
  }

  /**
   * Give up the step that is under way. The model hears that its calls were interrupted, and the
   * program of today goes on. Nothing that was sent is taken back.
   */
  async giveUp(): Promise<void> {
    const log = await this.log();
    const journal = await this.#journal(log.length);
    if (journal.next === 0) return;
    await this.#start(log, journal.name(journal.next), await this.#unheard(log), true);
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

  /** The messages that aren't in the log. Those for later only when the agent has nothing to do. */
  async #unheard(log: ReadonlyArray<Commit>): Promise<ReadonlyArray<Message>> {
    const heard = log.flatMap(({ entries }) => entries.map((entry) => entry["Heard"]?.[0]));
    const ids = new Set(heard);
    const left = (await parsed<Message>(this.#options.stores("inbox"))).filter(
      ({ id }) => !ids.has(id),
    );
    const now = left.filter(({ when }) => when !== "later");
    return now.length > 0 || log.at(-1)?.again === true ? now : left.slice(0, 1);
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
    const entries = log.slice(from).flatMap((commit) => commit.entries);
    const turn = new RecordValue({
      log: entries.map((entry) => parseJson(JSON.stringify(entry))),
      heard: heard.map(({ id, text }) => new RecordValue({ id, text })),
      lost,
    });
    const { program, stores } = this.#options;
    const bindings = this.#bindings(program);
    this.#source = program.version.source;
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
    const sent = new Map<string, Promise<void>>();
    let held: Standing | undefined;
    while (run.status.status === "waiting" && held === undefined) {
      for (const operation of run.pending) {
        if (operation.binding.class === "wait" || sent.has(operation.id)) continue;
        const answering = this.#answer(run, operation).then((standing) => {
          sent.delete(operation.id);
          held ??= standing;
        });
        // If one fails this worker is out, and nobody listens to the others.
        answering.catch(() => undefined);
        sent.set(operation.id, answering);
      }
      if (sent.size === 0) return { status: "waiting", operations: run.pending };
      // oxlint-disable-next-line no-await-in-loop -- an answer can bring new operations
      await Promise.race(sent.values());
    }
    await Promise.all(sent.values());
    if (held !== undefined) return held;
    const { status } = run;
    if (status.status !== "finished") return this.#finish(at);
    if (status.outcome !== "done") {
      return { status: "held", reason: status.outcome === "failed" ? status.message : "cancelled" };
    }
    const { next, whole, entries } = added(status.value);
    if (next.tag === "Hold") return { status: "held", reason: String(next.fields[0]) };
    const commit: Commit = {
      program: this.#source,
      entries: entries.map((entry): Entry => JSON.parse(printJson(entry))),
      whole,
      again: next.tag === "Again",
    };
    this.#run = undefined;
    await this.#options.stores("log").append(at, bytes(commit));
    return undefined;
  }

  /** Send one operation, or find out what became of it. */
  async #answer(run: DurableRun, operation: PendingOperation): Promise<Standing | undefined> {
    const { effect, op, args, attempts, binding, correlation } = operation;
    if (attempts > 0 && binding.class === "command") {
      const found = await this.#options.find?.(operation);
      try {
        await run.answer(correlation, found ?? err(errorValue(INTERRUPTED)));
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
    const handler = this.#options.host[effect]?.[op];
    if (handler === undefined) {
      return { status: "held", reason: `Nothing answers ${effect}.${op}`, operation };
    }
    await run.beginDispatch(correlation);
    await run.answer(correlation, await handler(...args));
    return undefined;
  }
}

/** Copy the first `steps` steps of a conversation. The plugins' states are in them. */
export async function fork(from: Store, to: Store, steps: number): Promise<void> {
  for (const [index, record] of (await from.records()).slice(0, steps).entries()) {
    // oxlint-disable-next-line no-await-in-loop -- a store takes them in order
    await to.append(index, record);
  }
}
