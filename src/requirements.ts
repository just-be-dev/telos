// Static analysis for the prototype's nominal (non-generic) requirements.
// Ignore scalar values, but follow functions, operations and installations
// through bindings and arguments. No script code or host handlers run here.
import type * as Ast from "./ast.ts";
import { runtimeError } from "./errors.ts";
import { declarationsInScope } from "./machine.ts";

type Row = Set<string>;
type Env = Map<string, Shapes>;
type Invoke = (args: Shapes[], row: Row, site: Ast.Expr) => Shapes;
type Shape =
  | { kind: "call"; invoke: Invoke }
  | { kind: "default" | "live"; effect: string }
  | { kind: "config"; decl: Ast.ImplDecl | Ast.MachineDecl; args: Shapes[] };
type Shapes = Shape[];

function include(row: Row, deps: Iterable<string>, except?: string): void {
  for (const name of deps) if (name !== except) row.add(name);
}

export function inferRequirements(
  program: Ast.Program,
  effects: ReadonlyMap<string, Ast.EffectDecl>,
): Map<string, string[]> {
  const globals: Env = new Map();
  const rows = new Map<string, string[]>();
  const active = new Set<Ast.ImplDecl | Ast.MachineDecl>();
  // Distinguish nested uses of the same combinator at different call sites
  // (e.g. work() -> twice -> twice) from cycles through the same call.
  const calls = new Map<Ast.FnDecl | Ast.Lambda, Set<Ast.Expr>>();
  const cache = new Map<Ast.FnDecl, { result: Shapes; deps: Row }>();

  function bind(env: Env, params: readonly Ast.Param[], args: Shapes[]): Env {
    const local = new Map(env);
    params.forEach(({ name, type }, i) => {
      const arg = args[i];
      if (arg?.length) local.set(name, arg);
      else if (type?.kind === "TypeName" && effects.has(type.name))
        local.set(name, [{ kind: "live", effect: type.name }]);
      else local.set(name, []);
    });
    return local;
  }

  function analyze(
    fn: Ast.FnDecl | Ast.Lambda,
    env: Env,
    args: Shapes[],
    row: Row,
    site: Ast.Expr = fn.body,
  ): Shapes {
    const named = fn.kind === "FnDecl" ? fn : null;
    const sites = calls.get(fn) ?? new Set<Ast.Expr>();
    if (sites.has(site)) {
      include(row, fn.requires ?? (named && rows.get(named.name)) ?? []);
      return [];
    }
    // Cache only calls with no higher-order arguments. A callback's row
    // belongs to its invocation, not the function receiving it.
    const key = named && args.every((a) => !a.length) ? named : null;
    const cached = key && cache.get(key);
    if (cached) {
      include(row, cached.deps);
      return cached.result;
    }
    sites.add(site);
    calls.set(fn, sites);
    const deps: Row = new Set();
    const result = block(fn.body.stmts, bind(env, fn.params, args), deps);
    sites.delete(site);
    if (fn.requires) {
      for (const name of fn.requires)
        if (!effects.has(name)) throw runtimeError(`Unknown requirement ${name}`, fn.loc);
      for (const name of deps)
        if (!fn.requires.includes(name))
          throw runtimeError(
            `${named?.name ?? "closure"} requires ${name} outside its declared requirements`,
            fn.loc,
          );
      deps.clear();
      include(deps, fn.requires);
    }
    if (key) cache.set(key, { result, deps });
    include(row, deps);
    return result;
  }

  function block(stmts: readonly Ast.Stmt[], env: Env, row: Row): Shapes {
    let result: Shapes = [];
    for (const stmt of stmts) {
      result = [];
      if (stmt.kind === "ExprStmt") result = expr(stmt.expr, env, row);
      else if (stmt.kind === "Let") env.set(stmt.name, expr(stmt.init, env, row));
      else env.set(stmt.name, [...(env.get(stmt.name) ?? []), ...expr(stmt.value, env, row)]);
    }
    return result;
  }

  function prerequisites(decl: Ast.ImplDecl | Ast.MachineDecl, args: Shapes[], row: Row): void {
    if (active.has(decl)) return;
    active.add(decl);
    const env = bind(globals, decl.params, args);
    if (decl.kind === "ImplDecl") {
      block(decl.init, env, row);
      for (const clause of decl.clauses) {
        const local = new Map(env);
        for (const pattern of clause.patterns) bindPattern(local, pattern);
        if (clause.resume) local.set(clause.resume, []);
        expr(clause.body, local, row);
      }
    } else {
      // Setup, `initial` and clauses all run outside the installation.
      const deps: Row = new Set();
      block(decl.init, env, deps);
      for (const c of decl.stateCases ?? []) env.set(c.name, []);
      expr(decl.initial, env, deps);
      for (const clause of decl.clauses) {
        const local = new Map(env);
        for (const pattern of [clause.state, ...clause.patterns]) bindPattern(local, pattern);
        expr(clause.body, local, deps);
      }
      if (decl.requires) {
        for (const name of decl.requires)
          if (!effects.has(name)) throw runtimeError(`Unknown requirement ${name}`, decl.loc);
        for (const name of deps)
          if (!decl.requires.includes(name))
            throw runtimeError(
              `machine ${decl.name} requires ${name} outside its declared requirements`,
              decl.loc,
            );
      }
      include(row, deps);
    }
    active.delete(decl);
  }

  /**
   * Bind a pattern's names, shadowing outer ones. A name bound to the whole
   * matched value (a binder or alias at the top, in any alternative)
   * receives `value`, so a function or installation reference keeps its
   * shape through `match`; nested binders get scalars.
   */
  function bindPattern(env: Env, pattern: Ast.Pattern, value: Shapes = []): void {
    const out = new Map<string, Shapes>();
    const add = (name: string, shapes: Shapes) =>
      out.set(name, [...(out.get(name) ?? []), ...shapes]);
    const visit = (p: Ast.Pattern, v: Shapes): void => {
      switch (p.kind) {
        case "PBind":
          add(p.name, v);
          break;
        case "PAlias":
          visit(p.pattern, v);
          add(p.name, v);
          break;
        case "POr":
          for (const alt of p.alternatives) visit(alt, v);
          break;
        case "PTuple":
          for (const item of p.items) visit(item, []);
          break;
        case "PCtor":
          for (const arg of p.args) visit(arg, []);
          break;
        default:
          break;
      }
    };
    visit(pattern, value);
    for (const [name, shapes] of out) env.set(name, shapes);
  }

  function expr(node: Ast.Expr, env: Env, row: Row): Shapes {
    const visit = (e: Ast.Expr) => expr(e, env, row);
    switch (node.kind) {
      case "Int":
      case "Str":
      case "Bool":
      case "Unit":
        return [];
      case "Var":
        return env.get(node.name) ?? [];
      case "Block":
        return block(node.stmts, new Map(env), row);
      case "Tuple":
        node.items.forEach(visit);
        return [];
      case "Negate":
      case "Propagate":
        visit(node.operand);
        return [];
      case "Binary":
        visit(node.left);
        visit(node.right);
        return [];
      case "If":
        visit(node.cond);
        return [...visit(node.then), ...(node.otherwise ? visit(node.otherwise) : [])];
      case "Match": {
        const value = visit(node.scrutinee);
        return node.arms.flatMap((arm) => {
          const local = new Map(env);
          bindPattern(local, arm.pattern, value);
          return expr(arm.body, local, row);
        });
      }
      case "Lambda": {
        const captured = new Map(env);
        if (node.requires) analyze(node, captured, [], new Set());
        return [
          { kind: "call", invoke: (args, deps, site) => analyze(node, captured, args, deps, site) },
        ];
      }
      case "Member":
        return visit(node.object).flatMap((receiver): Shapes => {
          if (receiver.kind !== "default") return [];
          const effect = receiver.effect;
          const op = effects.get(effect)?.cases.find((c) => c.name === node.name);
          if (!op) return [];
          if (op.params.length)
            return [
              {
                kind: "call",
                invoke: (_, deps) => {
                  deps.add(effect);
                  return [];
                },
              },
            ];
          row.add(effect);
          return [];
        });
      case "Call": {
        const callees = visit(node.callee);
        const slots = node.args.map((arg) => arg && visit(arg));
        return callees.flatMap((callee): Shapes => {
          if (callee.kind !== "call") return [];
          const fill: Invoke = (rest, deps, site) => {
            let i = 0;
            return callee.invoke(
              slots.map((slot) => slot ?? rest[i++] ?? []),
              deps,
              site,
            );
          };
          return slots.includes(null) ? [{ kind: "call", invoke: fill }] : fill([], row, node);
        });
      }
      case "With": {
        const operands = visit(node.implementation);
        if (!operands.length) return visit(node.body);
        return operands.flatMap((operand) => {
          if (operand.kind === "call" || operand.kind === "default") return [];
          if (operand.kind === "config") prerequisites(operand.decl, operand.args, row);
          const effect = operand.kind === "config" ? operand.decl.effect : operand.effect;
          const local = new Map(env);
          if (node.alias) local.set(node.alias, [{ kind: "live", effect }]);
          const deps: Row = new Set();
          const result = expr(node.body, local, deps);
          include(row, deps, effect);
          return result;
        });
      }
    }
  }

  for (const decl of declarationsInScope(program)) {
    switch (decl.kind) {
      case "EffectDecl":
        globals.set(decl.name, [{ kind: "default", effect: decl.name }]);
        break;
      case "ImplDecl":
      case "MachineDecl": {
        const config = (args: Shapes[]): Shape => ({ kind: "config", decl, args });
        const callable: Shape = { kind: "call", invoke: (args) => [config(args)] };
        globals.set(decl.name, decl.params.length ? [callable] : [callable, config([])]);
        break;
      }
      case "FnDecl":
        globals.set(decl.name, [
          { kind: "call", invoke: (args, row, site) => analyze(decl, globals, args, row, site) },
        ]);
        break;
    }
  }
  // Recursive calls use the previous approximation. Grow rows to a fixed
  // point, clearing per-pass summaries when a dependency changes.
  let changed: boolean;
  do {
    changed = false;
    cache.clear();
    for (const decl of program.decls) {
      if (decl.kind !== "FnDecl") continue;
      const previous = rows.get(decl.name) ?? [];
      const row = new Set(previous);
      analyze(decl, globals, [], row);
      if (row.size !== previous.length) changed = true;
      rows.set(decl.name, [...row]);
    }
  } while (changed);
  return rows;
}
