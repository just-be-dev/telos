// Compare a stored case with the one observed from its inputs. Everything
// must match exactly, except that informative fields (reference wording and
// renderings) are compared only when the stored case has them. Float values
// compare by the binary64 value their text denotes, not by text.

import { floatEquals } from "./fixture.ts";

export const INFORMATIVE: ReadonlySet<string> = new Set(["message", "display", "types"]);

const isRecord = (v: unknown): v is Readonly<Record<string, unknown>> =>
  typeof v === "object" && v !== null && !Array.isArray(v);

const show = (v: unknown): string => (v === undefined ? "(absent)" : JSON.stringify(v));

/** Paths and differences between `expected` and `observed`; empty when they agree. */
export function compare(expected: unknown, observed: unknown, path = "$"): Array<string> {
  if (Array.isArray(expected) && Array.isArray(observed)) {
    const out: Array<string> = [];
    const n = Math.max(expected.length, observed.length);
    for (let i = 0; i < n; i++) out.push(...compare(expected[i], observed[i], `${path}[${i}]`));
    return out;
  }
  if (
    isRecord(expected) &&
    isRecord(observed) &&
    typeof expected["float"] === "string" &&
    typeof observed["float"] === "string" &&
    Object.keys(expected).length === 1 &&
    Object.keys(observed).length === 1
  ) {
    return floatEquals(expected["float"], observed["float"])
      ? []
      : [`${path}: expected ${show(expected)}, observed ${show(observed)}`];
  }
  if (isRecord(expected) && isRecord(observed)) {
    const out: Array<string> = [];
    const keys = new Set([...Object.keys(expected), ...Object.keys(observed)]);
    for (const key of keys) {
      if (!(key in expected) && INFORMATIVE.has(key)) continue;
      out.push(...compare(expected[key], observed[key], `${path}.${key}`));
    }
    return out;
  }
  if (expected === observed) return [];
  return [`${path}: expected ${show(expected)}, observed ${show(observed)}`];
}
