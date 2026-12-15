// Conversions between fixture values and the reference interpreter's values,
// and between the reference's positions and fixture positions.

import {
  Tuple,
  UNIT,
  Variant,
  err,
  errorValue,
  formatValue,
  ok,
  type Value,
} from "telos-js/reference";
import type * as Fixture from "./fixture.ts";

/** A fixture value the host passes in (argument or answer). */
export function toHost(v: Fixture.Value): Value {
  if (v === "unit") return UNIT;
  if ("int" in v) return BigInt(v.int);
  // The reference has no Float or List (provisional: audit decisions P6, P9).
  if ("float" in v) throw new Error(`The reference has no Float: ${v.float}`);
  if ("list" in v) throw new Error("The reference has no List");
  if ("bool" in v) return v.bool;
  if ("string" in v) return v.string;
  if ("tuple" in v) return new Tuple(v.tuple.map(toHost));
  if ("ok" in v) return ok(toHost(v.ok));
  if ("err" in v) return err(toHost(v.err));
  if ("error" in v) return errorValue(v.error.name, ...v.error.fields.map(toHost));
  if ("variant" in v) {
    return new Variant(v.variant.family, v.variant.tag, v.variant.fields.map(toHost));
  }
  throw new Error(`An opaque value cannot be passed to the interpreter: ${v.opaque}`);
}

/** A value the interpreter produced, in fixture form. */
export function fromTelos(v: Value): Fixture.Value {
  if (typeof v === "bigint") return { int: v.toString() };
  if (typeof v === "boolean") return { bool: v };
  if (typeof v === "string") return { string: v };
  if (v === UNIT) return "unit";
  if (v instanceof Tuple) return { tuple: v.items.map(fromTelos) };
  if (v instanceof Variant) {
    const fields = v.fields.map(fromTelos);
    if (v.family === "Result" && v.tag === "Ok" && fields[0] !== undefined)
      return { ok: fields[0] };
    if (v.family === "Result" && v.tag === "Err" && fields[0] !== undefined) {
      return { err: fields[0] };
    }
    if (v.family === "error") return { error: { name: v.tag, fields } };
    return { variant: { family: v.family, tag: v.tag, fields } };
  }
  return { opaque: formatValue(v) };
}

export const display = (v: Value): string => formatValue(v);

/**
 * The reference counts columns in UTF-16 code units; fixtures count Unicode
 * scalar values. Convert with the line's text.
 */
export function toFixtureLoc(
  source: string,
  loc: { readonly line: number; readonly col: number } | null | undefined,
): Fixture.Loc | null {
  if (loc === null || loc === undefined) return null;
  const text = source.split("\n")[loc.line - 1] ?? "";
  const before = text.slice(0, Math.max(0, loc.col - 1));
  return { line: loc.line, col: [...before].length + 1 };
}

const LONE_SURROGATE = /[\uD800-\uDBFF](?![\uDC00-\uDFFF])|(?<![\uD800-\uDBFF])[\uDC00-\uDFFF]/;

/**
 * Messages are informative. One that is not valid Unicode (the reference
 * can quote half of a surrogate pair) is left out: strict JSON readers such
 * as serde_json reject it.
 */
export const portableMessage = (message: string): string | undefined =>
  LONE_SURROGATE.test(message) ? undefined : message;
