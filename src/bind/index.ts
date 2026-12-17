// Support for code `telos bind --target typescript` generates ("telos-js/bind"):
// codecs between host values and runtime values, the contract check a binding
// runs when it is bound to a program, and the driver its entries run on. See
// docs/telos-bind.md#typescript.
//
// Effect-free, as the synchronous API is: "telos-js/bind/effect" adds the Effect
// flavour on top. Generated code builds its codecs from the pieces here; a codec's
// `encode` takes any JS value and checks it (a JS caller is not held to the types),
// its `decode` checks the runtime's value against the contract the binding was
// generated from.

import { TelosError } from "../errors.ts";
import { Tuple, UNIT, Variant, type Value } from "../values.ts";
import {
  RangeValue,
  RecordValue,
  type Execution,
  type HostRequest,
  type Limits,
  type Program,
} from "../wasm/runtime.ts";

export { RangeValue, type HostRequest, type Limits, type Program, type Value };

// --- codecs --------------------------------------------------------------------

/**
 * How values of one Telos type cross the boundary. `encode` checks a host value and
 * gives the runtime's; `decode` checks a runtime value and gives the host's. Both
 * throw `TelosError` (kind "host") naming `path` (`sku`, `result.Ok[1].row`).
 */
export interface Codec<A> {
  /** The Telos type, for messages (`List<Piece?>`). */
  readonly describe: string;
  readonly encode: (u: unknown, path: string) => Value;
  readonly decode: (v: Value, path: string) => A;
}

/** A codec from its parts. */
export const codec = <A>(
  describe: string,
  encode: (u: unknown, path: string) => Value,
  decode: (v: Value, path: string) => A,
): Codec<A> => Object.freeze({ describe, encode, decode });

/** Whether `u` is a host value of `c`'s type (`encode` accepts it). */
export const isValid = <A>(c: Codec<A>, u: unknown): u is A => {
  try {
    c.encode(u, "value");
    return true;
  } catch {
    return false;
  }
};

/** A host error naming where a value went wrong. */
export const mismatch = (path: string, expected: string, found: unknown): TelosError =>
  new TelosError("host", `${path}: expected ${expected}, got ${describeJs(found)}`);

function describeJs(v: unknown): string {
  if (v === undefined) return "undefined";
  if (v === null) return "null";
  if (v === UNIT) return "()";
  if (typeof v === "bigint") return `the Int ${v}`;
  if (typeof v === "string") return `the String ${JSON.stringify(v)}`;
  if (typeof v === "number") return `the number ${v}`;
  if (typeof v === "boolean") return `the Bool ${v}`;
  if (v instanceof Variant) return `${v.tag} (${v.family})`;
  if (v instanceof Tuple) return `a tuple of ${v.items.length}`;
  if (v instanceof RecordValue) return `a record { ${Object.keys(v.fields).join(", ")} }`;
  if (Array.isArray(v)) return `an array of ${v.length}`;
  if (typeof v === "object" && "_tag" in v) return `${String(v._tag)}`;
  return `a JS ${typeof v}`;
}

export const int: Codec<bigint> = codec(
  "Int",
  (u, p) => {
    if (typeof u !== "bigint") throw mismatch(p, "an Int (a BigInt)", u);
    return u;
  },
  (v, p) => {
    if (typeof v !== "bigint") throw mismatch(p, "an Int", v);
    return v;
  },
);

export const float: Codec<number> = codec(
  "Float",
  (u, p) => {
    if (typeof u !== "number") throw mismatch(p, "a Float (a number)", u);
    return u;
  },
  (v, p) => {
    if (typeof v !== "number") throw mismatch(p, "a Float", v);
    return v;
  },
);

export const string: Codec<string> = codec(
  "String",
  (u, p) => {
    if (typeof u !== "string") throw mismatch(p, "a String", u);
    return u;
  },
  (v, p) => {
    if (typeof v !== "string") throw mismatch(p, "a String", v);
    return v;
  },
);

