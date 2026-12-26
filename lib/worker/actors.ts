// The actors of a Telos program as Durable Objects ("telos-js/worker/actors"): one for each name.
//
//   import * as app from "./app.telos.js";
//   import { worker } from "telos-js/worker";
//   import { actor } from "telos-js/worker/actors";
//
//   export class Room extends actor(app, "Room") {} // bound as `Room`
//   export default worker(app);
//
// An object takes one message at a time. What a message changed in `state`, and the timers it set, are stored together once
// it is done, and only then do its answers leave.

import { DurableObject } from "cloudflare:workers";
import { compiled, type CompiledModule } from "../../src/compiled.ts";
import { TelosError } from "../../src/errors.ts";
import { UNIT, Variant, type Value } from "../../src/values.ts";
import { RecordValue, none, some, type HostFunctions } from "../../src/wasm/runtime.ts";
import { actorEffects, actorNamed, fromText, toText, type Envelope } from "./messages.ts";

/** A message that waits for its turn, and whoever sent it. */
interface Letter extends Envelope {
  readonly answer: (text: string) => void;
  readonly fail: (error: unknown) => void;
  /** The stored timer that it comes from. */
  readonly timer?: { readonly key: string; readonly due: number };
}

const STATE = "state";
const HELD = "held:";
const TIMER = "timer:";
/** The actor's name, for a timer that wakes it. */
const NAME = "name";

/**
 * The class of a Durable Object that is one of the actors `name` of `module`. `effects` answers what the actor asks of its
 * host besides messages to other actors, which go to the objects bound under their names.
 */
