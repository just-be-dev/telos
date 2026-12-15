// Runtime values. Int is a JS BigInt, Bool a JS boolean, String a JS string.
// Everything else is one of the classes below.

import type * as Ast from "./ast.ts";
import type { Loc } from "./errors.ts";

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

/** A constructor with fields, applied like a function: `Authenticated(account)`. */
export class Constructor {
  readonly family: string;
  readonly tag: string;
  readonly arity: number;
  constructor(family: string, tag: string, arity: number) {
    this.family = family;
    this.tag = tag;
    this.arity = arity;
  }
}

/**
 * A JS value the host passed for a declared type this prototype does not check
 * (anything other than Int, Bool, String, Unit or tuples of them). It is kept
 * as is, so the union below covers every JS value.
 */
export type ForeignValue = number | symbol | null | undefined | object;

export type Value =
  | bigint
  | boolean
  | string
  | Unit
  | Tuple
  | Variant
  | Constructor
  | Closure
  | Builtin
  | Configuration
  | EffectNamespace
  | OpRequest
  | OpConstructor
  | HandlerValue
  | InstallationRef
  | ForeignValue;

/** Admit an arbitrary JS value at the host boundary (see ForeignValue). */
export function fromHost(value: unknown): Value {
  switch (typeof value) {
    case "bigint":
    case "boolean":
    case "string":
    case "number":
    case "symbol":
    case "undefined":
      return value;
    case "object":
    case "function":
      return value;
  }
}

// --- environments and handler contexts ------------------------------------------

export interface Cell {
  value: Value;
  readonly mutable: boolean;
}

export class Env {
  readonly parent: Env | null;
  readonly vars = new Map<string, Cell>();
  constructor(parent: Env | null = null) {
    this.parent = parent;
  }
  define(name: string, value: Value, mutable = false): Env {
    const child = new Env(this);
    child.vars.set(name, { value, mutable });
    return child;
  }
  lookup(name: string): Cell | null {
    const own = this.vars.get(name);
    if (own) return own;
    for (let e = this.parent; e !== null; e = e.parent) {
      const cell = e.vars.get(name);
      if (cell) return cell;
    }
    return null;
  }
}

/**
 * The chain of installations active at an execution site, ending in a root.
 */
export type Ctx =
  | { readonly root: "host" }
  | {
      readonly root: null;
      readonly effect: string;
      readonly inst: Installation;
      readonly parent: Ctx;
    };

export const HOST_CTX: Ctx = Object.freeze({ root: "host" });

export const HOST: unique symbol = Symbol("host");

/** A Telos operation travelling up the generator stack toward its handler. */
export interface Request {
  readonly req: OpRequest;
  readonly target: Installation | typeof HOST;
  readonly loc: Loc | null;
}

/**
 * One step of Telos evaluation. A generator yields requests outward and is
 * resumed with the operation's answer; its return value is the result.
 */
export type Eval<A = Value> = Generator<Request, A, Value>;

// --- callables and computations -------------------------------------------------

export class Closure {
  readonly name: string | null;
  readonly params: ReadonlyArray<Ast.Param>;
  readonly body: Ast.Block;
  readonly env: Env;
  readonly requirements: ReadonlyArray<string>;
  constructor(
    name: string | null,
    params: ReadonlyArray<Ast.Param>,
    body: Ast.Block,
    env: Env,
    requirements: ReadonlyArray<string> = [],
  ) {
    this.name = name;
    this.params = params;
    this.body = body;
    this.env = env;
    this.requirements = requirements;
  }
}

// A native callable implemented by the runtime, e.g. a `resume` continuation.
export class Builtin {
  readonly name: string;
  readonly arity: number;
  readonly call: (args: ReadonlyArray<Value>, ctx: Ctx, loc: Loc | null) => Eval;
  constructor(name: string, arity: number, call: Builtin["call"]) {
    this.name = name;
    this.arity = arity;
    this.call = call;
  }
}

// Inert until installed. Reusing this value does not share state.
export class Configuration {
  readonly handler: HandlerValue;
  readonly args: ReadonlyArray<Value>;
  constructor(handler: HandlerValue, args: ReadonlyArray<Value>) {
    this.handler = handler;
    this.args = args;
  }
}

// An `effect` declaration used as a namespace: `Counter.Next`.
export class EffectNamespace {
  readonly decl: Ast.EffectDecl;
  readonly ops: ReadonlyMap<string, Ast.OpCase>;
  constructor(decl: Ast.EffectDecl) {
    this.decl = decl;
    this.ops = new Map(decl.cases.map((c) => [c.name, c]));
  }
}

