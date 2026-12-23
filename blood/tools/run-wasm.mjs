#!/usr/bin/env node
// Serves a Telos module's messages over stdin and stdout, as `telos.session.main` does natively, so
// that tools/fuzz_session.py can compare the module itself with Rust. Works on Rust's module too.
//   run-wasm.mjs MODULE.wasm
// A line is an operation, a tab and the request; `load_artifact` takes `@PATH`, and `reset` starts
// a fresh instance. Each gets one line.
import { readFileSync, readSync, writeSync } from "node:fs";
const module = new WebAssembly.Module(readFileSync(process.argv[2]));
if (WebAssembly.Module.imports(module).length) throw new Error("the module imports something");
const fresh = () => new WebAssembly.Instance(module).exports;
let e = fresh();

/** Answer `op` with the request's bytes. */
function answer(op, request) {
  const run = e[`telos_${op}`];
  if (!run) return `no operation ${op}`;
  const at = e.telos_input(request.length) >>> 0;
  new Uint8Array(e.memory.buffer, at, request.length).set(request);
  const length = run(request.length) >>> 0;
  return Buffer.from(e.memory.buffer, e.telos_output() >>> 0, length).toString();
}

function respond(line) {
  if (line.toString() === "reset") {
    e = fresh();
    return "reset";
  }
  const tab = line.indexOf(9);
  const op = line.subarray(0, tab).toString();
  const request = line.subarray(tab + 1);
  try {
    return answer(op, op === "load_artifact" ? readFileSync(request.subarray(1).toString()) : request);
  } catch (error) {
    // A trap leaves the instance unusable.
    e = fresh();
    return `trap ${error}`;
  }
}

let rest = Buffer.alloc(0);
const chunk = Buffer.alloc(1 << 16);
for (;;) {
  const n = readSync(0, chunk);
  if (n === 0) break;
  rest = Buffer.concat([rest, chunk.subarray(0, n)]);
  for (let end = rest.indexOf(10); end >= 0; end = rest.indexOf(10)) {
    writeSync(1, `${respond(rest.subarray(0, end))}\n`);
    rest = rest.subarray(end + 1);
  }
}
