// Machines (spec §6.5): load-time checks, pattern matching and the
// transition rule. The evaluator (interpreter.ts) owns the state cell and
// runs clauses; this module decides which clause applies and what its value
// means.

import type * as Ast from "./ast.ts";
import { runtimeError, type Loc } from "./errors.ts";
import {
  Constructor,
  ERROR_FAMILY,
  Env,
  RESULT_FAMILY,
  Tuple,
  UNIT,
  Variant,
  err,
  formatValue,
  isResult,
  ok,
  valuesEqual,
  type Value,
} from "./values.ts";

/** Constructor names visible to patterns, with their family and field count. */
export type Constructors = ReadonlyMap<string, { readonly family: string; readonly arity: number }>;

/** `Ok` and `Err`, plus every `error` declaration of the program. */
/**
 * The declarations that name globals: the source declarations, with an
 * inline machine effect (`machine toggle() { effect = ... }` declares
 * `Toggle`) placed just before its machine. Duplicate names are checked on
 * this list, so an inline effect cannot redeclare an existing name.
 */
export function declarationsInScope(program: Ast.Program): Array<Ast.Decl> {
  return program.decls.flatMap((d) =>
    d.kind === "MachineDecl" && d.inlineEffect ? [d.inlineEffect, d] : [d],
  );
}

export function baseConstructors(
  program: Ast.Program,
): Map<string, { family: string; arity: number }> {
  const out = new Map([
    ["Ok", { family: RESULT_FAMILY, arity: 1 }],
    ["Err", { family: RESULT_FAMILY, arity: 1 }],
  ]);
  for (const decl of program.decls)
    if (decl.kind === "ErrorDecl")
      out.set(decl.name, { family: ERROR_FAMILY, arity: decl.fields.length });
  return out;
}

export const stateFamily = (decl: Ast.MachineDecl): string => `machine ${decl.name}`;

/** The constructors a machine's `initial` and clauses can use. */
export function machineConstructors(decl: Ast.MachineDecl, base: Constructors): Constructors {
  const out = new Map(base);
  for (const c of decl.stateCases ?? [])
    out.set(c.name, { family: stateFamily(decl), arity: c.fields.length });
  return out;
}

/** Bind the state constructors as values: `Locked` is a value, `Authenticated` a constructor. */
export function bindStateConstructors(decl: Ast.MachineDecl, env: Env): Env {
  let out = env;
  for (const c of decl.stateCases ?? []) {
    const family = stateFamily(decl);
    out = out.define(
      c.name,
      c.fields.length
        ? new Constructor(family, c.name, c.fields.length)
        : new Variant(family, c.name),
    );
  }
  return out;
}

// --- patterns --------------------------------------------------------------------

/** Match `value` against `pattern`, extending `env` with its binders, or return null. */
export function matchPattern(
  pattern: Ast.Pattern,
  value: Value,
  env: Env,
  ctors: Constructors,
): Env | null {
  switch (pattern.kind) {
    case "PWild":
      return env;
    case "PBind":
      return env.define(pattern.name, value);
    case "PLit":
      return valuesEqual(pattern.value, value) ? env : null;
    case "PTuple": {
      if (pattern.items.length === 0) return value === UNIT ? env : null;
      if (!(value instanceof Tuple) || value.items.length !== pattern.items.length) return null;
      let out: Env | null = env;
      for (let i = 0; i < pattern.items.length && out; i++) {
        const item = pattern.items[i];
        if (item) out = matchPattern(item, value.items[i], out, ctors);
      }
      return out;
    }
    case "PCtor": {
      const ctor = ctors.get(pattern.name);
      if (
        !ctor ||
        !(value instanceof Variant) ||
        value.family !== ctor.family ||
        value.tag !== pattern.name ||
        value.fields.length !== pattern.args.length
      )
        return null;
      let out: Env | null = env;
      for (let i = 0; i < pattern.args.length && out; i++) {
        const arg = pattern.args[i];
        if (arg) out = matchPattern(arg, value.fields[i], out, ctors);
      }
      return out;
    }
  }
}

