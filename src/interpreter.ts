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

import type * as Ast from "./ast.ts";
import { runtimeError, type Loc } from "./errors.ts";
import {
  Builtin,
  CLOSED_CTX,
  Closure,
  EffectNamespace,
  EffectValue,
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
  isComputation,
  valuesEqual,
  type Ctx,
  type Eval,
  type Request,
  type Value,
} from "./values.ts";

function pushInstallation(ctx: Ctx, inst: Installation): Ctx {
  return { root: null, effect: inst.effect, inst, parent: ctx };
}

function resolveDefault(ctx: Ctx, effect: string): Installation | "closed" | "host" {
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
        value = new Closure({
          name: decl.name,
          params: decl.params,
          body: decl.body,
          env: globals,
          workflow: isEffectType(decl.ret),
          eager: !isEffectType(decl.ret),
          ret: decl.ret,
        });
        break;
    }
    globals.vars.set(decl.name, { value, mutable: false });
  }
  return { env: globals, effects };
}

export function isEffectType(type: Ast.TypeNode | null): type is Ast.TypeName {
  return type !== null && type.kind === "TypeName" && type.name === "Effect";
}

// Names in the requirement argument of `Effect<A, R>`.
export function requirementNames(type: Ast.TypeNode | null): Array<string> {
  if (!isEffectType(type)) return [];
  const row = type.args[1];
  if (row === undefined) return [];
  const items = row.kind === "TypeUnion" ? row.items : [row];
  return items.flatMap((t) => (t.kind === "TypeName" ? [t.name] : []));
}

// --- evaluation ------------------------------------------------------------

export function* evalBlock(
  block: { readonly stmts: ReadonlyArray<Ast.Stmt> },
  env: Env,
  ctx: Ctx,
): Eval {
  const stmts = block.stmts;
  let result: Value = UNIT;
  for (let i = 0; i < stmts.length; i++) {
    const stmt = stmts[i];
    if (stmt === undefined) continue;
    const last = i === stmts.length - 1;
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
        if (!last && isComputation(result)) {
          // Spec §3.3: reject implicit discard of an effect value or request.
          throw runtimeError(
            `Implicit discard of ${formatValue(result)}; write 'run ...' to execute it or 'let _ = ...' to discard it`,
            stmt.loc,
          );
        }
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
      return new Closure({
        name: null,
        params: node.params,
        body: node.body,
        env,
        workflow: isEffectType(node.ret),
        eager: false,
      });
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
      // Callee first, then arguments left to right (spec §2.3), then the
      // trailing block as the final argument.
      const callee = yield* evalExpr(node.callee, env, ctx);
      const args: Array<Value> = [];
      for (const arg of node.args) args.push(yield* evalExpr(arg, env, ctx));
      if (node.trailing) args.push(yield* evalExpr(node.trailing, env, ctx));
      return yield* apply(callee, args, ctx, node.loc);
    }
    case "Run": {
      const operand = yield* evalExpr(node.operand, env, ctx);
      return yield* execute(operand, ctx, node.loc);
    }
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
  } else {
    throw runtimeError(`Cannot select .${node.name} from ${formatValue(object)}`, node.loc);
  }
  const opCase = effectDecl.cases.find((c) => c.name === node.name);
  if (!opCase) throw runtimeError(`${effectDecl.name} has no operation ${node.name}`, node.loc);
  // A nullary operation is already a request; others are constructors.
  if (opCase.params.length === 0) return new OpRequest(effectDecl.name, opCase, [], target);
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
    return new OpRequest(callee.effect, callee.opCase, args, callee.target);
  }
  if (callee instanceof HandlerValue) return installer(callee, args, loc);
  if (callee instanceof EffectValue || callee instanceof OpRequest) {
    throw runtimeError(
      `${formatValue(callee)} is a computation, not a function; use 'run' to execute it`,
      loc,
    );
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
  if (fn.workflow) {
    // Constructing a workflow evaluates arguments now and delays only the
    // body. Each execution gets fresh body-local state (spec §3).
    const label = fn.name !== null ? `${fn.name}(${args.map(formatValue).join(", ")})` : "closure";
    return new EffectValue(label, function* (runCtx) {
      return yield* evalBlock(fn.body, new Env(env), runCtx);
    });
  }
  // Named eager functions promise a closed requirement row; closures use the
  // invocation context.
  return yield* evalBlock(fn.body, new Env(env), fn.eager ? CLOSED_CTX : ctx);
}

