// The actors of a Telos program (lib/actor) as Durable Objects ("telos-js/worker/actors"): one for each name.
//
//   import * as app from "./app.telos.js";
//   import { worker } from "telos-js/worker";
//   import { actor, places } from "telos-js/worker/actors";
//
//   export class Room extends actor(app, "room_object") {} // bound as `Room`
//   export default worker(app, places);
//
// An object takes one message at a time. The state that a message leaves and the timers it set are stored together once it
// is done, and only then do its answers leave.

import { DurableObject } from "cloudflare:workers";
import { compiled, type CompiledModule } from "../../src/compiled.ts";
import { TelosError } from "../../src/errors.ts";
import { parseJson, printJson } from "../../src/remote.ts";
import { UNIT, Variant, err, errorValue, ok, type Value } from "../../src/values.ts";
import { RecordValue, none, some, type HostFunctions } from "../../src/wasm/runtime.ts";

/** What an object of `actor` does for others: a message, and its answer as JSON. `null`: there won't be one. */
interface Actor {
  send(operation: string, args: string): Promise<string | null>;
}

/** A stored timer: its key, and when it goes off. */
type Timer = readonly [key: string, due: number];

/** A message that waits for its turn or its answer, and whoever sent it. */
interface Mail {
  readonly operation: string;
  readonly args: string;
  readonly answer: (text: string | null) => void;
  readonly fail: (error: unknown) => void;
  readonly timer?: Timer;
}

const STATE = "state";
const TIMER = "timer:";
/** How often Cloudflare tries an alarm again that failed. */
const RETRIES = 6;

const has = (
  env: unknown,
  name: string,
): env is Record<string, { getByName(name: string): Actor }> =>
  typeof env === "object" && env !== null && name in env;

/** Answers `Actors`: a message to an actor goes to the object that is bound under its name. */
export const places = (env: unknown): HostFunctions => ({
  "Actors@actor": {
    Call: async (actor: string, name: string, operation: string, args: Value) => {
      try {
        if (!has(env, actor)) throw new TelosError("host", `nothing is bound as ${actor}`);
        const answer = await env[actor]?.getByName(name).send(operation, printJson(args));
        if (typeof answer === "string") return ok(parseJson(answer));
      } catch (error) {
        console.error(`${actor} ${JSON.stringify(name)}, ${operation}:`, error);
      }
      return err(errorValue("Abandoned"));
    },
  },
});

/**
 * The class of a Durable Object that does its messages with the function `entry` of `module`, which takes a `Letter`.
 * `effects` answers what the actor asks of its host besides messages to other actors.
 */
export const actor = <Env = unknown>(
  module: CompiledModule,
  entry: string,
  effects: (env: Env, state: ObjectState) => HostFunctions = () => ({}),
) => {
  const program = compiled(module);

  return class extends DurableObject<Env> implements Actor {
    readonly #line: Array<Mail> = [];
    #busy = false;
    /** Those whose answer comes later, by the id that a `Reply` holds. */
    readonly #waiting = new Map<bigint, Mail>();
    /** Never one that a state kept from an earlier life of this object. */
    #last = BigInt(Date.now()) * 1000n;

    send(operation: string, args: string): Promise<string | null> {
      return new Promise((answer, fail) => this.#enter({ operation, args, answer, fail }));
    }

    async alarm(info?: AlarmInfo): Promise<void> {
      const { kv } = this.ctx.storage;
      const now = Date.now();
      const failed: Array<unknown> = [];
      for (const [key, due] of Array.from(kv.list<number>({ prefix: TIMER }))) {
        if (due > now) continue;
        const [operation, args]: [string, string] = JSON.parse(key.slice(TIMER.length));
        await new Promise((answer, fail) =>
          this.#enter({ operation, args, timer: [key, due], answer, fail }),
        ).catch((error: unknown) => failed.push(error));
      }
      // Cloudflare tries an alarm that failed again, later and later. After the last time it's up to us to go on with the
      // timers that aren't due yet.
      if (failed.length > 0 && (info?.retryCount ?? 0) < RETRIES) throw failed[0];
      for (const error of failed) console.error(`${entry} gave up on a timer:`, error);
      this.#setAlarm(failed.length > 0 ? now : 0);
    }

    async #enter(mail: Mail): Promise<void> {
      this.#line.push(mail);
      if (this.#busy) return;
      this.#busy = true;
      for (let next = this.#line.shift(); next !== undefined; next = this.#line.shift())
        await this.#deliver(next).catch(next.fail);
      this.#busy = false;
    }

    async #deliver(mail: Mail): Promise<void> {
      const { storage } = this.ctx;
      const { kv } = storage;
      // Set again, or the actor stopped, while this one was in line.
      if (mail.timer !== undefined && kv.get(mail.timer[0]) !== mail.timer[1])
        return mail.answer(null);
      const kept = kv.get<string>(STATE);
      let state = kept;
      let stopped = false;
      let expected: ReadonlyArray<bigint> = [];
      const timers: Array<Timer> = [];
      const answers = new Map<bigint, string>();
      const id = ++this.#last;
      const waiting = new Map(this.#waiting).set(id, mail);

      const answer = (to: bigint, json: Value): Value => {
        const waits = waiting.has(to) && !answers.has(to);
        if (waits) answers.set(to, printJson(json));
        return new Variant("Resolution", waits ? "Delivered" : "Cancelled", []);
      };
      const context = {
        MessageId: () => id,
        Load: () => (kept === undefined ? none : some(parseJson(kept))),
        Save: (json: Value) => {
          state = printJson(json);
          return UNIT;
        },
        RejectState: (reason: string) => {
          throw new TelosError(
            "host",
            `${mail.operation} or the state that is kept doesn't fit ${entry}: ${reason}`,
          );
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
        ...places(this.env),
        ...effects(this.env, this.ctx),
        "ActorContext@actor": context,
      });
      if (now instanceof Variant && now.tag === "Some") answer(id, now.fields[0] ?? UNIT);

      storage.transactionSync(() => {
        if (state !== undefined && state !== kept) kv.put(STATE, state);
        if (mail.timer !== undefined) kv.delete(mail.timer[0]);
        for (const [key, due] of timers) kv.put(key, due);
        if (stopped) for (const [key] of Array.from(kv.list())) kv.delete(key);
      });
      if (stopped || timers.length > 0 || mail.timer !== undefined) this.#setAlarm();
      this.#waiting.clear();
      for (const [to, waits] of waiting) {
        const text = answers.get(to);
        if (text !== undefined) waits.answer(text);
        else if (stopped || waits.timer !== undefined || !expected.includes(to)) waits.answer(null);
        else this.#waiting.set(to, waits);
      }
    }

    /** One alarm, for the first timer that's due after `past`. */
    #setAlarm(past = 0): void {
      const { storage } = this.ctx;
      const timers = Array.from(storage.kv.list<number>({ prefix: TIMER }), ([, due]) => due);
      const dues = timers.filter((due) => due > past);
      void (dues.length > 0 ? storage.setAlarm(Math.min(...dues)) : storage.deleteAlarm());
    }
  };
};
