// Durable runs through "telos-js/journal", for a program compiled with `telos compile --js` and for the same
// one on the Wasm module. What a run does and writes in every way that a worker can be lost is
// blood/tools/check_js_journal.py's to check, against the native journal.

import { assert, describe, it } from "@effect/vitest";
import { execFileSync } from "node:child_process";
import { mkdtempSync, readdirSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { pathToFileURL } from "node:url";
import { afterAll } from "vitest";
import {
  decodeDurable,
  digest,
  durable,
  DurableRun,
  JournalError,
  MemoryStore,
  readJournalFile,
  StoreConflict,
  writeJournalFile,
  type Bindings,
  type DurableOptions,
  type DurableProgram,
  type Status,
  type Store,
} from "telos-js/journal";
import { FolderStore } from "telos-js/journal/node";
import { quoted } from "../src/journal/codec.ts";
import { err, formatValue, ok, TelosWasm, UNIT, type TracedSpan } from "telos-js/wasm";
import { readWasm } from "telos-js/wasm/node";
import { TELOS } from "../scripts/telos-command.ts";

const SOURCE = `
error Declined(reason: String)

effect Prices =
    | Of(item: String) -> Int

effect Bank =
    | Charge(cents: Int) -> Result<String, Declined>

impl Doubled for Prices {
    Of(item) => Prices.Of(item) * 2
}

fn main(items: List<String>) -> Result<String, Declined> requires { Prices, Bank, Wait } {
    mut total = 0
    for item in items {
        total += { Prices.Of(item) } given Doubled
    }
    let who = Wait.Receive("approval")
    let receipt = Bank.Charge(total)!
    Ok("{receipt} for {who}")
}

fn pair() -> Int requires Prices {
    Task.scope(fn {
        let a = Task.Fork(fn { Prices.Of("a") })
        let b = Task.Fork(fn { Prices.Of("b") })
        a.Join * 10 + b.Join
    })!
}

effect Setting<T> = Get(name: String) -> T

fn settings() -> (Int, String) requires { Setting<String>, Setting<Int> } {
    let size: Int = Setting<Int>.Get("size")
    let name: String = Setting<String>.Get("name")
    (size, name)
}

fn row() -> Int requires Prices {
    let n = Prices.Of("n")
    let many = List.length(List.filled(n, 0))
    Prices.Of("m") + many
}

fn half(n: Int) requires Prices {
    Prices.Of("n") / n
}
`;

const folder = mkdtempSync(join(tmpdir(), "telos-journal-"));
afterAll(() => rmSync(folder, { recursive: true }));
const at = (name: string): string => join(folder, name);
const telos = (...args: ReadonlyArray<string>): string =>
  execFileSync(TELOS, args, { encoding: "utf8" });

writeFileSync(at("app.telos"), SOURCE);
telos("compile", "-o", at("app.telosc"), at("app.telos"));
telos("compile", "--js", "-o", at("app.mjs"), at("app.telosc"));
const module = await import(pathToFileURL(at("app.mjs")).href);
const artifact = new Uint8Array(readFileSync(at("app.telosc")));
const engine = await TelosWasm.instantiate(readWasm(process.env["TELOS_WASM"]));

const PROGRAMS: ReadonlyArray<readonly [string, (options?: DurableOptions) => DurableProgram]> = [
  ["compiled", (options) => durable(module, options)],
  [
    "on the Wasm module",
    (options) => durable(engine.loadArtifact(artifact), { ...options, source }),
  ],
];
const source = await digest(artifact);
const [[, app]] = [PROGRAMS[0] ?? assert.fail()];

const bindings: Bindings = {
  Prices: { version: "v1", class: "observation" },
  Bank: { version: "v1", class: "command" },
  Wait: { version: "v1", class: "wait" },
};
const start = (program: DurableProgram, store: Store, entry = "main"): Promise<DurableRun> =>
  DurableRun.start(program, store, {
    run: "order-1",
    entry,
    args: entry === "main" ? [["tea", "milk"]] : entry === "half" ? [0n] : [],
    bindings,
  });
const recover = (program: DurableProgram, store: Store): Promise<DurableRun> =>
  DurableRun.recover(program, store, { bindings });

/** The key of the oldest operation. */
const oldest = (run: DurableRun): string => run.pending[0]?.correlation ?? "nothing";
const outcome = (s: Status): string =>
  s.status === "waiting" ? `waits on ${s.operation.id}` : JSON.stringify(s, show);
const show = (_: string, v: unknown): unknown => (typeof v === "bigint" ? `${v}` : v);

const failure = async (f: Promise<unknown>): Promise<JournalError> => {
  try {
    await f;
  } catch (error) {
    if (error instanceof JournalError) return error;
    throw error;
  }
  return assert.fail("it was not refused");
};

/** Each operation is answered by a worker of its own. */
async function withNewWorkers(program: () => DurableProgram, store: Store): Promise<string> {
  let run = await start(program(), store);
  for (const answer of [2n, 3n, "ada", ok("receipt")]) {
    // oxlint-disable-next-line no-await-in-loop -- one worker after the other
    await run.beginDispatch(oldest(run));
    // oxlint-disable-next-line no-await-in-loop
    await run.answer(oldest(run), answer);
    // oxlint-disable-next-line no-await-in-loop
    await run.release();
    // oxlint-disable-next-line no-await-in-loop
    run = await recover(program(), store);
  }
  return outcome(run.status);
}

const text = (records: ReadonlyArray<Uint8Array>): ReadonlyArray<string> =>
  records.map((r) => new TextDecoder().decode(r));

describe.each(PROGRAMS)("a durable program %s", (_, program) => {
  it("goes on with another worker after every answer, and ends the same", async () => {
    const lost = new MemoryStore();
    const done = await withNewWorkers(program, lost);
    assert.strictEqual(
      done,
      `{"status":"finished","outcome":"done","value":{"family":"Result","tag":"Ok","fields":["receipt for ada"]}}`,
    );
    const kept = new MemoryStore();
    const run = await start(program(), kept);
    for (const answer of [2n, 3n, "ada", ok("receipt")]) {
      // oxlint-disable-next-line no-await-in-loop -- in order
      await run.beginDispatch(oldest(run));
      // oxlint-disable-next-line no-await-in-loop
      await run.answer(oldest(run), answer);
    }
    assert.strictEqual(outcome(run.status), done);
    assert.deepStrictEqual(text(kept.records()), text(lost.records()));
    assert.strictEqual(
      outcome((await DurableRun.verify(program(), kept, { bindings })).status),
      done,
    );
  });

  it("says at which types an effect is asked, also to the next worker", async () => {
    const store = new MemoryStore();
    const settings = { bindings: { Setting: { version: "v1", class: "observation" } } } as const;
    const first = await DurableRun.start(program(), store, {
      run: "order-2",
      entry: "settings",
      args: [],
      ...settings,
    });
    assert.deepStrictEqual(first.pending[0]?.types, ["Int"]);
    await first.answer(oldest(first), 3n);
    await first.release();
    const next = await DurableRun.recover(program(), store, settings);
    assert.deepStrictEqual(next.pending[0]?.types, ["String"]);
    assert.notInclude(text(store.records()).join(), "String");
    await next.answer(oldest(next), "ada");
    assert.strictEqual(
      outcome(next.status),
      '{"status":"finished","outcome":"done","value":{"items":["3","ada"]}}',
    );
  });

  it("says what a lost worker may have sent", async () => {
    const store = new MemoryStore();
    const lost = await start(program(), store);
    assert.deepInclude(lost.pending[0], { id: "order-1/0/0", attempts: 0, recovered: false });
    assert.strictEqual(await lost.beginDispatch(oldest(lost)), 1);
    const run = await recover(program(), store);
    assert.deepInclude(run.pending[0], {
      id: "order-1/0/0",
      effect: "Prices",
      op: "Of",
      args: ["tea"],
      binding: { version: "v1", class: "observation" },
      attempts: 1,
      recovered: true,
    });
    assert.strictEqual(await run.beginDispatch(oldest(run)), 2);
  });

  it("keeps a defect as the run's outcome", async () => {
    const store = new MemoryStore();
    const run = await start(program(), store, "half");
    const ended = outcome(await run.answer(oldest(run), 1n));
    assert.include(ended, '"code":"division-by-zero"');
    assert.strictEqual(outcome((await recover(program(), store)).status), ended);
  });

  it("asks from two tasks at a time, and takes answers that come at once", async () => {
    const run = await start(program(), new MemoryStore(), "pair");
    assert.deepStrictEqual(
      run.pending.map((o) => o.id),
      ["order-1/0.0/0", "order-1/0.1/0"],
    );
    const [a, b] = run.pending.map((o) => o.correlation);
    const [first, last] = await Promise.all([run.answer(b ?? "", 3n), run.answer(a ?? "", 2n)]);
    assert.strictEqual(outcome(first), "waits on order-1/0.0/0");
    assert.deepInclude(last, { status: "finished", outcome: "done", value: 23n });
  });

  it("traces what a new worker does, not what it repeats", async () => {
    const told: Array<string> = [];
    const traced = program({
      tracer: {
        start: (span: TracedSpan, parent: unknown) => {
          told.push(`${String(parent)} > ${span.name}${span.replayed === true ? " again" : ""}`);
          return span.name;
        },
        end: (span, { outcome: how }) => told.push(`${String(span)}: ${how}`),
        within: (_span, handler) => handler(),
      },
    });
    const store = new MemoryStore();
    const lost = await start(traced, store);
    assert.deepStrictEqual(told.splice(0), [
      "undefined > main",
      "main > Prices.Of",
      "Prices.Of > Prices.Of",
    ]);
    await lost.answer(oldest(lost), 2n);
    assert.deepStrictEqual(told.splice(0), [
      "Prices.Of: ok",
      "Prices.Of: ok",
      "main > Prices.Of",
      "Prices.Of > Prices.Of",
    ]);
    const run = await recover(traced, store);
    assert.deepStrictEqual(told.splice(0), [
      "undefined > main again",
      "main > Prices.Of again",
      "Prices.Of > Prices.Of again",
    ]);
    await run.cancel(oldest(run));
    assert.deepStrictEqual(told.splice(0), [
      "Prices.Of: cancelled",
      "Prices.Of: cancelled",
      "main: cancelled",
    ]);
  });
});

describe("the codec", () => {
  const read = (text: string) => decodeDurable(new TextEncoder().encode(text));

  it("refuses a second spelling of Option, Result and errors", () => {
    for (const text of ["VN6;Result3;Err1;T", "VN6;Option4;Some1;U", "VN5;error4;Lost0;"]) {
      assert.throws(() => read(text), /unknown variant family/);
    }
    assert.deepStrictEqual(read("VR3;Err1;T"), err(true));
  });

  it("writes control characters in a message as the native journal does", () => {
    assert.strictEqual(
      quoted('"\\\n\r\t\0\x1b\x7f\x85 é😀'),
      String.raw`"\"\\\n\r\t\0\u{1b}\u{7f}\u{85} é😀"`,
    );
  });
});

describe("a journal", () => {
  it("lets one worker at a time go on", async () => {
    const store = new MemoryStore();
    const [one, two] = [await start(app(), store), await recover(app(), store)];
    await one.answer(oldest(one), 2n);
    const late = await failure(two.answer(oldest(two), 5n));
    assert.strictEqual(late.kind, "store");
    assert.instanceOf(late.cause, StoreConflict);
    assert.strictEqual((await failure(two.beginDispatch("order-1/0/0@"))).kind, "poisoned");
    assert.strictEqual(oldest(await recover(app(), store)), oldest(one));
  });

  it("belongs to one program, build and set of bindings", async () => {
    const store = new MemoryStore();
    await start(app(), store);
    const other = durable(module, { source: "0".repeat(64) });
    const changed = { ...bindings, Bank: { version: "v2", class: "command" as const } };
    for (const refused of [
      recover(other, store),
      recover(app({ build: "next" }), store),
      DurableRun.recover(app(), store, { bindings: changed }),
    ]) {
      // oxlint-disable-next-line no-await-in-loop -- each is refused by itself
      assert.strictEqual((await failure(refused)).kind, "version");
    }
    assert.strictEqual((await failure(start(app(), store))).kind, "journal");
  });

  it("is a folder in Node, which one worker at a time can add to", async () => {
    const store = new FolderStore(at("folder/order-1"));
    assert.deepStrictEqual(await store.records(), []);
    await withNewWorkers(app, store);
    const records = await store.records();
    const names = readdirSync(at("folder/order-1"));
    assert.strictEqual(names.length, records.length);
    const whole = Buffer.concat(names.map((n) => readFileSync(at(`folder/order-1/${n}`))));
    assert.deepStrictEqual(new Uint8Array(whole), await writeJournalFile(records));

    const rivals = Array.from({ length: 8 }, () => new FolderStore(at("folder/order-1")));
    const added = await Promise.allSettled(
      rivals.map((s, i) => s.append(records.length, new Uint8Array([i]))),
    );
    const refused = added.flatMap((r) => (r.status === "rejected" ? [String(r.reason)] : []));
    assert.strictEqual(refused.length, 7);
    for (const r of refused) assert.match(r, /^StoreConflict/);
    assert.strictEqual((await store.records()).length, records.length + 1);
    await store.append(records.length + 5, new Uint8Array()).then(
      () => assert.fail("a gap"),
      (error: unknown) => assert.instanceOf(error, StoreConflict),
    );

    writeFileSync(at(`folder/order-1/${names[2] ?? ""}`), "TJ1 1 ");
    assert.match((await failure(store.records())).message, /damaged/);
    rmSync(at(`folder/order-1/${names[2] ?? ""}`));
    assert.match((await failure(store.records())).message, /missing/);
  });

  it("goes on in the telos command, and the other way round", async () => {
    const runs = at("runs");
    // The command's journals name its own bindings.
    const host = { version: "telos-workflow-1", class: "command" } as const;
    const theirs: Bindings = { Prices: host, Bank: host, Wait: { ...host, class: "wait" } };
    const file = join(runs, "order-1/1.journal");
    const answer = (id: string, value: string): string =>
      telos("workflow", "answer", runs, id, value);

    const asked = telos("workflow", "start", runs, "order-1", at("app.telos"), '["tea", "milk"]');
    assert.include(asked, 'ask order-1/0/0 Prices.Of("tea")');
    answer("order-1/0/0", "2");

    // Here with the second price, and back.
    const store = new MemoryStore(await readJournalFile(new Uint8Array(readFileSync(file))));
    const run = await DurableRun.recover(app(), store, { bindings: theirs });
    assert.deepInclude(run.pending[0], { id: "order-1/0/1", args: ["milk"], attempts: 1 });
    await run.answer(oldest(run), 3n);
    writeFileSync(file, await writeJournalFile(store.records()));
    assert.include(telos("workflow", "tick", runs), 'receive order-1/0/2 "approval"');
    telos("workflow", "signal", runs, "order-1", "approval", "ada");
    const done = answer("order-1/0/3", 'Ok("receipt")');
    assert.include(done, 'done order-1 Ok("receipt for ada")');

    const whole = new MemoryStore(await readJournalFile(new Uint8Array(readFileSync(file))));
    const end = await DurableRun.verify(app(), whole, { bindings: theirs });
    assert.strictEqual(end.status.status, "finished");
  });

  it("is as it was when a worker needs more memory than its limit", async () => {
    const program = (maxBytes: number): DurableProgram =>
      durable(engine.loadArtifact(artifact), { source, limits: { maxBytes } });
    const store = new MemoryStore();
    const run = await start(program(100_000), store, "row");
    const refused = await failure(run.answer(oldest(run), 50_000n));
    assert.strictEqual(refused.kind, "limit");
    assert.match(refused.message, /Out of memory.*recover the run with a higher one/);
    assert.strictEqual((await failure(run.answer("row", 1n))).kind, "poisoned");
    // The answer is in it, and no end. So another worker with more goes on, and one without doesn't.
    assert.lengthOf(store.records(), 3);
    assert.strictEqual((await failure(recover(program(100_000), store))).kind, "limit");
    const next = await recover(program(1_000_000), store);
    assert.strictEqual(
      outcome(await next.answer(oldest(next), 1n)),
      '{"status":"finished","outcome":"done","value":"50001"}',
    );
    const compiled = durable(module, { limits: { maxBytes: 100_000 } });
    assert.strictEqual((await failure(start(compiled, new MemoryStore(), "row"))).kind, "start");
  });

  it("holds data, and nothing that only this process has", async () => {
    const run = await start(app(), new MemoryStore());
    const before = run.committed;
    assert.strictEqual((await failure(run.answer(oldest(run), () => 1))).kind, "not-durable");
    assert.strictEqual((await failure(run.answer(oldest(run), UNIT))).kind, "refused");
    assert.strictEqual((await failure(run.answer("order-1/0/0", 1n))).kind, "stale");
    assert.strictEqual(run.committed, before);
    const next = await run.answer(oldest(run), 1n);
    assert.strictEqual(next.status === "waiting" && formatValue(next.operation.args[0]), '"milk"');
  });
});
