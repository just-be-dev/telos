// What a program says must never become JavaScript of its own: the REPL's worker imports what the
// compiler wrote as a module (repl/worker.ts). Text and names that would break out of a string, a comment or
// an object if they were written as they are go through every place that a program has for them. A payload
// that gets out sets globalThis.escaped, or the module doesn't load.
import { afterEach, describe, expect, it } from "vitest";
import type { Outcome } from "../repl/engine.ts";
import { formatValue } from "../src/wasm/index.ts";
import { newEngine } from "./support/compiler.ts";

const PAYLOADS = [
  `");globalThis.escaped=1;//`,
  `');globalThis.escaped=1;//`,
  "`;globalThis.escaped=1;`",
  "${globalThis.escaped=1}",
  `\\");globalThis.escaped=1;//`,
  `\\\\");globalThis.escaped=1;//`,
  `*/globalThis.escaped=1;/*`,
  `\n;globalThis.escaped=1;\n`,
  `\u2028;globalThis.escaped=1;\u2029`,
  `</script><script>globalThis.escaped=1</script>`,
  `<img src=x onerror=globalThis.escaped=1>`,
];
/** Names that JavaScript, its objects or its modules have for something else. */
const NAMES = [
  "__proto__",
  "constructor",
  "prototype",
  "arguments",
  "eval",
  "undefined",
  "then",
  "default",
  "this",
  "toString",
  "hasOwnProperty",
  "globalThis",
];

/** `text` as a Telos literal. */
const literal = (text: string): string =>
  `"${text.replace(/["\\{]/g, "\\$&").replaceAll("\n", "\\n")}"`;

const text = (outcome: Outcome): string => {
  if (outcome.type !== "value") throw new Error(JSON.stringify(outcome));
  return outcome.text;
};

afterEach(() => {
  const escaped = "escaped" in globalThis;
  Reflect.deleteProperty(globalThis, "escaped");
  expect(escaped).toBe(false);
});

describe("REPL, hostile programs", () => {
  it("would notice a payload that runs", async () => {
    const payload = "data:text/javascript,globalThis.escaped=1";
    await import(/* @vite-ignore */ payload);
    expect(Reflect.deleteProperty(globalThis, "escaped")).toBe(true);
  });

  it.each(PAYLOADS)("keeps %j text wherever a program can hold it", async (payload) => {
    const repl = newEngine();
    const s = literal(payload);
    const shown = formatValue(payload);
    const defined = await repl.submit(
      `type Box = Empty | Full(String)\nerror Bad(why: String)\neffect Ask =\n    | Name(of: String) -> String\nfn fails(s: String) -> Result<Int, Bad> { Err(Bad(s)) }\nfn is(s: String) { match s {\n    ${s} => true\n    _ => false\n} }`,
    );
    expect(defined.type).toBe("defined");
    expect(text(await repl.submit(s))).toBe(shown);
    expect(text(await repl.submit(`let x = ${s}\n"{x}${s.slice(1)}`))).toBe(
      formatValue(payload + payload),
    );
    expect(text(await repl.submit(`(is(${s}), is("other"))`))).toBe("(true, false)");
    expect(text(await repl.submit(`({ at: ${s} }, [${s}], Full(${s}), fails(${s}))`))).toBe(
      `({ at: ${shown} }, [${shown}], Full(${shown}), Err(Bad(${shown})))`,
    );
    const asked = await repl.submit(`Ask.Name(${s})`);
    expect(asked).toMatchObject({ type: "request", args: [shown] });
    expect(text(repl.answer(shown))).toBe(shown);
  });

  it.each(PAYLOADS)("refuses %j where a program has a name or a path", async (payload) => {
    const repl = newEngine();
    for (const input of [
      payload,
      `fn ${payload}() { 1 }`,
      `effect ${payload} = A`,
      `type T = | ${payload}`,
      `import std/${payload}.{first}`,
      `import "${payload}" {first}`,
      `{ ${payload}: 1 }`,
      `1 }\nfn more() { ${payload}`,
    ]) {
      expect(await repl.submit(input)).toMatchObject({ type: "error" });
    }
    expect(repl.definitions()).toEqual([]);
  });

  it.each(NAMES)("takes %s as a name of the program, not of JavaScript", async (name) => {
    const repl = newEngine();
    await repl.submit(`fn ${name}(${name}: Int) { ${name} + 1 }`);
    expect(text(await repl.submit(`${name}(1)`))).toBe("2");
    const input = `let ${name} = { ${name}: 1, zz: 2 }\nlet { ${name}: it, ..rest } = ${name}\n({ ..${name}, ${name}: 3 }, ${name}.${name}, it, rest)`;
    expect(text(await repl.submit(input))).toBe(`({ ${name}: 3, zz: 2 }, 1, 1, { zz: 2 })`);
  });

  it("gives a program nothing of JavaScript's", async () => {
    const repl = newEngine();
    for (const input of ["globalThis", "self", "fetch", `"a".constructor`, `(fn { 1 }).call`]) {
      expect(await repl.submit(input)).toMatchObject({ type: "error", error: { kind: "check" } });
    }
  });
});