export const bool: Codec<boolean> = codec(
  "Bool",
  (u, p) => {
    if (typeof u !== "boolean") throw mismatch(p, "a Bool (a boolean)", u);
    return u;
  },
  (v, p) => {
    if (typeof v !== "boolean") throw mismatch(p, "a Bool", v);
    return v;
  },
);

/** `()`: `undefined` on the host side (what a `void` function returns). */
export const unit: Codec<undefined> = codec(
  "()",
  (u, p) => {
    if (u !== undefined && u !== UNIT) throw mismatch(p, "() (undefined)", u);
    return UNIT;
  },
  (v, p) => {
    if (v !== UNIT) throw mismatch(p, "()", v);
    return undefined;
  },
);

/**
 * The answer of an operation answering `()`: whatever the implementation returns
 * is ignored, as a `void` function's result is.
 */
export const ignored: Codec<void> = codec(
  "()",
  () => UNIT,
  (v, p) => {
    if (v !== UNIT) throw mismatch(p, "()", v);
  },
);

/** `Never`: no value has it. */
export const never: Codec<never> = codec(
  "Never",
  (u, p) => {
    throw mismatch(p, "no value (Never)", u);
  },
  (v, p) => {
    throw mismatch(p, "no value (Never)", v);
  },
);

export const range: Codec<RangeValue> = codec(
  "Range",
  (u, p) => {
    if (!(u instanceof RangeValue)) throw mismatch(p, "a Range (RangeValue)", u);
    return u;
  },
  (v, p) => {
    if (!(v instanceof RangeValue)) throw mismatch(p, "a Range", v);
    return v;
  },
);

/**
 * A value of a type variable the binding does not fix (an entry's own type
 * parameters): passed as the runtime's value; the runtime checks it.
 */
export const raw: Codec<Value> = codec(
  "any value",
  (u, p) => {
    if (u === undefined || typeof u === "function" || typeof u === "symbol") {
      throw mismatch(p, "a Telos value", u);
    }
    if (typeof u === "object" || typeof u === "bigint" || typeof u === "boolean") return u;
    if (typeof u === "string" || typeof u === "number") return u;
    throw mismatch(p, "a Telos value", u);
  },
  (v) => v,
);

export const list = <A>(item: Codec<A>): Codec<ReadonlyArray<A>> =>
  codec(
    `List<${item.describe}>`,
    (u, p) => {
      if (!Array.isArray(u)) throw mismatch(p, `a List (an array)`, u);
      return Object.freeze(u.map((x: unknown, i) => item.encode(x, `${p}[${i}]`)));
    },
    (v, p) => {
      if (!Array.isArray(v)) throw mismatch(p, `a List`, v);
      return Object.freeze(v.map((x: Value, i) => item.decode(x, `${p}[${i}]`)));
    },
  );

/** The items of a host tuple of `n` (a JS array), checked. */
export const items = (u: unknown, n: number, p: string): ReadonlyArray<unknown> => {
  if (!Array.isArray(u) || u.length !== n) throw mismatch(p, `a tuple of ${n} (an array)`, u);
  return u;
};

/** The items of a runtime tuple of `n`, checked. */
export const tupleItems = (v: Value, n: number, p: string): ReadonlyArray<Value> => {
  if (!(v instanceof Tuple) || v.items.length !== n) throw mismatch(p, `a tuple of ${n}`, v);
  return v.items;
};

export const tuple = (encoded: ReadonlyArray<Value>): Value => new Tuple([...encoded]);

/** A property of a host object (`undefined` when `u` is not an object). */
export const prop = (u: unknown, key: string): unknown =>
  typeof u === "object" && u !== null ? Reflect.get(u, key) : undefined;

/** `a`, frozen: generated constructors build frozen values. */
export const freeze = <A>(a: A): A => {
  Object.freeze(a);
  return a;
};

/** The `_tag` of a host value of a union, error or option. */
export const tagOf = (u: unknown, p: string, describe: string): string => {
  const tag = prop(u, "_tag");
  if (typeof tag !== "string") throw mismatch(p, describe, u);
  return tag;
};

