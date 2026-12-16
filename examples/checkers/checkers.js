import { readFileSync } from "node:fs";
import { createInterface } from "node:readline";
import { UNIT, load, none, some } from "telos-js";

const source = readFileSync(new URL("./checkers.telos", import.meta.url), "utf8");
const program = load(source);
const input = createInterface({ input: process.stdin, terminal: false });
const lines = input[Symbol.asyncIterator]();

const Terminal = {
  async ReadLine() {
    const { done, value } = await lines.next();
    return done ? none : some([...value]);
  },
  Write(text) {
    process.stdout.write(text);
    return UNIT;
  },
};

try {
  await program.run("play", [], { Terminal });
} finally {
  input.close();
  program.dispose();
}
