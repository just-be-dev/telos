// Machines (spec §6.5): load-time checks, pattern matching and the
// transition rule. The evaluator (interpreter.ts) owns the state cell and
// runs clauses; this module decides which clause applies and what its value
// means.

import type * as Ast from "./ast.ts";
import { runtimeError, type Loc } from "./errors.ts";
import {
  analyzeCoverage,
  checkBinders,
  checkPattern,
  formatPattern,
  matchAll,
  matchPattern,
  topAlternatives,
  type Constructors,
} from "./patterns.ts";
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
  type Value,
} from "./values.ts";

export type { Constructors };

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

/** `Ok` and `Err`, plus every `error` declaration of the program. */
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

// --- load-time checks ------------------------------------------------------------

/** How diagnostics name a clause: grouped clauses name their group's head. */
const describeClause = (clause: Ast.MachineClause): string =>
  clause.grouped
    ? `${clause.op} clause in the group ${formatPattern(clause.state)} {…}`
    : `${clause.op} clause`;

/**
 * The checks the prototype can make without a type checker: clauses name
 * real operations and constructors, each clause binds a name at most once
 * and its alternatives bind the same names, and per operation the rows
 * (state, arguments...) pass the usefulness and exhaustiveness checks of
 * §2.3.4 (see patterns.ts). Clause groups were expanded by the parser, so
 * these checks see exactly the paired clauses they stand for. As before,
 * `Int` and `String` literal refinements of arguments and states are left
 * to dispatch.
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
    for (const p of [clause.state, ...clause.patterns]) checkPattern(p, ctors);
    if (states) {
      for (const p of topAlternatives(clause.state))
        if (p.kind !== "PCtor" && p.kind !== "PWild" && p.kind !== "PBind")
          throw runtimeError(`${where}: a state pattern names a state or is _`, clause.loc);
        else if (p.kind === "PCtor" && !states.includes(p.name))
          throw runtimeError(`${p.name} is not a state of ${where}`, clause.loc);
    }
    checkBinders([clause.state, ...clause.patterns], clause.loc);
  }
  for (const opCase of effect.cases) {
    const clauses = decl.clauses.filter((c) => c.op === opCase.name);
    if (!clauses.length) {
      throw runtimeError(`${where} has no clause for ${effect.name}.${opCase.name}`, decl.loc);
    }
    const { unreachable, missing } = analyzeCoverage(
      clauses.map((c) => [c.state, ...c.patterns]),
      ctors,
      { literalsAssumedComplete: true, loc: clauses[0]?.loc ?? decl.loc },
    );
    const [first] = unreachable;
    const shadowed = first === undefined ? undefined : clauses[first];
    if (shadowed) {
      throw runtimeError(
        `${where}: this ${describeClause(shadowed)} is unreachable; earlier clauses match first`,
        shadowed.loc,
      );
    }
    if (missing) {
      const [state = "_", ...args] = missing;
      const request = args.length
        ? `${effect.name}.${opCase.name}(${args.join(", ")})`
        : `${effect.name}.${opCase.name}`;
      throw runtimeError(`${where} does not handle ${request} in state ${state}`, decl.loc);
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
    // The state cell is tested before the argument patterns.
    const withState = matchPattern(clause.state, state, env, ctors);
    const local = withState && matchAll(clause.patterns, args, withState, ctors);
    if (local) return { clause, env: local };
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
