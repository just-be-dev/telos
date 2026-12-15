// Tree-walking evaluator.
//
// Every evaluation function is a generator. Executing an operation yields a
// request `{ req, target }` up the JS generator stack:
//   - a handler installation drives its body's generator and answers requests
//     addressed to it (deep handler, spec §6.1);
//   - requests for other targets are forwarded outward with `yield`;
//   - a request that leaves the outermost generator goes to the host, which
//     receives a one-shot token for the suspended execution (spec §10).
// A suspended JS generator is the one-shot continuation: it can be resumed
// once, which matches the affine continuations of spec §7.
//
// Handler lookup is dynamic: `ctx` is the chain of installations active at
// the execution site. Lexical variables live in `Env`.
//
// This module is deliberately synchronous and free of the `effect` package:
// Telos effects and handlers are interpreted here with generators, so that
// `call()` and `start()` stay synchronous. The Effect API wraps this core at
// the host boundary (src/effect.ts).

import { inferRequirements } from "./requirements.ts";
import type * as Ast from "./ast.ts";
import { runtimeError, type Loc } from "./errors.ts";
import {
  Builtin,
  Configuration,
  Closure,
  EffectNamespace,
  Env,
  HOST,
  HandlerValue,
  Installation,
  InstallationRef,
  OpConstructor,
  OpRequest,
  Tuple,
  UNIT,
  formatValue,
  valuesEqual,
  type Ctx,
  type Eval,
  type Request,
  type Value,
} from "./values.ts";

function pushInstallation(ctx: Ctx, inst: Installation): Ctx {
  return { root: null, effect: inst.effect, inst, parent: ctx };
}

function resolveDefault(ctx: Ctx, effect: string): Installation | "host" {
  let c = ctx;
  while (c.root === null) {
    if (c.effect === effect) return c.inst;
    c = c.parent;
  }
  return c.root;
}

// --- program loading -------------------------------------------------------

export interface Globals {
  readonly env: Env;
  readonly effects: ReadonlyMap<string, Ast.EffectDecl>;
}

export function buildGlobals(program: Ast.Program): Globals {
  const names = new Set<string>();
  const effects = new Map<string, Ast.EffectDecl>();
  for (const decl of program.decls) {
    if (names.has(decl.name)) throw runtimeError(`Duplicate declaration ${decl.name}`, decl.loc);
    names.add(decl.name);
    if (decl.kind === "EffectDecl") effects.set(decl.name, decl);
  }
  // Declarations are mutually visible: build one frame and fill it.
  const rows = inferRequirements(program, effects);
  const globals = new Env();
  for (const decl of program.decls) {
    let value: Value;
    switch (decl.kind) {
      case "EffectDecl":
        value = new EffectNamespace(decl);
        break;
      case "ImplDecl": {
        const effect = effects.get(decl.effect);
        if (!effect) {
          throw runtimeError(`impl ${decl.name} is for unknown effect ${decl.effect}`, decl.loc);
        }
        for (const clause of decl.clauses) {
          const opCase = effect.cases.find((c) => c.name === clause.op);
          if (!opCase)
            throw runtimeError(`${decl.effect} has no operation ${clause.op}`, clause.loc);
          if (clause.patterns.length !== opCase.params.length) {
            throw runtimeError(
              `Clause ${clause.op} has ${clause.patterns.length} patterns but ${decl.effect}.${clause.op} takes ${opCase.params.length} arguments`,
              clause.loc,
            );
          }
        }
        value = new HandlerValue(decl, effect, globals);
        break;
      }
      case "FnDecl":
        value = new Closure(decl.name, decl.params, decl.body, globals, rows.get(decl.name));
        break;
    }
    globals.vars.set(decl.name, { value, mutable: false });
  }
  return { env: globals, effects };
}

// --- evaluation ------------------------------------------------------------

