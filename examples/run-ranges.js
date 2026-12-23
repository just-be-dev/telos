// Runs examples/ranges.telos (spec §2.3.7) through the embedding API, on the
// Telos runtime compiled to Wasm (telos-js). A Range crosses the boundary as a
// RangeValue: two exact bigint bounds.
//   node examples/run-ranges.js
import { readFileSync } from "node:fs";
import { formatValue, load, RangeValue } from "telos-js";

const source = readFileSync(new URL("./ranges.telos", import.meta.url), "utf8");
const program = load(source);

console.log("main() =", formatValue(program.call("main")));

// A range argument, and one past 64 bits.
console.log("sum(1..100) =", formatValue(program.call("sum", new RangeValue(1n, 100n))));
const big = 2n ** 70n;
console.log(
  "sum(2^70..2^70 + 1) =",
  formatValue(program.call("sum", new RangeValue(big, big + 1n))),
);

// The host answers a request with a range.
let state = program.start("picked", [], { capabilities: ["Pick"] });
const [around] = state.request.args;
console.log(
  `Pick.Span(${formatValue(around)}) asked; answering ${around.first * 3n}..${around.last * 3n}`,
);
state = state.resume(new RangeValue(around.first * 3n, around.last * 3n));
console.log("picked() =", formatValue(state.value));

// A value that is not a range is refused where a Range is expected.
try {
  program.call("sum", [1n, 2n]);
} catch (e) {
  console.log("refused:", e.message);
}
