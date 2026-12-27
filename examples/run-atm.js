// Runs examples/atm.telos (a state machine, spec §6.5) through the embedding API, on the
// Telos runtime compiled to Wasm (telos-js).
//   node examples/run-atm.js
import { readFileSync } from "node:fs";
import { err, errorValue, formatValue, memoryModules, ok, sharedTelosWasm, Tuple } from "telos-js";

const source = readFileSync(new URL("./atm.telos", import.meta.url), "utf8");
// It imports std/machine, so it loads as a module.
const program = sharedTelosWasm().loadModulesSync("atm", memoryModules({ atm: source }));
const show = (request) =>
  `${request.effect}.${request.op}(${request.args.map(formatValue).join(", ")})`;

// Closed entry: the Bank is a Telos impl installed outside the machine.
console.log("offline() =", formatValue(program.call("offline")));

// main() requires Bank, not ATM: the machine discharges ATM.
console.log("main requires", program.signature("main").requirements);

// The host answers Bank. A step that calls the bank suspends the whole
// execution; the machine takes its next state only when the step returns.
let state = program.start("main", [], { capabilities: ["Bank"] });
console.log("suspended on", show(state.request));
state = state.resume(ok(7n));
console.log("suspended on", show(state.request));
state = state.resume(ok(new Tuple([7n, 50n])));
console.log("main() =", formatValue(state.value));

// A failing host answer: the bank's error is the answer, the state stays
// Locked, and the withdrawal is refused without asking the bank.
state = program.start("attempt", [], { capabilities: ["Bank"] });
console.log("suspended on", show(state.request));
state = state.resume(err(errorValue("BankError")));
console.log("attempt() =", formatValue(state.value));