export function* evalBlock(
  block: { readonly stmts: ReadonlyArray<Ast.Stmt> },
  env: Env,
  ctx: Ctx,
): Eval {
  let result: Value = UNIT;
  for (const stmt of block.stmts) {
    switch (stmt.kind) {
      case "Let": {
        const value = yield* evalExpr(stmt.init, env, ctx);
        if (stmt.name !== "_") env = env.define(stmt.name, value, stmt.mutable);
        result = UNIT;
        break;
      }
      case "Assign": {
        const cell = env.lookup(stmt.name);
        if (!cell) throw runtimeError(`Unknown variable ${stmt.name}`, stmt.loc);
        if (!cell.mutable) {
          throw runtimeError(`Cannot assign to immutable binding ${stmt.name}`, stmt.loc);
        }
        cell.value = yield* evalExpr(stmt.value, env, ctx);
        result = UNIT;
        break;
      }
      case "ExprStmt": {
        result = yield* evalExpr(stmt.expr, env, ctx);
        break;
      }
    }
  }
  return result;
}

export function* evalExpr(node: Ast.Expr, env: Env, ctx: Ctx): Eval {
  switch (node.kind) {
    case "Int":
    case "Str":
    case "Bool":
      return node.value;
    case "Unit":
      return UNIT;
    case "Tuple": {
      const items: Array<Value> = [];
      for (const item of node.items) items.push(yield* evalExpr(item, env, ctx));
      return new Tuple(items);
    }
    case "Var": {
      const cell = env.lookup(node.name);
      if (!cell) throw runtimeError(`Unknown name ${node.name}`, node.loc);
      return cell.value;
    }
    case "Block":
      return yield* evalBlock(node, new Env(env), ctx);
    case "Lambda":
      return new Closure(null, node.params, node.body, env);
    case "If": {
      const cond = yield* evalExpr(node.cond, env, ctx);
      if (typeof cond !== "boolean") {
        throw runtimeError(`if condition must be a Bool, got ${formatValue(cond)}`, node.loc);
      }
      if (cond) return yield* evalExpr(node.then, env, ctx);
      if (node.otherwise) return yield* evalExpr(node.otherwise, env, ctx);
      return UNIT;
    }
    case "Negate": {
      const v = yield* evalExpr(node.operand, env, ctx);
      if (typeof v !== "bigint") throw runtimeError(`Cannot negate ${formatValue(v)}`, node.loc);
      return -v;
    }
    case "Binary":
      return yield* evalBinary(node, env, ctx);
    case "Member":
      return yield* evalMember(node, env, ctx);
    case "Call": {
      const callee = yield* evalExpr(node.callee, env, ctx);
      const args: Array<Value> = [];
      const holes: Array<number> = [];
      for (const arg of node.args) {
        if (arg === null) {
          holes.push(args.length);
          args.push(undefined);
        } else args.push(yield* evalExpr(arg, env, ctx));
      }
      if (!holes.length) return yield* apply(callee, args, ctx, node.loc);
      const arity =
        callee instanceof Closure
          ? callee.params.length
          : callee instanceof OpConstructor
            ? callee.opCase.params.length
            : callee instanceof HandlerValue
              ? callee.decl.params.length
              : callee instanceof Builtin
                ? callee.arity
                : null;
      if (arity === null || arity !== args.length)
        throw runtimeError("Invalid partial application: account for every parameter", node.loc);
      return new Builtin("partial", holes.length, function* (rest, site, loc) {
        const filled = args.slice();
        holes.forEach((index, i) => {
          filled[index] = rest[i];
        });
        return yield* apply(callee, filled, site, loc);
      });
    }
    case "With":
      return yield* install(node, env, ctx);
  }
}

const isComparable = (v: Value): boolean =>
  typeof v === "bigint" ||
  typeof v === "boolean" ||
  typeof v === "string" ||
  v === UNIT ||
  v instanceof Tuple;

function* evalBinary(node: Extract<Ast.Expr, { kind: "Binary" }>, env: Env, ctx: Ctx): Eval {
  const { op } = node;
  const left = yield* evalExpr(node.left, env, ctx);
  if (op === "&&" || op === "||") {
    if (typeof left !== "boolean") throw runtimeError(`${op} expects Bool operands`, node.loc);
    if (op === "&&" && !left) return false;
    if (op === "||" && left) return true;
    const right = yield* evalExpr(node.right, env, ctx);
    if (typeof right !== "boolean") throw runtimeError(`${op} expects Bool operands`, node.loc);
    return right;
  }
  const right = yield* evalExpr(node.right, env, ctx);
  if (op === "==" || op === "!=") {
    if (!isComparable(left) || !isComparable(right)) {
      throw runtimeError(
        `Cannot compare ${formatValue(left)} and ${formatValue(right)} with ${op}`,
        node.loc,
      );
    }
    const eq = valuesEqual(left, right);
    return op === "==" ? eq : !eq;
  }
  if (typeof left !== "bigint" || typeof right !== "bigint") {
    throw runtimeError(
      `${op} expects Int operands, got ${formatValue(left)} and ${formatValue(right)}`,
      node.loc,
    );
  }
  switch (op) {
    case "+":
      return left + right;
    case "-":
      return left - right;
    case "*":
      return left * right;
    case "<":
      return left < right;
    case "<=":
      return left <= right;
    case ">":
      return left > right;
    case ">=":
      return left >= right;
  }
}

