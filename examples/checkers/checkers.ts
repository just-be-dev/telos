// The checkers host: stdin and stdout behind the `Terminal` effect, through the
// bindings `telos bind --target typescript` generated in ./bindings/typescript
// (`mise run bind:examples` regenerates them after checkers.telos changes).
import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { memoryModules, sharedTelosWasm } from "telos-js";
import { none, some } from "telos-js/bind";
import { bind, type Terminal } from "./bindings/typescript/index.ts";

const source = readFileSync(new URL("./checkers.telos", import.meta.url), "utf8");
// Loaded as the module `checkers`, as `telos bind` (and `telos run`) name the file:
// the module is part of every declaration's identity in the host contract.
const program = sharedTelosWasm().loadModulesSync("checkers", memoryModules({ checkers: source }));
const input = createInterface({ input: process.stdin, terminal: false });
const lines = input[Symbol.asyncIterator]();

const terminal: Terminal = {
  async readLine() {
    const next = await lines.next();
    return next.done === true ? none : some([...next.value]);
  },
  write(text) {
    process.stdout.write(text);
  },
};

try {
  // `bind` refuses a checkers.telos whose host contract the bindings do not match.
  await bind(program).play({ Terminal: terminal });
} finally {
  input.close();
  program.dispose();
}