/**
 * Encode a host record: `fields` lists each field's Telos name, host name and
 * codec. Extra host properties are ignored, as TypeScript's structural types allow.
 */
export const encodeRecord = (
  u: unknown,
  p: string,
  fields: ReadonlyArray<readonly [telos: string, host: string, codec: Codec<unknown>]>,
): Value => {
  if (typeof u !== "object" || u === null) throw mismatch(p, "a record (an object)", u);
  return new RecordValue(
    fields.map(([telos, host, c]) => [telos, c.encode(prop(u, host), `${p}.${host}`)] as const),
  );
};

/** The fields of a runtime record, checked to be exactly `names`. */
export const recordFields = (
  v: Value,
  names: ReadonlyArray<string>,
  p: string,
): Readonly<Record<string, Value>> => {
  if (!(v instanceof RecordValue)) throw mismatch(p, `a record`, v);
  const found = Object.keys(v.fields);
  if (found.length !== names.length || names.some((n) => !Object.hasOwn(v.fields, n))) {
    throw mismatch(p, `a record { ${names.join(", ")} }`, v);
  }
  return v.fields;
};

/** A constructed runtime value (a union's constructor, an error, `Some`, `Ok`). */
export const variant = (family: string, tag: string, fields: ReadonlyArray<Value>): Value =>
  new Variant(family, tag, [...fields]);

/**
 * A runtime value of a union, error, option or result: checked to be constructed
 * by one of `families` (a union's own and spread ones; `error`; `Option`; `Result`).
 */
export const variantOf = (
  v: Value,
  families: ReadonlyArray<string>,
  p: string,
  describe: string,
): Variant => {
  if (!(v instanceof Variant) || !families.includes(v.family)) throw mismatch(p, describe, v);
  return v;
};

/** The fields of a constructed runtime value, checked to number `n`. */
export const fieldsOf = (
  x: Variant,
  n: number,
  p: string,
  describe: string,
): ReadonlyArray<Value> => {
  if (x.fields.length !== n) throw mismatch(p, describe, x);
  return x.fields;
};

// --- options and results (the plain TypeScript flavour) ------------------------

/** `T?`: `Some(value)` or `None`, tagged so that `T??` stays distinct. */
export type Option<A> = { readonly _tag: "None" } | { readonly _tag: "Some"; readonly value: A };

export const none: Option<never> = Object.freeze({ _tag: "None" });
export const some = <A>(value: A): Option<A> => Object.freeze({ _tag: "Some", value });

export const option = <A>(item: Codec<A>): Codec<Option<A>> =>
  codec(
    `${item.describe}?`,
    (u, p) => {
      const tag = tagOf(u, p, `Some or None`);
      if (tag === "None") return variant("Option", "None", []);
      if (tag === "Some") return variant("Option", "Some", [item.encode(prop(u, "value"), p)]);
      throw mismatch(p, "Some or None", u);
    },
    (v, p) => {
      const x = variantOf(v, ["Option"], p, `${item.describe}?`);
      if (x.tag === "None") return none;
      return some(item.decode(x.fields[0], p));
    },
  );

/** `Result<A, E>`: `Ok(value)` or `Err(error)`. */
export type Result<A, E> =
  | { readonly _tag: "Ok"; readonly value: A }
  | { readonly _tag: "Err"; readonly error: E };

export const ok = <A>(value: A): Result<A, never> => Object.freeze({ _tag: "Ok", value });
export const err = <E>(error: E): Result<never, E> => Object.freeze({ _tag: "Err", error });