function* evalMember(node: Extract<Ast.Expr, { kind: "Member" }>, env: Env, ctx: Ctx): Eval {
  const object = yield* evalExpr(node.object, env, ctx);
  let effectDecl: Ast.EffectDecl;
  let target: Installation | null = null;
  if (object instanceof EffectNamespace) {
    effectDecl = object.decl;
  } else if (object instanceof InstallationRef) {
    effectDecl = object.installation.handler.effectDecl;
    target = object.installation;
    if (!target.active) throw runtimeError("Installation is no longer active", node.loc);
  } else {
    throw runtimeError(`Cannot select .${node.name} from ${formatValue(object)}`, node.loc);
  }
  const opCase = effectDecl.cases.find((c) => c.name === node.name);
  if (!opCase) throw runtimeError(`${effectDecl.name} has no operation ${node.name}`, node.loc);
  if (opCase.params.length === 0)
    return yield* dispatch(new OpRequest(effectDecl.name, opCase, [], target), ctx, node.loc);
  return new OpConstructor(effectDecl.name, opCase, target);
}

export function* apply(callee: Value, args: Array<Value>, ctx: Ctx, loc: Loc | null): Eval {
  if (callee instanceof Closure) return yield* callClosure(callee, args, ctx, loc);
  if (callee instanceof Builtin) {
    if (args.length !== callee.arity) {
      throw runtimeError(
        `${callee.name} expects ${callee.arity} argument(s), got ${args.length}`,
        loc,
      );
    }
    return yield* callee.call(args, ctx, loc);
  }
  if (callee instanceof OpConstructor) {
    const n = callee.opCase.params.length;
    if (args.length !== n) {
      throw runtimeError(
        `${callee.effect}.${callee.opCase.name} expects ${n} argument(s), got ${args.length}`,
        loc,
      );
    }
    return yield* dispatch(
      new OpRequest(callee.effect, callee.opCase, args, callee.target),
      ctx,
      loc,
    );
  }
  if (callee instanceof HandlerValue) {
    if (args.length !== callee.decl.params.length)
      throw runtimeError(
        `${callee.decl.name} expects ${callee.decl.params.length} configuration argument(s)`,
        loc,
      );
    return new Configuration(callee, args);
  }
  throw runtimeError(`${formatValue(callee)} is not callable`, loc);
}

function bindParams(env: Env, params: ReadonlyArray<Ast.Param>, args: ReadonlyArray<Value>): Env {
  let out = env;
  params.forEach((p, i) => {
    out = out.define(p.name, args[i]);
  });
  return out;
}

function* callClosure(fn: Closure, args: Array<Value>, ctx: Ctx, loc: Loc | null): Eval {
  if (args.length !== fn.params.length) {
    throw runtimeError(
      `${fn.name ?? "closure"} expects ${fn.params.length} argument(s), got ${args.length}`,
      loc,
    );
  }
  const env = bindParams(fn.env, fn.params, args);
  return yield* evalBlock(fn.body, env, ctx);
}

function* install(node: Ast.With, env: Env, ctx: Ctx): Eval {
  const operand = yield* evalExpr(node.implementation, env, ctx);
  const body = (ref: InstallationRef) =>
    evalExpr(
      node.body,
      node.alias ? env.define(node.alias, ref) : env,
      pushInstallation(ctx, ref.installation),
    );
  if (operand instanceof InstallationRef) {
    if (!operand.installation.active)
      throw runtimeError("Installation is no longer active", node.loc);
    // Rebinding changes lookup, not the owner of the continuation.
    return yield* body(operand);
  }
  const config =
    operand instanceof HandlerValue && operand.decl.params.length === 0
      ? new Configuration(operand, [])
      : operand;
  if (!(config instanceof Configuration))
    throw runtimeError("with expects a configured implementation or live reference", node.loc);
  const { handler, args } = config;
  const { decl } = handler;
  const state = yield* evalInit(decl.init, bindParams(handler.env, decl.params, args), ctx);
  const inst = new Installation(handler, state, ctx);
  inst.active = true;
  try {
    return yield* drive(inst, body(new InstallationRef(inst)));
  } finally {
    inst.active = false;
  }
}

