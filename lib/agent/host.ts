// The host side of lib/agent ("telos-js/agent"): the library's source for a module loader, and
// its Model effect answered in plain JSON.
//
//   const program = telos.loadModulesSync("main", memoryModules({ main: source, ...agentModules }));
//   await program.run("editor", ["Fix the typo"], { ...modelHost(generate), Files: { Read, Write } });
//
// `generate` gets a ModelRequest and gives a ModelReply. Calling a provider is its job.

import { readFileSync } from "node:fs";
import { TelosError } from "../../src/errors.ts";
import { parseJson } from "../../src/remote.ts";
import { Tuple, Variant, err, errorValue, ok, type Value } from "../../src/values.ts";
import { RecordValue, type HostFunctions } from "../../src/wasm/runtime.ts";

declare global {
  interface JSON {
    /** Not in TypeScript's library yet. */
    rawJSON(text: string): unknown;
  }
}

/** What `import agent` finds. Spread it into `memoryModules`, or serve it from a loader of yours. */
export const agentModules: Readonly<Record<string, string>> = Object.freeze({
  agent: readFileSync(new URL("agent.telos", import.meta.url), "utf8"),
});

/** The linked name of the effect a host answers, as `capabilities` and handlers name it. */
export const MODEL = "Model@agent";

export interface ModelCall {
  readonly id: string;
  readonly tool: string;
  /** Any JSON value. The program checks it against the tool. */
  readonly arguments: unknown;
}

export type ModelMessage =
  | { readonly role: "user"; readonly text: string }
  | {
      readonly role: "assistant";
      readonly text: string;
      readonly calls: ReadonlyArray<ModelCall>;
      /** What `generate` gave as `raw`. Send this if it's there, unchanged. */
      readonly raw?: unknown;
    }
  /** The answer to a call, or why it was refused. An integer past 2^53 is a `JSON.rawJSON`. */
  | { readonly role: "tool"; readonly id: string; readonly answer: unknown }
  | { readonly role: "tool"; readonly id: string; readonly refused: string }
  /** What changed since the first request: instructions to add, tools that are new or different, tools that are gone. */
  | {
      readonly role: "system";
      readonly told: ReadonlyArray<string>;
      readonly tools: ReadonlyArray<ModelTool>;
      readonly gone: ReadonlyArray<string>;
    };

export interface ModelTool {
  readonly name: string;
  /** JSON Schemas of what the tool takes and answers. */
  readonly arguments: JsonSchema;
  readonly answer: JsonSchema;
}

export type JsonSchema = Readonly<Record<string, unknown>>;

/**
 * From one request to the next only `messages` grows. Claude checks that before it takes its thinking
 * back, and a cache needs it too. After a summary everything starts over.
 */
export interface ModelRequest {
  readonly instructions: string;
  readonly messages: ReadonlyArray<ModelMessage>;
  readonly tools: ReadonlyArray<ModelTool>;
}

/** Without calls, the text is the answer. */
export interface ModelReply {
  readonly text?: string;
  readonly calls?: ReadonlyArray<ModelCall>;
  /** For people to read. */
  readonly thinking?: string;
  /** Any JSON value: the reply as the provider gave it. It comes back with every later request. */
  readonly raw?: unknown;
  readonly usage?: ModelUsage;
}

/** Tokens, and what they cost. `input` leaves out what was read from a cache or written to one. */
export interface ModelUsage {
  readonly input?: number;
  readonly output?: number;
  readonly cacheRead?: number;
  readonly cacheWrite?: number;
  readonly dollars?: number;
}

/** One time that an operation is sent. `Conversation` gives it to each handler, after the arguments. */
export interface Sent {
  /** The same one if it's sent again after a crash. */
  readonly id: string;
  /** From 1. */
  readonly attempt: number;
  /** Aborted when the answer isn't wanted any more. */
  readonly signal: AbortSignal;
  /** Shows a piece of the answer while it's being made. */
  readonly write: (piece: string) => void;
}

/** For a program that runs without a `Conversation`. */
const ALONE: Sent = {
  id: "",
  attempt: 1,
  signal: new AbortController().signal,
  write: () => undefined,
};

/**
 * Answers `Model` with `generate`. If it throws, or its reply isn't a `ModelReply`, the program
 * gets a `ModelFailed` with the reason.
 */
