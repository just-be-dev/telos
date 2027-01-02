// The actors of a Telos program (lib/actor) as Durable Objects ("telos-js/worker/actors"): one for each name.
//
//   import * as app from "./app.telos.js";
//   import { worker } from "telos-js/worker";
//   import { actor, places } from "telos-js/worker/actors";
//
//   export class Room extends actor(app, "rooms") {} // bound as `Room`
//   export default worker(app, places);
//
// An object takes one message at a time. What a message leaves is stored together once it is done: the state, the timers it
// set and the messages it sent. Only then do its answers and those messages leave.
//
// A message that was sent is stored by whoever gets it before the sender forgets it. It can come twice, so a sender numbers
// its messages, and an object keeps the last number that it took from each.

import { DurableObject } from "cloudflare:workers";
import { compiled, type CompiledModule } from "../../src/compiled.ts";
import { TelosError } from "../../src/errors.ts";
import { durable } from "../../src/journal/index.ts";
import { parseJson, printJson } from "../../src/remote.ts";
import { UNIT, Variant, err, errorValue, ok, type Value } from "../../src/values.ts";
import { RecordValue, none, some, type HostFunctions } from "../../src/wasm/runtime.ts";
import { Jobs, type JobOptions, type Order } from "./jobs.ts";

export type { JobOptions, Sent } from "./jobs.ts";

/** What an object of `actor` does for others. */
interface Actor {
  /** Does a message, and gives its answer as JSON. `null`: there won't be one. */
  send(operation: string, args: string): Promise<string | null>;
  /** Stores a message, and does it after this. `from`: the object that sent it, and which of its messages this is. */
  leave(
    operation: string,
    args: string,
    from?: readonly [id: string, number: number],
  ): Promise<void> | void;
}

/** A stored timer: its key, and when it goes off. */
type Timer = readonly [key: string, due: number];

/** A message that was sent, as it's stored. `tries`: how often it has failed. */
interface Stored {
  readonly operation: string;
  readonly args: string;
  readonly tries: number;
  /** Not before then. */
  readonly due: number;
}

/** One that an actor sent and that hasn't arrived yet. */
interface Parcel {
  readonly actor: string;
  readonly name: string;
  readonly operation: string;
  readonly args: string;
}

/** A message that waits for its turn or its answer. */
interface Mail {
  readonly operation: string;
  readonly args: string;
  /** Whoever waits for the answer. */
  readonly caller?: {
    readonly answer: (text: string | null) => void;
    readonly fail: (error: unknown) => void;
  };
  readonly timer?: Timer;
  /** The key that it's stored under. */
  readonly stored?: string;
}

/** A message that was tried too often, or that the actor can't read. Or a job that can't go on. */
export interface Failed {
  readonly id: string;
  /** The operation of a message. */
  readonly operation?: string;
  /** The id that a job was started with. */
  readonly job?: string;
  /** The arguments of the message, or the job. */
  readonly args: string;
  readonly reason: string;
}

const STATE = "state";
/** The version of the state's shape, unless it's 0. */
const VERSION = "version";
const TIMER = "timer:";
/** The entries of the actor's log, from 0. */
const LOG = "log:";
/** How many there are. */
const LOGGED = "logged";
/** Messages that came and aren't done, in the order they came. */
const IN = "in:";
/** Messages that are on their way to others, in the order they were sent. */
const OUT = "out:";
/** How many messages the object has sent. */
const SENT = "sent";
/** The last number that came from an object. */
const SEEN = "seen:";
const FAILED = "failed:";
/** The key of the message or timer that is being done. Found when the object starts, it was lost in the middle of that. */
const DOING = "doing";

/** How often a message is tried, and how many seconds after it failed the first and the second time. */
const PAUSES = [2, 10];
/** An object that's lost in the middle of something is woken again after this. */
const RESCUE = 30_000;
const HOUR = 3_600_000;

/** The actor can't go on with its state, whatever the message. */
class Held extends TelosError {}
/** The actor doesn't have such a message. */
class Unknown extends TelosError {}

const numbered = (prefix: string, n: number | bigint): string =>
  prefix + String(n).padStart(16, "0");
