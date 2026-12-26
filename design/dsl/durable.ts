// Runs the actors of actor.telos as Durable Objects: one for each name, one message at a time. What a message
// changed is stored together when it's done, and only then do its answers leave.
import { DurableObject } from "cloudflare:workers";
import { compiled, type CompiledModule } from "../../src/compiled.ts";
import { TelosError } from "../../src/errors.ts";
import { parseJson, printJson } from "../../src/remote.ts";
import { UNIT, Variant, err, errorValue, ok, type Value } from "../../src/values.ts";
import { none, some, RecordValue, type HostFunctions } from "../../src/wasm/runtime.ts";

type Mail = { op: string; args: string; name: string; timer?: [key: string, due: number]; done: (answer: string) => void; fail: (e: unknown) => void };

/** Answers `Places` with the objects bound under the names of the actors. */
export const places = (env: any): HostFunctions => ({
  "Places@actor": {
    Call: async (actor: string, name: string, op: string, args: Value) => {
      try {
        return ok(parseJson(await env[actor].getByName(name).send(op, printJson(args), name)));
      } catch (e) {
        console.error(actor, name, op, e);
        return err(errorValue("Abandoned"));
      }
    },
  },
});

export const actor = (module: CompiledModule, entry: string) => {
  const program = compiled(module);
  return class extends DurableObject<any> {
    #line: Array<Mail> = [];
    #busy = false;
    #asked = new Map<bigint, Mail>();
    #last = 0n;

    send(op: string, args: string, name: string): Promise<string> {
      return new Promise((done, fail) => this.#enter({ op, args, name, done, fail }));
    }

    async #enter(mail: Mail): Promise<void> {
      this.#line.push(mail);
      if (this.#busy) return;
      this.#busy = true;
      for (let next = this.#line.shift(); next; next = this.#line.shift()) await this.#one(next);
      this.#busy = false;
    }

    async #one(mail: Mail): Promise<void> {
      const { storage } = this.ctx as any;
      const { kv } = storage;
      const id = ++this.#last;
      let state: string | undefined;
      let stopped = false;
      const timers: Array<[string, number]> = [];
      const leave: Array<() => void> = [];
      const answer = (to: bigint, text: string): Value => {
        const waits = this.#asked.get(to);
        this.#asked.delete(to);
        if (waits) leave.push(() => waits.done(text));
        return new Variant("Resolution", waits ? "Delivered" : "Cancelled", []);
      };
      this.#asked.set(id, mail);
      try {
        const letter = new RecordValue({ operation: mail.op, arguments: parseJson(mail.args), id });
        const out: any = await program.run(entry, [letter], {
          ...places(this.env),
          "Desk@actor": {
            Load: () => (kv.get("state") === undefined ? none : some(parseJson(kv.get("state")))),
            Save: (json: Value) => ((state = printJson(json)), UNIT),
            Unreadable: (reason: string) => {
              throw new TelosError("host", `what is kept for ${mail.name} no longer fits: ${reason}`);
            },
            Answer: (to: bigint, json: Value) => answer(to, printJson(json)),
            After: (seconds: bigint, op: string, args: Value) => {
              timers.push([JSON.stringify([op, printJson(args), mail.name]), Date.now() + Number(seconds) * 1000]);
              return UNIT;
            },
            Stop: () => ((stopped = true), UNIT),
          },
        });
        if (out.tag === "Some") answer(id, printJson(out.fields[0]));
        storage.transactionSync(() => {
          if (state !== undefined) kv.put("state", state);
          for (const [key, due] of timers) kv.put(`timer:${key}`, due);
          if (mail.timer && kv.get(`timer:${mail.timer[0]}`) === mail.timer[1]) kv.delete(`timer:${mail.timer[0]}`);
          if (stopped) for (const [key] of [...kv.list()]) kv.delete(key);
        });
        this.#alarm();
        for (const go of leave) go();
      } catch (e) {
        this.#asked.delete(id);
        mail.fail(e);
      }
    }

    #alarm(): void {
      const { storage } = this.ctx as any;
      const dues = [...storage.kv.list({ prefix: "timer:" })].map(([, due]: any) => due);
      void (dues.length ? storage.setAlarm(Math.min(...dues)) : storage.deleteAlarm());
    }

    async alarm(): Promise<void> {
      const { kv } = (this.ctx as any).storage;
      for (const [stored, due] of [...kv.list({ prefix: "timer:" })] as Array<[string, number]>) {
        if (due > Date.now()) continue;
        const key = stored.slice("timer:".length);
        const [op, args, name] = JSON.parse(key);
        await new Promise<string>((done, fail) => this.#enter({ op, args, name, timer: [key, due], done, fail }));
      }
      this.#alarm();
    }
  };
};
