// The host of std/remote ("telos-js/remote"): one program's requests of an effect,
// answered by another program over HTTP.
//
//   // the caller: grants Wire and answers it with fetch
//   await client.run("main", [], fetchWire("https://example.com/visits"));
//
//   // the other side: `serve` is the program's own entry, as in examples/std/remote.telos
//   const handle = wireHandler((operation, args) => server.run("serve", [operation, args], hosts));
//   export default { fetch: handle }; // a Request in, a Response out
//
// A call is a POST of {"operation": "visits.Count", "arguments": {"page": "home"}}, where
// `visits` is the name the program gave its effect. Its answer is a 2xx response with the
// encoded value. Anything else reaches the caller's program as Unreachable, a typed error.
//
// `serve` performs every operation its effect declares. Decide who may call which one
// before `wireHandler`'s argument runs it: check the session and the operation there, or
// in front of the handler. A browser sends whatever its user makes it send.

import { TelosError } from "./errors.ts";
import { ERROR_FAMILY, RESULT_FAMILY, Tuple, Variant, type Value } from "./values.ts";
import { formatFloat, type HostFunctions } from "./wasm/runtime.ts";

const JSON_FAMILY = "Json@std/json";

/** The linked name of the effect a host answers, as `capabilities` and handlers name it. */
export const WIRE = "Wire@std/remote";

/** The classes of the values to make. A compiled module that runs without `telos-js` has its own. */
export interface ValueClasses {
  readonly Tuple: new (items: ReadonlyArray<Value>) => Value;
  readonly Variant: new (family: string, tag: string, fields?: ReadonlyArray<Value>) => Value;
}

const OWN: ValueClasses = { Tuple, Variant };

