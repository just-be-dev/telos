import { DurableObject } from "cloudflare:workers";
import { compiled } from "../../src/compiled.ts";
import { encodeValue, decodeValue, some, none } from "../../src/wasm/runtime.ts";
import { Variant, ok, err, errorValue, UNIT } from "../../src/values.ts";
const text = (v: any) => JSON.stringify(encodeValue(v)), value = (t: string) => decodeValue(JSON.parse(t));
const abandoned = () => err(errorValue("Abandoned"));
type Meta = Record<string, { entry: string; asks: string[]; kept: string[]; timed: string[] }>;

/** `given Room` where nobody in the program gives it: each name is an object of its own. */
export const actors = (meta: Meta, env: any, ctx: any) => Object.fromEntries(Object.keys(meta).filter((A) => env[A]).map((A) => [A + "_",
  new Proxy({}, { has: () => true, get: (_, op: string) => (ref: any, ...args: any[]) => {
    const stub = env[A].getByName(JSON.stringify(ref.fields.map(encodeValue)));
    const sent = stub.message(text(ref), op, args.map(text));
    if (!meta[A].asks.includes(op)) { ctx.waitUntil(sent.catch((e: any) => console.error(A, op, "lost:", e.message))); return UNIT; }
    return sent.then((t: string) => { const v: any = value(t); return v.tag === "Ok" && v.fields[0] instanceof Variant && v.fields[0].family === "Result" ? v.fields[0] : v; }, (e: any) => { console.error(A, op, e.message); return abandoned(); });
  } })]));

export const actor = (module: any, meta: Meta, A: string) => { const program = compiled(module), m = meta[A];
  return class extends DurableObject {
    kv = (this.ctx.storage as any).kv; inbox: any[] = []; ids = 0n; answers = new Map<bigint, any>(); wake: any = null; current: any = null;
    writes = new Map<string, string>(); replies: any[] = []; timers: any[] = []; stopped = false; run: any = null; woke = false;
    async message(ref: string, op: string, args: string[]) { return await new Promise((resolve, reject) => { this.enter({ ref, op, args, resolve, reject }); }); }
    enter(letter: any) { this.inbox.push(letter); if (!this.run) this.start(letter.ref); else if (this.wake) { const w = this.wake; this.wake = null; w(); } }
    start(ref: string) { console.log(A, "wakes", ref);
      const run: any = this.run = (program.run(m.entry, [value(ref)], { ...actors(meta, this.env, this.ctx), [A + "Desk"]: this.desk() } as any) as Promise<any>).then(() => this.end(new Error("stopped")), (e) => { console.error(A, "crashed:", e.message.split("\n")[0]); this.end(e); }); }
    // A crash leaves what was saved: whoever waits hears it, and the next message starts from there.
    // One that can't even wake fails the messages that wait, so it doesn't try again until the next one.
    end(e: Error) { if (!this.woke) for (const l of this.inbox.splice(0)) l.reject(e); this.run = null; this.woke = false; this.wake = null; this.writes.clear(); this.replies = []; this.timers = []; this.stopped = false;
      this.current?.reject(e); this.current = null; for (const a of this.answers.values()) a.reject(e); this.answers.clear(); if (this.inbox.length) this.start(this.inbox[0].ref); }
    // One message is done: what it changed is stored at once, and then its answers leave.
    commit() { const s = this.ctx.storage as any; const done = this.current; this.current = null;
      s.transactionSync(() => { for (const [k, t] of this.writes) this.kv.put("field:" + k, t); for (const [k, due] of this.timers) this.kv.put("timer:" + k, due); if (done?.timer) { if (this.kv.get("timer:" + done.timer) === done.due) this.kv.delete("timer:" + done.timer); } if (this.stopped) for (const [k] of [...this.kv.list()]) this.kv.delete(k); });
      this.writes.clear(); this.timers = []; this.alarmAt(); for (const f of this.replies) f(); this.replies = []; done?.resolve(""); }
    alarmAt() { const dues = [...this.kv.list({ prefix: "timer:" })].map(([, d]: any) => d); if (dues.length) this.ctx.storage.setAlarm(Math.min(...dues)); else this.ctx.storage.deleteAlarm(); }
    desk() { const self = this, h: any = {
      Next: async () => { this.woke = true; this.commit(); if (this.stopped) return none; if (!this.inbox.length) await new Promise<void>((r) => (this.wake = r));
        const l = this.inbox.shift(); const args = l.args.map(value); if (m.asks.includes(l.op)) { const id = this.ids++; this.answers.set(id, l); args.push(id); this.current = { reject: () => {}, resolve: () => {} }; } else this.current = l;
        return some(new Variant(A + "Letter", "L" + A + l.op, args)); },
      After: (s: bigint, msg: any) => { this.timers.push([JSON.stringify([msg.tag.slice(1 + A.length), ...msg.fields.map(text)]), Date.now() + Number(s) * 1000]); return UNIT; },
      Stop: () => { this.stopped = true; return UNIT; } };
      for (const op of m.asks) h["Answer_" + op] = (id: bigint, v: any) => { const a = this.answers.get(id); this.answers.delete(id); const t = text(v); if (a) { if (this.current) this.replies.push(() => a.resolve(t)); else a.resolve(t); } return UNIT; };
      for (const k of m.kept) { h["Load_" + k] = () => { const t = this.kv.get("field:" + k); return t === undefined ? none : some(value(t)); }; h["Save_" + k] = (v: any) => { this.writes.set(k, text(v)); return UNIT; }; }
      return h; }
    async alarm() { const now = Date.now(); const ref = this.kv.get("ref") ; for (const [k, due] of [...this.kv.list({ prefix: "timer:" })] as any) if (due <= now) { const timer = k.slice(6), [op, ...args] = JSON.parse(timer); await new Promise((resolve, reject) => this.enter({ ref: this.refText(), op, args, timer, due, resolve, reject })); } this.alarmAt(); }
    refText() { const fields = JSON.parse((this.ctx.id as any).name).map(decodeValue); return text(new Variant(fields.length ? A : A + "Ref", fields.length ? A : A + "Ref", fields)); }
  }; };
export const worker = (module: any, meta: Meta) => { const program = compiled(module); return { async fetch(r: Request, env: any, ctx: any) {
  const v: any = await program.run("page", [Object.freeze(new URL(r.url).pathname.split("/").slice(1).map(decodeURIComponent))], actors(meta, env, ctx) as any); return new Response(v + "\n"); } }; };
