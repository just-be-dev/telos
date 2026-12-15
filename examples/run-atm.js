// Runs examples/atm.telos (spec §6.5 machines) through the embedding API, on the
// Rust runtime compiled to Wasm (telos-js/wasm).
//   node examples/run-atm.js
import { readFileSync } from "node:fs";
import { formatValue, ok, err, errorValue, Tuple } from "telos-js/wasm";
import { load } from "telos-js/wasm/node";

const source = readFileSync(new URL("./atm.telos", import.meta.url), "utf8");
const program = load(source);
const show = (request) =>
  `${request.effect}.${request.op}(${request.args.map(formatValue).join(", ")})`;

// Closed entry: the Bank is a Telos impl installed outside the machine.
console.log("offline() =", formatValue(program.call("offline")));

// main() requires Bank, not ATM: the machine discharges ATM.
console.log("main requires", program.signature("main").requirements);

// The host answers Bank. Each clause that calls the bank suspends the whole
// execution; the machine commits its next state only when the clause ends.
let state = program.start("main", [], { capabilities: ["Bank"] });
console.log("suspended on", show(state.request));
state = state.resume(ok(7n));
console.log("suspended on", show(state.request));
state = state.resume(ok(new Tuple([7n, 50n])));
console.log("main() =", formatValue(state.value));

// A failing host answer: the clause exits with the error, the state stays
// Locked, and the withdrawal is refused without asking the bank.
state = program.start("attempt", [], { capabilities: ["Bank"] });
console.log("suspended on", show(state.request));
state = state.resume(err(errorValue("BankError")));
console.log("attempt() =", formatValue(state.value));
