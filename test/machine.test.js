// Machines (spec §6.5): the outline, the effect an inline machine declares, and `requires`.
// What machines do is tested in Telos (test/lang/machines.telos, `mise run std:test machines`)
// and in conformance/cases/machines, which also has the rejected ones.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { load, sharedTelosWasm } from "telos-js";
import { throwsTelos } from "./support/throws-telos.js";

const ATM = readFileSync(new URL("../examples/atm.telos", import.meta.url), "utf8");

const TOGGLE = `
machine Toggle {
    effect =
        | Flip
        | Peek -> Bool

    state =
        | Off
        | On

    initial Off

    Off, Flip => On
    On, Flip => Off
    Off, Peek => (Off, false)
    On, Peek => (On, true)
}
`;

test("the outline lists source declarations; the inline effect stays inside its machine", () => {
  // Tooling (editor outlines) lists these names next to the source's declarations,
  // so the derived Toggle must not appear on its own.
  const decls = sharedTelosWasm().outline(`${TOGGLE}\nfn main() { Toggle.Peek given Toggle }`);
  assert.deepEqual(
    decls.map((d) => `${d.kind} ${d.name}`),
    ["machine Toggle", "fn main"],
  );
  assert.deepEqual(
    sharedTelosWasm()
      .outline(ATM)
      .filter((d) => d.kind === "machine" || d.name === "ATM")
      .map((d) => `${d.kind} ${d.name}`),
    ["effect ATM", "machine Atm"],
  );
});

test("an inline effect is still a global declaration: duplicates are rejected", () => {
  throwsTelos(
    () => load(`effect Toggle =\n    | Other\n${TOGGLE}`),
    "load",
    /Duplicate declaration Toggle/,
  );
  throwsTelos(() => load(`${TOGGLE}\neffect Toggle =\n    | Other`), "load", /Duplicate declaration Toggle/);
  throwsTelos(() => load(`${TOGGLE}\n${TOGGLE}`), "load", /Duplicate declaration Toggle/);
});

test("a requires bound on a machine is checked", () => {
  const source = ATM.replace("machine Atm for ATM {", "machine Atm for ATM requires {} {");
  throwsTelos(() => load(source), "load", /machine Atm (requires|needs) Bank/);
  assert.doesNotThrow(() =>
    load(ATM.replace("machine Atm for ATM {", "machine Atm for ATM requires Bank {")),
  );
});