function* evalInit(stmts: ReadonlyArray<Ast.Stmt>, env: Env, ctx: Ctx): Eval<Env> {
  for (const stmt of stmts) {
    if (stmt.kind === "Let") {
      const value = yield* evalExpr(stmt.init, env, ctx);
      if (stmt.name !== "_") env = env.define(stmt.name, value, stmt.mutable);
    } else {
      yield* evalBlock({ stmts: [stmt] }, env, ctx);
    }
  }
  return env;
}

// Drive a handled body. Answer requests addressed to `inst`, forward the rest.
function* drive(inst: Installation, gen: Eval): Eval {
  let finished = false;
  try {
    return yield* driveLoop(inst, gen, undefined, () => {
      finished = true;
    });
  } finally {
    // Leaving early (an error, or an outer clause discarding its
    // continuation) unwinds the suspended body.
    if (!finished) gen.return(undefined);
  }
}

function* driveLoop(inst: Installation, gen: Eval, initial: Value, markFinished: () => void): Eval {
  let input = initial;
  for (;;) {
    const step = gen.next(input);
    if (step.done === true) {
      markFinished();
      return step.value;
    }
    const request: Request = step.value;
    if (request.target !== inst) {
      input = yield request;
      continue;
    }
    const { req, loc } = request;
    const { clause, env } = selectClause(inst, req, loc);
    if (clause.resume === null) {
      // Implicit resumption: the clause's value is the operation's answer.
      input = yield* evalExpr(clause.body, env, inst.outerCtx);
      continue;
    }
    // Explicit continuation clause (spec §7): `resume` may be called at most
    // once. Its result is the handled body's final answer.
    const k: { state: "live" | "resumed" | "discarded" } = { state: "live" };
    const resume = new Builtin("resume", 1, function* (resumeArgs, _ctx, callLoc) {
      if (k.state === "resumed") {
        throw runtimeError("Continuation already resumed; a continuation is one-shot", callLoc);
      }
      if (k.state === "discarded") {
        throw runtimeError("Continuation was discarded when its clause finished", callLoc);
      }
      k.state = "resumed";
      return yield* driveLoop(inst, gen, resumeArgs[0], markFinished);
    });
    let answer: Value;
    try {
      answer = yield* evalExpr(clause.body, env.define(clause.resume, resume), inst.outerCtx);
    } finally {
      if (k.state === "live") k.state = "discarded";
    }
    // The clause's answer is the installation's answer. If `resume` was not
    // called, the body stays suspended and `drive` unwinds it.
    if (k.state === "discarded") return answer;
    markFinished();
    return answer;
  }
}

function selectClause(
  inst: Installation,
  req: OpRequest,
  loc: Loc | null,
): { readonly clause: Ast.Clause; readonly env: Env } {
  const decl = inst.handler.decl;
  let sawOp = false;
  for (const clause of decl.clauses) {
    if (clause.op !== req.opCase.name) continue;
    sawOp = true;
    let env = inst.env;
    let ok = true;
    clause.patterns.forEach((p, i) => {
      if (!ok) return;
      const arg = req.args[i];
      if (p.kind === "PWild") return;
      if (p.kind === "PBind") env = env.define(p.name, arg);
      else if (!valuesEqual(p.value, arg)) ok = false;
    });
    if (ok) return { clause, env };
  }
  if (!sawOp) {
    throw runtimeError(`impl ${decl.name} has no clause for ${req.effect}.${req.opCase.name}`, loc);
  }
  throw runtimeError(`No clause of impl ${decl.name} matched ${formatValue(req)}`, loc);
}

function* dispatch(req: OpRequest, ctx: Ctx, loc: Loc | null): Eval {
  const selected = req.target ?? resolveDefault(ctx, req.effect);
  if (selected !== "host" && !selected.active)
    throw runtimeError(`Installation of ${selected.handler.decl.name} is no longer active`, loc);
  return yield { req, target: selected === "host" ? HOST : selected, loc };
}
