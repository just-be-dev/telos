// Runs examples/approval.telos through the embedding API, on the Rust runtime
// compiled to Wasm (telos-js/wasm; the module: see src/wasm/node.ts).
//   node examples/run.js
import { readFileSync } from "node:fs";
import { formatValue } from "telos-js/wasm";
import { load } from "telos-js/wasm/node";

const source = readFileSync(new URL("./approval.telos", import.meta.url), "utf8");
const program = load(source);

// Eager entry: the counter is fully handled inside main.
console.log("main() =", formatValue(program.call("main")));

// Workflow entry: the host provides Approval and drives the execution.
let state = program.start("ticket_review", ["ship it"], { capabilities: ["Approval"] });
console.log("suspended on", `${state.request.effect}.${state.request.op}(${state.request.args.map(formatValue).join(", ")})`);
const token = state;
state = token.resume(true);
console.log("ticket_review(\"ship it\") =", formatValue(state.value));

try {
  token.resume(false);
} catch (e) {
  console.log("second resume rejected:", e.message);
}
