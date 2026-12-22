#!/usr/bin/env node
// The RUN-PROTOCOL.md commands against out/telos.wasm. The module is stateless between calls,
// so every command replays the ones before it in a fresh instance (runs are deterministic).
//   run-wasm.mjs FILE.telosc           commands on stdin, one event a line
//   run-wasm.mjs --check FILE.telos    what the module's checker prints
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
const module = new WebAssembly.Module(readFileSync(new URL("../out/telos.wasm", import.meta.url)));
if (WebAssembly.Module.imports(module).length) throw new Error("the module imports something");
export function call(name, ...inputs) {
  const e = new WebAssembly.Instance(module).exports;
  e.__wasm_call_ctors?.();
  const put = (bytes) => {
    const at = e.blood_alloc(Math.max(bytes.length, 1), 16) >>> 0;
    if (!at) throw new Error("blood_alloc failed");
    new Uint8Array(e.memory.buffer, at, bytes.length).set(bytes);
    return [at, bytes.length];
  };
  const args = inputs.flatMap(put);
  const cap = 4 << 20;
  const out = e.blood_alloc(cap, 16) >>> 0;
  const n = e[name](...args, out, cap) >>> 0;
  if (n > cap) throw new Error("output too long");
  return new TextDecoder().decode(new Uint8Array(e.memory.buffer, out, n));
}
const args = process.argv.slice(2);
if (args[0] === "--check") console.log(call("telos_check", readFileSync(args[1])));
else {
  const artifact = readFileSync(args[0]);
  const history = [];
  for await (const line of createInterface({ input: process.stdin })) {
    if (!line.trim()) continue;
    history.push(line);
    let event;
    try {
      event = call("telos_run", artifact, Buffer.from(history.join("\n"))).trimEnd().split("\n").at(-1);
    } catch (error) {
      event = JSON.stringify({ trap: String(error) });
    }
    console.log(event);
  }
}
