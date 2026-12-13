// Runtime values. Int is a JS BigInt, Bool a JS boolean, String a JS string.
// Everything else is one of the classes below.

export const UNIT = Object.freeze({ toString: () => "()" });

export class Tuple {
  constructor(items) {
    this.items = Object.freeze(items);
    Object.freeze(this);
  }
}

// A function declared with `fn` or a closure (trailing block or `fn(...) { }`).
export class Closure {
  constructor({ name, params, body, env, workflow, eager, ret = null }) {
    this.name = name;
    this.ret = ret; // declared return type, if any
    this.params = params;
    this.body = body;
    this.env = env;
    // workflow: calling builds an EffectValue (declared `-> Effect<...>`).
    this.workflow = workflow;
    // eager: a named function whose requirement row is closed; its body cannot
    // reach the caller's installations or the host.
    this.eager = eager;
  }
}

// A native callable implemented by the runtime, e.g. a `resume` continuation.
export class Builtin {
  constructor(name, arity, call) {
    this.name = name;
    this.arity = arity;
    this.call = call; // generator function (args, ctx, loc) => value
  }
}

// Deferred work: `Effect<A, R>`. `exec(ctx)` returns a fresh generator for one
// execution, so nothing happens until `run` and each run starts over.
export class EffectValue {
  constructor(label, exec) {
    this.label = label;
    this.exec = exec;
  }
}

// An `effect` declaration used as a namespace: `Counter.Next`.
export class EffectNamespace {
  constructor(decl) {
    this.decl = decl;
    this.ops = new Map(decl.cases.map((c) => [c.name, c]));
  }
}

// A request description: `Op<F, A>`. `target` is an installation when the
// request was built through an installation reference (`counter.Next`),
// otherwise null and the default is resolved at execution.
export class OpRequest {
  constructor(effect, opCase, args, target) {
    this.effect = effect;
    this.opCase = opCase;
    this.args = Object.freeze(args);
    this.target = target;
  }
}

// An operation with parameters before application: `Random.Int`.
export class OpConstructor {
  constructor(effect, opCase, target) {
    this.effect = effect;
    this.opCase = opCase;
    this.target = target;
  }
}

// An `impl` declaration: a callable whose final argument is the computation.
export class HandlerValue {
  constructor(decl, env) {
    this.decl = decl;
    this.env = env;
  }
}

// One installation of a handler. A fresh identity per installation (spec §6.1).
export class Installation {
  constructor(handler) {
    this.handler = handler;
    this.effect = handler.decl.effect;
    this.env = null; // implementation state after initialization
    this.outerCtx = null; // environment outside the installation, used by clauses
    this.active = false;
  }
}

// The scoped reference a one-parameter body receives: `{ counter => ... }`.
export class InstallationRef {
  constructor(installation) {
    this.installation = installation;
  }
}

export function formatValue(v) {
  if (typeof v === "bigint") return v.toString();
  if (typeof v === "boolean") return v ? "true" : "false";
  if (typeof v === "string") return JSON.stringify(v);
  if (v === UNIT) return "()";
  if (v instanceof Tuple) return `(${v.items.map(formatValue).join(", ")})`;
  if (v instanceof Closure) return v.name ? `<fn ${v.name}>` : "<closure>";
  if (v instanceof Builtin) return `<${v.name}>`;
  if (v instanceof EffectValue) return `<effect ${v.label}>`;
  if (v instanceof OpRequest) return `<op ${v.effect}.${v.opCase.name}(${v.args.map(formatValue).join(", ")})>`;
  if (v instanceof OpConstructor) return `<op constructor ${v.effect}.${v.opCase.name}>`;
  if (v instanceof HandlerValue) return `<impl ${v.decl.name}>`;
  if (v instanceof InstallationRef) return `<installation ${v.installation.handler.decl.name}>`;
  if (v instanceof EffectNamespace) return `<effect ${v.decl.name}>`;
  return String(v);
}

export function valuesEqual(a, b) {
  if (a instanceof Tuple && b instanceof Tuple) {
    return a.items.length === b.items.length && a.items.every((x, i) => valuesEqual(x, b.items[i]));
  }
  return a === b;
}

export function isComputation(v) {
  return v instanceof EffectValue || v instanceof OpRequest;
}
