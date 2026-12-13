import { appendFileSync } from "node:fs";

const real = await import(new URL("../../src/parser.ts", import.meta.url).href + "?real");

export function parse(source) {
  if (process.env.TELOS_RECORD_FILE) {
    appendFileSync(process.env.TELOS_RECORD_FILE, JSON.stringify(source) + "\n");
  }
  return real.parse(source);
}
