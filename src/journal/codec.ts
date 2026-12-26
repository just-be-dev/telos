// The journal's codec, the same bytes as blood/journal/codec.blood: every value has exactly one
// encoding, and any other bytes are refused, so equal values have equal bytes and equal digests.
// The table of forms is in that file. A value that holds code has no encoding.

import { Tuple, UNIT, Variant, type Value } from "../values.ts";
import { Opaque, RangeValue, RecordValue } from "../wasm/runtime.ts";
import { JournalError } from "./error.ts";

/** The version of this codec, which every journal's header names. */
export const CODEC_VERSION = 1;

const encoder = new TextEncoder();
const decoder = new TextDecoder("utf-8", { fatal: true, ignoreBOM: true });

export const bad = (what: string): JournalError =>
  new JournalError("codec", `journal codec: ${what}`);

export const concat = (parts: ReadonlyArray<Uint8Array>): Uint8Array => {
  const out = new Uint8Array(parts.reduce((n, p) => n + p.length, 0));
  let at = 0;
  for (const p of parts) {
    out.set(p, at);
    at += p.length;
  }
  return out;
};

const ESCAPES: ReadonlyMap<string, string> = new Map([
  ['"', '\\"'],
  ["\\", "\\\\"],
  ["\n", "\\n"],
  ["\r", "\\r"],
  ["\t", "\\t"],
  ["\0", "\\0"],
]);

