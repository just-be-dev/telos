// The three WebAssembly modules and compiled JavaScript in a real browser. Everywhere else they run in Node.
import { execFileSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { createServer, type Server } from "node:http";
import { stripTypeScriptTypes } from "node:module";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { afterAll, beforeAll, describe, expect, it } from "vitest";
import { RUNTIME_WASM_PATH, defaultWasmPath } from "../src/wasm/module.node.ts";
import { CHROME, openChrome, type Chrome } from "./support/chrome.ts";
import { COMPILER_PATH } from "./support/compiler.ts";

const TELOS = fileURLToPath(new URL("../blood/out/telos", import.meta.url));

const PROGRAM = `import std/machine {Machine, or_stay}

type Gate = Locked | Open(coins: Int)

error Shut(gate: Gate)
error Bent

effect Turnstile =
    | Coin(good: Bool) -> Result<Int, Bent>
    | Push -> Result<String, Shut>
    | Look -> Gate

fn accept(good: Bool) {
    good ? 1 ?? Bent
}

fn turnstile<A>(gate: Gate, request: Effect<Turnstile, A>) -> (Gate, A) {
    match (gate, request) {
        (Locked, Turnstile.Coin(good)) => or_stay(gate) { (.Open(accept(good)!), 1) }
        (Open(n), Turnstile.Coin(good)) => or_stay(gate) { (.Open(n + accept(good)!), n + 1) }
        (Open(_), Turnstile.Push) => (.Locked, Ok("through"))
        (Locked, Turnstile.Push) => (gate, Err(Shut(gate)))
        (_, Turnstile.Look) => (gate, gate)
    }
}

fn visit() {
    let early = Turnstile.Push
    let bent = Turnstile.Coin(false)
    let coins = Turnstile.Coin(true)! + Turnstile.Coin(true)!
    let open = Turnstile.Look
    (early, bent, coins, open, Turnstile.Push!, Turnstile.Look)
}

fn both(f: fn<A>(A) -> List<A>) {
    (f(1), f("x"))
}

fn main() {
    (visit()! given Machine<Turnstile>(Locked, turnstile), both(fn(x) { [x, x] }))
}
`;

const ANSWER = `Ok(((Err(Shut(Locked)), Err(Bent), 3, Open(2), "through", Locked), ([1, 1], ["x", "x"])))`;

describe.skipIf(CHROME === undefined)("in a browser", () => {
  let server: Server;
  let chrome: Chrome;
  const temporary = mkdtempSync(join(tmpdir(), "telos-browser-test-"));

  beforeAll(async () => {
    writeFileSync(join(temporary, "main.telos"), PROGRAM);
    execFileSync(TELOS, [
      "compile",
      "--out",
      join(temporary, "main.telosc"),
      join(temporary, "main.telos"),
    ]);
    const files: Readonly<Record<string, string | URL>> = {
      "/full.wasm": defaultWasmPath(),
      "/runtime.wasm": RUNTIME_WASM_PATH,
      "/compiler.wasm": COMPILER_PATH,
      "/main.telosc": join(temporary, "main.telosc"),
    };
    server = createServer((request, response) => {
      const path = request.url ?? "/";
      const file = files[path];
      if (file !== undefined) {
        response.writeHead(200, { "content-type": "application/wasm" }).end(readFileSync(file));
      } else if (/^\/src\/[\w/]+\.ts$/.test(path)) {
        const source = readFileSync(new URL(`..${path}`, import.meta.url), "utf8");
        response
          .writeHead(200, { "content-type": "text/javascript" })
          .end(stripTypeScriptTypes(source));
      } else {
        response
          .writeHead(200, { "content-type": "text/html" })
          .end("<!doctype html><title>Telos</title>");
      }
    });
    await new Promise<void>((listening) => server.listen(0, "127.0.0.1", listening));
    const address = server.address();
    if (address === null || typeof address === "string") throw new Error("no port");
    chrome = await openChrome();
    await chrome.goto(`http://127.0.0.1:${address.port}/`);
    await chrome.page(`(async () => {
      window.telos = await import("/src/wasm/index.ts");
      window.compiled = (await import("/src/compiled.ts")).compiled;
      window.open_ = async (name) => telos.TelosWasm.instantiate(await (await fetch(name)).arrayBuffer());
      window.program = async (name) => (await open_(name)).loadModulesSync("main", telos.memoryModules({ main: ${JSON.stringify(PROGRAM)} }));
    })()`);
  }, 60_000);

  afterAll(async () => {
    await chrome?.close();
    server?.close();
    rmSync(temporary, { recursive: true });
  });

  it("checks and runs a program", async () => {
    expect(
      await chrome.page(
        `(async () => telos.formatValue((await program("/full.wasm")).call("main")))()`,
      ),
    ).toBe(ANSWER);
  });

  it("runs an artifact on the module without a compiler", async () => {
    expect(
      await chrome.page(`(async () => {
        const artifact = new Uint8Array(await (await fetch("/main.telosc")).arrayBuffer());
        return telos.formatValue((await open_("/runtime.wasm")).loadArtifact(artifact).call("main"));
      })()`),
    ).toBe(ANSWER);
  });

  it("writes JavaScript and runs that", async () => {
    expect(
      await chrome.page(`(async () => {
        const text = (await program("/compiler.wasm")).compile();
        const address = URL.createObjectURL(new Blob([text], { type: "text/javascript" }));
        return telos.formatValue(compiled(await import(address)).call("main"));
      })()`),
    ).toBe(ANSWER);
  });

  it("says what to write where a program declares a machine", async () => {
    expect(
      await chrome.page(`(async () => {
        const report = (await open_("/full.wasm")).check("effect E = A -> Int\\nmachine M for E {\\n state = Int\\n}\\n");
        return report.diagnostics.map((d) => d.message);
      })()`),
    ).toEqual(["`machine` is not a declaration any more: write a state machine with std/machine"]);
  });
});
