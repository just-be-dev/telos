// Runs examples/recovery.telos (error sets, catch, caused_by, guards) through
// the embedding API, on the Rust runtime compiled to Wasm (telos-js/wasm).
//   node examples/run-recovery.js
import { readFileSync } from "node:fs";
import { formatValue } from "telos-js/wasm";
import { load } from "telos-js/wasm/node";

const source = readFileSync(new URL("./recovery.telos", import.meta.url), "utf8");
const program = load(source);
const show = (request) =>
  `${request.effect}.${request.op}(${request.args.map(formatValue).join(", ")})`;

// The host answers Users.Find; each answer picks a path through the catch.
const drive = (entry, args, answers) => {
  let state = program.start(entry, args, { capabilities: ["Users"] });
  const asked = [];
  for (const answer of answers) {
    asked.push(show(state.request));
    state = state.resume(answer);
  }
  console.log(
    `${entry}(${args.map(formatValue).join(", ")})`,
    asked.join(" "),
    "=",
    formatValue(state.value),
  );
};

drive("lookup", [3n], [5n, 7n]); // both found: Ok(12)
drive("lookup", [3n], [0n]); // NotFound(3) recovered: Ok(3)
drive("lookup", [30n], [0n]); // guarded arm returns from lookup: Ok(1000)
drive("lookup", [3n], [1n]); // Unavailable replaced: Err(Gone)
drive("first_found", [5n], [0n, 0n, 9n]); // 9
drive("first_found", [5n], [0n, 1n]); // break from a catch arm: -2

console.log("io(true) =", formatValue(program.call("io", true)));