function binders(pattern: Ast.Pattern, out: Array<string> = []): Array<string> {
  if (pattern.kind === "PBind") out.push(pattern.name);
  else if (pattern.kind === "PTuple") for (const p of pattern.items) binders(p, out);
  else if (pattern.kind === "PCtor") for (const p of pattern.args) binders(p, out);
  return out;
}

/** Check that every constructor a pattern names exists and gets its fields. */
export function checkPattern(pattern: Ast.Pattern, ctors: Constructors, loc: Loc): void {
  if (pattern.kind === "PTuple") for (const p of pattern.items) checkPattern(p, ctors, loc);
  if (pattern.kind !== "PCtor") return;
  const ctor = ctors.get(pattern.name);
  if (!ctor) throw runtimeError(`Unknown constructor ${pattern.name} in a pattern`, pattern.loc);
  if (ctor.arity !== pattern.args.length) {
    throw runtimeError(
      `${pattern.name} has ${ctor.arity} field(s) but the pattern gives ${pattern.args.length}`,
      pattern.loc,
    );
  }
  for (const p of pattern.args) checkPattern(p, ctors, loc);
}

const irrefutable = (p: Ast.Pattern): boolean =>
  p.kind === "PWild" ||
  p.kind === "PBind" ||
  (p.kind === "PTuple" && p.items.length > 0 && p.items.every(irrefutable));

// --- load-time checks ------------------------------------------------------------

/**
 * The checks the prototype can make without a type checker: clauses name
 * real operations and constructors, alternatives bind the same names, every
 * (state, operation) pair has a clause, and no clause is shadowed by earlier
 * catch-all clauses. Coverage is checked per state constructor; clauses that
 * refine arguments or fields with literals are left to dispatch.
 */
export function checkMachine(
  decl: Ast.MachineDecl,
  effect: Ast.EffectDecl,
  ctors: Constructors,
): void {
  const where = `machine ${decl.name}`;
  const states = decl.stateCases?.map((c) => c.name) ?? null;
  for (const clause of decl.clauses) {
    const opCase = effect.cases.find((c) => c.name === clause.op);
    if (!opCase) throw runtimeError(`${effect.name} has no operation ${clause.op}`, clause.loc);
    if (clause.patterns.length !== opCase.params.length) {
      throw runtimeError(
        `Clause ${clause.op} has ${clause.patterns.length} patterns but ${effect.name}.${clause.op} takes ${opCase.params.length} arguments`,
        clause.loc,
      );
    }
    for (const p of [...clause.states, ...clause.patterns]) checkPattern(p, ctors, clause.loc);
    if (states) {
      for (const p of clause.states)
        if (p.kind !== "PCtor" && p.kind !== "PWild" && p.kind !== "PBind")
          throw runtimeError(`${where}: a state pattern names a state or is _`, clause.loc);
        else if (p.kind === "PCtor" && !states.includes(p.name))
          throw runtimeError(`${p.name} is not a state of ${where}`, clause.loc);
    }
    const [first, ...rest] = clause.states.map((p) => binders(p).sort().join(","));
    if (rest.some((names) => names !== first)) {
      throw runtimeError(
        `${where}: the alternatives of a state pattern must bind the same names`,
        clause.loc,
      );
    }
  }
  for (const opCase of effect.cases) {
    const clauses = decl.clauses.filter((c) => c.op === opCase.name);
    if (!clauses.length) {
      throw runtimeError(`${where} has no clause for ${effect.name}.${opCase.name}`, decl.loc);
    }
    const all = states ?? ["*"];
    // States fully handled by earlier clauses that accept any arguments.
    const covered = new Set<string>();
    for (const clause of clauses) {
      const alternatives = clause.states.map((p) =>
        p.kind === "PCtor" ? [p.name] : irrefutable(p) ? all : [],
      );
      if (alternatives.every((names) => names.length > 0 && names.every((n) => covered.has(n)))) {
        throw runtimeError(
          `${where}: this ${opCase.name} clause is unreachable; earlier clauses match first`,
          clause.loc,
        );
      }
      if (!clause.patterns.every(irrefutable)) continue;
      clause.states.forEach((p, i) => {
        const fieldsFree = p.kind !== "PCtor" || p.args.every(irrefutable);
        if (fieldsFree) for (const n of alternatives[i] ?? []) covered.add(n);
      });
    }
    if (!states) continue;
    const mentioned = new Set(
      clauses.flatMap((c) => c.states.flatMap((p) => (p.kind === "PCtor" ? [p.name] : states))),
    );
    const missing = states.filter((s) => !mentioned.has(s));
    if (missing.length) {
      throw runtimeError(
        `${where} does not handle ${effect.name}.${opCase.name} in state ${missing.join(", ")}`,
        decl.loc,
      );
    }
  }
}

