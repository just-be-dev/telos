// Host answers: when an expression performs an effect nobody handles, the REPL (and
// the tour) ask the user for the answer, typed into a text field. This module turns
// that text into a Telos value. It is a small data parser, not the language: nothing
// is evaluated, and only literals and constructors are understood.
//
// When the operation's answer type is known (from the program's host contract) the
// text is read as that type, so the field accepts what a person would type:
//
//   - String: the text itself (`Ada`, `42`, `Ada Lovelace`); a quoted literal
//     (`"Ada"`, `"a\"b"`) is still read as one, escapes and all. Inside a list,
//     tuple, record or constructor a String may be a bare word too (`[Ada, Grace]`).
//   - Int: a whole number (Telos Ints are unbounded); Float: any number (`3` is `3.0`).
//   - Bool: `true` or `false`; Unit: `()`.
//   - tuples, lists, records, Option, Result and declared unions as Telos writes
//     them, each part read as its own type.
//
// A mismatch is reported with the type expected and an example. Without a known
// type (a generic operation such as `State<T>.Get`) the text is read as a literal,
// with one concession to plain language: a bare word that names no constructor is a
// String (`test`), as are `42` an Int and `false` a Bool.

import type { ContractType, ContractTypeDecl } from "../src/wasm/contract.ts";
import {
  RangeValue,
  RecordValue,
  Tuple,
  UNIT,
  Variant,
  err,
  errorValue,
  none,
  ok,
  some,
  type TelosWasm,
  type Value,
} from "../src/wasm/index.ts";
import { UNTYPED_HINT, type AnswerHint } from "./hint.ts";

/**
 * The constructors an answer may name besides the prelude's: each tagged union's
 * own constructors (by the union that declares them, their nominal identity) and
 * the `error` declarations.
 */
export interface Constructors {
  /** Constructor name -> the unions that declare a constructor of that name. */
  readonly unions: ReadonlyMap<string, ReadonlyArray<string>>;
  readonly errors: ReadonlySet<string>;
}

export const NO_CONSTRUCTORS: Constructors = { unions: new Map(), errors: new Set() };

/** The constructors `source` declares, from the module's outline. */
export function constructorsOf(telos: TelosWasm, source: string): Constructors {
  const unions = new Map<string, Array<string>>();
  const errors = new Set<string>();
  for (const decl of telos.outline(source)) {
    if (decl.kind === "error") errors.add(decl.name);
    // A grouped error set declares its errors; a named set (`error S = A | B`) is a
    // type, not a constructor (spec §8.5).
    for (const e of decl.errors ?? []) errors.add(e.name);
    for (const ctor of decl.ctors ?? []) {
      unions.set(ctor.name, [...(unions.get(ctor.name) ?? []), decl.name]);
    }
  }
  return { unions, errors };
}

/** What the operation being answered expects, from the host contract. */
export interface Expectation {
  /** The operation, as the user sees it: `Host.AskName`. */
  readonly op: string;
  readonly type: ContractType;
  /** The answer type as written in the declaration, when it was. */
  readonly written?: string | null;
  /** The contract's declared types, to read `named` types and aliases. */
  readonly types?: Readonly<Record<string, ContractTypeDecl>>;
}

