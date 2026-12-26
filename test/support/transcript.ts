import { readFileSync } from "node:fs";
import type { TelosWasm } from "telos-js/wasm";

export interface Exchange {
  readonly op: string;
  readonly request: string;
  readonly response: string;
}

/** The exchanges of a file in test/fixtures/wasm, which `mise run wasm:bless` records. */
export const recorded = (file: string): ReadonlyArray<Exchange> =>
  readFileSync(new URL(`../fixtures/wasm/${file}`, import.meta.url), "utf8")
    .split("\n")
    .filter((line) => line.length > 0)
    .map((line): Exchange => JSON.parse(line));

/** Sends every request again; the first 5 answers that aren't the recorded ones. */
export const replay = (telos: TelosWasm, transcript: ReadonlyArray<Exchange>): Array<string> => {
  const mismatches: Array<string> = [];
  for (const [i, { op, request, response }] of transcript.entries()) {
    // An artifact is recorded in hex.
    const sent = op === "load_artifact" ? Uint8Array.from(Buffer.from(request, "hex")) : request;
    const actual = telos.raw(op, sent);
    if (actual !== response && mismatches.length < 5) {
      mismatches.push(
        `line ${i + 1} ${op} ${request.slice(0, 120)}\n  recorded ${response.slice(0, 300)}\n  wasm     ${actual.slice(0, 300)}`,
      );
    }
  }
  return mismatches;
};