/** The message that a timer sends. */
const fromTimer = (key: string): Stored => {
  const [operation, args]: [string, string] = JSON.parse(key.slice(TIMER.length));
  return { operation, args, tries: 0, due: 0 };
};
/** Two places in a list, whatever a program asks for. */
const within = (from: bigint | number, to: bigint | number): [number, number] => {
  const place = (n: bigint | number) => Math.min(Math.max(Number(n), 0), Number.MAX_SAFE_INTEGER);
  return [place(from), place(to)];
};
/** The entries of the log that are stored, from number `from` up to and without `to`. */
const logOf = (
  kv: ObjectState["storage"]["kv"],
  from: bigint | number,
  to: bigint | number,
): Array<string> => {
  const [start, end] = within(from, to);
  if (start >= end) return [];
  const some = kv.list<string>({ start: numbered(LOG, start), end: numbered(LOG, end) });
  return Array.from(some, ([, entry]) => entry);
};
const reasonOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

const has = (
  env: unknown,
  name: string,
): env is Record<string, { getByName(name: string): Actor }> =>
  typeof env === "object" && env !== null && name in env;

const object = (env: unknown, actor: string, name: string): Actor => {
  const found = has(env, actor) ? env[actor]?.getByName(name) : undefined;
  if (found === undefined) throw new TelosError("host", `nothing is bound as ${actor}`);
  return found;
};

/** Answers `Actors`: a message to an actor goes to the object that is bound under its name. */
export const places = (env: unknown): HostFunctions => ({
  "Actors@actor": {
    Call: async (actor: string, name: string, operation: string, args: Value) => {
      try {
        const answer = await object(env, actor, name).send(operation, printJson(args));
        if (typeof answer === "string") return ok(parseJson(answer));
      } catch (error) {
        console.error(`${actor} ${JSON.stringify(name)}, ${operation}:`, error);
      }
      return err(errorValue("Abandoned"));
    },
    Send: async (actor: string, name: string, operation: string, args: Value) => {
      await object(env, actor, name).leave(operation, printJson(args));
      return UNIT;
    },
  },
});

/**
 * The class of a Durable Object that does its messages with the actor `actorName` of `module`, a `pub let`, or with a function of
 * that name, which takes a `Letter`.
 * `effects` answers what the actor and its jobs ask of their host besides messages to other actors. `jobs` says how to do its
 * jobs, if it starts any.
 */
