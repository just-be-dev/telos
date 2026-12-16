// The values a host exchanges with Telos. Int is a JS BigInt, Bool a JS boolean,
// String a JS string; Unit, tuples and constructed values are the classes below.
// The Wasm adapter (src/wasm/runtime.ts) adds floats, lists, records and opaque
// values on top of these.

export interface Unit {
  readonly toString: () => string;
}

export const UNIT: Unit = Object.freeze({ toString: () => "()" });

export class Tuple {
  readonly items: ReadonlyArray<Value>;
  constructor(items: ReadonlyArray<Value>) {
    // Freezes the array it is given, as the JS prototype did.
    this.items = Object.freeze(items);
    Object.freeze(this);
  }
}

/**
 * A constructed value: `Ok(v)`, `Err(e)`, an `error` value such as
 * `IllegalMove("blocked")`, or a machine's private state such as `Locked`.
 * `family` makes the constructor nominal: two machines may both declare
 * `Locked` without their states being equal.
 */
export class Variant {
  readonly family: string;
  readonly tag: string;
  readonly fields: ReadonlyArray<Value>;
  constructor(family: string, tag: string, fields: ReadonlyArray<Value> = []) {
    this.family = family;
    this.tag = tag;
    this.fields = Object.freeze(fields);
    Object.freeze(this);
  }
}

export const RESULT_FAMILY = "Result";
export const ERROR_FAMILY = "error";

export const ok = (value: Value): Variant => new Variant(RESULT_FAMILY, "Ok", [value]);
export const err = (error: Value): Variant => new Variant(RESULT_FAMILY, "Err", [error]);
/** An `error` value as the host builds it: `errorValue("IllegalMove", "blocked")`. */
export const errorValue = (name: string, ...fields: Array<Value>): Variant =>
  new Variant(ERROR_FAMILY, name, fields);

export const isResult = (v: Value): v is Variant =>
  v instanceof Variant && v.family === RESULT_FAMILY;

/**
 * Any other JS value. The union below covers every JS value, so a host function
 * can return whatever it likes; the adapter rejects what Telos has no type for.
 */
export type ForeignValue = number | symbol | null | undefined | object;

export type Value = bigint | boolean | string | Unit | Tuple | Variant | ForeignValue;

/**
 * A declaration's name as its module wrote it: a module graph links the names of
 * imported modules' declarations as `name@module` (an error `NotFound@util/store`),
 * and values print without the suffix, as the runtime prints them.
 */
export const sourceName = (name: string): string => {
  const at = name.indexOf("@");
  return at < 0 ? name : name.slice(0, at);
};

/** The data forms of `Value` as Telos writes them; anything else as `String(v)`. */
export function formatValue(v: Value): string {
  if (typeof v === "bigint") return v.toString();
  if (typeof v === "boolean") return v ? "true" : "false";
  if (typeof v === "string") return JSON.stringify(v);
  if (v === UNIT) return "()";
  if (v instanceof Tuple) return `(${v.items.map(formatValue).join(", ")})`;
  if (v instanceof Variant) {
    const tag = sourceName(v.tag);
    return v.fields.length ? `${tag}(${v.fields.map(formatValue).join(", ")})` : tag;
  }
  return String(v);
}
