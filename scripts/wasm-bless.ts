// Re-record what the Wasm modules answer to the requests in test/fixtures/wasm, after an
// intended change. test/wasm.test.ts and test/wasm-runtime.test.ts compare them byte for
// byte. A new request is a line with an empty response, recorded here.
//   mise run wasm:bless
import { readFileSync, writeFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { DEFAULT_WASM_PATH, RUNTIME_WASM_PATH } from "../src/wasm/node.ts";
import { TelosWasm } from "../src/wasm/runtime.ts";

interface Exchange {
  readonly op: string;
  readonly request: string;
  readonly response: string;
}

const fixtures = [
  { file: "protocol.jsonl", module: DEFAULT_WASM_PATH },
  { file: "artifact.jsonl", module: RUNTIME_WASM_PATH },
];

for (const { file, module } of fixtures) {
  const path = fileURLToPath(new URL(`../test/fixtures/wasm/${file}`, import.meta.url));
  const compiled = new WebAssembly.Module(readFileSync(module));
  const operations = new Set(WebAssembly.Module.exports(compiled).map((e) => e.name));
  const telos = TelosWasm.instantiateSync(compiled);
  let changed = 0;
  const refused: Array<string> = [];
  const lines = readFileSync(path, "utf8")
    .split("\n")
    .filter((line) => line.length > 0)
    .map((line, i) => {
      const { op, request, response }: Exchange = JSON.parse(line);
      // What a module without the operation answers natively; the tests skip it too.
      if (!operations.has(`telos_${op}`)) return line;
      // An artifact is recorded in hex.
      const sent = op === "load_artifact" ? Uint8Array.from(Buffer.from(request, "hex")) : request;
      const actual = telos.raw(op, sent);
      if (actual === response) return line;
      // An artifact of an older format can't be the request any more.
      if (op === "load_artifact" && response.startsWith('{"ok"') && !actual.startsWith('{"ok"'))
        refused.push(`line ${i + 1}: ${actual}`);
      changed += 1;
      return JSON.stringify({ op, request, response: actual });
    });
  if (refused.length > 0) {
    console.error(
      `test/fixtures/wasm/${file} is as it was: these artifacts loaded and are refused now. Compile them again (docs/artifacts.md, "Recorded answers").\n${refused.join("\n")}`,
    );
    process.exitCode = 1;
    continue;
  }
  writeFileSync(path, `${lines.join("\n")}\n`);
  console.log(`test/fixtures/wasm/${file}: ${changed} of ${lines.length} answers changed`);
}