export const actor = <Env = unknown>(
  module: CompiledModule,
  actorName: string,
  effects: (env: Env, state: ObjectState) => HostFunctions = () => ({}),
  jobs?: JobOptions,
) => {
  const program = compiled(module);
  const entry = [`${actorName}.Receive`, actorName].find((f) => program.functions.includes(f));
  if (entry === undefined)
    throw new TelosError(
      "host",
      `the program has no actor ${actorName}, as a \`pub let\` or a function`,
    );
  const work = jobs === undefined ? undefined : { options: jobs, program: durable(module) };

  return class extends DurableObject<Env> implements Actor {
    readonly #line: Array<Mail> = [];
    #busy = false;
    /** Those whose answer comes later, by the id that a `Reply` holds. */
    readonly #waiting = new Map<bigint, Mail>();
    /** Never one that a state kept from an earlier life of this object. */
    #last = BigInt(Date.now()) * 1000n;
    /** The stored messages and timers that are in `#line`, or under way. */
    readonly #lined = new Set<string>();
    /** No stored message is tried before then, because the actor can't read its state. */
    #held = 0;
    /** The number of the last message that was there when the object started. */
    readonly #old: bigint;
    /** The actors that something is on its way to. */
    readonly #sending = new Set<string>();
    /** Those that couldn't be reached: when to try again, and how long to wait after that. */
    readonly #resend = new Map<string, { readonly at: number; readonly pause: number }>();
    readonly #jobs: Jobs | undefined;
    /** When the alarm goes off, as far as this life of the object knows. */
    #alarm = Infinity;

    constructor(ctx: ObjectState, env: Env) {
      super(ctx, env);
      const { kv } = ctx.storage;
      for (const [key] of kv.list({ prefix: IN })) {
        const id = BigInt(key.slice(IN.length));
        if (id > this.#last) this.#last = id;
      }
      this.#old = this.#last;
      if (work !== undefined) {
        this.#jobs = new Jobs({
          storage: ctx.storage,
          id: ctx.id.toString(),
          ...work,
          effects: () => ({ ...places(env), ...effects(env, ctx) }),
          history: this.#history([]),
          done: (operation, args) => this.#put({ operation, args }),
          send: (actor, name, operation, args) => this.#post([{ actor, name, operation, args }]),
          failed: (job, args, reason) => {
            kv.put(FAILED + numbered("", ++this.#last), { job, args, reason });
          },
          next: () => this.#next(),
        });
      }
      // It may be what ended the object. It keeps its place.
      const doing = kv.get<string>(DOING);
      if (doing !== undefined) this.#stumbled(doing, "its object was lost", 0);
      this.#next();
    }

    send(operation: string, args: string): Promise<string | null> {
      return new Promise((answer, fail) => {
        this.#line.push({ operation, args, caller: { answer, fail } });
        void this.#work();
      });
    }

    leave(operation: string, args: string, from?: readonly [id: string, number: number]): void {
      const { storage } = this.ctx;
      const { kv } = storage;
      if (from !== undefined && (kv.get<number>(SEEN + from[0]) ?? 0) >= from[1]) return;
      storage.transactionSync(() => {
        this.#put({ operation, args });
        if (from !== undefined) kv.put(SEEN + from[0], from[1]);
      });
      this.#next();
    }

    /** Stores a message, behind the others. */
    #put(message: { readonly operation: string; readonly args: string }): void {
      const letter: Stored = { ...message, tries: 0, due: 0 };
      this.ctx.storage.kv.put(numbered(IN, ++this.#last), letter);
    }

    /** Stores messages for others. */
    #post(parcels: ReadonlyArray<Parcel>): void {
      if (parcels.length === 0) return;
      const { kv } = this.ctx.storage;
      let sent = kv.get<number>(SENT) ?? 0;
      for (const parcel of parcels) kv.put(numbered(OUT, ++sent), parcel);
      kv.put(SENT, sent);
    }

    alarm(): void {
      this.#alarm = Infinity;
      this.#next();
    }

    /** What's in the actor's log, as JSON, from number `from` up to and without `to`. */
    log(from = 0, to = Infinity): ReadonlyArray<unknown> {
      return logOf(this.ctx.storage.kv, from, to).map((entry): unknown => JSON.parse(entry));
    }

    /** The messages that were given up. */
    failed(): ReadonlyArray<Failed> {
      return Array.from(
        this.ctx.storage.kv.list<Omit<Failed, "id">>({ prefix: FAILED }),
        ([key, left]) => ({
          id: key.slice(FAILED.length),
          ...left,
        }),
      );
    }

    /** Tries one of them again. False if it isn't there any more. */
    retry(id: string): boolean {
      const { storage } = this.ctx;
      const left = storage.kv.get<Failed>(FAILED + id);
      if (left === undefined) return false;
      const { operation, job, args } = left;
      const again = storage.transactionSync(() => {
        if (operation === undefined) {
          // Not if another one was started under that id.
          if (this.#jobs?.again(job ?? "", args) !== true) return false;
        } else {
          const letter: Stored = { operation, args, tries: 0, due: 0 };
          storage.kv.put(IN + id, letter);
        }
        return storage.kv.delete(FAILED + id);
      });
      this.#next();
      return again;
    }

    /** Goes on with everything that's stored, and sees to it that the object is woken for the rest. */
    #next(): void {
      const { kv } = this.ctx.storage;
      const now = Date.now();
      let wake = Infinity;
      const later = (key: string, due: number): boolean => {
        const at = Math.max(due, this.#held);
        // It's in line, so only a crash would leave it there.
        wake = Math.min(wake, at > now ? at : now + RESCUE);
        return at > now || this.#lined.has(key);
      };
      for (const [key, { operation, args, due }] of kv.list<Stored>({ prefix: IN })) {
        if (later(key, due)) continue;
        this.#lined.add(key);
        this.#line.push({ operation, args, stored: key });
      }
      for (const [key, due] of kv.list<number>({ prefix: TIMER })) {
        if (later(key, due)) continue;
        const { operation, args } = fromTimer(key);
        this.#lined.add(key);
        this.#line.push({ operation, args, timer: [key, due] });
      }
      for (const [, { actor, name }] of Array.from(kv.list<Parcel>({ prefix: OUT }))) {
        const at = this.#resend.get(JSON.stringify([actor, name]))?.at ?? 0;
        wake = Math.min(wake, at > now ? at : now + RESCUE);
        if (at <= now) this.#send(actor, name);
      }
      wake = Math.min(wake, this.#jobs?.next(now + RESCUE) ?? Infinity);
      if (wake < this.#alarm) {
        this.#alarm = wake;
        void this.ctx.storage.setAlarm(wake);
      }
      void this.#work();
    }

    /** Does what's in line, one after the other. */
    async #work(): Promise<void> {
      if (this.#busy || this.#line.length === 0) return;
      this.#busy = true;
      let next = false;
      for (let mail = this.#line.shift(); mail !== undefined; mail = this.#line.shift()) {
        const { stored, timer, caller } = mail;
        const key = stored ?? timer?.[0];
        try {
          // oxlint-disable-next-line no-await-in-loop -- one after the other
          if (key === undefined || this.#held <= Date.now()) await this.#deliver(mail, key);
        } catch (error) {
          if (caller !== undefined) caller.fail(error);
          else if (error instanceof Held) {
            this.#held = Date.now() + HOUR;
            this.ctx.storage.kv.delete(DOING);
            console.error(`${actorName} can't go on:`, error);
          } else if (key !== undefined) this.#stumbled(key, error);
        }
        if (key === undefined) continue;
        this.#lined.delete(key);
        next = true;
      }
      this.#busy = false;
      if (next) this.#next();
    }

    /**
     * A stored message or timer has failed. It's tried again in a while, `wait` seconds if that's given, and those behind it go
     * first. Or it's put aside, if it was tried often enough or can't be read.
     */
    #stumbled(key: string, error: unknown, wait?: number): void {
      const { storage } = this.ctx;
      const { kv } = storage;
      storage.transactionSync(() => {
        kv.delete(DOING);
        const kept = kv.get<Stored | number>(key);
        if (kept === undefined) return;
        const letter = typeof kept === "number" ? fromTimer(key) : kept;
        // From here on a timer is a message like any other.
        const id = typeof kept === "number" ? numbered("", ++this.#last) : key.slice(IN.length);
        kv.delete(key);
        const { operation, args, tries } = letter;
        const pause = error instanceof Unknown ? undefined : PAUSES[tries];
        console.error(`${actorName}, ${operation}:`, error);
        if (pause === undefined) {
          console.error(`${actorName} gave up on ${operation}`);
          kv.put(FAILED + id, { operation, args, reason: reasonOf(error) });
        } else {
          const due = Date.now() + (wait ?? pause) * 1000;
          kv.put(IN + id, { operation, args, tries: tries + 1, due });
        }
      });
    }

    /** `key`: where the message is stored, if it is. */
    async #deliver(mail: Mail, key?: string): Promise<void> {
      const { storage } = this.ctx;
      const { kv } = storage;
      // Set again, or the actor stopped, while this one was in line.
      if (mail.timer !== undefined && kv.get(mail.timer[0]) !== mail.timer[1]) return;
      if (key !== undefined) {
        kv.put(DOING, key);
        // One that may have ended the object before is only done once that's on disk. Nothing else has to wait for it.
        if (mail.stored === undefined || BigInt(mail.stored.slice(IN.length)) <= this.#old)
          await storage.sync();
      }
      const kept = kv.get<string>(STATE);
      const keptVersion = kv.get<number>(VERSION) ?? 0;
      let state = kept;
      let version = keptVersion;
      let stopped = false;
      let expected: ReadonlyArray<bigint> = [];
      const timers: Array<Timer> = [];
      const parcels: Array<Parcel> = [];
      const entries: Array<string> = [];
      const orders: Array<Order> = [];
      const answers = new Map<bigint, string>();
      const id = ++this.#last;
      const waiting = new Map(this.#waiting);
      if (mail.caller !== undefined) waiting.set(id, mail);

      const answer = (to: bigint, json: Value): Value => {
        const waits = waiting.has(to) && !answers.has(to);
        if (waits) answers.set(to, printJson(json));
        return new Variant("Resolution", waits ? "Delivered" : "Cancelled", []);
      };
      const context = {
        MessageId: () => id,
        Name: () => this.ctx.id.name ?? "",
        Load: () =>
          kept === undefined
            ? none
            : some(new RecordValue({ version: BigInt(keptVersion), state: parseJson(kept) })),
        Save: (saved: RecordValue) => {
          state = printJson(saved.fields.state ?? UNIT);
          version = Number(saved.fields.version);
          return UNIT;
        },
        RejectState: (reason: string) => {
          throw new Held("host", `the state that is kept doesn't fit ${actorName}: ${reason}`);
        },
        RejectMessage: (reason: string) => {
          throw new Unknown("host", `${mail.operation} doesn't fit ${actorName}: ${reason}`);
        },
        Reply: answer,
        PendingReplies: (ids: ReadonlyArray<bigint>) => {
          expected = ids;
          return UNIT;
        },
        Schedule: (seconds: bigint, operation: string, args: Value) => {
          const key = TIMER + JSON.stringify([operation, printJson(args)]);
          timers.push([key, Date.now() + Number(seconds) * 1000]);
          return UNIT;
        },
        Append: (entry: Value) => {
          entries.push(printJson(entry));
          return UNIT;
        },
        Start: (job: string, json: Value) => {
          if (this.#jobs === undefined) {
            throw new TelosError(
              "host",
              `nothing does the jobs of ${actorName}: give \`actor\` its \`work\``,
            );
          }
          orders.push({ start: job, job: printJson(json) });
          return UNIT;
        },
        Cancel: (job: string) => {
          orders.push({ cancel: job });
          return UNIT;
        },
        Notify: (job: string, source: string, text: string) => {
          orders.push({ notify: job, source, text });
          return UNIT;
        },
        Stop: () => {
          stopped = true;
          return UNIT;
        },
      };
      const letter = new RecordValue({
        operation: mail.operation,
        arguments: parseJson(mail.args),
        id,
      });
      const now = await program.run(entry, [letter], {
        "Actors@actor": {
          ...places(this.env)["Actors@actor"],
          Send: (actor: string, name: string, operation: string, args: Value) => {
            parcels.push({ actor, name, operation, args: printJson(args) });
            return UNIT;
          },
        },
        ...effects(this.env, this.ctx),
        "ActorContext@actor": context,
        "History@actor": this.#history(entries),
      });
      if (now instanceof Variant && now.tag === "Some") answer(id, now.fields[0] ?? UNIT);

      storage.transactionSync(() => {
        if (state !== undefined && state !== kept) kv.put(STATE, state);
        if (version !== keptVersion) kv.put(VERSION, version);
        if (mail.timer !== undefined) kv.delete(mail.timer[0]);
        if (mail.stored !== undefined) kv.delete(mail.stored);
        for (const [key, due] of timers) kv.put(key, due);
        let logged = kv.get<number>(LOGGED) ?? 0;
        for (const entry of entries) kv.put(numbered(LOG, logged++), entry);
        if (entries.length > 0) kv.put(LOGGED, logged);
        this.#jobs?.store(orders);
        // What was sent to it or by it isn't its own to forget.
        if (stopped) {
          kv.delete(STATE);
          kv.delete(VERSION);
          kv.delete(LOGGED);
          this.#jobs?.forgetAll();
          for (const prefix of [TIMER, LOG]) {
            for (const [key] of Array.from(kv.list({ prefix }))) kv.delete(key);
          }
        }
        this.#post(parcels);
      });
      if (timers.length + parcels.length + orders.length > 0 || stopped) this.#next();
      this.#waiting.clear();
      for (const [to, waits] of waiting) {
        const text = answers.get(to);
        if (text !== undefined) waits.caller?.answer(text);
        else if (stopped || !expected.includes(to)) waits.caller?.answer(null);
        else this.#waiting.set(to, waits);
      }
    }

    /** Answers `History`: the entries that are stored, and after them the `fresh` ones. */
    #history(fresh: ReadonlyArray<string>) {
      const { kv } = this.ctx.storage;
      const stored = (): number => kv.get<number>(LOGGED) ?? 0;
      return {
        Length: () => BigInt(stored() + fresh.length),
        Entries: (from: bigint | number, to: bigint | number) => {
          const [start, end] = [from, to].map((n) => Number(n) - stored());
          return [
            ...logOf(kv, from, to).map(parseJson),
            ...fresh.slice(...within(start ?? 0, end ?? 0)).map(parseJson),
          ];
        },
      };
    }

    /** Sends what is stored for an actor, one after the other, so that it comes in order. */
    #send(actor: string, name: string): void {
      const to = JSON.stringify([actor, name]);
      if (this.#sending.has(to)) return;
      this.#sending.add(to);
      void this.#sendTo(actor, name)
        .then(
          () => this.#resend.delete(to),
          (error: unknown) => {
            console.error(`${actorName} can't reach ${actor} ${JSON.stringify(name)} yet:`, error);
            const pause = this.#resend.get(to)?.pause ?? 1000;
            this.#resend.set(to, { at: Date.now() + pause, pause: Math.min(pause * 2, HOUR) });
          },
        )
        .then(() => {
          this.#sending.delete(to);
          this.#next();
        });
    }

    async #sendTo(actor: string, name: string): Promise<void> {
      const { kv } = this.ctx.storage;
      const me = this.ctx.id.toString();
      for (;;) {
        const next = Array.from(kv.list<Parcel>({ prefix: OUT })).find(
          ([, parcel]) => parcel.actor === actor && parcel.name === name,
        );
        if (next === undefined) return;
        const [key, { operation, args }] = next;
        // oxlint-disable-next-line no-await-in-loop -- one after the other
        await object(this.env, actor, name).leave(operation, args, [
          me,
          Number(key.slice(OUT.length)),
        ]);
        kv.delete(key);
      }
    }
  };
};