export const result = <A, E>(okCodec: Codec<A>, errors: Codec<E>): Codec<Result<A, E>> =>
  codec(
    `Result<${okCodec.describe}, ${errors.describe}>`,
    (u, p) => {
      const tag = tagOf(u, p, "Ok or Err");
      if (tag === "Ok") return variant("Result", "Ok", [okCodec.encode(prop(u, "value"), p)]);
      if (tag === "Err") return variant("Result", "Err", [errors.encode(prop(u, "error"), p)]);
      throw mismatch(p, "Ok or Err", u);
    },
    (v, p) => {
      const x = variantOf(v, ["Result"], p, "Ok or Err");
      if (x.tag === "Ok") return ok(okCodec.decode(x.fields[0], p));
      return err(errors.decode(x.fields[0], p));
    },
  );

/** A value of another module's opaque type: the host holds it, but cannot open it. */
export interface Opaque<Key extends string> {
  readonly _tag: "Opaque";
  /** The type (`Account@ledger`). */
  readonly type: Key;
  /** The runtime's value. */
  readonly value: Variant;
}

export const opaque = <Key extends string>(key: Key): Codec<Opaque<Key>> =>
  codec(
    key,
    (u, p) => {
      const value = prop(u, "value");
      if (prop(u, "type") !== key || !(value instanceof Variant) || value.family !== key) {
        throw mismatch(p, `a ${key} the runtime gave the host`, u);
      }
      return value;
    },
    (v, p) => Object.freeze({ _tag: "Opaque", type: key, value: variantOf(v, [key], p, key) }),
  );

/** The codec of one error declaration: its key and its host `_tag`. */
export interface ErrorCodec<A> extends Codec<A> {
  /** The error's key in the contract (`Overdrawn@ledger`). */
  readonly key: string;
  /** Its `_tag` on the host side (`Overdrawn`). */
  readonly tag: string;
}

/**
 * The codec of the error `key`: `make` builds the host value from the runtime's
 * fields, `fieldCodecs` lists each field's host name and codec in declaration
 * order (on first use, so declarations may come in any order).
 */
export const errorCodec = <A>(
  key: string,
  tag: string,
  fieldCodecs: () => ReadonlyArray<readonly [host: string, codec: Codec<unknown>]>,
  make: (fields: ReadonlyArray<Value>, path: string) => A,
): ErrorCodec<A> => {
  let made: ReadonlyArray<readonly [string, Codec<unknown>]> | undefined;
  const fields = (): ReadonlyArray<readonly [string, Codec<unknown>]> => (made ??= fieldCodecs());
  return Object.freeze({
    key,
    tag,
    describe: key,
    encode: (u: unknown, p: string): Value => {
      if (prop(u, "_tag") !== tag) throw mismatch(p, `the error ${key}`, u);
      return variant(
        "error",
        key,
        fields().map(([host, c]) => c.encode(prop(u, host), `${p}.${host}`)),
      );
    },
    decode: (v: Value, p: string): A => {
      const x = variantOf(v, ["error"], p, key);
      if (x.tag !== key || x.fields.length !== fields().length) throw mismatch(p, key, v);
      return make(x.fields, p);
    },
  });
};

/**
 * A value that is one of several errors (an `error` type, a result's errors):
 * `errors<Missing | Overdrawn>($Missing, $Overdrawn)`.
 */
export const errors = <E>(...cases: ReadonlyArray<ErrorCodec<E>>): Codec<E> => {
  const describe = cases.map((c) => c.key).join(" | ");
  return codec(
    describe,
    (u, p) => {
      const tag = prop(u, "_tag");
      const c = cases.find((e) => e.tag === tag);
      if (c === undefined) throw mismatch(p, describe, u);
      return c.encode(u, p);
    },
    (v, p) => {
      const x = variantOf(v, ["error"], p, describe);
      const c = cases.find((e) => e.key === x.tag);
      if (c === undefined) throw mismatch(p, describe, v);
      return c.decode(v, p);
    },
  );
};

/** A codec built on first use: declarations may refer to each other (recursion). */
export const lazy = <A>(describe: string, make: () => Codec<A>): Codec<A> => {
  let made: Codec<A> | undefined;
  const get = (): Codec<A> => (made ??= make());
  return codec(
    describe,
    (u, p) => get().encode(u, p),
    (v, p) => get().decode(v, p),
  );
};