// --- dispatch and transitions ----------------------------------------------------

/** First clause, in source order, whose state and argument patterns both match. */
export function selectTransition(
  decl: Ast.MachineDecl,
  ctors: Constructors,
  env: Env,
  state: Value,
  op: string,
  args: ReadonlyArray<Value>,
): { readonly clause: Ast.MachineClause; readonly env: Env } | null {
  for (const clause of decl.clauses) {
    if (clause.op !== op) continue;
    for (const alternative of clause.states) {
      let local = matchPattern(alternative, state, env, ctors);
      for (let i = 0; i < clause.patterns.length && local; i++) {
        const p = clause.patterns[i];
        if (p) local = matchPattern(p, args[i], local, ctors);
      }
      if (local) return { clause, env: local };
    }
  }
  return null;
}

/** Whether an operation's declared answer has an error layer, and its success payload. */
export function answerShape(opCase: Ast.OpCase): {
  readonly fallible: boolean;
  readonly payload: Ast.TypeNode;
} {
  const a = opCase.answer;
  if (a.kind === "TypeName" && a.name === "Result" && a.args[0])
    return { fallible: true, payload: a.args[0] };
  return { fallible: false, payload: a };
}

const isUnitType = (t: Ast.TypeNode): boolean =>
  (t.kind === "TypeName" && t.name === "Unit") || (t.kind === "TypeTuple" && !t.items.length);

const isWrapperType = (t: Ast.TypeNode): boolean =>
  t.kind === "TypeName" && (t.name === "Result" || t.name === "Option");

/**
 * Split a clause value into the next state and the operation's answer. The
 * rule keys on the declared payload: `Unit` means the value is the next
 * state; anything else means `(next state, reply)`.
 */
export function transition(
  decl: Ast.MachineDecl,
  opCase: Ast.OpCase,
  value: Value,
  loc: Loc | null,
): { readonly next: Value; readonly answer: Value } {
  const { fallible, payload } = answerShape(opCase);
  const what = `${decl.name}: the ${opCase.name} clause`;
  const isState = (v: Value): boolean =>
    decl.stateCases === null || (v instanceof Variant && v.family === stateFamily(decl));
  let next: Value;
  let reply: Value;
  if (isUnitType(payload)) {
    if (!isState(value)) {
      throw runtimeError(
        value instanceof Tuple
          ? `${what} must return the next state, not a pair; ${opCase.name} has no reply`
          : `${what} must return the next state, got ${formatValue(value)}`,
        loc,
      );
    }
    next = value;
    reply = UNIT;
  } else {
    const [first, second] = value instanceof Tuple ? value.items : [];
    if (!(value instanceof Tuple) || value.items.length !== 2 || !isState(first)) {
      throw runtimeError(`${what} must return (next state, reply), got ${formatValue(value)}`, loc);
    }
    if (isResult(second) && !isWrapperType(payload)) {
      throw runtimeError(
        `${what} must write the reply itself, not ${formatValue(second)}; the answer is wrapped for it`,
        loc,
      );
    }
    next = first;
    reply = second;
  }
  return { next, answer: fallible ? ok(reply) : reply };
}

/** The answer for a clause that failed with `error`, or a runtime error without an error layer. */
export function failedAnswer(
  decl: Ast.MachineDecl,
  opCase: Ast.OpCase,
  error: Value,
  loc: Loc | null,
): Value {
  if (answerShape(opCase).fallible) return err(error);
  throw runtimeError(
    `${decl.name}: the ${opCase.name} clause failed with ${formatValue(error)}, but ${opCase.name} declares no error`,
    loc,
  );
}