// `impl name(params) for E` applied to its parameters and a final computation
// builds the scoped computation; `run` installs it (spec §6).
function installer(handler: HandlerValue, args: Array<Value>, loc: Loc | null): EffectValue {
  const { decl } = handler;
  if (args.length !== decl.params.length + 1) {
    throw runtimeError(
      `${decl.name} expects ${decl.params.length} argument(s) and a final computation, got ${args.length} argument(s)`,
      loc,
    );
  }
  const params = args.slice(0, -1);
  const body = args[args.length - 1];
  let bodyFor: (innerCtx: Ctx, inst: Installation) => Eval;
  if (body instanceof EffectValue || body instanceof OpRequest) {
    bodyFor = (innerCtx) => execute(body, innerCtx, loc);
  } else if (body instanceof Closure && body.params.length === 0 && !body.workflow) {
    bodyFor = (innerCtx) => callClosure(body, [], innerCtx, loc);
  } else if (body instanceof Closure && body.params.length === 1 && !body.workflow) {
    bodyFor = (innerCtx, inst) => callClosure(body, [new InstallationRef(inst)], innerCtx, loc);
  } else {
    throw runtimeError(
      `${decl.name} expects a computation or a block with zero or one parameter as its final argument`,
      loc,
    );
  }
  return new EffectValue(`${decl.name}(...)`, function* (ctx) {
    // Initialization runs once per installation, outside the installation.
    const env = yield* evalInit(decl.init, bindParams(handler.env, decl.params, params), ctx);
    const inst = new Installation(handler, env, ctx);
    inst.active = true;
    try {
      const gen = bodyFor(pushInstallation(ctx, inst), inst);
      return yield* drive(inst, gen);
    } finally {
      inst.active = false;
    }
  });
}

function* evalInit(stmts: ReadonlyArray<Ast.Stmt>, env: Env, ctx: Ctx): Eval<Env> {
  for (const stmt of stmts) {
    if (stmt.kind === "Let") {
      const value = yield* evalExpr(stmt.init, env, ctx);
      if (stmt.name !== "_") env = env.define(stmt.name, value, stmt.mutable);
    } else {
      // Reuse block evaluation for assignments and expression statements.
      const unit: Ast.Stmt = {
        kind: "ExprStmt",
        expr: { kind: "Unit", loc: stmt.loc },
        loc: stmt.loc,
      };
      yield* evalBlock({ stmts: [stmt, unit] }, env, ctx);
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

// `run v`: execute one layer (spec §3.3).
export function* execute(value: Value, ctx: Ctx, loc: Loc | null): Eval {
  if (value instanceof EffectValue) return yield* value.exec(ctx);
  if (value instanceof OpRequest) {
    let target: Installation | typeof HOST;
    if (value.target) {
      target = value.target;
      if (!target.active) {
        throw runtimeError(`Installation of ${target.handler.decl.name} is no longer active`, loc);
      }
    } else {
      const resolved = resolveDefault(ctx, value.effect);
      if (resolved === "closed") {
        throw runtimeError(
          `Unhandled operation ${value.effect}.${value.opCase.name}: no installation in scope and the enclosing function's requirement row is closed (declare it '-> Effect<..., ${value.effect}>')`,
          loc,
        );
      }
      target = resolved === "host" ? HOST : resolved;
    }
    return yield { req: value, target, loc };
  }
  if (value instanceof Closure && value.params.length === 0) {
    return yield* callClosure(value, [], ctx, loc);
  }
  throw runtimeError(
    `run expects an effect value, an operation request or a nullary callback, got ${formatValue(value)}`,
    loc,
  );
}
