// The runtime-only Wasm module (scripts/build-wasm.sh runtime: target/wasm/telos-runtime.wasm,
// the global setup builds it): trusted artifacts from `telos compile` run with no
// parser or checker in the module (docs/artifacts.md).
//
// 1. The artifact transcript recorded from the native runtime-only build
//    (crates/telos-wasm/tests/fixtures/artifact.jsonl: approval, ATM, values and
//    limits, grants, refused artifacts, the deepest artifact the decoder takes) is
//    replayed against the runtime-only module byte for byte, and against the full
//    module, which loads artifacts the same way.
// 2. The JS adapter (`TelosWasm#loadArtifact`) and the Effect API (`loadArtifact`).

import { execFileSync, spawnSync } from "node:child_process";
import { mkdirSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { assert, describe, it } from "@effect/vitest";
import * as Effect from "effect/Effect";
import * as Exit from "effect/Exit";
import * as TelosWasmEffect from "telos-js/wasm/effect";
import { RUNTIME_WASM_PATH, readWasm } from "telos-js/wasm/node";
import { TelosError, TelosWasm, TelosWasmError, formatValue } from "telos-js/wasm";

const runtimeBytes = readWasm(process.env["TELOS_RUNTIME_WASM"] ?? RUNTIME_WASM_PATH);
const fullBytes = readWasm(process.env["TELOS_WASM"]);
const runtime = (): Promise<TelosWasm> => TelosWasm.instantiate(runtimeBytes);

interface Exchange {
  readonly op: string;
  readonly request: string;
  readonly response: string;
}

const transcript: ReadonlyArray<Exchange> = readFileSync(
  new URL("../crates/telos-wasm/tests/fixtures/artifact.jsonl", import.meta.url),
  "utf8",
)
  .split("\n")
  .filter((line) => line.length > 0)
  .map((line): Exchange => JSON.parse(line));

const fromHex = (hex: string): Uint8Array =>
  Uint8Array.from({ length: hex.length / 2 }, (_, i) => parseInt(hex.slice(2 * i, 2 * i + 2), 16));

/** The artifact of an example, compiled by the CLI (as `telos compile` would). */
const compiled = (example: string): Uint8Array => {
  mkdirSync(new URL("../target/artifacts/", import.meta.url), { recursive: true });
  const out = fileURLToPath(new URL(`../target/artifacts/test-${example}c`, import.meta.url));
  execFileSync(
    "cargo",
    [
      "run",
      "-q",
      "--locked",
      "-p",
      "telos-cli",
      "--",
      "compile",
      `examples/${example}`,
      "--out",
      out,
    ],
    { cwd: fileURLToPath(new URL("..", import.meta.url)), stdio: ["ignore", "ignore", "inherit"] },
  );
  return readFileSync(out);
};

const APPROVAL = compiled("approval.telos");

/** Replay the transcript on `telos`; mismatches (at most 5) and the count replayed. */
const replay = (telos: TelosWasm, skip: (e: Exchange) => boolean) => {
  const mismatches: Array<string> = [];
  let replayed = 0;
  for (const [i, e] of transcript.entries()) {
    if (skip(e)) continue;
    const request = e.op === "load_artifact" ? fromHex(e.request) : e.request;
    const actual = telos.raw(e.op, request);
    if (actual !== e.response && mismatches.length < 5) {
      mismatches.push(
        `line ${i + 1} ${e.op} ${e.request.slice(0, 120)}\n  native ${e.response.slice(0, 300)}\n  wasm   ${actual.slice(0, 300)}`,
      );
    }
    replayed += 1;
  }
  return { mismatches, replayed };
};

describe("the runtime-only module", () => {
  it("imports nothing and exports only the runtime's operations", () => {
    const module = new WebAssembly.Module(runtimeBytes);
    assert.deepStrictEqual(WebAssembly.Module.imports(module), []);
    const names = new Set(WebAssembly.Module.exports(module).map((e) => e.name));
    for (const op of [
      "load_artifact",
      "signature",
      "call",
      "start",
      "step",
      "complete",
      "cancel",
      "stats",
    ]) {
      assert.isTrue(names.has(`telos_${op}`), op);
    }
    for (const op of ["load", "check", "outline", "std", "contract", "graph_begin", "graph_link"]) {
      assert.isFalse(names.has(`telos_${op}`), op);
    }
  });

  it("is a fraction of the full module", () => {
    assert.isBelow(runtimeBytes.length, fullBytes.length / 2);
  });

  it("replays the native artifact transcript byte for byte", async () => {
    const telos = await runtime();
    // `contract` is the compile side's: the module has no such export.
    const { mismatches, replayed } = replay(telos, (e) => e.op === "contract");
    assert.deepStrictEqual(mismatches, []);
    assert.strictEqual(replayed, transcript.length - 1);
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("the transcript covers effects, grants, limits, refusals and the deepest artifact", () => {
    const responses = transcript.map((e) => e.response).join("\n");
    for (const needle of [
      '"status":"suspended"',
      '"status":"cancelled"',
      "which the host does not provide",
      "is not an effect declared by the script",
      '"code":"frame-limit"',
      '"code":"list-limit"',
      "not a Telos artifact",
      "the artifact is truncated",
      "is not supported",
      "checksum does not match",
      "nests deeper than 1024",
    ]) {
      assert.include(responses, needle);
    }
  });

  it("refuses the compile side with a message that says what to do", async () => {
    const telos = await runtime();
    assert.isTrue(telos.runtimeOnly);
    assert.isFalse(telos.supports("load"));
    assert.isTrue(telos.supports("load_artifact"));
    assert.throws(() => telos.load("fn main() { 1 }"), /runtime-only build.*loadArtifact/);
    assert.throws(() => telos.check("fn main() { 1 }"), /runtime-only build/);
    assert.throws(() => telos.standardLibrary(), /runtime-only build/);
  });
});

describe("the full module loads artifacts too", () => {
  it("replays the artifact transcript as the runtime-only module does", async () => {
    const telos = await TelosWasm.instantiate(fullBytes);
    assert.isFalse(telos.runtimeOnly);
    // `contract` answers in the full module (refused for an artifact's program).
    const { mismatches } = replay(telos, (e) => e.op === "contract");
    assert.deepStrictEqual(mismatches, []);
  });

  it("an artifact answers as its source does", async () => {
    const telos = await TelosWasm.instantiate(fullBytes);
    const source = telos.load(
      readFileSync(new URL("../examples/approval.telos", import.meta.url), "utf8"),
    );
    const artifact = telos.loadArtifact(APPROVAL);
    assert.deepStrictEqual(artifact.effects, source.effects);
    assert.strictEqual(formatValue(artifact.call("main")), formatValue(source.call("main")));
    assert.deepStrictEqual(artifact.signature("ticket_review"), source.signature("ticket_review"));
    assert.throws(() => artifact.contract(), /no host contract/);
    source.dispose();
    artifact.dispose();
  });
});

describe("runtime-only benchmark", () => {
  const run = (expect: string) =>
    spawnSync(
      process.execPath,
      [
        "scripts/bench-wasm.ts",
        JSON.stringify({
          artifact: "target/artifacts/test-approval.telosc",
          entry: "main",
          grants: [],
          expect,
          requests: 0,
          slice: 1 << 20,
          limit: 60,
          warmup: 0,
          time: 0,
          minRuns: 2,
          maxRuns: 2,
        }),
      ],
      { cwd: fileURLToPath(new URL("..", import.meta.url)), encoding: "utf8" },
    );

  it("separates warm-up and checked samples and reports memory capacity", () => {
    const child = run("((10, 11), (12, 13))");
    assert.strictEqual(child.status, 0, child.stderr);
    const report = JSON.parse(child.stdout);
    assert.strictEqual(report.warmup_runs, 1);
    assert.lengthOf(report.wall_ns, 2);
    const memory = report.linear_memory_bytes;
    assert.isAbove(memory.initial, 0);
    assert.isAtLeast(memory.loaded, memory.initial);
    assert.isAtLeast(memory.first_run, memory.loaded);
    assert.isAtLeast(memory.final, memory.first_run);
  });

  it("rejects an incorrect workload result before reporting timings", () => {
    const child = run("wrong");
    assert.strictEqual(child.status, 1);
    assert.match(child.stderr, /expected wrong/);
    assert.strictEqual(child.stdout, "");
  });
});

describe("loadArtifact", () => {
  it("loads, calls and answers a host effect", async () => {
    const telos = await runtime();
    const program = telos.loadArtifact(APPROVAL);
    assert.includeMembers([...program.functions], ["main", "ticket_review"]);
    assert.includeMembers([...program.effects], ["Approval", "Counter"]);
    assert.deepStrictEqual(program.diagnostics, []);
    assert.strictEqual(formatValue(program.call("main")), "((10, 11), (12, 13))");
    const state = program.start("ticket_review", ["ship it"], { capabilities: ["Approval"] });
    assert.strictEqual(state.status, "suspended");
    if (state.status !== "suspended") return;
    assert.strictEqual(`${state.request.effect}.${state.request.op}`, "Approval.Wait");
    const done = state.resume(true);
    assert.strictEqual(done.status, "done");
    if (done.status === "done") assert.strictEqual(formatValue(done.value), "((100, 101), true)");
    // Grants are checked as for source.
    assert.throws(() => program.start("ticket_review", ["x"]), /requires Approval/);
    program.dispose();
    assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
  });

  it("refuses bytes that are not a sound artifact as an artifact failure", async () => {
    const telos = await runtime();
    const damaged = APPROVAL.map((byte, i) => (i === APPROVAL.length - 1 ? byte ^ 0x40 : byte));
    for (const [bytes, message] of [
      [new TextEncoder().encode("fn main() { 1 }"), /not a Telos artifact/],
      [APPROVAL.subarray(0, 20), /truncated/],
      [damaged, /checksum/],
    ] as const) {
      try {
        telos.loadArtifact(bytes);
        assert.fail("loaded");
      } catch (error) {
        assert.instanceOf(error, TelosWasmError);
        assert.instanceOf(error, TelosError);
        if (!(error instanceof TelosWasmError)) return;
        assert.match(error.message, message);
        assert.strictEqual(error.code, "artifact");
        assert.strictEqual(error.failure, "artifact");
        assert.strictEqual(error.kind, "runtime");
        assert.isUndefined(error.loc);
      }
    }
    // The instance is unharmed.
    assert.strictEqual(
      formatValue(telos.loadArtifact(APPROVAL).call("main")),
      "((10, 11), (12, 13))",
    );
  });
});

describe("the Effect API", () => {
  const layer = TelosWasmEffect.layer(runtimeBytes);

  it.effect("loadArtifact is scoped and runs host effects", () =>
    Effect.gen(function* () {
      const asked: Array<string> = [];
      const answer = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.loadArtifact(APPROVAL);
          return yield* TelosWasmEffect.run(program, "ticket_review", ["ship it"], {
            Approval: {
              Wait: (text) => Effect.sync(() => (asked.push(formatValue(text)), true)),
            },
          });
        }),
      );
      assert.strictEqual(formatValue(answer), "((100, 101), true)");
      assert.deepStrictEqual(asked, ['"ship it"']);
      const telos = yield* TelosWasmEffect.TelosWasm;
      assert.deepStrictEqual(telos.stats(), { programs: 0, executions: 0, graphs: 0 });
    }).pipe(Effect.provide(layer)),
  );

  it.effect("a refused artifact is a TelosRuntimeError; a missing grant a TelosHostError", () =>
    Effect.gen(function* () {
      const refused = yield* Effect.scoped(
        TelosWasmEffect.loadArtifact(APPROVAL.subarray(0, 20)),
      ).pipe(Effect.exit);
      assert.isTrue(Exit.isFailure(refused));
      const tag = yield* Effect.scoped(TelosWasmEffect.loadArtifact(APPROVAL.subarray(0, 20))).pipe(
        Effect.as("loaded"),
        Effect.catchTag("TelosRuntimeError", (e) => Effect.succeed(`${e._tag}: ${e.reason}`)),
      );
      assert.strictEqual(tag, "TelosRuntimeError: the artifact is truncated");
      const missing = yield* Effect.scoped(
        Effect.gen(function* () {
          const program = yield* TelosWasmEffect.loadArtifact(APPROVAL);
          return yield* TelosWasmEffect.run(program, "ticket_review", ["x"], {});
        }),
      ).pipe(Effect.catchTag("TelosHostError", (e) => Effect.succeed(e.reason)));
      assert.match(String(missing), /requires Approval/);
    }).pipe(Effect.provide(layer)),
  );
});
