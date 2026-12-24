#!/usr/bin/env node
// The JavaScript journal behind the lines that blood/journal/session.blood describes, for check_js_journal.py. `module`
// in a line is the program as `telos compile --js` wrote it.
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";
import { decodeDurable, encodeDurable } from "../../src/journal/codec.ts";
import { JournalError } from "../../src/journal/error.ts";
import { durable, DurableRun } from "../../src/journal/run.ts";
import { MemoryStore } from "../../src/journal/store.ts";
import { formatValue, Opaque } from "../../src/wasm/runtime.ts";

const bytes = (hex) => new Uint8Array(Buffer.from(hex, "hex"));
const hex = (data) => Buffer.from(data).toString("hex");
class Bad extends Error {}
const value = (text) => {
  if (text === "?") return new Opaque("<f>");
  try {
    return decodeDurable(bytes(text));
  } catch (error) {
    throw new Bad(error.message);
  }
};
const told = (v) => {
  try {
    return hex(encodeDurable(v));
  } catch {
    return `?${formatValue(v)}`;
  }
};
const why = (error) => {
  if (!(error instanceof JournalError)) throw error;
  return { error: error.kind, message: error.message };
};

/** The append of record `at` goes wrong, once. */
class Harmed extends MemoryStore {
  constructor(records, [at, kind = "", other = ""]) {
    super(records);
    Object.assign(this, { at, kind, other: bytes(other) });
  }
  once() {
    const { kind } = this;
    this.kind = "";
    return kind;
  }
  records() {
    const all = super.records();
    if (all.length === this.at && this.kind === "early")
      super.append(this.at, this.other, this.once());
    return all;
  }
  append(index, record) {
    if (index === this.at && this.kind !== "early" && this.kind !== "") {
      const kind = this.once();
      if (kind === "rival") super.append(index, this.other);
      else {
        if (kind === "kept") super.append(index, record);
        throw new Error("lost");
      }
    }
    super.append(index, record);
    if (index + 1 === this.at && this.kind === "early")
      super.append(this.at, this.other, this.once());
  }
}

const NAMES = { observation: "Observation", command: "Command", wait: "Wait" };
const shown = (o) => [
  o.correlation,
  `${o.effect}.${o.op}`,
  o.args.map(told),
  `${o.effect}@${o.binding.version} (${NAMES[o.binding.class]})`,
  o.attempts,
  o.recovered,
];
const ended = (s) =>
  s.outcome === "done"
    ? { done: told(s.value) }
    : s.outcome === "cancelled"
      ? "cancelled"
      : [s.kind, s.code, s.message];
const stands = (r) => ({
  ...(r.status.status === "waiting"
    ? { waiting: r.status.operation.correlation }
    : { finished: ended(r.status) }),
  pending: r.pending.map(shown),
  withdrawn: r.takeWithdrawn().map((o) => o.id),
  committed: r.committed,
});

const key = (r, k) => {
  if (typeof k === "string") return k;
  const o = r.pending[k];
  if (o === undefined) throw new Bad("nothing is pending there");
  return o.correlation;
};
const call = async (r, [what, of, given]) => {
  try {
    if (what === "dispatch") return { attempt: await r.beginDispatch(key(r, of)), ...stands(r) };
    if (what === "cancel") await r.cancel(key(r, of));
    else if (what === "answer") await r.answer(key(r, of), value(given));
    else await r.answerTogether(of.map(([k, v]) => ({ correlation: key(r, k), value: value(v) })));
    return stands(r);
  } catch (error) {
    if (error instanceof Bad) return { bad: error.message };
    return [why(error), stands(r)];
  }
};

const life = async (l) => {
  const program = durable(await import(pathToFileURL(l.module).href));
  const bindings = Object.fromEntries(
    l.bind.map(([e, version, kind]) => [e, { version, class: kind }]),
  );
  const store = new Harmed(l.store.map(bytes), l.harm ?? []);
  const said = [];
  try {
    const run =
      l.open === "start"
        ? await DurableRun.start(program, store, {
            run: "run",
            entry: l.entry,
            args: l.args.map(value),
            bindings,
          })
        : await DurableRun[l.open](program, store, { bindings });
    said.push(stands(run));
    for (const c of l.calls) said.push(await call(run, c));
  } catch (error) {
    said.push(why(error));
  }
  return { said, journal: store.records().map(hex) };
};

for await (const line of createInterface({ input: process.stdin })) {
  console.log(JSON.stringify(await life(JSON.parse(line))));
}
