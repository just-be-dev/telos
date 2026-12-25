import meta from "./cart.meta.json";
import * as app from "./cart.js";
import { actor, actors } from "./actors.ts"; import { compiled } from "../../src/compiled.ts"; import { UNIT } from "../../src/values.ts"; import { RecordValue } from "../../src/wasm/runtime.ts";
// The page: it keeps what actors save (`saved`), and draws every island again after a save.
const open = (saved: Map<string, any>) => { const islands: any[] = []; const Home = actor(app, meta, "Cart"); let home: any;
  const redraw = () => { for (const i of islands) i.next?.({ handler: 999n, value: "", key: "", checked: false }); };
  const storage = { kv: { get: (k: string) => saved.get(k), put: (k: string, v: any) => { saved.set(k, v); setTimeout(redraw); }, delete: (k: string) => saved.delete(k), list: () => [...saved].filter(([k]) => k.startsWith("timer:")) }, transactionSync: (f: any) => f(), setAlarm() {}, deleteAlarm() {} };
  const env: any = { Cart: { getByName: (name: string) => (home ??= new (Home as any)({ storage, id: { name }, waitUntil() {} }, {})) } };
  for (const entry of ["buy_island", "badge_island"]) { const i: any = { entry, renders: 0 }; islands.push(i);
    compiled(app as any).run(entry, [], { ...actors(meta, env, { waitUntil() {} }), "Dom@ui": { Render: (n: any) => { i.nodes = n; i.renders++; return UNIT; }, Next: () => new Promise((r) => (i.next = (e: any) => { i.next = null; r(new RecordValue(e)); })), Perform: () => UNIT } } as any).catch((e: any) => console.error(entry, e.message)); }
  return islands; };
const wait = () => new Promise((r) => setTimeout(r, 30)); const show = (is: any[]) => is.map((i) => /Buy tea|Cart: \d+/.exec(JSON.stringify(i.nodes, (_, v) => typeof v === "bigint" ? Number(v) : v))?.[0]).join(" | ");
const saved = new Map<string, any>(); let is = open(saved); await wait(); console.log("opened     ", show(is));
const click = async (n: number) => { is[n].next({ handler: 0n, value: "", key: "", checked: false }); await wait(); };
await click(0); await click(0); console.log("bought two ", show(is)); is = open(saved); await wait(); console.log("reloaded   ", show(is)); await click(0); console.log("bought one ", show(is)); await click(1); console.log("clicked the badge ", show(is));
process.exit(0);
