// How a Worker and the Durable Objects of a program's actors talk: values go as text.

import { TelosError } from "../../src/errors.ts";
import { err, errorValue, sourceName, UNIT, Variant, type Value } from "../../src/values.ts";
import {
  decodeValue,
  encodeValue,
  type HostFunctions,
  type Program,
} from "../../src/wasm/runtime.ts";

/** A message to one actor. */
export interface Envelope {
  /** The value that names the actor. */
  readonly ref: string;
  readonly op: string;
  readonly args: ReadonlyArray<string>;
}

/** What keeps work alive after a Worker has answered. */
interface Context {
  waitUntil(promise: Promise<unknown>): void;
}

/** The object of a name, as a Durable Object binding gives it. */
interface Stub {
  send(envelope: Envelope): Promise<string>;
}

interface Namespace {
  getByName(name: string): Stub;
}

export const toText = (value: unknown): string => JSON.stringify(encodeValue(value));
export const fromText = (text: string): Value => decodeValue(JSON.parse(text));

/** What the program calls the actor that a binding calls `name`: an imported one is `Room@rooms`. */
export const actorNamed = (program: Program, name: string): string => {
  const found = Object.keys(program.actors).filter((actor) => sourceName(actor) === name);
  const [only] = found;
  if (only !== undefined && found.length === 1) return only;
  throw new TelosError(
    "host",
    found.length === 0
      ? `The program sends nothing to an actor named ${name}`
      : `The program has several actors named ${name}: ${found.join(", ")}`,
  );
};

const isNamespace = (value: unknown): value is Namespace =>
  typeof value === "object" &&
  value !== null &&
  "getByName" in value &&
  typeof value.getByName === "function";

/**
 * Messages to the program's actors, each to the object of its name. Whoever only sends one doesn't wait, and a message
 * that fails then is in the log.
 */
export const actorEffects = (program: Program, env: unknown, context: Context): HostFunctions => {
  const bindings = new Map(Object.entries(typeof env === "object" && env !== null ? env : {}));
  const effects: Record<string, Record<string, unknown>> = {};
  for (const [linked, { keyed, asks, says }] of Object.entries(program.actors)) {
    const name = sourceName(linked);
    const binding = bindings.get(name);
    if (!isNamespace(binding)) continue;
    // Messages from one sender to one actor arrive in the order that they were sent, which holds for one stub.
    const stubs = new Map<string, Stub>();
    const send = (op: string, given: ReadonlyArray<unknown>): unknown => {
      const ref = keyed ? given[0] : new Variant(`${linked}#ref`, `${linked}#only`, []);
      const key = ref instanceof Variant ? JSON.stringify(ref.fields.map(encodeValue)) : "";
      const stub = stubs.get(key) ?? binding.getByName(key);
      stubs.set(key, stub);
      const args = (keyed ? given.slice(1) : given).map(toText);
      const sent = stub.send({ ref: toText(ref), op, args });
      if (!asks.includes(op)) {
        context.waitUntil(sent.catch((error) => console.error(`${name}.${op} was lost`, error)));
        return UNIT;
      }
      // Whether the message says `Abandoned` decides whether its sender goes on without an answer.
      return says.includes(op)
        ? sent.then(
            (text) => told(fromText(text)),
            (error) => {
              console.error(`${name}.${op} was abandoned`, error);
              return abandoned();
            },
          )
        : sent.then((text) => answered(fromText(text), `${name}.${op}`));
    };
    effects[linked] = new Proxy(
      {},
      {
        has: (_, op) => typeof op === "string",
        get: (_, op) =>
          typeof op === "string" ? (...given: Array<unknown>) => send(op, given) : undefined,
      },
    );
  }
  return effects;
};

const abandoned = (): Variant => err(errorValue("Abandoned"));

// The actor's own answer comes as `Ok(answer)`, or as `Err(Abandoned)`.

/** The answer of a message that says `Abandoned`. An answer that can fail in ways of its own has them beside it. */
const told = (value: Value): Value => {
  const inner = value instanceof Variant && value.tag === "Ok" ? value.fields[0] : undefined;
  return inner instanceof Variant && inner.family === "Result" ? inner : value;
};

const answered = (value: Value, message: string): Value => {
  if (value instanceof Variant && value.tag === "Ok") return value.fields[0] ?? UNIT;
  throw new TelosError("host", `${message} has no answer: the actor dropped it`);
};