export const modelHost = (
  generate: (request: ModelRequest, sent: Sent) => Promise<ModelReply> | ModelReply,
): HostFunctions => ({
  [MODEL]: {
    Generate: async (prompt: Value, sent?: unknown): Promise<Variant> => {
      const request = readPrompt(prompt);
      try {
        return ok(writeReply(await generate(request, isSent(sent) ? sent : ALONE), prompt));
      } catch (error) {
        const reason = error instanceof Error ? error.message : String(error);
        return err(errorValue("ModelFailed@agent", reason));
      }
    },
  },
});

const isSent = (value: unknown): value is Sent =>
  typeof value === "object" && value !== null && "signal" in value;

// --- from Telos -------------------------------------------------------------------------

const unexpected = (what: string): never => {
  throw new TelosError("host", `Expected ${what} of lib/agent`);
};

const text = (value: Value): string => (typeof value === "string" ? value : unexpected("a String"));
const items = (value: Value): ReadonlyArray<Value> =>
  Array.isArray(value) ? value : unexpected("a List");
const field = (value: Value, name: string): Value =>
  value instanceof RecordValue ? value.fields[name] : unexpected("a record");
const variant = (value: Value): Variant =>
  value instanceof Variant ? value : unexpected("a constructed value");
const pair = (value: Value): readonly [string, Value] =>
  value instanceof Tuple ? [text(value.items[0]), value.items[1]] : unexpected("a pair");

/** A `Json` of std/json as plain JSON. JavaScript would round a big Int, so that is one that `JSON.stringify` writes exactly. */
const json = (value: Value): unknown => {
  const { tag, fields } = variant(value);
  const [inner] = fields;
  if (tag === "Null") return null;
  if (tag === "Integer") {
    return Number.isSafeInteger(Number(inner)) ? Number(inner) : JSON.rawJSON(String(inner));
  }
  if (tag === "Array") return items(inner).map(json);
  if (tag === "Object") {
    return Object.fromEntries(
      items(inner)
        .map(pair)
        .map(([name, part]) => [name, json(part)]),
    );
  }
  return inner;
};

const readPrompt = (prompt: Value): ModelRequest => ({
  instructions: text(field(prompt, "instructions")),
  messages: items(field(prompt, "messages")).map(readMessage),
  tools: items(field(prompt, "tools")).map(readTool),
});

const readTool = (tool: Value): ModelTool => ({
  name: text(field(tool, "name")),
  arguments: jsonSchema(field(tool, "arguments")),
  answer: jsonSchema(field(tool, "answer")),
});

const readMessage = (message: Value): ModelMessage => {
  const { tag, fields } = variant(message);
  if (tag === "User") return { role: "user", text: text(fields[0]) };
  if (tag === "Assistant") {
    const calls = items(field(fields[0], "calls")).map((call) => ({
      id: text(field(call, "id")),
      tool: text(field(call, "tool")),
      arguments: json(field(call, "arguments")),
    }));
    const raw = text(field(fields[0], "raw"));
    const said = { role: "assistant", text: text(field(fields[0], "text")), calls } as const;
    return raw === "" ? said : { ...said, raw: JSON.parse(raw) };
  }
  if (tag === "Told") {
    return {
      role: "system",
      told: items(field(fields[0], "told")).map(text),
      tools: items(field(fields[0], "tools")).map(readTool),
      gone: items(field(fields[0], "gone")).map(text),
    };
  }
  const answer = variant(fields[1]);
  const id = text(fields[0]);
  return answer.tag === "Gave"
    ? { role: "tool", id, answer: json(answer.fields[0]) }
    : { role: "tool", id, refused: text(answer.fields[0]) };
};

const object = (members: ReadonlyArray<readonly [string, JsonSchema]>): JsonSchema => ({
  type: "object",
  properties: Object.fromEntries(members),
  required: members.map(([name]) => name),
  additionalProperties: false,
});