// --- the contract check -----------------------------------------------------------

/**
 * The program does not present the interface the binding was generated for: a
 * stale binding (the script changed since `telos bind`), or the wrong program.
 * `differences` names each entry, effect, type and error that differs.
 */
export class ContractMismatch extends TelosError {
  readonly differences: ReadonlyArray<string>;
  constructor(module: string, differences: ReadonlyArray<string>) {
    super(
      "host",
      `The program does not match the bindings generated for module ${module} (run telos bind again): ${differences.join("; ")}`,
    );
    this.name = "ContractMismatch";
    this.differences = Object.freeze([...differences]);
  }
}

type Json = null | boolean | number | string | ReadonlyArray<Json> | { readonly [k: string]: Json };

const isObject = (j: unknown): j is { readonly [k: string]: unknown } =>
  typeof j === "object" && j !== null && !Array.isArray(j);

const TYPE_KEYS = ["kind", "items", "item", "ok", "errors", "fields", "rest", "ref", "args"];
const TYPE_MORE = ["name", "type", "params", "result", "requires", "effect", "of", "text"];

/** A type's interface: its structure, without what only describes it. */
function projectType(t: unknown): Json {
  if (Array.isArray(t)) return t.map(projectType);
  if (!isObject(t)) return isJson(t) ? t : null;
  const out: Record<string, Json> = {};
  for (const key of [...TYPE_KEYS, ...TYPE_MORE]) {
    if (key in t) out[key] = projectType(t[key]);
  }
  return out;
}

const isJson = (u: unknown): u is Json =>
  u === null || typeof u === "string" || typeof u === "number" || typeof u === "boolean";

const pick = (o: unknown, keys: ReadonlyArray<string>, types: ReadonlyArray<string>): Json => {
  if (!isObject(o)) return null;
  const out: Record<string, Json> = {};
  for (const key of keys) {
    if (!(key in o)) continue;
    const v = o[key];
    if (types.includes(key)) out[key] = projectType(v);
    else if (key === "params" || key === "fields") out[key] = projectFields(v);
    else if (key === "operations") {
      out[key] = Array.isArray(v)
        ? v.map((op: unknown) => pick(op, ["name", "params", "answer"], ["answer"]))
        : null;
    } else if (key === "alternatives") {
      out[key] = Array.isArray(v)
        ? v.map((a: unknown) => pick(a, ["name", "owner", "fields"], []))
        : null;
    } else if (key === "instances") {
      out[key] = Array.isArray(v)
        ? v.map((i: unknown) => pick(i, ["effect", "args"], ["args"]))
        : null;
    } else out[key] = projectType(v);
  }
  return out;
};

const projectFields = (v: unknown): Json =>
  Array.isArray(v) ? v.map((f: unknown) => pick(f, ["name", "type"], ["type"])) : null;

const ENTRY = [
  "name",
  "module",
  "type_params",
  "params",
  "result",
  "requires",
  "instances",
  "callback_params",
  "start",
  "unsupported",
];
const EFFECT = ["name", "module", "declared", "type_params", "keys", "includes", "operations"];
const TYPE_DECL = ["name", "module", "kind", "type_params", "alternatives", "target"];
const ERROR_DECL = ["name", "module", "fields"];

/**
 * The parts of a contract (format version 1) that a host depends on, by section:
 * `module`, `entry NAME`, `effect KEY`, `type KEY`, `error KEY`. What only
 * describes the interface (`compatibility`, `modules`, `visibility`, `row`, the
 * printed `type` and the `written` annotations) is left out, as are fields this
 * reader does not know, so a field added within the version does not break a
 * binding.
 */