export const actor = <Env = unknown>(
  module: CompiledModule,
  name: string,
  effects: (env: Env, state: ObjectState) => HostFunctions = () => ({}),
) => {
  const program = compiled(module);
  const linked = actorNamed(program, name);
  const asks = new Set(program.actors[linked]?.asks);

  return class extends DurableObject<Env> {
    #inbox: Array<Letter> = [];
    /** Those whose answer hasn't come, by the number that the actor has for it. */
    readonly #asked = new Map<bigint, Letter>();
    #last = 0n;
    /** Goes on with an actor that waits for a message. */
    #wake: (() => void) | undefined;
    #running = false;
    /** Whether the actor has taken a message, or could have. */
    #awake = false;
    // What the current message has done so far. It is stored when the message is done.
    #current: Letter | undefined;
    #writes = new Map<string, string>();
    #timers: Array<readonly [key: string, due: number]> = [];
    #replies: Array<() => void> = [];
    #stopped = false;

    /** A message from a Worker or from another object. The answer is a value as text, or "" for a message that has none. */
    send(envelope: Envelope): Promise<string> {
      return new Promise((answer, fail) => this.#enter({ ...envelope, answer, fail }));
    }

    async alarm(): Promise<void> {
      const { kv } = this.ctx.storage;
      const ref = kv.get<string>(NAME);
      const now = Date.now();
      for (const [stored, due] of Array.from(kv.list<number>({ prefix: TIMER }))) {
        if (ref === undefined || due > now) continue;
        const key = stored.slice(TIMER.length);
        const [op, ...args]: [string, ...Array<string>] = JSON.parse(key);
        const timer = { key, due };
        await new Promise((answer, fail) => this.#enter({ ref, op, args, timer, answer, fail }));
      }
      this.#setAlarm();
    }

    #enter(letter: Letter): void {
      this.#inbox.push(letter);
      if (!this.#running) this.#start(letter.ref);
      const wake = this.#wake;
      this.#wake = undefined;
      wake?.();
    }

    #start(ref: string): void {
      this.#running = true;
      program
        .run(`${linked}#wake`, [fromText(ref)], {
          ...actorEffects(program, this.env, this.ctx),
          ...effects(this.env, this.ctx),
          [`${linked}#desk`]: this.#desk(),
        })
        .then(
          () => this.#end(new TelosError("host", `${name} stopped before it answered`)),
          (error: unknown) => {
            console.error(name, error);
            this.#end(error);
          },
        );
    }

    /**
     * The actor stopped or crashed. What was stored before stays, whoever waits for an answer hears of it, and the next
     * message starts it anew. One that can't even start fails the messages that wait for it, so that it isn't tried forever.
     */
    #end(error: unknown): void {
      if (!this.#awake) for (const letter of this.#inbox.splice(0)) letter.fail(error);
      this.#running = this.#awake = this.#stopped = false;
      this.#writes.clear();
      this.#timers = [];
      this.#replies = [];
      this.#current?.fail(error);
      this.#current = undefined;
      for (const letter of this.#asked.values()) letter.fail(error);
      this.#asked.clear();
      const next = this.#inbox[0];
      if (next !== undefined) this.#start(next.ref);
    }

    #commit(): void {
      const { storage } = this.ctx;
      const done = this.#current;
      this.#current = undefined;
      const changed = this.#stopped || this.#timers.length > 0 || done?.timer !== undefined;
      storage.transactionSync(() => {
        const { kv } = storage;
        for (const [key, text] of this.#writes) kv.put(key, text);
        if (this.#timers.length > 0 && done !== undefined) kv.put(NAME, done.ref);
        for (const [key, due] of this.#timers) kv.put(TIMER + key, due);
        // The message may have set its own timer again.
        const timer = done?.timer;
        if (timer !== undefined && kv.get(TIMER + timer.key) === timer.due)
          kv.delete(TIMER + timer.key);
        if (this.#stopped) for (const [key] of Array.from(kv.list())) kv.delete(key);
      });
      this.#writes.clear();
      this.#timers = [];
      if (changed) this.#setAlarm();
      for (const reply of this.#replies.splice(0)) reply();
      if (done !== undefined && !asks.has(done.op)) done.answer("");
    }

    /** One alarm, for the first timer. */
    #setAlarm(): void {
      const { storage } = this.ctx;
      const dues = Array.from(storage.kv.list<number>({ prefix: TIMER }), ([, due]) => due);
      void (dues.length > 0 ? storage.setAlarm(Math.min(...dues)) : storage.deleteAlarm());
    }

    async #next(): Promise<Value> {
      this.#awake = true;
      this.#commit();
      if (this.#stopped) return none;
      if (this.#inbox.length === 0) await new Promise<void>((go) => (this.#wake = go));
      const letter = this.#inbox.shift();
      if (letter === undefined) return none;
      this.#current = letter;
      const args = letter.args.map(fromText);
      if (asks.has(letter.op)) {
        this.#last += 1n;
        this.#asked.set(this.#last, letter);
        args.push(this.#last);
      }
      return some(new Variant(`${linked}#letter`, `${linked}#l_${letter.op}`, args));
    }

    /** An answer. One that the current message gives leaves when what the message changed is stored. */
    #answer(id: bigint, value: Value): void {
      const letter = this.#asked.get(id);
      this.#asked.delete(id);
      if (letter === undefined) return;
      const text = toText(value);
      if (this.#current === undefined) letter.answer(text);
      else this.#replies.push(() => letter.answer(text));
    }

    #save(key: string, value: Value): Value {
      this.#writes.set(key, toText(value));
      return UNIT;
    }

    /** What the program asks of the host that runs an actor (blood/syntax/actors.blood). */
    #desk(): Record<string, unknown> {
      const { kv } = this.ctx.storage;
      const desk: Record<string, unknown> = {
        Next: () => this.#next(),
        Load: (first: Value) => {
          const text = kv.get<string>(STATE);
          return text === undefined ? first : merged(fromText(text), first);
        },
        Save: (value: Value) => this.#save(STATE, value),
        After: (seconds: bigint, message: Variant) => {
          const op = message.tag.slice(`${linked}#t_`.length);
          const key = JSON.stringify([op, ...message.fields.map(toText)]);
          this.#timers.push([key, Date.now() + Number(seconds) * 1000]);
          return UNIT;
        },
        Stop: () => {
          this.#stopped = true;
          return UNIT;
        },
        Stopped: () => this.#stopped,
      };
      for (const op of asks) {
        desk[`Answer_${op}`] = (id: bigint, value: Value) => {
          this.#answer(id, value);
          return UNIT;
        };
      }
      return new Proxy(desk, {
        has: () => true,
        get: (known, op) => {
          if (typeof op !== "string" || op in known) return Reflect.get(known, op);
          // A machine that the actor holds, by the name it has there.
          const [does, ...rest] = op.split("_");
          const key = HELD + rest.join("_");
          if (does === "Save") return (value: Value) => this.#save(key, value);
          return () => {
            const text = kv.get<string>(key);
            return text === undefined ? none : some(fromText(text));
          };
        },
      });
    }
  };
};

/** A stored record gets the first value of each field that it hasn't, and loses those that are gone. */
const merged = (stored: Value, first: Value): Value =>
  stored instanceof RecordValue && first instanceof RecordValue
    ? new RecordValue(
        Object.fromEntries(
          Object.entries(first.fields).map(([field, value]) => [
            field,
            Object.hasOwn(stored.fields, field) ? stored.fields[field] : value,
          ]),
        ),
      )
    : stored;