const SPACE = /[ \t\n\r]*/y;
// JSON refuses raw control characters in a string.
// eslint-disable-next-line no-control-regex
const TEXT = /"(?:[^"\\\u0000-\u001f]|\\(?:["\\/bfnrt]|u[0-9a-fA-F]{4}))*"/y;
const NUMBER = /-?(?:0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?/y;
const HALF_PAIR = /\p{Surrogate}/u;
/** The module reads 1,000 levels of its own JSON (blood/wasm/json.blood), and an object of ours is six of them. */
const MAX_DEPTH = 160;
const WORDS = [
  ["null", "Null", []],
  ["true", "Boolean", [true]],
  ["false", "Boolean", [false]],
] as const;

/**
 * JSON text as a `Json` of std/json. Unlike `JSON.parse`, it keeps what a codec looks at:
 * an integer of any size, `1.0` apart from `1`, and a repeated member. Throws a
 * `SyntaxError`, also for half a surrogate pair, which a Telos String can't hold, or a
 * `RangeError` when arrays and objects are nested more than 160 deep.
 */
export const parseJson = (text: string): Value => readJson(text, OWN);

function readJson(text: string, classes: ValueClasses): Value {
  const node = (tag: string, ...fields: ReadonlyArray<Value>): Value =>
    new classes.Variant(JSON_FAMILY, tag, fields);
  let at = 0;
  let depth = 0;
  const fail = (): never => {
    throw new SyntaxError(at < text.length ? `Unexpected text at ${at}` : "Unexpected end of JSON");
  };
  const take = (pattern: RegExp): RegExpExecArray | null => {
    pattern.lastIndex = at;
    const found = pattern.exec(text);
    if (found !== null) at = pattern.lastIndex;
    return found;
  };
  /** The next character, past any space, if it is `wanted`. */
  const next = (wanted: string): boolean => {
    take(SPACE);
    if (text[at] !== wanted) return false;
    at++;
    return true;
  };
  const string = (): string => {
    take(SPACE);
    const found = take(TEXT);
    if (found === null) return fail();
    const read = String(JSON.parse(found[0]));
    if (HALF_PAIR.test(read)) throw new SyntaxError(`Half a surrogate pair before ${at}`);
    return read;
  };
  /** The items up to `end`, separated by commas. */
  const items = (end: string, item: () => Value): ReadonlyArray<Value> => {
    const out: Array<Value> = [];
    if (next(end)) return out;
    if (++depth > MAX_DEPTH) throw new RangeError("Nested too deeply");
    do out.push(item());
    while (next(","));
    depth--;
    return next(end) ? out : fail();
  };
  const member = (): Value => {
    const name = string();
    return next(":") ? new classes.Tuple([name, value()]) : fail();
  };
  const value = (): Value => {
    if (next("{")) return node("Object", items("}", member));
    if (next("[")) return node("Array", items("]", value));
    if (text[at] === '"') return node("Text", string());
    for (const [word, tag, fields] of WORDS) {
      if (text.startsWith(word, at)) {
        at += word.length;
        return node(tag, ...fields);
      }
    }
    const number = take(NUMBER);
    if (number === null) return fail();
    if (number[1] === undefined && number[2] === undefined) {
      return node("Integer", BigInt(number[0]));
    }
    const real = Number(number[0]);
    return Number.isFinite(real) ? node("Real", real) : fail();
  };
  const whole = value();
  take(SPACE);
  return at === text.length ? whole : fail();
}

/** Whether `value` is a union's, whichever class it has. */
const isVariant = (value: unknown): value is Variant =>
  typeof value === "object" && value !== null && "family" in value && "fields" in value;

const isTuple = (value: unknown): value is Tuple =>
  typeof value === "object" && value !== null && "items" in value;

/** A `Json` of std/json as text that `parseJson` reads back as the same value. */
export function printJson(value: Value): string {
  if (isVariant(value) && value.family === JSON_FAMILY) {
    const [item] = value.fields;
    if (value.tag === "Null") return "null";
    if (value.tag === "Text" && typeof item === "string") return JSON.stringify(item);
    if (value.tag === "Boolean" || value.tag === "Integer") return String(item);
    if (value.tag === "Real" && typeof item === "number") return formatFloat(item);
    if (value.tag === "Decimal" && typeof item === "bigint") {
      const power = value.fields[1];
      if (typeof power === "bigint") return `${item}e${power}`;
    }
    if (value.tag === "Array" && Array.isArray(item)) return `[${item.map(printJson).join(",")}]`;
    if (value.tag === "Object" && Array.isArray(item))
      return `{${item.map(printMember).join(",")}}`;
  }
  throw new TelosError("host", "Expected a Json value of std/json");
}

const printMember = (member: Value): string => {
  const [name, value] = isTuple(member) ? member.items : [];
  if (typeof name !== "string") throw new TelosError("host", "Expected a member of a Json object");
  return `${JSON.stringify(name)}:${printJson(value)}`;
};

const reasonOf = (error: unknown): string =>
  error instanceof Error ? error.message : String(error);

/** What a host tells a handler besides the arguments, if it does. */
type Sent = { readonly signal?: AbortSignal } | undefined;

export interface FetchWireOptions {
  /** What sends the call: `globalThis.fetch` unless given. */
  readonly fetch?: (url: string | URL, init: RequestInit) => Promise<Response>;
  /** For every call: headers, credentials, a signal that aborts them all. Method and body are the call's. */
  readonly init?: RequestInit;
  /** The compiled module that asks, if it isn't run through `telos-js`. */
  readonly classes?: ValueClasses;
}

/**
 * Answers `Wire` with a POST to `url`. Spread it beside a program's other handlers:
 * `program.run("main", [], { ...fetchWire(url), Console })`. A call that the program cancels aborts its request. The
 * server may have done what it was asked by then.
 */
export const fetchWire = (url: string | URL, options: FetchWireOptions = {}): HostFunctions => {
  const { classes = OWN } = options;
  const answer = (tag: string, value: Value): Value =>
    new classes.Variant(RESULT_FAMILY, tag, [value]);
  const unreachable = (reason: string): Value =>
    answer("Err", new classes.Variant(ERROR_FAMILY, "Unreachable@std/remote", [reason]));
  const send = options.fetch ?? ((to, init) => globalThis.fetch(to, init));
  const headers = new Headers(options.init?.headers);
  headers.set("content-type", "application/json");
  const call = async (operation: string, args: Value, sent: Sent): Promise<Value> => {
    const body = `{"operation":${JSON.stringify(operation)},"arguments":${printJson(args)}}`;
    try {
      const signals = [options.init?.signal, sent?.signal].flatMap((given) => given ?? []);
      const signal = signals.length > 1 ? AbortSignal.any(signals) : signals[0];
      const init = { ...options.init, method: "POST", headers, body };
      const response = await send(url, signal === undefined ? init : { ...init, signal });
      const text = await response.text();
      if (response.ok) return answer("Ok", readJson(text, classes));
      // 400 is wireHandler's: the program there refused the operation or its arguments.
      const start = text.slice(0, 200).replace(HALF_PAIR, "");
      const detail = response.status === 400 ? `: ${start}` : "";
      return unreachable(`HTTP ${response.status}${detail}`);
    } catch (error) {
      return unreachable(reasonOf(error));
    }
  };
  return { [WIRE]: { Call: call } };
};

/** The operation and arguments of a call's body. */
const readCall = (body: string): readonly [string, Value] | null => {
  const call = parseJson(body);
  const members = call instanceof Variant && call.tag === "Object" ? call.fields[0] : null;
  if (!Array.isArray(members) || members.length !== 2) return null;
  const found = new Map(members.map((m: Tuple) => [m.items[0], m.items[1]] as const));
  const operation = found.get("operation");
  const args = found.get("arguments");
  if (!(operation instanceof Variant) || operation.tag !== "Text" || args === undefined)
    return null;
  return [String(operation.fields[0]), args];
};

const plain = (status: number, text: string): Response =>
  new Response(text, { status, headers: { "content-type": "text/plain; charset=utf-8" } });

/**
 * Answers `fetchWire`'s calls on the other side. `serve` gets the operation, such as
 * `visits.Count`, and its arguments as a `Json`, and answers `Result<Json, DecodeError>`:
 * `Ok` becomes a 200 and `Err` a 400 with the decoder's reason. A failure of `serve` itself rejects, so the
 * server reports it as it reports any other and the caller sees only a status.
 */
export const wireHandler =
  (serve: (operation: string, args: Value, request: Request) => Promise<Value> | Value) =>
  async (request: Request): Promise<Response> => {
    if (request.method !== "POST") return plain(405, "Expected a POST");
    // Another site's form can send a POST with this site's cookies, but not with this type.
    if (!/^application\/json\b/i.test(request.headers.get("content-type") ?? "")) {
      return plain(415, "Expected application/json");
    }
    let call: readonly [string, Value] | null;
    try {
      call = readCall(await request.text());
    } catch (error) {
      return plain(400, reasonOf(error));
    }
    if (call === null) return plain(400, "Expected an operation and its arguments");
    const answer = await serve(call[0], call[1], request);
    const [value] = answer instanceof Variant ? answer.fields : [];
    if (answer instanceof Variant && answer.tag === "Ok") {
      return new Response(printJson(value), { headers: { "content-type": "application/json" } });
    }
    const reason = value instanceof Variant ? value.fields[0] : undefined;
    return plain(400, typeof reason === "string" ? reason : "The call was refused");
  };