export function contractSections(document: unknown): ReadonlyMap<string, string> {
  if (!isObject(document) || document["contract"] !== "telos.host-contract") {
    throw new TelosError("host", "Not a host contract document");
  }
  if (document["version"] !== 1) {
    throw new TelosError(
      "host",
      `Host contract version ${String(document["version"])} is not supported (bindings read version 1)`,
    );
  }
  const sections = new Map<string, string>();
  sections.set("module", canonical(projectType(document["module"])));
  const entries = document["entries"];
  if (Array.isArray(entries)) {
    for (const e of entries) {
      if (isObject(e))
        sections.set(`entry ${String(e["name"])}`, canonical(pick(e, ENTRY, ["result"])));
    }
  }
  const maps: ReadonlyArray<
    readonly [string, string, ReadonlyArray<string>, ReadonlyArray<string>]
  > = [
    ["effects", "effect", EFFECT, []],
    ["types", "type", TYPE_DECL, ["target"]],
    ["errors", "error", ERROR_DECL, []],
  ];
  for (const [field, label, keys, types] of maps) {
    const map = document[field];
    if (!isObject(map)) continue;
    for (const [key, decl] of Object.entries(map)) {
      sections.set(`${label} ${key}`, canonical(pick(decl, keys, types)));
    }
  }
  return sections;
}

/** JSON with object keys sorted: equal documents give equal text. */
function canonical(j: Json): string {
  if (Array.isArray(j)) return `[${j.map(canonical).join(",")}]`;
  if (isObject(j)) {
    const keys = Object.keys(j).sort();
    return `{${keys.map((k) => `${JSON.stringify(k)}:${canonical(j[k] ?? null)}`).join(",")}}`;
  }
  return JSON.stringify(j);
}

/** What differs between the contract bound against and the program's: one line each. */
export function contractDifferences(expected: unknown, found: unknown): ReadonlyArray<string> {
  const want = contractSections(expected);
  const got = contractSections(found);
  const out: Array<string> = [];
  for (const [section, text] of want) {
    const other = got.get(section);
    if (other === undefined) out.push(`${section} is gone`);
    else if (other !== text) out.push(`${section} changed${firstDifference(text, other)}`);
  }
  for (const section of got.keys()) {
    if (!want.has(section)) out.push(`${section} is new`);
  }
  return out;
}

/** ` at PATH` for the first place two canonical texts differ, if found. */
function firstDifference(a: string, b: string): string {
  const path = diffPath(JSON.parse(a), JSON.parse(b), "");
  return path === null || path === "" ? "" : ` at ${path}`;
}

function diffPath(a: unknown, b: unknown, at: string): string | null {
  if (Array.isArray(a) && Array.isArray(b)) {
    if (a.length !== b.length) return `${at} (length ${a.length} -> ${b.length})`;
    for (let i = 0; i < a.length; i++) {
      const d = diffPath(a[i], b[i], `${at}[${i}]`);
      if (d !== null) return d;
    }
    return null;
  }
  if (isObject(a) && isObject(b)) {
    for (const k of new Set([...Object.keys(a), ...Object.keys(b)])) {
      const d = diffPath(a[k], b[k], at === "" ? k : `${at}.${k}`);
      if (d !== null) return d;
    }
    return null;
  }
  return JSON.stringify(a) === JSON.stringify(b) ? null : at;
}

/** The names of the entries a contract document holds. */
export function contractEntries(document: unknown): ReadonlyArray<string> {
  const entries = isObject(document) ? document["entries"] : undefined;
  if (!Array.isArray(entries)) throw new TelosError("host", "Not a host contract document");
  return entries.map((e: unknown) => String(isObject(e) ? e["name"] : e));
}

/**
 * Check that `program` presents the contract a binding was generated from:
 * `expected` is the document `telos bind` read (embedded in the binding). The
 * program's own contract for the same entries is fetched and compared section by
 * section, not by fingerprint. Throws `ContractMismatch` listing the differences
 * (an entry that is no longer a function of the program among them), or
 * `TelosError` (kind "host") when the program cannot describe itself (a module
 * built before the `contract` operation).
 */
