#!/usr/bin/env node
// Runs a program that `telos compile --js` made, as `telos-run` runs an artifact: commands come on stdin and events go
// to stdout, a JSON line each (tools/RUN-PROTOCOL.md, golden/session.blood).
//   run-js.mjs MODULE.mjs
//   run-js.mjs --batch FILE    the commands of many programs at once: FILE holds [{module, commands}], and the events of
//                              each are a line of stdout. tools/check_js.py uses it.
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { pathToFileURL } from "node:url";

const shown = (x) =>
  Number.isInteger(x) && Math.abs(x) < 1e16 ? `${Object.is(x, -0) ? "-0" : x}.0` : String(x);

/** A session on the program that `m`, a compiled module, is. */
export function session(m) {
  const program = m.default;
  const { UNIT, Tuple, Variant, RangeValue, Opaque, display } = m;

  const out = (v) => {
    if (v === UNIT) return "unit";
    if (typeof v === "bigint") return { int: String(v) };
    if (typeof v === "boolean") return { bool: v };
    if (typeof v === "string") return { string: v };
    if (typeof v === "number") return { float: shown(v) };
    if (Array.isArray(v)) return { list: v.map(out) };
    if (v instanceof Tuple) return { tuple: v.items.map(out) };
    if (v instanceof RangeValue) return { range: { first: String(v.first), last: String(v.last) } };
    if (v instanceof Variant) {
      const fields = v.fields.map(out);
      if (v.family === "Result") return { [v.tag.toLowerCase()]: fields[0] };
      return v.family === "error"
        ? { error: { name: v.tag, fields } }
        : { variant: { family: v.family, tag: v.tag, fields } };
    }
    return { opaque: display(v) };
  };
  const into = (v) => {
    if (v === "unit") return UNIT;
    const [[tag, x]] = Object.entries(v);
    switch (tag) {
      case "int":
        return BigInt(x);
      case "float":
        return Number(x);
      case "bool":
      case "string":
        return x;
      case "list":
        return x.map(into);
      case "tuple":
        return new Tuple(x.map(into));
      case "ok":
      case "err":
        return new Variant("Result", tag === "ok" ? "Ok" : "Err", [into(x)]);
      case "error":
        return new Variant("error", x.name, x.fields.map(into));
      case "variant":
        return new Variant(x.family, x.tag, x.fields.map(into));
      case "range":
        return new RangeValue(BigInt(x.first), BigInt(x.last));
      default:
        return new Opaque(String(x));
    }
  };

  let id = null;
  /** The token given last, and the one used last. */
  let pending = null;
  let used = null;

  const span = (d) => (d.span === undefined ? null : [d.span.start, d.span.end]);
  const failed = (e) => {
    if (!(e instanceof m.TelosFailure))
      return {
        failed: { kind: "internal", code: "crash", message: String(e.stack ?? e), span: null },
      };
    const { kind, code, message, diagnostics } = e.failure;
    if (code === "unsupported") return { unsupported: message };
    return {
      failed: { kind, code: kind === "host" ? "host" : code, message, span: span(diagnostics[0]) },
    };
  };
  const done = (v) => ({ done: out(v), display: display(v) });
  const event = (s) => {
    if (s.status === "done") return done(s.value);
    if (s.status === "cancelled") return { cancelled: true };
    pending = s.token;
    return {
      suspended: { effect: s.request.effect, op: s.request.op, args: s.request.args.map(out) },
    };
  };
  const step = () => event(program.execution(id).step());

  const respond = (c) => {
    if (c.call !== undefined) {
      const args = (c.args ?? []).map(into);
      if (c.grant === undefined) return done(program.call(c.call, ...args));
      id = program.start(c.call, args, { capabilities: c.grant });
      return step();
    }
    if (c.signature !== undefined) return { signature: program.signature(c.signature) };
    if (c.reuse !== undefined) {
      if (c.reuse === "cancel") program.execution(id).cancel(used);
      else program.execution(id).complete(used, into(c.resume));
      return {
        failed: { kind: "internal", code: "crash", message: "a used token was taken", span: null },
      };
    }
    const token = pending;
    if (c.cancel) program.execution(id).cancel(token);
    else program.execution(id).complete(token, into(c.resume));
    used = token;
    return step();
  };

  const index = (token) => Number(token.split(":")[1]);
  const listed = (waiting) =>
    waiting.map((w) => [
      index(w.token),
      `${w.task} ${w.request.effect}.${w.request.op}`,
      w.request.args.map(out),
    ]);
  /** Run as far as it goes, and tell all of it. */
  const advance = (x, budget, note) => {
    let ended;
    try {
      let s;
      do s = x.step(program.metered ? budget : undefined);
      while (s.status === "paused");
      ended = s.status === "done" ? done(s.value) : { [s.status]: true };
    } catch (e) {
      ended = failed(e);
    }
    const waiting = listed(x.waiting.map((w) => x.shown(w)));
    const withdrawn = listed(x.news().withdrawn ?? []);
    const causes = x.pendingCauses();
    return {
      ...ended,
      ...note,
      ...(waiting.length ? { waiting } : {}),
      ...(withdrawn.length ? { withdrawn } : {}),
      ...(causes.length ? { causes: causes.map(out) } : {}),
    };
  };
  const hosted = (c) => {
    const refusable = (f) => {
      try {
        return f();
      } catch (e) {
        if (e instanceof m.TelosFailure) return { refused: e.message };
        throw e;
      }
    };
    if (c.begin !== undefined) {
      if (c.scopes) return { unsupported: "a limit on scopes" };
      const limits = {};
      if (c.frames) limits.maxFrames = c.frames;
      if (c.items) limits.maxListItems = c.items;
      const refused = refusable(() => {
        id = program.start(c.begin, (c.args ?? []).map(into), {
          capabilities: c.grant ?? [],
          limits,
        });
      });
      return refused ?? advance(program.execution(id), c.budget, {});
    }
    const x = program.execution(id);
    let note = {};
    const refused = refusable(() => {
      if (c.stop !== undefined) {
        if (x.cancel(`${id}:${c.stop}`, c.failed === true) === "deferred") note = { deferred: true };
      } else if (c.answers !== undefined) {
        note = {
          delivered: x
            .completeTogether(c.answers.map(([t, v]) => ({ token: `${id}:${t}`, answer: into(v) })))
            .map(index),
        };
      } else x.complete(`${id}:${c.answer}`, c.with === undefined ? UNIT : into(c.with));
    });
    return refused ?? advance(x, c.budget, note);
  };

  return (line) => {
    try {
      const c = JSON.parse(line);
      return "begin" in c || "answer" in c || "answers" in c || "stop" in c
        ? hosted(c)
        : respond(c);
    } catch (e) {
      return failed(e);
    }
  };
}

const load = async (path) => session(await import(pathToFileURL(path).href));
if (process.argv[2] === "--batch") {
  for (const { module, commands } of JSON.parse(readFileSync(process.argv[3], "utf8"))) {
    let events;
    try {
      const answer = await load(module);
      events = commands.map(answer);
    } catch (e) {
      events = [{ refused: String(e.stack ?? e) }];
    }
    process.stdout.write(`${JSON.stringify(events)}\n`);
  }
} else if (process.argv[2] !== undefined) {
  const answer = await load(process.argv[2]);
  for await (const line of createInterface({ input: process.stdin }))
    process.stdout.write(`${JSON.stringify(answer(line))}\n`);
}
