import { appendFileSync } from "node:fs";
import { join } from "node:path";
import { pathToFileURL } from "node:url";

// The interpreter checkout under test (default: this repository).
const root = process.env.TELOS_INTERPRETER_ROOT;
const parserUrl = root
  ? pathToFileURL(join(root, "src/parser.ts")).href
  : new URL("../../src/parser.ts", import.meta.url).href;
const real = await import(parserUrl + "?real");

export function parse(source) {
  if (process.env.TELOS_RECORD_FILE) {
    appendFileSync(process.env.TELOS_RECORD_FILE, JSON.stringify(source) + "\n");
  }
  return real.parse(source);
}