/** A `Schema` of std/codec as a JSON Schema: the JSON that the codec reads and writes. */
export function jsonSchema(schema: Value): JsonSchema {
  const { tag, fields } = variant(schema);
  const [inner] = fields;
  const members = (): ReadonlyArray<readonly [string, JsonSchema]> =>
    items(inner)
      .map(pair)
      .map(([name, part]) => [name, jsonSchema(part)]);
  switch (tag) {
    case "SNull":
      return { type: "null" };
    case "SBool":
      return { type: "boolean" };
    case "SInt":
      return { type: "integer" };
    case "SFloat":
      return { type: "number" };
    case "SString":
      return { type: "string" };
    case "SStringEnum":
      return { type: "string", enum: items(inner).map(text) };
    // `None` is [] and `Some(x)` is [x].
    case "SOption":
      return { type: "array", items: jsonSchema(inner), maxItems: 1 };
    case "SList":
      return { type: "array", items: jsonSchema(inner) };
    case "STuple": {
      const parts = items(inner).map(jsonSchema);
      return { type: "array", prefixItems: parts, minItems: parts.length, maxItems: parts.length };
    }
    case "SObject":
      return object(members());
    // One property, named for the case.
    case "SUnion":
      return { anyOf: members().map((member) => object([member])) };
    // Nested deeper than the library looks.
    default:
      return {};
  }
}

// --- to Telos ---------------------------------------------------------------------------

const writeReply = (reply: ModelReply, prompt: Value): RecordValue => {
  const { text: said = "", calls = [], thinking = "", raw, usage = {} } = reply;
  if (typeof said !== "string" || typeof thinking !== "string" || !Array.isArray(calls)) {
    throw new TypeError("The model's reply needs a text or a list of calls");
  }
  const later = items(field(prompt, "messages"))
    .map(variant)
    .flatMap(({ tag, fields }) => (tag === "Told" ? items(field(fields[0], "tools")) : []));
  const schemas = new Map(
    [...items(field(prompt, "tools")), ...later].map((t) => [
      field(t, "name"),
      field(t, "arguments"),
    ]),
  );
  return new RecordValue({
    text: said,
    calls: calls.map(({ id, tool, arguments: args = {} }: ModelCall) => {
      if (typeof id !== "string" || id.trim() === "" || typeof tool !== "string") {
        throw new TypeError("A call of the model needs an id and a tool");
      }
      return new RecordValue({
        id,
        tool,
        arguments: fit(parseJson(JSON.stringify(args)), schemas.get(tool)),
      });
    }),
    thinking,
    raw: raw === undefined ? "" : JSON.stringify(raw),
    usage: new RecordValue({
      input: BigInt(usage.input ?? 0),
      output: BigInt(usage.output ?? 0),
      cache_read: BigInt(usage.cacheRead ?? 0),
      cache_write: BigInt(usage.cacheWrite ?? 0),
      dollars: usage.dollars ?? 0,
    }),
  });
};

/**
 * JavaScript writes 20.0 as 20, and a codec tells an Int from a Float. So a whole number is a
 * `Real` where `schema` has a Float. Elsewhere it has to be one that JavaScript didn't round. Deeper
 * than the schema goes, one that may be rounded is a `Real` too: a codec takes no `Real` for an Int.
 */
const fit = (value: Value, schema: Value): Value => {
  if (!(schema instanceof Variant)) return value;
  const { family, tag, fields } = variant(value);
  const [inner] = fields;
  const [parts] = schema.fields;
  const cut = schema.tag === "Truncated";
  if (tag === "Integer") {
    const safe = Number.isSafeInteger(Number(inner));
    if (schema.tag === "SFloat" || (cut && !safe)) {
      return new Variant(family, "Real", [Number(inner)]);
    }
    if (safe) return value;
    throw new RangeError(`${String(inner)} is not a safe integer`);
  }
  if (tag === "Array") {
    const whole = cut ? schema : parts;
    const part = (i: number): Value => (schema.tag === "STuple" ? items(parts)[i] : whole);
    return new Variant(family, tag, [items(inner).map((item, i) => fit(item, part(i)))]);
  }
  if (tag === "Object" && (cut || schema.tag === "SObject" || schema.tag === "SUnion")) {
    const named = new Map(cut ? [] : items(parts).map(pair));
    const members = items(inner).map(pair);
    return new Variant(family, tag, [
      members.map(([name, v]) => new Tuple([name, fit(v, cut ? schema : named.get(name))])),
    ]);
  }
  return value;
};
