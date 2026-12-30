// Host contracts through the Wasm module (docs/host-contract.md): byte parity with
// the native `telos inspect --json` (the recorded test/fixtures/contract/*/contract.json),
// schema validation, the Effect API's scoped lifecycle and driving a host from a
// contract with same-name imported effects.

import { readFileSync } from "node:fs";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as TelosWasmEffect from "telos-js/wasm/effect";
import { readWasm } from "telos-js/wasm/node";
import {
  TelosWasm,
  UNIT,
  formatValue,
  memoryModules,
  type HostContract,
  type Program,
  type Value,
} from "telos-js/wasm";

const bytes = readWasm(process.env["TELOS_WASM"]);

const FIXTURES = new URL("./fixtures/contract/", import.meta.url);
const fixture = (path: string): string => readFileSync(new URL(path, FIXTURES), "utf8");

/** A fixture's modules, by id, as `telos inspect` loads them from its directory. */
const GRAPHS: Readonly<Record<string, Readonly<Record<string, string>>>> = {
  inventory: { main: fixture("inventory/main.telos"), ledger: fixture("inventory/ledger.telos") },
  "same-name": { main: fixture("same-name/main.telos"), audit: fixture("same-name/audit.telos") },
};

const loadFixture = (telos: TelosWasm, name: string): Program =>
  telos.loadModulesSync("main", memoryModules(GRAPHS[name] ?? {}));

/** The raw responses `telos` sends for `op`, as the protocol carries them. */
const recordRaw = (telos: TelosWasm, op: string): Array<string> => {
  const seen: Array<string> = [];
  const raw = telos.raw.bind(telos);
  telos.raw = (o, request) => {
    const response = raw(o, request);
    if (o === op) seen.push(response);
    return response;
  };
  return seen;
};

