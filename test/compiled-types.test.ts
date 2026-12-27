// The TypeScript types that `telos compile --js` writes beside a program (docs/compiled-js.md#types): a host that uses them is
// checked by the repository's own type checker, and then run. That they are true of every kind of value is
// blood/tools/check_js_types.py's to check.

import { execFileSync, spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { afterAll, expect, it } from "vitest";
import { TelosWasm } from "telos-js/wasm";
import { compileFile } from "telos-js/worker/build";
import { TELOS } from "../scripts/telos-command.ts";
import { COMPILER } from "./support/compiler.ts";

const PROGRAM = `type Phase = Running | Paused(by: String, left: Int)

type Tree = Node(l: Tree, v: Int, r: Tree) | Leaf

type Point = { x: Float, y: Float }

error Gone(id: Int)

effect Store =
    | Save(phase: Phase) -> Unit
    | Load(id: Int) -> Result<Phase, Gone>

fn sum(tree: Tree) -> Int {
    match tree {
        Leaf => 0
        Node(l, v, r) => sum(l) + v + sum(r)
    }
}

fn find(id: Int) -> Result<Point, Gone> {
    id == 0 ? { Err(Gone(id)) } ?? { Ok({ x: 1.0, y: 2.0 }) }
}

fn first(points: List<Point>) -> Point? {
    match points {
        [p, ..] => Some(p)
        [] => None
    }
}

fn passed<E>(r: Result<Int, E>) -> Result<Int, E> {
    r
}

fn pair(a: Bool) {
    (a, "b")
}

fn apply(f: fn(Int) -> Int) -> Int {
    f(1)
}

fn pause(id: Int, by: String) -> Bool requires Store {
    match Store.Load(id) {
        Ok(Running) => {
            Store.Save(Paused(by, 3))
            true
        }
        _ => false
    }
}
`;

const HOST = `import program, {
  RecordValue, TelosFailure, UNIT, Variant, find, first, pair, passed, sum,
  type Entries, type Phase, type Store, type Tree,
} from "./app.telos.js";
import * as app from "./app.telos.js";
import { compiled } from "SOURCES/compiled.ts";

export const seen: unknown[] = [];

const leaf = new Variant("Tree", "Leaf");
const tree: Tree = new Variant("Tree", "Node", [leaf, 2n, new Variant("Tree", "Node", [leaf, 3n, leaf])]);
const depth = (t: Tree): number => (t.tag === "Leaf" ? 0 : 1 + Math.max(depth(t.fields[0]), depth(t.fields[2])));
seen.push(sum(tree), depth(tree));

const point = find(1n);
if (point.tag === "Ok") seen.push(point.fields[0].fields.x + 1);
const none = find(0n);
if (none.tag === "Err") {
  const [gone] = none.fields;
  const [id] = gone.fields;
  seen.push(gone.tag, id + 1n);
}
const gone = passed(new Variant("Result", "Err", [new Variant("error", "Gone", [7n])]));
if (gone.tag === "Err") seen.push(gone.fields[0].tag);
const got = first([new RecordValue({ x: 5, y: 6 })]);
if (got.tag === "Some") seen.push(got.fields[0].fields.y);
const [yes, text] = pair(true).items;
seen.push(yes && text.length);

const named = (phase: Phase): string => {
  switch (phase.tag) {
    case "Running":
      return "running";
    case "Paused": {
      const [by, left] = phase.fields;
      return by + String(left + 1n);
    }
  }
};
const store: Store = {
  Save: (phase) => {
    seen.push(named(phase));
    return UNIT;
  },
  Load: async (id) =>
    id === 1n
      ? new Variant("Result", "Ok", [new Variant("Phase", "Running")])
      : new Variant("Result", "Err", [new Variant("error", "Gone", [id])]),
};
seen.push(await program.run("pause", [1n, "me"], { Store: store }), await program.run("sum", [leaf]));

// A run that the host drives.
const start = <Name extends keyof Entries>(name: Name, args: Entries[Name]["args"]) => {
  const id = program.start(name, args, { capabilities: ["Store"] });
  return { step: () => program.execution(id).step(), complete: program.execution(id).complete.bind(program.execution(id)) };
};
const run = start("pause", [2n, "you"]);
const asked = run.step();
if (asked.status === "suspended" && asked.request.op === "Load") {
  const [id] = asked.request.args;
  run.complete(asked.token, new Variant("Result", "Err", [new Variant("error", "Gone", [id + 1n])]));
}
const end = run.step();
if (end.status === "done") seen.push(end.value ? "paused" : "not paused");
try {
  // @ts-expect-error A Float is no Int.
  sum(new Variant("Tree", "Node", [leaf, 1, leaf]));
} catch (error) {
  if (error instanceof TelosFailure) seen.push(error.kind);
}
seen.push(compiled(app).functions.length);

export const wrong = [
  // @ts-expect-error There is no such constructor.
  (): Tree => new Variant("Tree", "Twig"),
  // @ts-expect-error One field is missing.
  (): Phase => new Variant("Phase", "Paused", ["me"]),
  // @ts-expect-error The record has no y.
  () => first([new RecordValue({ x: 1 })]),
  // @ts-expect-error A host has no function for Telos.
  () => app.apply((n: bigint) => n),
  // @ts-expect-error This needs a Store, so it can't just be called.
  () => app.pause(1n, "me"),
  // @ts-expect-error The same.
  () => program.call("pause", 1n, "me"),
  // @ts-expect-error And this is without one.
  () => program.run("pause", [1n, "me"]),
  // @ts-expect-error \`Load\` is missing.
  () => program.run("pause", [1n, "me"], { Store: { Save: store.Save } }),
  // @ts-expect-error No entry has that name.
  () => program.run("sums", [leaf]),
  // @ts-expect-error Unit is a value.
  (): Store => ({ ...store, Save: () => undefined }),
];
`;

const folder = mkdtempSync(join(tmpdir(), "telos-types-"));
afterAll(() => rmSync(folder, { recursive: true }));

const CONFIG = {
  compilerOptions: {
    target: "ESNext",
    module: "NodeNext",
    lib: ["ESNext", "DOM"],
    allowImportingTsExtensions: true,
    strict: true,
    exactOptionalPropertyTypes: true,
    noUncheckedIndexedAccess: true,
    noEmit: true,
    skipLibCheck: false,
    types: [],
  },
  files: ["host.ts"],
};

it("types a host, which does what they say", async () => {
  const file = (name: string) => join(folder, name);
  writeFileSync(file("app.telos"), PROGRAM);
  writeFileSync(file("package.json"), `{"type":"module"}`);
  writeFileSync(file("tsconfig.json"), JSON.stringify(CONFIG));
  const sources = fileURLToPath(new URL("../src", import.meta.url));
  writeFileSync(file("host.ts"), HOST.replace("SOURCES", sources));
  execFileSync(TELOS, ["compile", "--js", file("app.telos")], { stdio: "pipe" });

  const checker = fileURLToPath(new URL("../node_modules/.bin/tsrs", import.meta.url));
  const checked = spawnSync(checker, ["--pretty", "false", "-p", folder], { encoding: "utf8" });
  expect(checked.stdout + checked.stderr).toBe("");
  expect(checked.status).toBe(0);

  const { seen } = await import(/* @vite-ignore */ pathToFileURL(file("host.ts")).href);
  expect(seen).toEqual([
    5n,
    2,
    2,
    "Gone",
    1n,
    "Gone",
    6,
    1,
    "me4",
    true,
    0n,
    "not paused",
    "host",
    7,
  ]);

  // The module for JavaScript hosts writes the same.
  const compiler = TelosWasm.instantiateSync(COMPILER);
  const { types } = await compileFile(file("app.telos"), { compiler });
  expect(types).toBe(readFileSync(file("app.telos.d.ts"), "utf8"));
  const some = await compileFile(file("app.telos"), { compiler, entries: ["sum"] });
  expect(some.types).toContain("export function sum(tree: Tree): bigint;");
  expect(some.types).not.toMatch(/find|Phase|Gone|type Store/);
});