// A request description: `Op<F, A>`. `target` is an installation when the
// request was built through an installation reference (`counter.Next`),
// otherwise null and the default is resolved at execution.
export class OpRequest {
  readonly effect: string;
  readonly opCase: Ast.OpCase;
  readonly args: ReadonlyArray<Value>;
  readonly target: Installation | null;
  constructor(
    effect: string,
    opCase: Ast.OpCase,
    args: ReadonlyArray<Value>,
    target: Installation | null,
  ) {
    this.effect = effect;
    this.opCase = opCase;
    this.args = Object.freeze(args);
    this.target = target;
  }
}

// An operation with parameters before application: `Random.Int`.
export class OpConstructor {
  readonly effect: string;
  readonly opCase: Ast.OpCase;
  readonly target: Installation | null;
  constructor(effect: string, opCase: Ast.OpCase, target: Installation | null) {
    this.effect = effect;
    this.opCase = opCase;
    this.target = target;
  }
}

// An impl or machine declaration, callable to bind its configuration arguments.
export class HandlerValue {
  readonly decl: Ast.ImplDecl | Ast.MachineDecl;
  readonly effectDecl: Ast.EffectDecl;
  readonly env: Env;
  /** Constructor names its patterns may use (`Ok`, `Err`, errors, a machine's states). */
  readonly ctors: ReadonlyMap<string, { readonly family: string; readonly arity: number }>;
  constructor(
    decl: Ast.ImplDecl | Ast.MachineDecl,
    effectDecl: Ast.EffectDecl,
    env: Env,
    ctors: HandlerValue["ctors"] = new Map(),
  ) {
    this.decl = decl;
    this.effectDecl = effectDecl;
    this.env = env;
    this.ctors = ctors;
  }
}

// One installation of a handler. A fresh identity per installation (spec §6.1).
export class Installation {
  readonly handler: HandlerValue;
  readonly effect: string;
  /** Implementation state after initialization. */
  readonly env: Env;
  /** Environment outside the installation, used by clauses. */
  readonly outerCtx: Ctx;
  active = false;
  /** A machine instance's private state cell (spec §6.5); null for an impl. */
  machine: { state: Value; busy: boolean } | null = null;
  constructor(handler: HandlerValue, env: Env, outerCtx: Ctx) {
    this.handler = handler;
    this.effect = handler.decl.effect;
    this.env = env;
    this.outerCtx = outerCtx;
  }
}

// The scoped reference a one-parameter body receives: `{ counter => ... }`.
export class InstallationRef {
  readonly installation: Installation;
  constructor(installation: Installation) {
    this.installation = installation;
  }
}

export function formatValue(v: Value): string {
  if (typeof v === "bigint") return v.toString();
  if (typeof v === "boolean") return v ? "true" : "false";
  if (typeof v === "string") return JSON.stringify(v);
  if (v === UNIT) return "()";
  if (v instanceof Tuple) return `(${v.items.map(formatValue).join(", ")})`;
  if (v instanceof Variant) {
    return v.fields.length ? `${v.tag}(${v.fields.map(formatValue).join(", ")})` : v.tag;
  }
  if (v instanceof Constructor) return `<constructor ${v.tag}>`;
  if (v instanceof Closure) return v.name !== null ? `<fn ${v.name}>` : "<closure>";
  if (v instanceof Builtin) return `<${v.name}>`;
  if (v instanceof Configuration) return `<impl ${v.handler.decl.name}(...)>`;
  if (v instanceof OpRequest) {
    return `<op ${v.effect}.${v.opCase.name}(${v.args.map(formatValue).join(", ")})>`;
  }
  if (v instanceof OpConstructor) return `<op constructor ${v.effect}.${v.opCase.name}>`;
  if (v instanceof HandlerValue) return `<impl ${v.decl.name}>`;
  if (v instanceof InstallationRef) return `<installation ${v.installation.handler.decl.name}>`;
  if (v instanceof EffectNamespace) return `<effect ${v.decl.name}>`;
  return String(v);
}

export function valuesEqual(a: Value, b: Value): boolean {
  if (a instanceof Tuple && b instanceof Tuple) {
    return a.items.length === b.items.length && a.items.every((x, i) => valuesEqual(x, b.items[i]));
  }
  if (a instanceof Variant && b instanceof Variant) {
    return (
      a.family === b.family &&
      a.tag === b.tag &&
      a.fields.length === b.fields.length &&
      a.fields.every((x, i) => valuesEqual(x, b.fields[i]))
    );
  }
  return a === b;
}