describe("host contracts through Wasm", () => {
  for (const name of Object.keys(GRAPHS)) {
    it(`gives the native bytes for ${name}`, async () => {
      const telos = await TelosWasm.instantiate(bytes);
      const responses = recordRaw(telos, "contract");
      const program = loadFixture(telos, name);
      const contract = program.contract();
      const golden = fixture(`${name}/contract.json`);
      // The CLI pretty-prints the document the module sends compactly: same keys, same
      // order, same text.
      const compact = JSON.stringify(JSON.parse(golden));
      assert.deepStrictEqual(responses, [`{"ok":{"contract":${compact}}}`]);
      assert.deepStrictEqual(contract, JSON.parse(golden));
      program.dispose();
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    });
  }

  it.effect("decodes a sized integer", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      const program = telos.load("pub fn twice(ns: List<UInt8>) -> Int64 { 2 }");
      const contract = yield* TelosWasmEffect.contract(program);
      const [entry] = contract.entries;
      assert.deepStrictEqual(entry?.params[0]?.type, {
        kind: "list",
        item: { kind: "fixed_int", name: "UInt8" },
      });
      assert.deepStrictEqual(entry?.result, { kind: "fixed_int", name: "Int64" });
    }).pipe(Effect.provide(TelosWasmEffect.layer(bytes))),
  );

  it.effect("validates documents: another version fails, unknown fields are dropped", () =>
    Effect.gen(function* () {
      const golden: HostContract = JSON.parse(fixture("inventory/contract.json"));
      const newer = yield* Effect.flip(
        TelosWasmEffect.decodeHostContract({ ...golden, version: 2 }),
      );
      assert.strictEqual(newer._tag, "HostContractInvalid");
      assert.match(newer.message, /version/);
      const broken = yield* Effect.flip(
        TelosWasmEffect.decodeHostContract({
          ...golden,
          entries: [{ ...golden.entries[0], result: { kind: "quaternion" } }],
        }),
      );
      assert.strictEqual(broken._tag, "HostContractInvalid");
      assert.strictEqual(
        (yield* Effect.flip(TelosWasmEffect.decodeHostContract("{}")))._tag,
        "HostContractInvalid",
      );
      const extended = yield* TelosWasmEffect.decodeHostContract({ ...golden, later: true });
      assert.deepStrictEqual(extended, golden);
    }),
  );

  it.effect("describes opaque imports and generic effects", () =>
    Effect.gen(function* () {
      const program = yield* TelosWasmEffect.loadModules(
        "main",
        TelosWasmEffect.syncLoader(memoryModules(GRAPHS["inventory"] ?? {})),
      );
      const contract = yield* TelosWasmEffect.contract(program, ["account", "restock"]);
      assert.deepStrictEqual(
        contract.entries.map((e) => [e.name, e.start, e.requires]),
        [
          ["account", "call", []],
          ["restock", "start", ["Store", "Log"]],
        ],
      );
      const account = contract.types["Account@ledger"];
      assert.deepStrictEqual(
        account && [
          account.module,
          account.visibility,
          account.kind === "union" && account.alternatives,
        ],
        ["ledger", "opaque", null],
      );
      const store = contract.effects["Store"];
      assert.deepStrictEqual([store?.type_params, store?.includes], [["K", "V"], ["Reader"]]);
      assert.deepStrictEqual(
        store?.operations?.map((o) => o.name),
        ["Put", "Get"],
      );
      assert.deepStrictEqual(contract.entries[1]?.instances, [
        { effect: "Store", args: [{ kind: "string" }, { kind: "int" }] },
      ]);
    }).pipe(Effect.scoped, Effect.provide(TelosWasmEffect.layer(bytes))),
  );

  it.effect("answers a contract's entries by its effect keys, same-name imports included", () =>
    Effect.gen(function* () {
      const program = yield* TelosWasmEffect.loadModules(
        "main",
        TelosWasmEffect.syncLoader(memoryModules(GRAPHS["same-name"] ?? {})),
      );
      const contract = yield* TelosWasmEffect.contract(program, ["both"]);
      const both = contract.entries[0];
      assert.deepStrictEqual(both?.requires, ["Log", "Log@audit"]);
      assert.deepStrictEqual(
        Object.entries(contract.effects).map(([key, e]) => [key, e.name, e.module]),
        [
          ["Log", "Log", "main"],
          ["Log@audit", "Log", "audit"],
        ],
      );
      // A host built from the contract alone: one handler per operation, keyed as
      // the contract keys the effects.
      const seen: Array<string> = [];
      const handlers = Object.fromEntries(
        (both?.requires ?? []).map((key) => [
          key,
          Object.fromEntries(
            (contract.effects[key]?.operations ?? []).map((op) => [
              op.name,
              (...args: Array<Value>) =>
                Effect.sync(() => {
                  seen.push(`${key}.${op.name}(${args.map(formatValue).join(", ")})`);
                  return UNIT;
                }),
            ]),
          ),
        ]),
      );
      yield* TelosWasmEffect.run(program, "both", ["hi"], handlers);
      assert.deepStrictEqual(seen, ['Log.Info("hi")', 'Log@audit.Write("hi")']);
    }).pipe(Effect.scoped, Effect.provide(TelosWasmEffect.layer(bytes))),
  );

  it.effect("a program's contract ends with its scope", () =>
    Effect.gen(function* () {
      const telos = yield* TelosWasmEffect.TelosWasm;
      const program = yield* Effect.scoped(
        Effect.gen(function* () {
          const loaded = yield* TelosWasmEffect.load("pub fn main() { 1 }");
          const contract = yield* TelosWasmEffect.contract(loaded);
          assert.deepStrictEqual(
            contract.entries.map((e) => e.name),
            ["main"],
          );
          const unknown = yield* Effect.flip(TelosWasmEffect.contract(loaded, ["nope"]));
          assert.strictEqual(unknown._tag, "TelosHostError");
          assert.match(unknown.message, /no function nope/);
          return loaded;
        }),
      );
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
      const disposed = yield* Effect.flip(TelosWasmEffect.contract(program));
      assert.strictEqual(disposed._tag, "TelosHostError");
      assert.match(disposed.message, /disposed/);
    }).pipe(Effect.provide(TelosWasmEffect.layer(bytes))),
  );
});
