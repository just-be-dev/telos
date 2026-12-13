// Runtime values. Int is a JS BigInt, Bool a JS boolean, String a JS string.
// Everything else is one of the classes below.
//
// These are Telos values. A Telos `EffectValue` (deferred Telos work) is not an
// Effect from the `effect` package; see src/effect.ts for the host-side Effect API.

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
  | Closure
  | Builtin
  | EffectValue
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
 * An eager function runs under the "closed" root: its declared row is empty,
 * so it cannot use the caller's installations or the host.
 */
export type Ctx =
  | { readonly root: "closed" | "host" }
  | {
      readonly root: null;
      readonly effect: string;
      readonly inst: Installation;
      readonly parent: Ctx;
    };

export const CLOSED_CTX: Ctx = Object.freeze({ root: "closed" });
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

// A function declared with `fn` or a closure (trailing block or `fn(...) { }`).
export class Closure {
  readonly name: string | null;
  readonly params: ReadonlyArray<Ast.Param>;
  readonly body: Ast.Block;
  readonly env: Env;
  /** Calling builds an EffectValue (declared `-> Effect<...>`). */
  readonly workflow: boolean;
  /**
   * A named function whose requirement row is closed; its body cannot reach
   * the caller's installations or the host.
   */
  readonly eager: boolean;
  /** Declared return type, if any. */
  readonly ret: Ast.TypeNode | null;

  constructor(options: {
    readonly name: string | null;
    readonly params: ReadonlyArray<Ast.Param>;
    readonly body: Ast.Block;
    readonly env: Env;
    readonly workflow: boolean;
    readonly eager: boolean;
    readonly ret?: Ast.TypeNode | null;
  }) {
    this.name = options.name;
    this.ret = options.ret ?? null;
    this.params = options.params;
    this.body = options.body;
    this.env = options.env;
    this.workflow = options.workflow;
    this.eager = options.eager;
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

// Deferred work: `Effect<A, R>`. `exec(ctx)` returns a fresh generator for one
// execution, so nothing happens until `run` and each run starts over.
export class EffectValue {
  readonly label: string;
  readonly exec: (ctx: Ctx) => Eval;
  constructor(label: string, exec: (ctx: Ctx) => Eval) {
    this.label = label;
    this.exec = exec;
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

// An `impl` declaration: a callable whose final argument is the computation.
export class HandlerValue {
  readonly decl: Ast.ImplDecl;
  readonly effectDecl: Ast.EffectDecl;
  readonly env: Env;
  constructor(decl: Ast.ImplDecl, effectDecl: Ast.EffectDecl, env: Env) {
    this.decl = decl;
    this.effectDecl = effectDecl;
    this.env = env;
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
  if (v instanceof Closure) return v.name !== null ? `<fn ${v.name}>` : "<closure>";
  if (v instanceof Builtin) return `<${v.name}>`;
  if (v instanceof EffectValue) return `<effect ${v.label}>`;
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
  return a === b;
}

export function isComputation(v: Value): v is EffectValue | OpRequest {
  return v instanceof EffectValue || v instanceof OpRequest;
}