/** `text` between quotes, for a message: escaped as `debug` of blood/journal/id.blood does. */
export const quoted = (text: string): string => {
  const escaped = text.replaceAll(
    /["\\\p{Cc}\p{Surrogate}]/gu,
    (c) => ESCAPES.get(c) ?? `\\u{${c.charCodeAt(0).toString(16)}}`,
  );
  return `"${escaped}"`;
};

/** Whether `text` has a UTF-8 form: half a surrogate pair has none. */
const LONE_SURROGATE = /\p{Surrogate}/u;

const families: ReadonlyMap<string, string> = new Map([
  ["Result", "R"],
  ["Option", "O"],
  ["error", "E"],
]);
const familyOf: ReadonlyMap<string, string> = new Map(
  [...families].map(([name, tag]) => [tag, name]),
);

// --- writing ---------------------------------------------------------------------------

/** Collects the bytes of a record. */
export class Writer {
  readonly #parts: Array<Uint8Array> = [];
  #ascii = "";

  /** Text of ASCII characters only. */
  raw(ascii: string): this {
    this.#ascii += ascii;
    return this;
  }
  natural(n: number): this {
    return this.raw(`${n};`);
  }
  text(s: string): this {
    if (LONE_SURROGATE.test(s)) {
      throw new JournalError("not-durable", `${quoted(s)} is not Unicode text`);
    }
    const bytes = encoder.encode(s);
    this.natural(bytes.length);
    this.#flush();
    this.#parts.push(bytes);
    return this;
  }
  values(items: ReadonlyArray<unknown>): this {
    this.natural(items.length);
    for (const v of items) this.value(v);
    return this;
  }

  value(value: unknown): this {
    // What is left to write, the next one last. A name is that of the record field after it.
    const work: Array<{ readonly v: unknown } | { readonly name: string }> = [{ v: value }];
    const push = (items: ReadonlyArray<unknown>): void => {
      for (let i = items.length - 1; i >= 0; i--) work.push({ v: items[i] });
    };
    for (let next = work.pop(); next !== undefined; next = work.pop()) {
      if ("name" in next) {
        this.text(next.name);
        continue;
      }
      const { v } = next;
      if (v === UNIT) this.raw("U");
      else if (typeof v === "boolean") this.raw(v ? "T" : "F");
      else if (typeof v === "bigint") this.raw(`I${v};`);
      else if (typeof v === "number") this.raw(`D${bitsOf(v)};`);
      else if (typeof v === "string") this.raw("S").text(v);
      else if (v instanceof RangeValue) this.raw(`G${v.first};${v.last};`);
      else if (Array.isArray(v)) {
        this.raw("L").natural(v.length);
        push(v);
      } else if (v instanceof Tuple) {
        const { length } = v.items;
        if (length < 2) {
          throw new JournalError("not-durable", `a tuple has two or more items, got ${length}`);
        }
        this.raw("P").natural(length);
        push(v.items);
      } else if (v instanceof Variant) {
        const family = families.get(v.family);
        if (family === undefined) this.raw("VN").text(v.family);
        else this.raw(`V${family}`);
        this.text(v.tag).natural(v.fields.length);
        push(v.fields);
      } else if (v instanceof RecordValue) {
        const fields = Object.entries(v.fields).toSorted(([a], [b]) => compare(a, b));
        this.raw("C").natural(fields.length);
        for (const [name, item] of fields.toReversed()) work.push({ v: item }, { name });
      } else throw new JournalError("not-durable", undurable(v));
    }
    return this;
  }

  bytes(): Uint8Array {
    this.#flush();
    return concat(this.#parts);
  }

  #flush(): void {
    if (this.#ascii !== "") this.#parts.push(encoder.encode(this.#ascii));
    this.#ascii = "";
  }
}

function undurable(v: unknown): string {
  if (v instanceof Opaque) {
    return `${v.text} is a code value or process-local handle; journals hold data only`;
  }
  return `Telos has no type for ${v === null || v === undefined ? String(v) : `a JS ${typeof v}`}`;
}

const float = new DataView(new ArrayBuffer(8));

/** The IEEE 754 bits of `x` in hex. */
function bitsOf(x: number): string {
  float.setFloat64(0, x);
  return float.getBigUint64(0).toString(16).padStart(16, "0");
}

/** By code point, which is also the order of the UTF-8 bytes. */
function compare(a: string, b: string): number {
  const [x, y] = [Array.from(a), Array.from(b)];
  for (let i = 0; i < x.length && i < y.length; i++) {
    const d = (x[i]?.codePointAt(0) ?? 0) - (y[i]?.codePointAt(0) ?? 0);
    if (d !== 0) return d;
  }
  return x.length - y.length;
}

/** The canonical bytes of `value`. Throws for one that holds code, or that no program has. */
export const encodeDurable = (value: unknown): Uint8Array => new Writer().value(value).bytes();

/** Check that a journal can hold `value`. */
export function checkDurable(value: unknown): asserts value is Value {
  encodeDurable(value);
}

// --- reading ---------------------------------------------------------------------------

const DECIMAL = /^(?:0|-?[1-9][0-9]*)$/;

/** A list, tuple, variant or record that is being read, up to its `count` parts. */
class Container {
  readonly items: Array<Value> = [];
  /** The names of a record's fields. */
  readonly names: Array<string> = [];
  readonly count: number;
  readonly named: boolean;
  readonly #make: (parts: Container) => Value;
  constructor(count: number, make: (parts: Container) => Value, named = false) {
    this.count = count;
    this.named = named;
    this.#make = make;
  }
  value(): Value {
    return this.#make(this);
  }
}

/** Reads canonical bytes from front to back. */
export class Reader {
  readonly #bytes: Uint8Array;
  #at = 0;

  constructor(bytes: Uint8Array) {
    this.#bytes = bytes;
  }

  #bad(what: string): JournalError {
    return bad(`${what} at byte ${this.#at}`);
  }

  end(): void {
    if (this.#at !== this.#bytes.length) throw this.#bad("trailing bytes");
  }
  tag(): string {
    const b = this.#bytes[this.#at];
    if (b === undefined) throw this.#bad("unexpected end");
    this.#at++;
    return String.fromCharCode(b);
  }
  /** The text up to the next `;`. */
  #number(): string {
    const end = this.#bytes.indexOf(0x3b, this.#at);
    if (end < 0) throw this.#bad("unterminated number");
    const text = this.#utf8(end, "non-ASCII number");
    this.#at++;
    return text;
  }
  #utf8(end: number, otherwise: string): string {
    try {
      const text = decoder.decode(this.#bytes.subarray(this.#at, end));
      this.#at = end;
      return text;
    } catch {
      throw this.#bad(otherwise);
    }
  }
  natural(): number {
    const text = this.#number();
    const n = Number(text);
    if (!DECIMAL.test(text) || !Number.isSafeInteger(n) || n < 0) {
      throw this.#bad("non-canonical natural number");
    }
    return n;
  }
  #int(): bigint {
    const text = this.#number();
    if (!DECIMAL.test(text)) throw this.#bad("non-canonical Int");
    return BigInt(text);
  }
  /** A count of things that each take at least one byte: never more than the bytes left. */
  count(): number {
    const n = this.natural();
    if (n > this.#bytes.length - this.#at) throw this.#bad("count larger than the input");
    return n;
  }
  text(): string {
    const n = this.count();
    return this.#utf8(this.#at + n, "invalid UTF-8");
  }
  #float(): number {
    const text = this.#number();
    if (!/^[0-9a-f]{16}$/.test(text)) throw this.#bad("non-canonical Float");
    float.setBigUint64(0, BigInt(`0x${text}`));
    return float.getFloat64(0);
  }
  values(): ReadonlyArray<Value> {
    return Array.from({ length: this.count() }, () => this.value());
  }

  value(): Value {
    const open: Array<Container> = [];
    for (;;) {
      const around = open.at(-1);
      if (around?.named === true) {
        const name = this.text();
        const last = around.names.at(-1);
        if (last !== undefined && compare(last, name) >= 0) {
          throw this.#bad("record fields out of order");
        }
        around.names.push(name);
      }
      const tag = this.tag();
      const container = this.#container(tag);
      if (container !== null && container.count > 0) {
        open.push(container);
        continue;
      }
      // Give the value to its container, and close each container that this completes.
      let done = container === null ? this.#leaf(tag) : container.value();
      for (;;) {
        const top = open.at(-1);
        if (top === undefined) return done;
        top.items.push(done);
        if (top.items.length < top.count) break;
        open.pop();
        done = top.value();
      }
    }
  }

  /** What `tag` starts, if it has parts. */
  #container(tag: string): Container | null {
    switch (tag) {
      case "L":
        return new Container(this.count(), ({ items }) => Object.freeze(items));
      case "P": {
        const n = this.count();
        if (n < 2) throw this.#bad("a tuple has two or more items");
        return new Container(n, ({ items }) => new Tuple(items));
      }
      case "V": {
        const kind = this.tag();
        const family = kind === "N" ? this.text() : familyOf.get(kind);
        if (family === undefined || (kind === "N" && families.has(family)))
          throw this.#bad("unknown variant family");
        const name = this.text();
        return new Container(this.count(), ({ items }) => new Variant(family, name, items));
      }
      case "C":
        return new Container(
          this.count(),
          ({ names, items }) =>
            new RecordValue(
              names.map((name, i): readonly [string, Value] => [name, items[i] ?? UNIT]),
            ),
          true,
        );
      default:
        return null;
    }
  }

  #leaf(tag: string): Value {
    switch (tag) {
      case "U":
        return UNIT;
      case "T":
      case "F":
        return tag === "T";
      case "I":
        return this.#int();
      case "D":
        return this.#float();
      case "S":
        return this.text();
      case "G": {
        const first = this.#int();
        return new RangeValue(first, this.#int());
      }
      default:
        throw this.#bad("unknown value tag");
    }
  }
}

/** The value of canonical `bytes`. */
export function decodeDurable(bytes: Uint8Array): Value {
  const r = new Reader(bytes);
  const v = r.value();
  r.end();
  return v;
}

/** The SHA-256 digest of `data` in lowercase hex. */
export async function digest(data: Uint8Array | string): Promise<string> {
  const bytes = typeof data === "string" ? encoder.encode(data) : new Uint8Array(data);
  const hash = await crypto.subtle.digest("SHA-256", bytes);
  return Array.from(new Uint8Array(hash), (b) => b.toString(16).padStart(2, "0")).join("");
}
