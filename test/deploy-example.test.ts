// examples/deploy: the stack against the stand-in cloud, and a deploy that dies at every moment it can.
import { spawnSync } from "node:child_process";
import { cpSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { fileURLToPath, pathToFileURL } from "node:url";
import { afterAll, beforeAll, describe, expect, test } from "vitest";
import { compiled, type CompiledModule } from "telos-js/compiled";
import { durable, DurableRun, JournalError, MemoryStore } from "telos-js/journal";
import {
  formatValue,
  RecordValue,
  Tuple,
  UNIT,
  Variant,
  type Program,
  type Value,
} from "telos-js/wasm";

const root = fileURLToPath(new URL("..", import.meta.url));
const telos = `${root}/blood/out/telos`;
// One deploy that creates, updates, replaces and deletes. `World` says what was there before.
const CRASH = `import deploy {Later, Of, Stack, declare, deploy}

fn stack(first: String) -> Later<String> requires Stack {
    declare("box", first, { size: 2 })
    declare("box", "b", { size: 2 })
    declare("fixed", "f", { size: 2 })
    let a: Later<String> = Of(first, "name")
    let f: Later<String> = Of("f", "name")
    declare("box", "c", { a: a, f: f })
    Of("c", "name")
}

fn up(first: String) {
    deploy("s", fn { stack(first) })
}
`;

let dir: string;

beforeAll(() => {
  dir = mkdtempSync(`${tmpdir()}/telos-deploy-`);
  for (const f of ["app", "cloudflare", "cloudflare_api", "deploy"])
    cpSync(`${root}/examples/deploy/${f}.telos`, `${dir}/${f}.telos`);
  writeFileSync(`${dir}/crash.telos`, CRASH);
});
afterAll(() => rmSync(dir, { recursive: true, force: true }));

test("the engine's own tests pass", { timeout: 60_000 }, () => {
  const { status, stdout } = spawnSync(telos, ["test", "examples/deploy"], {
    cwd: root,
    encoding: "utf8",
  });
  expect(status, stdout).toBe(0);
});

describe("the stack in app.telos", { timeout: 60_000 }, () => {
  const host = (world: string, ...args: string[]) => {
    const { stdout, stderr } = spawnSync(
      process.execPath,
      [
        `${root}/examples/deploy/host/main.ts`,
        `${dir}/${world}`,
        "--file",
        `${dir}/app.telos`,
        ...args,
      ],
      { encoding: "utf8" },
    );
    return (stdout + stderr)
      .split("\n")
      .flatMap((line) => (line.trim() === "" ? [] : [line.trim()]));
  };
  const url = "https://demo-site.demo-account.workers.dev";

  test("is deployed with distilled's operations, answers, and is taken down", () => {
    expect(host("a", "plan")).toEqual(["+ create  bucket uploads", "+ create  worker site"]);
    expect(host("a", "deploy")).toEqual([
      "cloud: POST r2/buckets",
      "cloud: PUT workers/scripts/demo-site",
      "cloud: POST workers/scripts/demo-site/subdomain",
      url,
    ]);
    expect(host("a", "deploy")).toEqual([url]);

    const text = readFileSync(`${dir}/app.telos`, "utf8");
    writeFileSync(
      `${dir}/app.telos`,
      text.replace("bucket_props(),", 'bucket_props(), storage_class: Some("InfrequentAccess"),'),
    );
    expect(host("a", "plan")).toEqual(["~ update  bucket uploads", "= keep  worker site"]);
    writeFileSync(`${dir}/app.telos`, text.replace('"enam"', '"weur"'));
    expect(host("a", "plan")).toEqual([
      "! replace  bucket uploads",
      "? depends on the above  worker site",
    ]);
    writeFileSync(`${dir}/app.telos`, text.replace('[("Files", uploads)]', "[]"));
    expect(host("a", "plan")).toEqual([
      "failed: plan: worker site: site requires Files, and nothing is bound to it",
    ]);
    writeFileSync(`${dir}/app.telos`, text);

    expect(host("a", "destroy")).toEqual([
      "cloud: DELETE workers/scripts/demo-site",
      "cloud: DELETE r2/buckets/demo-uploads",
    ]);
  });

  test("goes on after the process died before the cloud's answer was on record", () => {
    host("b", "deploy", "--die-after", "POST r2/buckets");
    expect(host("b", "plan")).toEqual(["+ finish  bucket uploads", "+ create  worker site"]);
    expect(host("b", "deploy")).not.toContain("cloud: POST r2/buckets");
    expect(host("b", "visit", "hi")).toEqual(["cloud: put hi", "hi is new here"]);
    expect(host("b", "visit", "hi")).toEqual(["hi, now with a visitor"]);
  });
});

class Died extends Error {}

/** A cloud, a state store and a process that dies at step `die`. */
class World {
  readonly cloud = new Map<string, string>();
  readonly rows = new Map<string, RecordValue>();
  #steps = 0;
  readonly #die: number;
  /** Leave out what a deploy writes down before it asks the cloud. */
  readonly #forgetful: boolean;

  constructor(die = 0, forgetful = false) {
    this.#die = die;
    this.#forgetful = forgetful;
    // `b` and `f` have other props now, and `old` isn't declared any more.
    for (const [id, kind] of [
      ["b", "box"],
      ["f", "fixed"],
      ["old", "box"],
    ] as const) {
      const name = `s-${id}`;
      this.cloud.set(name, "as before");
      this.rows.set(id, before(id, kind, name));
    }
  }

  step(): void {
    this.#steps++;
    if (this.#steps === this.#die) throw new Died();
  }

  answer(op: string, args: ReadonlyArray<Value>): Value {
    const [kind, name, props] = [args[0], String(args[1]), args[2]];
    switch (op) {
      case "All":
        return [...this.rows.values()];
      case "Save": {
        if (!(kind instanceof RecordValue)) throw new Error("a row is a record");
        if (kind.fields["settled"] === true || !this.#forgetful)
          this.rows.set(String(kind.fields["id"]), kind);
        return UNIT;
      }
      case "Drop":
        this.rows.delete(String(kind));
        return UNIT;
      case "Compare":
        return kind === "fixed"
          ? new Variant("Change@deploy", "Replace", [])
          : new Variant("Change@deploy", "Update", [[]]);
      case "Put":
        this.cloud.set(name, formatValue(props ?? UNIT));
        return ok(object("name", json("Text", name)));
      default:
        this.cloud.delete(name);
        return ok(UNIT);
    }
  }

  get left() {
    const rows = [...this.rows.values()].map(
      ({ fields }) => `${String(fields["id"])} ${String(fields["settled"])}`,
    );
    return { cloud: Object.fromEntries([...this.cloud].sort()), rows: rows.sort() };
  }
}

const json = (tag: string, value: Value) => new Variant("Json@std/json", tag, [value]);
const object = (name: string, value: Value) => json("Object", [new Tuple([name, value])]);
const ok = (value: Value) => new Variant("Result", "Ok", [value]);
const before = (id: string, kind: string, name: string) =>
  new RecordValue({
    id,
    kind,
    name,
    generation: 1n,
    settled: true,
    props: object("size", json("Integer", 1n)),
    made: new Variant("Option", "Some", [object("name", json("Text", name))]),
    needs: [],
    replaced: [],
  });

const operations = {
  "State@deploy": ["All", "Save", "Drop"],
  "Provider@deploy": ["Compare", "Put", "Delete"],
};

/** Runs the deploy, which can die before each request and before its answer. */
const deploy = (program: Program, world: World, first: string) =>
  program.run(
    "up",
    [first],
    Object.fromEntries(
      Object.entries(operations).map(([effect, ops]) => [
        effect,
        Object.fromEntries(
          ops.map((op) => [
            op,
            (...args: ReadonlyArray<Value>) => {
              world.step();
              const answer = world.answer(op, args);
              world.step();
              return answer;
            },
          ]),
        ),
      ]),
    ),
  );

const bindings = Object.fromEntries(
  Object.keys(operations).map((effect) => [effect, { version: "1", class: "command" as const }]),
);

/** The same with a journal, and takes up the run in it if there is one. */
async function journaled(module: CompiledModule, world: World, store: MemoryStore, build = "1") {
  const program = durable(module, { build });
  const run =
    (await store.records()).length === 0
      ? await DurableRun.start(program, store, { run: "r", entry: "up", args: ["a"], bindings })
      : await DurableRun.recover(program, store, { bindings });
  while (run.status.status === "waiting") {
    const { correlation, op, args } = run.status.operation;
    world.step();
    await run.beginDispatch(correlation);
    world.step();
    const answer = world.answer(op, args);
    world.step();
    await run.answer(correlation, answer);
  }
}

const dies = async (run: Promise<unknown>) => {
  try {
    await run;
    return false;
  } catch (error) {
    if (error instanceof Died) return true;
    if (error instanceof Error && error.cause instanceof Died) return true;
    throw error;
  }
};

describe("a deploy that dies", { timeout: 60_000 }, () => {
  let module: CompiledModule;
  let program: Program;
  beforeAll(async () => {
    const out = `${dir}/crash.mjs`;
    spawnSync(telos, ["compile", "--js", "--out", out, `${dir}/crash.telos`], { stdio: "inherit" });
    module = await import(pathToFileURL(out).href);
    program = compiled(module);
  });

  /** Every moment a deploy can die at, each with what `next` leaves after it. */
  async function* deaths(
    run: (w: World) => Promise<unknown>,
    next: (w: World) => Promise<unknown>,
    forgetful = false,
  ) {
    for (let die = 1; ; die++) {
      const world = new World(die, forgetful);
      if (!(await dies(run(world)))) return;
      await next(world);
      yield world.left;
    }
  }
  const undisturbed = async (first: string) => {
    const world = new World();
    await deploy(program, world, first);
    return world.left;
  };

  test("leaves nothing behind once the next deploy is through, also of an edited stack", async () => {
    for (const next of ["a", "z"]) {
      const expected = await undisturbed(next);
      let n = 0;
      for await (const left of deaths(
        (w) => deploy(program, w, "a"),
        (w) => deploy(program, w, next),
      )) {
        expect(left).toEqual(expected);
        n++;
      }
      expect(n).toBeGreaterThan(30);
    }
  });

  test("would leave resources that nobody knows of, without the rows it writes first", async () => {
    const expected = JSON.stringify(await undisturbed("z"));
    let lost = 0;
    for await (const left of deaths(
      (w) => deploy(program, w, "a"),
      (w) => deploy(program, w, "z"),
      true,
    ))
      if (JSON.stringify(left) !== expected) lost++;
    expect(lost).toBeGreaterThan(0);
  });

  test("goes on from a journal, if the program is still the same", async () => {
    const expected = await undisturbed("a");
    let store = new MemoryStore();
    const run = (w: World) => journaled(module, w, (store = new MemoryStore()));
    let n = 0;
    for await (const left of deaths(run, (w) => journaled(module, w, store), true)) {
      expect(left).toEqual(expected);
      n++;
    }
    expect(n).toBeGreaterThan(50);

    await dies(journaled(module, new World(20), (store = new MemoryStore())));
    const other = journaled(module, new World(), store, "2").catch((e: unknown) => e);
    expect(await other).toMatchObject({ constructor: JournalError, kind: "version" });
  });
});