export function checkContract(program: Program, expected: unknown): void {
  const module = isObject(expected) ? String(expected["module"]) : "?";
  const names = contractEntries(expected);
  const gone = names.filter((n) => !program.functions.includes(n));
  if (gone.length > 0) {
    throw new ContractMismatch(
      module,
      gone.map((n) => `entry ${n} is gone`),
    );
  }
  const differences = contractDifferences(expected, program.contract(names));
  if (differences.length > 0) throw new ContractMismatch(module, differences);
}

// --- running entries --------------------------------------------------------------

/** What an operation's implementation is told besides its payload. */
export interface OperationContext {
  /**
   * Aborted when the run no longer wants answers: the caller's signal fired or
   * another request failed, and the run is being cancelled. A cleanup request (one
   * a release makes while the run unwinds) gets a signal of its own.
   */
  readonly signal: AbortSignal;
}

/** Options for one run of an entry that needs host effects. */
export interface RunOptions {
  /** Cancels the run: its cleanup runs, then the call rejects with the signal's reason. */
  readonly signal?: AbortSignal;
  /** Runtime bounds (`maxFrames`, ...). */
  readonly limits?: Limits;
}

/** Answers one request: the runtime value of the operation's answer. */
export type Dispatch = (request: HostRequest, context: OperationContext) => Value | Promise<Value>;

/**
 * Run `entry(...args)` to its answer, answering each request with `dispatch`
 * (keyed by effect: the capabilities granted). A failure of `dispatch`, or
 * `options.signal` aborting, cancels the run: its cleanup runs (the requests its
 * releases make answered by `dispatch` too) and the call rejects with the failure
 * or the signal's reason. The execution is freed however the run ends.
 */
export async function runEntry(
  program: Program,
  entry: string,
  args: ReadonlyArray<Value>,
  dispatch: Readonly<Record<string, Dispatch>>,
  options: RunOptions = {},
): Promise<Value> {
  const { signal } = options;
  signal?.throwIfAborted();
  const execution: Execution = program.open(entry, args, {
    capabilities: Object.keys(dispatch),
    ...(options.limits === undefined ? {} : { limits: options.limits }),
  });
  const running = new AbortController();
  const aborted = new Promise<never>((_, reject) => {
    running.signal.addEventListener("abort", () => reject(running.signal.reason), { once: true });
  });
  // Nobody may be waiting on `aborted` when it rejects.
  aborted.catch(() => undefined);
  const onAbort = (): void => running.abort(signal?.reason);
  signal?.addEventListener("abort", onAbort, { once: true });
  const answerWith =
    (context: OperationContext, race: boolean) =>
    (request: HostRequest): Promise<Value> => {
      const answer = dispatchOf(dispatch, request);
      const answered = Promise.resolve().then(() => answer(request, context));
      return race ? Promise.race([answered, aborted]) : answered;
    };
  try {
    const step = await execution.drive(answerWith({ signal: running.signal }, true));
    if (step.status === "cancelled") throw new TelosError("host", "The run was cancelled");
    return step.value;
  } catch (error) {
    running.abort(error);
    const pending = execution.pending();
    if (pending !== null) {
      const cleanup = { signal: new AbortController().signal };
      try {
        await execution.drive(answerWith(cleanup, false), execution.cancel(pending.token));
      } catch {
        // The cleanup failed too: disposing abandons what is left (§10.4).
      }
    }
    throw error;
  } finally {
    signal?.removeEventListener("abort", onAbort);
    execution.dispose();
  }
}

function dispatchOf(dispatch: Readonly<Record<string, Dispatch>>, request: HostRequest): Dispatch {
  const d = Object.hasOwn(dispatch, request.effect) ? dispatch[request.effect] : undefined;
  if (d === undefined) {
    throw new TelosError("host", `No handler was given for effect ${request.effect}`);
  }
  return d;
}

/** An operation the binding does not know (the contract check makes this a defect). */
export const unknownOperation = (request: HostRequest): TelosError =>
  new TelosError(
    "host",
    `The bindings have no operation ${request.op} for effect ${request.effect} (run telos bind again)`,
  );
