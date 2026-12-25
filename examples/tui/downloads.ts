// Runs downloads.telos in this terminal: `mise run example:tui`.
import { readFileSync } from "node:fs";
import { memoryModules, sharedTelosWasm } from "telos-js";
import { bind } from "./bindings/typescript/index.ts";
import { Interrupted, Screen, timer } from "./host/terminal.ts";

const read = (name: string): string =>
  readFileSync(new URL(`./${name}.telos`, import.meta.url), "utf8");

if (process.stdin.isTTY && process.stdout.isTTY) {
  const program = sharedTelosWasm().loadModulesSync(
    "downloads",
    memoryModules({ downloads: read("downloads"), tui: read("tui") }),
  );
  const screen = new Screen(process.stdin, process.stdout);
  try {
    await bind(program).main({ Terminal: screen, Timer: timer }, { signal: screen.stopped });
  } catch (error) {
    if (!(error instanceof Interrupted)) throw error;
    process.exitCode = error.status;
  } finally {
    screen.close();
    program.dispose();
  }
} else {
  process.stderr.write("downloads: this needs a terminal for its keys and its screen\n");
  process.exitCode = 1;
}