const NUMBER = /^-?\d+(?:\.\d+)?(?:[eE][+-]?\d+)?/;
const IDENT = /^[A-Za-z_]\w*/;
/** A bare String inside a structure: up to the next delimiter. */
const BARE = /^[^,()[\]{}"]+/;

const unaliased = (
  type: ContractType,
  types: Readonly<Record<string, ContractTypeDecl>>,
  seen: ReadonlySet<string> = new Set(),
): ContractType => {
  if (type.kind !== "named" || seen.has(type.ref)) return type;
  const decl = types[type.ref];
  if (decl?.kind !== "alias" || decl.type_params.length > 0) return type;
  return unaliased(decl.target, types, new Set([...seen, type.ref]));
};

/** A type as Telos writes it. */
export function showType(type: ContractType): string {
  switch (type.kind) {
    case "int":
      return "Int";
    case "float":
      return "Float";
    case "string":
      return "String";
    case "bool":
      return "Bool";
    case "unit":
      return "()";
    case "never":
      return "Never";
    case "range":
      return "Range";
    case "unknown":
      return "_";
    case "fixed_int":
    case "view":
    case "var":
      return type.name;
    case "tuple":
      return `(${type.items.map(showType).join(", ")})`;
    case "list":
      return `List<${showType(type.item)}>`;
    case "option":
      return `Option<${showType(type.item)}>`;
    case "result":
      return `Result<${showType(type.ok)}, ${type.errors.join(" | ") || "_"}>`;
    case "error":
      return type.errors.join(" | ");
    case "record":
      return `{ ${[
        ...type.fields.map((f) => `${f.name}: ${showType(f.type)}`),
        ...(type.rest ? [".."] : []),
      ].join(", ")} }`;
    case "named":
      return type.args.length > 0 ? `${type.ref}<${type.args.map(showType).join(", ")}>` : type.ref;
    case "function":
      return `(${type.params.map(showType).join(", ")}) -> ${showType(type.result)}`;
    case "capability":
      return type.effect;
    case "internal":
      return type.text;
  }
}

/** An answer of `type` as the user would type it, or undefined when there is none to give. */
function exampleOf(
  type: ContractType,
  types: Readonly<Record<string, ContractTypeDecl>>,
  nested: boolean,
  depth = 0,
): string | undefined {
  if (depth > 4) return undefined;
  const t = unaliased(type, types);
  const ex = (u: ContractType) => exampleOf(u, types, true, depth + 1);
  switch (t.kind) {
    case "int":
    case "fixed_int":
      return "42";
    case "float":
      return "3.14";
    case "string":
      return nested ? '"Ada"' : "Ada";
    case "bool":
      return "true";
    case "unit":
      return "()";
    case "range":
      return "1..10";
    case "tuple": {
      const items = t.items.map(ex);
      return items.every((s) => s !== undefined) ? `(${items.join(", ")})` : undefined;
    }
    case "list": {
      const item = ex(t.item);
      return item === undefined ? "[]" : `[${item}]`;
    }
    case "option": {
      const item = ex(t.item);
      return item === undefined ? "None" : `Some(${item})`;
    }
    case "result": {
      const item = ex(t.ok);
      return item === undefined ? undefined : `Ok(${item})`;
    }
    case "error":
      return t.errors[0];
    case "record": {
      const fields = t.fields.map((f) => [f.name, ex(f.type)] as const);
      return fields.every(([, s]) => s !== undefined)
        ? `{ ${fields.map(([n, s]) => `${n}: ${s}`).join(", ")} }`
        : undefined;
    }
    case "named": {
      const decl = types[t.ref];
      if (decl?.kind !== "union" || !decl.alternatives) return undefined;
      // The first constructor without fields, else the first whose fields have examples.
      for (const alt of [...decl.alternatives].sort((a, b) => a.fields.length - b.fields.length)) {
        const fields = alt.fields.map((f) => ex(f.type));
        if (fields.every((s) => s !== undefined)) {
          return fields.length === 0 ? alt.name : `${alt.name}(${fields.join(", ")})`;
        }
      }
      return undefined;
    }
    default:
      return undefined;
  }
}

/** What to tell the user about answering `expected`. */
export function hintFor(expected: Expectation): AnswerHint {
  const types = expected.types ?? {};
  const t = unaliased(expected.type, types);
  const type = expected.written ?? showType(expected.type);
  const example = exampleOf(expected.type, types, false);
  if (example === undefined) return { ...UNTYPED_HINT, type };
  switch (t.kind) {
    case "string":
      return { type, example, help: "Type plain text, like Ada. Quotes are optional." };
    case "int":
    case "fixed_int":
      return { type, example, help: "Type a whole number, like 42." };
    case "float":
      return { type, example, help: "Type a number, like 3.14 or 2." };
    case "bool":
      return { type, example, help: "Type true or false." };
    case "unit":
      return { type, example, help: "Type () to continue." };
    default:
      return { type, example, help: `Write it as a Telos value, like ${example}.` };
  }
}

const article = (type: string): string =>
  /^(?!UInt)[AEIOU]/.test(type) ? `an ${type}` : `a ${type}`;

/**
 * Read `text` as an answer. With `expected`, as that type (see the top of this
 * module); without, as a Telos literal. Throws an Error whose message says what is
 * wrong and how to write it instead.
 */
export function parseAnswer(
  text: string,
  ctors: Constructors = NO_CONSTRUCTORS,
  expected?: Expectation,
): Value {
  const types = expected?.types ?? {};
  let i = 0;
  /** How many structures the parser is inside: a bare word is a String only outside them. */
  let depth = 0;
  const ws = (): void => {
    while (i < text.length && /\s/.test(text[i] ?? "")) i++;
  };
  const at = (): string => (text.trim().length > 1 ? ` at position ${i + 1} of the answer` : "");
  const fail = (what: string): never => {
    throw new Error(`${what}${at()}`);
  };
  /** The next token, described for an error message. */
  const got = (): string => {
    const rest = text.slice(i);
    const c = rest[0];
    if (c === undefined) return "nothing";
    if (c === '"') return `the String ${/^"(?:[^"\\]|\\.)*"?/.exec(rest)?.[0] ?? c}`;
    if (c === "(") return "a tuple";
    if (c === "[") return "a list";
    if (c === "{") return "a record";
    const word = NUMBER.exec(rest)?.[0] ?? /^[^\s,()[\]{}]+/.exec(rest)?.[0] ?? c;
    if (/^-?\d+$/.test(word)) return `the Int ${word}`;
    if (NUMBER.test(word)) return `the Float ${word}`;
    if (word === "true" || word === "false") return `the Bool ${word}`;
    return `\`${word}\``;
  };
  /** The answer is not of `type`: say what was expected, with an example. */
  const mismatch = (type: ContractType, detail?: string): never => {
    const shown = type === expected?.type ? (expected.written ?? showType(type)) : showType(type);
    const example = exampleOf(type, types, type !== expected?.type);
    const like = example === undefined ? "" : `, like ${example}`;
    const what = detail ?? `got ${got()}`;
    if (type === expected?.type) {
      throw new Error(`${expected.op} expects ${article(shown)}${like}; ${what}`);
    }
    return fail(`Expected ${article(shown)}${like}, ${what}`);
  };

  const quoted = (): string => {
    let out = "";
    i++;
    while (i < text.length && text[i] !== '"') {
      if (text[i] === "\\") {
        i++;
        const e = text[i];
        const mapped =
          e === "n"
            ? "\n"
            : e === "t"
              ? "\t"
              : e === '"' || e === "\\" || e === "{"
                ? e
                : fail(`Unknown escape \\${e ?? ""}; use \\n, \\t, \\", \\\\ or \\{`);
        out += mapped;
      } else out += text[i];
      i++;
    }
    if (text[i] !== '"') fail('Unterminated string; end it with "');
    i++;
    return out;
  };

  /** `(a, b)`, `[a, b]`, `{ a: 1 }`, `Ctor(a)`: items until `close`, a trailing comma allowed. */
  const items = <A>(close: string, item: (index: number) => A): Array<A> => {
    const out: Array<A> = [];
    depth++;
    ws();
    while (text[i] !== close) {
      out.push(item(out.length));
      ws();
      if (text[i] !== ",") break;
      i++;
      ws();
    }
    if (text[i] !== close) fail(`Expected '${close}'`);
    i++;
    depth--;
    return out;
  };

  /** A constructor's fields: `(a, b)`, or none when no `(` follows. */
  const payload = (fieldTypes?: ReadonlyArray<ContractType | undefined>): Array<Value> => {
    ws();
    if (text[i] !== "(") return [];
    i++;
    return items(")", (k) => value(fieldTypes?.[k]));
  };

  const value = (want?: ContractType): Value => {
    ws();
    const type = want === undefined ? undefined : unaliased(want, types);
    if (text[i] === undefined) return fail("Expected a value");
    switch (type?.kind) {
      case "string":
        return string();
      case "int":
      case "fixed_int": {
        const word = NUMBER.exec(text.slice(i))?.[0];
        if (word === undefined) return mismatch(type);
        if (!/^-?\d+$/.test(word)) return mismatch(type, `${word} is a Float`);
        i += word.length;
        return BigInt(word);
      }
      case "float": {
        const word = NUMBER.exec(text.slice(i))?.[0];
        if (word === undefined) return mismatch(type);
        const n = Number(word);
        if (!Number.isFinite(n)) return fail(`${word} is too large for a Float`);
        i += word.length;
        return n;
      }
      case "bool": {
        const word = IDENT.exec(text.slice(i))?.[0];
        if (word !== "true" && word !== "false") return mismatch(type);
        i += word.length;
        return word === "true";
      }
      case "unit":
        if (!/^\(\s*\)/.test(text.slice(i))) return mismatch(type);
        return untyped();
      case "tuple": {
        if (text[i] !== "(") return mismatch(type);
        i++;
        const start = i;
        const parts = items(")", (k) => value(type.items[k]));
        if (parts.length !== type.items.length) {
          i = start - 1;
          return mismatch(type, `got ${parts.length} item${parts.length === 1 ? "" : "s"}`);
        }
        return new Tuple(parts);
      }
      case "list":
        if (text[i] !== "[") return mismatch(type);
        i++;
        return Object.freeze(items("]", () => value(type.item)));
      case "record": {
        if (text[i] !== "{") return mismatch(type);
        return record(type);
      }
      case "option":
      case "result": {
        const word = IDENT.exec(text.slice(i))?.[0];
        const names = type.kind === "option" ? ["Some", "None"] : ["Ok", "Err"];
        if (word === undefined || !names.includes(word)) return mismatch(type);
        if (word === "Some" && type.kind === "option") {
          i += word.length;
          return some(wrapped(type.item));
        }
        if (word === "Ok" && type.kind === "result") {
          i += word.length;
          return ok(wrapped(type.ok));
        }
        return untyped();
      }
      case "named":
        return named(type);
      default:
        return untyped();
    }
  };

  /** `(x)` after `Some`, `Ok` or `Err`. */
  const wrapped = (type?: ContractType): Value => {
    ws();
    if (text[i] !== "(") return fail("Expected '('");
    i++;
    depth++;
    ws();
    const inner = value(type);
    ws();
    if (text[i] !== ")") fail("Expected ')'");
    i++;
    depth--;
    return inner;
  };

  /** A String inside a structure: a literal, or bare text up to the next delimiter. */
  const string = (): string => {
    if (text[i] === '"') return quoted();
    const bare = BARE.exec(text.slice(i))?.[0]?.trimEnd();
    if (!bare) return fail('Expected a String, like "Ada"');
    i += bare.length;
    return bare;
  };

  const record = (type?: Extract<ContractType, { kind: "record" }>): Value => {
    i++;
    const seen: Array<string> = [];
    const fields = items("}", () => {
      const name = IDENT.exec(text.slice(i))?.[0];
      if (name === undefined) return fail("Expected a field name");
      const field = type?.fields.find((f) => f.name === name);
      if (type !== undefined && field === undefined && type.rest === null) {
        fail(
          `No field ${name}; ${showType(type)} has ${type.fields.map((f) => f.name).join(", ")}`,
        );
      }
      i += name.length;
      ws();
      if (text[i] !== ":") return fail(`Expected ':' after field ${name}`);
      i++;
      seen.push(name);
      return [name, value(field?.type)] as const;
    });
    const missing = type?.fields.filter((f) => !seen.includes(f.name)) ?? [];
    if (missing.length > 0) {
      fail(
        `Missing field${missing.length > 1 ? "s" : ""} ${missing.map((f) => f.name).join(", ")}`,
      );
    }
    try {
      return new RecordValue(fields);
    } catch (e) {
      return fail(e instanceof Error ? e.message : String(e));
    }
  };

  /** A value of a declared union: one of its constructors. */
  const named = (type: Extract<ContractType, { kind: "named" }>): Value => {
    const decl = types[type.ref];
    const alts = decl?.kind === "union" ? decl.alternatives : null;
    if (!alts) return untyped();
    const word = IDENT.exec(text.slice(i))?.[0];
    if (word === undefined) return mismatch(type);
    let name = word;
    let qualified = false;
    const dotted = new RegExp(`^${word}\\.([A-Za-z_]\\w*)`).exec(text.slice(i))?.[1];
    if (dotted !== undefined) {
      name = dotted;
      qualified = true;
    }
    const alt = alts.find((a) => a.name === name && (!qualified || a.owner === word));
    const names = alts.map((a) => a.name).join(", ");
    if (alt === undefined)
      return mismatch(type, `${name} is not one of its constructors (${names})`);
    i += qualified ? word.length + 1 + name.length : word.length;
    const fields = payload(alt.fields.map((f) => f.type));
    if (fields.length !== alt.fields.length) {
      return fail(
        `${alt.name} takes ${alt.fields.length} field${alt.fields.length === 1 ? "" : "s"}, got ${fields.length}`,
      );
    }
    return new Variant(alt.owner, alt.name, fields);
  };

  /** A literal of no particular type. */
  const untyped = (): Value => {
    const c = text[i];
    if (c === undefined) return fail("Expected a value");
    if (c === '"') return quoted();
    if (c === "(") {
      i++;
      ws();
      if (text[i] === ")") {
        i++;
        return UNIT;
      }
      const parts = items(")", () => value());
      const [only] = parts;
      return parts.length === 1 && only !== undefined ? only : new Tuple(parts);
    }
    if (c === "[") {
      i++;
      return Object.freeze(items("]", () => value()));
    }
    if (c === "{") return record();
    // A number with a fraction or an exponent is a Float (as Telos prints it:
    // `1.5`, `-0.0`, `1e16`); one without is an Int.
    const word = NUMBER.exec(text.slice(i))?.[0] ?? IDENT.exec(text.slice(i))?.[0];
    if (word === undefined) return fail(`Unexpected '${c}'`);
    i += word.length;
    if (/^-?\d+$/.test(word)) {
      // `-5..3`: a Range, its bounds integer literals as in a range pattern.
      if (!text.startsWith("..", i)) return BigInt(word);
      i += 2;
      const last = /^-?\d+/.exec(text.slice(i))?.[0];
      if (last === undefined || /^[.\deE]/.test(text.slice(i + last.length))) {
        return fail("Expected an Int literal after '..'");
      }
      i += last.length;
      return new RangeValue(BigInt(word), BigInt(last));
    }
    if (/^-?\d/.test(word)) return Number(word);
    if (word === "true") return true;
    if (word === "false") return false;
    if (word === "Ok" || word === "Err" || word === "Some") {
      const inner = wrapped();
      return word === "Ok" ? ok(inner) : word === "Err" ? err(inner) : some(inner);
    }
    if (word === "None") return none;
    // `Union.Ctor`, as Telos writes a constructor whose short name is ambiguous.
    const qualified = /^\.([A-Za-z_]\w*)/.exec(text.slice(i))?.[1];
    if (qualified !== undefined) {
      if (!(ctors.unions.get(qualified) ?? []).includes(word)) {
        return fail(`No constructor ${qualified} in a union named ${word}`);
      }
      i += qualified.length + 1;
      return new Variant(word, qualified, payload());
    }
    const unions = ctors.unions.get(word) ?? [];
    const [union] = unions;
    if (ctors.errors.has(word) && unions.length === 0) return errorValue(word, ...payload());
    if (union !== undefined && unions.length === 1 && !ctors.errors.has(word)) {
      return new Variant(union, word, payload());
    }
    if (unions.length > 0) {
      return fail(`${word} is ambiguous; write ${unions.map((u) => `${u}.${word}`).join(" or ")}`);
    }
    // Plain language: an answer that is one bare word naming no constructor is a
    // String. Inside a structure of unknown type a String needs its quotes.
    ws();
    if (depth === 0 && text[i] !== "(") return word;
    return fail(
      `Cannot write ${word} as an answer: no constructor ${word} is declared; use Int, Float, String ("text"), Bool, (), tuples, lists, records, Ok(..), Err(..), Some(..), None or a declared constructor`,
    );
  };

  /** The whole answer. A String answer is the text itself unless it is a literal. */
  const answer = (): Value => {
    const top = expected === undefined ? undefined : unaliased(expected.type, types);
    const trimmed = text.trim();
    if (top?.kind === "string" && !trimmed.startsWith('"')) {
      if (trimmed === "") {
        throw new Error(
          `${expected?.op ?? "The operation"} expects a String; type some text, or "" for an empty one`,
        );
      }
      return trimmed;
    }
    const result = value(expected?.type);
    ws();
    if (i < text.length) {
      if (top === undefined && typeof result === "string" && !trimmed.startsWith('"')) {
        fail(
          `Unexpected trailing text; to answer the text ${JSON.stringify(trimmed)}, put it in quotes`,
        );
      }
      if (top?.kind === "string") {
        fail(
          'Unexpected text after the closing quote; to answer the text as typed, leave out the quotes or escape them as \\"',
        );
      }
      fail("Unexpected trailing text");
    }
    return result;
  };
  return answer();
}
