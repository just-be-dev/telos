// Static checker for the Telos subset this prototype parses. It never
// evaluates script code: it reads the syntax tree from src/parser.ts, infers
// and checks types, and reuses the load-time analyses of src/patterns.ts
// (binders, coverage), src/machine.ts (machine clause coverage) and
// src/requirements.ts (requirement rows), turning their first-error
// exceptions into diagnostics.
//
// Typing is Hindley–Milner with let-generalization of top-level functions and
// handlers (checked in dependency order, one strongly connected group at a
// time), plus error rows for `Result` and failures (§8). Anything whose
// static meaning is not established yields an `incomplete` diagnostic, so a
// program is only reported `verified` when every part was checked.

import type * as Ast from "../ast.ts";
import { TelosError, type Loc } from "../errors.ts";
import { baseConstructors, checkMachine, declarationsInScope } from "../machine.ts";
import {
  analyzeCoverage,
  checkBinders,
  formatPattern,
  type ConstructorInfo,
  type Constructors,
} from "../patterns.ts";
import { inferRequirements } from "../requirements.ts";
import {
  type CheckReport,
  type Diagnostic,
  type DiagnosticCode,
  type Severity,
  statusOf,
} from "./diagnostics.ts";
import {
  BOOL,
  INT,
  Mismatch,
  NEVER,
  RowVar,
  STRING,
  UNIT,
  UNKNOWN,
  Vars,
  addToRow,
  findRow,
  flow,
  flowRow,
  formatRow,
  formatType,
  hasUnknown,
  instantiate,
  join,
  mono,
  prune,
  tuple,
  unify,
  unifyRows,
  type Scheme,
  type Ty,
} from "./types.ts";

// --- scopes and contexts ------------------------------------------------------------

interface Binding {
  readonly ty: Ty;
  readonly mutable: boolean;
}

class Scope {
  readonly vars = new Map<string, Binding>();
  readonly parent: Scope | null;
  constructor(parent: Scope | null) {
    this.parent = parent;
  }
  lookup(name: string): Binding | undefined {
    return this.vars.get(name) ?? this.parent?.lookup(name);
  }
  define(name: string, ty: Ty, mutable = false): void {
    if (name !== "_") this.vars.set(name, { ty, mutable });
  }
}

/** A constructor usable in patterns, with its field and result types. */
interface CtorSig {
  readonly info: ConstructorInfo;
  /** Fresh field types and the matched type, per use. */
  readonly make: (vars: Vars) => { readonly fields: ReadonlyArray<Ty>; readonly result: Ty };
  /** For an error constructor: its name, matched against error rows. */
  readonly error: string | null;
}

/**
 * Where a failure (a bare error or the failure path of `!`) goes: the
 * nearest function, closure or returning operation clause (§8.1).
 */
interface Boundary {
  readonly row: RowVar;
  fallible: boolean;
  /** Set when failing here is an error: the destination has no error layer. */
  readonly noLayer: string | null;
  /** Set when the destination is only known at run time (setup, `initial`, `with resume`). */
  readonly dynamic: string | null;
  reportedDynamic: boolean;
}

interface Cx {
  readonly scope: Scope;
  readonly boundary: Boundary;
  readonly ctors: ReadonlyMap<string, CtorSig>;
}

interface OpSig {
  readonly decl: Ast.OpCase;
  readonly params: ReadonlyArray<Ty>;
  readonly answer: Ty;
}

interface EffectSig {
  readonly decl: Ast.EffectDecl;
  readonly ops: ReadonlyMap<string, OpSig>;
}

type Checked = Ast.FnDecl | Ast.ImplDecl | Ast.MachineDecl;

const RESULT_TYPE = "Result";

// --- entry point ------------------------------------------------------------------------

/** Check a parsed program without running it. */
export function checkProgram(program: Ast.Program): CheckReport {
  return new Checker(program).run();
}

class Checker {
  readonly #program: Ast.Program;
  readonly #vars = new Vars();
  readonly #diags: Array<Diagnostic> = [];
  readonly #seen = new Set<string>();
  readonly #effects = new Map<string, EffectSig>();
  readonly #errors = new Map<string, { readonly decl: Ast.ErrorDecl; fields: Array<Ty> }>();
  readonly #globals = new Map<string, Scheme>();
  readonly #decls = new Map<string, Ast.Decl>();
  readonly #base: Constructors;
  readonly #baseSigs = new Map<string, CtorSig>();
  /** Comparisons on values whose type was still unknown; checked at the end of their group. */
  #deferredCompare: Array<{ readonly ty: Ty; readonly loc: Loc }> = [];

  constructor(program: Ast.Program) {
    this.#program = program;
    this.#base = baseConstructors(program);
  }

  run(): CheckReport {
    this.#declare();
    const rows = this.#requirements();
    this.#checkGroups();
    const types: Record<string, string> = {};
    for (const [name, scheme] of this.#globals) {
      const decl = this.#decls.get(name);
      if (
        !decl ||
        (decl.kind !== "FnDecl" && decl.kind !== "ImplDecl" && decl.kind !== "MachineDecl")
      )
        continue;
      // A safety net: an unknown part left by an error already reported adds nothing.
      if (hasUnknown(scheme.ty) && !this.#diags.some((d) => d.severity === "error"))
        this.#incomplete(`The type of ${name} is only partly known`, decl.loc);
      const row = rows?.get(name);
      types[name] = formatType(scheme.ty) + (row?.length ? ` requires ${row.join(" | ")}` : "");
    }
    const diagnostics = [...this.#diags].sort(
      (a, b) => (a.loc?.line ?? 0) - (b.loc?.line ?? 0) || (a.loc?.col ?? 0) - (b.loc?.col ?? 0),
    );
    return { status: statusOf(diagnostics), diagnostics, types };
  }

  // --- diagnostics ---------------------------------------------------------------------

  #report(code: DiagnosticCode, message: string, loc: Loc | null, severity: Severity = "error") {
    const key = `${code}|${severity}|${message}|${loc?.line}:${loc?.col}`;
    if (this.#seen.has(key)) return;
    this.#seen.add(key);
    this.#diags.push({
      code,
      severity,
      message,
      loc: loc ? { line: loc.line, col: loc.col } : null,
    });
  }

  #incomplete(message: string, loc: Loc | null): void {
    this.#report("unchecked", message, loc, "incomplete");
  }

  /** Run a constraint; a mismatch becomes a diagnostic at `loc`. */
  #try(code: DiagnosticCode, loc: Loc | null, f: () => void, context?: string): boolean {
    try {
      f();
      return true;
    } catch (e) {
      if (e instanceof Mismatch) {
        this.#report(code, context ? `${context}: ${e.message}` : e.message, loc);
        return false;
      }
      throw e;
    }
  }

  /** Reuse a load-time analysis that throws its first finding as a TelosError. */
  #reuse(classify: (reason: string) => DiagnosticCode, fallback: Loc | null, f: () => void) {
    try {
      f();
    } catch (e) {
      if (e instanceof TelosError) this.#report(classify(e.reason), e.reason, e.loc ?? fallback);
      else throw e;
    }
  }

  // --- declarations ----------------------------------------------------------------------

  #declare(): void {
    for (const decl of declarationsInScope(this.#program)) {
      if (this.#decls.has(decl.name)) {
        this.#report("duplicate-declaration", `Duplicate declaration ${decl.name}`, decl.loc);
        continue;
      }
      this.#decls.set(decl.name, decl);
    }
    for (const decl of this.#decls.values())
      if (decl.kind === "ErrorDecl") this.#errors.set(decl.name, { decl, fields: [] });
    // Error payloads and operation signatures may name each other's types.
    for (const { decl, fields } of this.#errors.values())
      for (const f of decl.fields) {
        if (!f.type) {
          this.#report(
            "unknown-type",
            `Field ${f.name} of error ${decl.name} needs a type`,
            decl.loc,
          );
          fields.push(UNKNOWN);
        } else fields.push(this.#resolve(f.type, decl.loc));
      }
    for (const decl of this.#decls.values()) {
      if (decl.kind !== "EffectDecl") continue;
      const ops = new Map<string, OpSig>();
      for (const c of decl.cases) {
        if (ops.has(c.name))
          this.#report("duplicate-declaration", `${decl.name} declares ${c.name} twice`, c.loc);
        ops.set(c.name, {
          decl: c,
          params: c.params.map((p) => this.#resolve(p.type, c.loc)),
          answer: this.#resolve(c.answer, c.loc),
        });
      }
      this.#effects.set(decl.name, { decl, ops });
    }
    // Pattern constructors every scope sees: Ok, Err and declared errors.
    for (const [name, info] of this.#base) {
      if (name === "Ok" || name === "Err") {
        this.#baseSigs.set(name, {
          info,
          error: null,
          make: (vars) => {
            const ok = vars.fresh();
            const row = vars.row();
            return {
              fields: [name === "Ok" ? ok : { k: "Error", row }],
              result: { k: "Result", ok, err: row },
            };
          },
        });
      } else {
        const fields = this.#errors.get(name)?.fields ?? [];
        this.#baseSigs.set(name, {
          info,
          error: name,
          make: (vars) => ({ fields, result: { k: "Error", row: vars.row([name]) } }),
        });
      }
    }
  }

  #requirements(): Map<string, string[]> | null {
    const effects = new Map<string, Ast.EffectDecl>();
    for (const [name, sig] of this.#effects) effects.set(name, sig.decl);
    try {
      return inferRequirements(this.#program, effects);
    } catch (e) {
      if (!(e instanceof TelosError)) throw e;
      this.#report("requirements", e.reason, e.loc ?? null);
      return null;
    }
  }

  // --- type annotations ------------------------------------------------------------------

  #resolve(node: Ast.TypeNode, loc: Loc | null): Ty {
    switch (node.kind) {
      case "TypeHole":
        return this.#vars.fresh();
      case "TypeTuple":
        return tuple(node.items.map((t) => this.#resolve(t, loc)));
      case "TypeUnion":
        this.#report(
          "error-type-position",
          "A union of types is only allowed as the error set of a Result",
          loc,
        );
        return UNKNOWN;
      case "TypeName":
        return this.#resolveName(node, loc);
    }
  }

  #resolveName(node: Ast.TypeName, loc: Loc | null): Ty {
    const arity = (n: number): boolean => {
      if (node.args.length === n) return true;
      this.#report("unknown-type", `${node.name} takes ${n} type argument(s)`, loc);
      return false;
    };
    switch (node.name) {
      case "Int":
        return arity(0) ? INT : UNKNOWN;
      case "String":
        return arity(0) ? STRING : UNKNOWN;
      case "Bool":
        return arity(0) ? BOOL : UNKNOWN;
      case "Unit":
        return arity(0) ? UNIT : UNKNOWN;
      case "Never":
        return arity(0) ? NEVER : UNKNOWN;
      case "Option": {
        const [item] = node.args;
        return arity(1) && item ? { k: "Option", item: this.#resolve(item, loc) } : UNKNOWN;
      }
      case RESULT_TYPE: {
        const [ok, err] = node.args;
        if (!ok || node.args.length > 2) {
          this.#report("unknown-type", "Result takes a success type and an error set", loc);
          return UNKNOWN;
        }
        return { k: "Result", ok: this.#resolve(ok, loc), err: this.#errorRow(err ?? null, loc) };
      }
    }
    const decl = this.#decls.get(node.name);
    if (decl?.kind === "EffectDecl" && node.args.length === 0)
      return { k: "Live", effect: node.name };
    if (decl?.kind === "ErrorDecl") {
      this.#report(
        "error-type-position",
        `${node.name} is an error; it can only appear in the error set of a Result (§8.1)`,
        loc,
      );
      return UNKNOWN;
    }
    this.#report("unknown-type", `Unknown type ${node.name}`, loc);
    return UNKNOWN;
  }

  /** The error set of `Result<T, E>`: error names, `A | B`, or `Never`. */
  #errorRow(node: Ast.TypeNode | null, loc: Loc | null): RowVar {
    const names: Array<string> = [];
    const visit = (t: Ast.TypeNode): void => {
      if (t.kind === "TypeUnion") return t.items.forEach(visit);
      if (t.kind === "TypeName" && t.name === "Never" && !t.args.length) return;
      if (t.kind === "TypeName" && this.#errors.has(t.name) && !t.args.length) {
        names.push(t.name);
        return;
      }
      const what = t.kind === "TypeName" ? t.name : "this type";
      this.#report(
        "error-type-position",
        `The error set of a Result names declared errors; ${what} is not an error`,
        loc,
      );
    };
    if (node) visit(node);
    return this.#vars.row(names, true);
  }

  // --- declaration groups ------------------------------------------------------------------

  /** Check functions and handlers in dependency order, generalizing each group. */
  #checkGroups(): void {
    const nodes: Array<Checked> = [];
    for (const d of this.#decls.values())
      if (d.kind === "FnDecl" || d.kind === "ImplDecl" || d.kind === "MachineDecl") nodes.push(d);
    const byName = new Map(nodes.map((d) => [d.name, d]));
    const deps = new Map(
      nodes.map((d) => [d, [...mentions(d)].flatMap((n) => byName.get(n) ?? [])]),
    );
    for (const group of stronglyConnected(nodes, (d) => deps.get(d) ?? [])) this.#checkGroup(group);
  }

  #checkGroup(group: ReadonlyArray<Checked>): void {
    this.#vars.level = 1;
    this.#deferredCompare = [];
    const sigs = new Map<Checked, Ty>();
    for (const decl of group) {
      const sig = this.#signature(decl);
      sigs.set(decl, sig);
      this.#globals.set(decl.name, mono(sig));
    }
    for (const decl of group) {
      const sig = sigs.get(decl) ?? UNKNOWN;
      if (decl.kind === "FnDecl") this.#checkFn(decl, sig);
      else if (decl.kind === "ImplDecl") this.#checkImpl(decl, sig);
      else this.#checkMachine(decl, sig);
    }
    for (const { ty, loc } of this.#deferredCompare)
      if (prune(ty).k === "Var")
        this.#incomplete(
          "Comparison of a value whose type is generic here; that it is comparable is not checked",
          loc,
        );
    this.#vars.level = 0;
    for (const decl of group)
      this.#globals.set(decl.name, { level: 0, ty: sigs.get(decl) ?? UNKNOWN });
  }

  #paramTypes(params: ReadonlyArray<Ast.Param>, loc: Loc): Array<Ty> {
    return params.map((p) => (p.type ? this.#resolve(p.type, loc) : this.#vars.fresh()));
  }

  #signature(decl: Checked): Ty {
    const params = this.#paramTypes(decl.params, decl.loc);
    if (decl.kind === "FnDecl")
      return {
        k: "Fn",
        params,
        ret: decl.ret ? this.#resolve(decl.ret, decl.loc) : this.#vars.fresh(),
      };
    const resumes = decl.kind === "ImplDecl" && decl.clauses.some((c) => c.resume !== null);
    return {
      k: "Handler",
      name: decl.name,
      effect: decl.effect,
      params,
      answer: resumes ? this.#vars.fresh() : null,
    };
  }

  #newBoundary(opts: { noLayer?: string; dynamic?: string; row?: RowVar } = {}): Boundary {
    return {
      row: opts.row ?? this.#vars.row(),
      fallible: false,
      noLayer: opts.noLayer ?? null,
      dynamic: opts.dynamic ?? null,
      reportedDynamic: false,
    };
  }

  /** The failure boundary of a function or closure with optional declared return type. */
  #fnBoundary(name: string, declared: Ty | null): Boundary {
    const d = declared && prune(declared);
    if (!d || d.k === "Var" || d.k === "Unknown") return this.#newBoundary();
    if (d.k === "Result") return this.#newBoundary({ row: d.err });
    return this.#newBoundary({
      noLayer: `${name} fails, but its return type ${formatType(d)} has no error layer; declare Result<${formatType(d)}, …>`,
    });
  }

  #checkFn(decl: Ast.FnDecl, sig: Ty): void {
    if (sig.k !== "Fn") return;
    const scope = new Scope(null);
    decl.params.forEach((p, i) => scope.define(p.name, sig.params[i] ?? UNKNOWN));
    const declared = decl.ret ? sig.ret : null;
    const boundary = this.#fnBoundary(decl.name, declared);
    const cx: Cx = { scope, boundary, ctors: this.#baseSigs };
    const body = this.#block(decl.body.stmts, cx);
    const ret = this.#complete(body, boundary, declared, decl.body.loc, decl.name);
    if (!declared) this.#try("type-mismatch", decl.loc, () => unify(ret, sig.ret));
  }

  /**
   * The value a call returns, given the body's type (§8.3, as the prototype
   * runs it): a body that can fail returns `Ok(value)` or `Err(e)`, a body
   * that cannot returns its value unchanged; a body value that is already a
   * Result passes through.
   */
  #complete(body: Ty, boundary: Boundary, declared: Ty | null, loc: Loc, name: string): Ty {
    const b = prune(body);
    if (!boundary.fallible) {
      if (!declared) return body;
      const d = prune(declared);
      if (
        d.k === "Result" &&
        b.k !== "Result" &&
        b.k !== "Never" &&
        b.k !== "Var" &&
        b.k !== "Unknown"
      ) {
        this.#report(
          "missing-ok",
          `${name} returns ${formatType(b)} where ${formatType(d)} is declared; the body cannot fail, so write Ok(...) (this prototype inserts Ok only in bodies that can fail)`,
          loc,
        );
        return declared;
      }
      this.#try("type-mismatch", loc, () => flow(body, declared), `${name} returns`);
      return declared;
    }
    if (boundary.noLayer) return declared ?? UNKNOWN;
    if (b.k === "Var")
      this.#incomplete(
        `${name} can fail and its value has a generic type here; whether it is wrapped in Ok is decided at run time`,
        loc,
      );
    let completed: Ty;
    if (b.k === "Result") {
      this.#try("undeclared-error", loc, () => flowRow(b.err, boundary.row), `${name} returns`);
      completed = { k: "Result", ok: b.ok, err: boundary.row };
    } else completed = { k: "Result", ok: body, err: boundary.row };
    if (!declared) return completed;
    this.#try("type-mismatch", loc, () => flow(completed, declared), `${name} returns`);
    return declared;
  }

  // --- implementations -----------------------------------------------------------------------

  #handlerScope(decl: Ast.ImplDecl | Ast.MachineDecl, sig: Ty): Scope {
    const scope = new Scope(null);
    if (sig.k === "Handler")
      decl.params.forEach((p, i) => scope.define(p.name, sig.params[i] ?? UNKNOWN));
    return scope;
  }

  #setup(
    stmts: ReadonlyArray<Ast.Stmt>,
    scope: Scope,
    ctors: ReadonlyMap<string, CtorSig>,
    what: string,
  ) {
    const boundary = this.#newBoundary({
      dynamic: `A failure in ${what} propagates to the function that installs it; that destination is not checked`,
    });
    for (const stmt of stmts) this.#stmt(stmt, { scope, boundary, ctors }, false);
  }

  #effectOf(decl: Ast.ImplDecl | Ast.MachineDecl): EffectSig | null {
    const effect = this.#effects.get(decl.effect);
    if (!effect) {
      const kind = decl.kind === "ImplDecl" ? "impl" : "machine";
      this.#report(
        "unknown-effect",
        `${kind} ${decl.name} is for unknown effect ${decl.effect}`,
        decl.loc,
      );
    }
    return effect ?? null;
  }

  #clauseOp(
    effect: EffectSig,
    clause: {
      readonly op: string;
      readonly patterns: ReadonlyArray<Ast.Pattern>;
      readonly loc: Loc;
    },
  ): OpSig | null {
    const op = effect.ops.get(clause.op);
    if (!op) {
      this.#report(
        "unknown-operation",
        `${effect.decl.name} has no operation ${clause.op}`,
        clause.loc,
      );
      return null;
    }
    if (clause.patterns.length !== op.params.length) {
      this.#report(
        "arity",
        `Clause ${clause.op} has ${clause.patterns.length} patterns but ${effect.decl.name}.${clause.op} takes ${op.params.length} arguments`,
        clause.loc,
      );
      return null;
    }
    return op;
  }

  /** The failure boundary of a returning clause for `op`. */
  #clauseBoundary(op: OpSig, owner: string): Boundary {
    const answer = prune(op.answer);
    if (answer.k === RESULT_TYPE) return this.#newBoundary({ row: answer.err });
    return this.#newBoundary({
      noLayer: `The ${op.decl.name} clause of ${owner} fails, but ${op.decl.name} declares no error`,
    });
  }

  #checkImpl(decl: Ast.ImplDecl, sig: Ty): void {
    const scope = this.#handlerScope(decl, sig);
    this.#setup(decl.init, scope, this.#baseSigs, `the setup of impl ${decl.name}`);
    const effect = this.#effectOf(decl);
    if (!effect) return;
    const answer = sig.k === "Handler" ? sig.answer : null;
    const byOp = new Map<string, Array<Ast.Clause>>();
    for (const clause of decl.clauses) {
      const op = this.#clauseOp(effect, clause);
      if (!op) continue;
      byOp.set(op.decl.name, [...(byOp.get(op.decl.name) ?? []), clause]);
      const local = new Scope(scope);
      const ok = clause.patterns.every((p, i) =>
        this.#pattern(p, op.params[i] ?? UNKNOWN, local, this.#baseSigs, clause.loc),
      );
      this.#reuse(
        () => "pattern",
        clause.loc,
        () => checkBinders(clause.patterns, clause.loc),
      );
      if (clause.resume !== null) {
        const result = answer ?? this.#vars.fresh();
        local.define(clause.resume, { k: "Fn", params: [op.answer], ret: result });
        const boundary = this.#newBoundary({
          dynamic: `A failure in the ${clause.op} clause with resume propagates to the function that installs ${decl.name}; that destination is not checked`,
        });
        const body = this.#expr(clause.body, { scope: local, boundary, ctors: this.#baseSigs });
        this.#try(
          "type-mismatch",
          clause.body.loc,
          () => flow(body, result),
          `The ${clause.op} clause`,
        );
      } else {
        const boundary = this.#clauseBoundary(op, `impl ${decl.name}`);
        const body = this.#expr(clause.body, { scope: local, boundary, ctors: this.#baseSigs });
        this.#answer(body, op, clause.body.loc, `The ${clause.op} clause of impl ${decl.name}`);
      }
      if (!ok) byOp.delete(op.decl.name);
    }
    for (const [name, op] of effect.ops) {
      const clauses = byOp.get(name);
      if (!decl.clauses.some((c) => c.op === name)) {
        this.#report(
          "handler",
          `impl ${decl.name} has no clause for ${effect.decl.name}.${name}; performing it under this implementation fails at run time`,
          decl.loc,
        );
        continue;
      }
      if (clauses)
        this.#coverage(
          clauses.map((c) => c.patterns),
          op.params,
          clauses.map((c) => c.loc),
          `impl ${decl.name}`,
          `${effect.decl.name}.${name}`,
          decl.loc,
        );
    }
  }

  /** A returning impl clause's value against the operation's answer (implicit Ok as the runtime does). */
  #answer(body: Ty, op: OpSig, loc: Loc, what: string): void {
    const answer = prune(op.answer);
    const b = prune(body);
    if (answer.k === RESULT_TYPE && b.k !== RESULT_TYPE && b.k !== "Var")
      this.#try("type-mismatch", loc, () => flow(body, answer.ok), `${what} answers`);
    else this.#try("type-mismatch", loc, () => flow(body, answer), `${what} answers`);
  }

  /**
   * Usefulness and exhaustiveness of one operation's clauses (§2.3.4).
   * Int and String literals that leave values uncovered are a warning: the
   * prototype leaves them to dispatch.
   */
  #coverage(
    rows: ReadonlyArray<ReadonlyArray<Ast.Pattern>>,
    columns: ReadonlyArray<Ty>,
    locs: ReadonlyArray<Loc>,
    where: string,
    request: string,
    loc: Loc,
  ): void {
    const ctors = this.#typedCtors(columns, rows.flat(), this.#baseSigs, loc);
    try {
      const strict = analyzeCoverage(rows, ctors, { literalsAssumedComplete: false, loc });
      const [first] = strict.unreachable;
      if (first !== undefined)
        this.#report(
          "unreachable",
          `${where}: this clause is unreachable; earlier clauses match first`,
          locs[first] ?? loc,
        );
      if (!strict.missing) return;
      const lenient = analyzeCoverage(rows, ctors, { literalsAssumedComplete: true, loc });
      const args = strict.missing.length ? `(${strict.missing.join(", ")})` : "";
      if (lenient.missing)
        this.#report("non-exhaustive", `${where} does not handle ${request}${args}`, loc);
      else
        this.#report(
          "non-exhaustive",
          `${where} does not handle ${request}${args}; literal patterns leave values to fail at dispatch`,
          loc,
          "warning",
        );
    } catch (e) {
      if (!(e instanceof TelosError)) throw e;
      this.#report("pattern", e.reason, e.loc ?? loc);
    }
  }

  // --- machines ------------------------------------------------------------------------------

  #checkMachine(decl: Ast.MachineDecl, sig: Ty): void {
    const scope = this.#handlerScope(decl, sig);
    this.#setup(decl.init, scope, this.#baseSigs, `the setup of machine ${decl.name}`);
    const state: Ty = decl.stateCases
      ? { k: "State", machine: decl.name }
      : decl.stateType
        ? this.#resolve(decl.stateType, decl.loc)
        : UNKNOWN;
    const ctors = new Map(this.#baseSigs);
    const structural = new Map(this.#base);
    for (const c of decl.stateCases ?? []) {
      const fields = this.#paramTypes(c.fields, c.loc);
      if (c.fields.some((f) => !f.type))
        this.#report(
          "unknown-type",
          `State ${c.name} of machine ${decl.name}: every field needs a type`,
          c.loc,
        );
      const info = { family: `machine ${decl.name}`, arity: fields.length };
      structural.set(c.name, info);
      ctors.set(c.name, { info, error: null, make: () => ({ fields, result: state }) });
      scope.define(c.name, fields.length ? { k: "Fn", params: fields, ret: state } : state);
    }
    const initialBoundary = this.#newBoundary({
      dynamic: `A failure in the initial state of machine ${decl.name} propagates to the function that installs it; that destination is not checked`,
    });
    const initial = this.#expr(decl.initial, { scope, boundary: initialBoundary, ctors });
    this.#try(
      "machine",
      decl.initial.loc,
      () => flow(initial, state),
      `machine ${decl.name}: initial`,
    );
    const effect = this.#effectOf(decl);
    if (!effect) return;
    let structuralOk = true;
    for (const clause of decl.clauses) {
      const op = this.#clauseOp(effect, clause);
      if (!op) {
        structuralOk = false;
        continue;
      }
      const local = new Scope(scope);
      const patternsOk = [clause.state, ...clause.patterns].every((p, i) =>
        this.#pattern(p, i === 0 ? state : (op.params[i - 1] ?? UNKNOWN), local, ctors, clause.loc),
      );
      if (!patternsOk) structuralOk = false;
      const boundary = this.#clauseBoundary(op, `machine ${decl.name}`);
      const body = this.#expr(clause.body, { scope: local, boundary, ctors });
      this.#transition(decl, op, state, body, clause.body.loc);
    }
    if (structuralOk)
      this.#reuse(
        (reason) =>
          reason.includes("does not handle") || reason.includes("has no clause")
            ? "non-exhaustive"
            : reason.includes("unreachable")
              ? "unreachable"
              : "machine",
        decl.loc,
        () => checkMachine(decl, effect.decl, structural),
      );
  }

  /** §6.5: a clause's value is the next state, or `(next state, reply)` when the answer has a payload. */
  #transition(decl: Ast.MachineDecl, op: OpSig, state: Ty, body: Ty, loc: Loc): void {
    const answer = prune(op.answer);
    const payload = answer.k === RESULT_TYPE ? prune(answer.ok) : answer;
    const what = `${decl.name}: the ${op.decl.name} clause`;
    const b = prune(body);
    if (b.k === "Never" || b.k === "Unknown") return;
    if (payload.k === "Unit") {
      if (b.k === "Tuple") {
        this.#report(
          "machine",
          `${what} must return the next state, not a pair; ${op.decl.name} has no reply`,
          loc,
        );
        return;
      }
      this.#try("machine", loc, () => flow(body, state), `${what} must return the next state`);
      return;
    }
    const next = this.#vars.fresh();
    const reply = this.#vars.fresh();
    if (b.k !== "Tuple" && b.k !== "Var") {
      this.#report("machine", `${what} must return (next state, reply), got ${formatType(b)}`, loc);
      return;
    }
    if (
      !this.#try(
        "machine",
        loc,
        () => unify(body, tuple([next, reply])),
        `${what} must return (next state, reply)`,
      )
    )
      return;
    this.#try("machine", loc, () => flow(next, state), `${what}: the next state`);
    const r = prune(reply);
    if (r.k === RESULT_TYPE && payload.k !== RESULT_TYPE && payload.k !== "Option") {
      this.#report(
        "machine",
        `${what} must write the reply itself, not a Result; the answer is wrapped for it`,
        loc,
      );
      return;
    }
    this.#try("type-mismatch", loc, () => flow(reply, payload), `${what}: the reply`);
  }

  // --- statements and blocks --------------------------------------------------------------------

  #block(stmts: ReadonlyArray<Ast.Stmt>, cx: Cx): Ty {
    const inner: Cx = { ...cx, scope: new Scope(cx.scope) };
    let result: Ty = UNIT;
    let diverged = false;
    stmts.forEach((stmt, i) => {
      result = this.#stmt(stmt, inner, i < stmts.length - 1);
      if (prune(result).k === "Never") diverged = true;
    });
    return diverged ? NEVER : result;
  }

  /** One statement; returns its value type (`()` for bindings, Never when it cannot complete). */
  #stmt(stmt: Ast.Stmt, cx: Cx, discarded: boolean): Ty {
    switch (stmt.kind) {
      case "Let": {
        let t = this.#expr(stmt.init, cx);
        if (stmt.type) {
          const declared = this.#resolve(stmt.type, stmt.loc);
          const init = t;
          this.#try("type-mismatch", stmt.init.loc, () => flow(init, declared), `let ${stmt.name}`);
          if (prune(t).k !== "Never") t = declared;
        }
        cx.scope.define(stmt.name, t, stmt.mutable);
        return prune(t).k === "Never" ? NEVER : UNIT;
      }
      case "Assign": {
        const t = this.#expr(stmt.value, cx);
        const cell = cx.scope.lookup(stmt.name);
        if (!cell) {
          const global = this.#globals.has(stmt.name) || this.#decls.has(stmt.name);
          this.#report(
            global ? "immutable-assign" : "unknown-name",
            global
              ? `Cannot assign to immutable binding ${stmt.name}`
              : `Unknown variable ${stmt.name}`,
            stmt.loc,
          );
        } else if (!cell.mutable) {
          this.#report(
            "immutable-assign",
            `Cannot assign to immutable binding ${stmt.name}`,
            stmt.loc,
          );
        } else
          this.#try(
            "type-mismatch",
            stmt.loc,
            () => flow(t, cell.ty),
            `Assignment to ${stmt.name}`,
          );
        return prune(t).k === "Never" ? NEVER : UNIT;
      }
      case "ExprStmt": {
        const t = this.#expr(stmt.expr, cx);
        if (discarded && prune(t).k === RESULT_TYPE)
          this.#report(
            "unused-result",
            `This ${formatType(t)} is discarded; handle it, propagate it with !, or write let _ = ... (§8.2)`,
            stmt.loc,
            "warning",
          );
        return t;
      }
    }
  }

  // --- expressions ---------------------------------------------------------------------------------

  /** Record a failure at the nearest boundary (§8.1). */
  #fail(row: RowVar, cx: Cx, loc: Loc): void {
    const b = cx.boundary;
    b.fallible = true;
    if (b.dynamic) {
      if (!b.reportedDynamic) this.#incomplete(b.dynamic, loc);
      b.reportedDynamic = true;
      return;
    }
    if (b.noLayer) {
      this.#report("no-error-layer", `${b.noLayer} (fails with ${formatRow(row)})`, loc);
      return;
    }
    this.#try("undeclared-error", loc, () => flowRow(row, b.row), "This failure");
  }

  /** An error occurrence in ordinary position raises it (§8.1): type Never. */
  #raiseIfError(t: Ty, cx: Cx, loc: Loc, capture: boolean): Ty {
    const p = prune(t);
    if (p.k !== "Error" || capture) return t;
    this.#fail(p.row, cx, loc);
    return NEVER;
  }

  #expr(e: Ast.Expr, cx: Cx, capture = false): Ty {
    switch (e.kind) {
      case "Int":
        return INT;
      case "Str":
        return STRING;
      case "Bool":
        return BOOL;
      case "Unit":
        return UNIT;
      case "Tuple": {
        const items = e.items.map((i) => this.#expr(i, cx));
        return items.some((t) => prune(t).k === "Never") ? NEVER : tuple(items);
      }
      case "Var":
        return this.#raiseIfError(this.#var(e.name, cx, e.loc), cx, e.loc, capture);
      case "Block":
        return this.#block(e.stmts, cx);
      case "Lambda":
        return this.#lambda(e, cx);
      case "If":
        return this.#if(e, cx);
      case "Negate":
        this.#try("type-mismatch", e.loc, () => flow(this.#expr(e.operand, cx), INT), "Negation");
        return INT;
      case "Binary":
        return this.#binary(e, cx);
      case "Member":
        return this.#member(e, cx);
      case "Propagate":
        return this.#propagate(e, cx);
      case "Call":
        return this.#call(e, cx, capture);
      case "With":
        return this.#with(e, cx);
      case "Match":
        return this.#match(e, cx);
    }
  }

  #var(name: string, cx: Cx, loc: Loc): Ty {
    const local = cx.scope.lookup(name);
    if (local) return local.ty;
    const scheme = this.#globals.get(name);
    if (scheme) return instantiate(this.#vars, scheme);
    const decl = this.#decls.get(name);
    if (decl?.kind === "EffectDecl") return { k: "Effect", effect: name };
    if (decl?.kind === "ErrorDecl") {
      const fields = this.#errors.get(name)?.fields ?? [];
      const occurrence: Ty = { k: "Error", row: this.#vars.row([name]) };
      return fields.length ? { k: "Fn", params: fields, ret: occurrence } : occurrence;
    }
    if (decl) {
      // A function or handler of a group not checked yet cannot occur (groups follow dependencies).
      this.#incomplete(`${name} is used before its type is known`, loc);
      return UNKNOWN;
    }
    if (name === "Ok") {
      const ok = this.#vars.fresh();
      return { k: "Fn", params: [ok], ret: { k: "Result", ok, err: this.#vars.row() } };
    }
    if (name === "Err") {
      const row = this.#vars.row();
      return {
        k: "Fn",
        params: [{ k: "Error", row }],
        ret: { k: "Result", ok: this.#vars.fresh(), err: row },
      };
    }
    this.#report("unknown-name", `Unknown name ${name}`, loc);
    return UNKNOWN;
  }

  #lambda(e: Ast.Lambda, cx: Cx): Ty {
    const params = this.#paramTypes(e.params, e.loc);
    const scope = new Scope(cx.scope);
    e.params.forEach((p, i) => scope.define(p.name, params[i] ?? UNKNOWN));
    const declared = e.ret ? this.#resolve(e.ret, e.loc) : null;
    const boundary = this.#fnBoundary("This closure", declared);
    const body = this.#block(e.body.stmts, { ...cx, scope, boundary });
    return {
      k: "Fn",
      params,
      ret: this.#complete(body, boundary, declared, e.body.loc, "This closure"),
    };
  }

  #if(e: Ast.If, cx: Cx): Ty {
    this.#try(
      "type-mismatch",
      e.cond.loc,
      () => flow(this.#expr(e.cond, cx), BOOL),
      "if condition",
    );
    const then = this.#expr(e.then, cx);
    if (!e.otherwise) {
      this.#try(
        "if-without-else",
        e.loc,
        () => flow(then, UNIT),
        "An if without else yields () when the condition is false, so its branch must be ()",
      );
      return UNIT;
    }
    const otherwise = this.#expr(e.otherwise, cx);
    let result: Ty = UNKNOWN;
    this.#try(
      "type-mismatch",
      e.loc,
      () => {
        result = join(this.#vars, then, otherwise);
      },
      "The branches of this if disagree",
    );
    return result;
  }

  #binary(e: Extract<Ast.Expr, { kind: "Binary" }>, cx: Cx): Ty {
    const l = this.#expr(e.left, cx);
    const r = this.#expr(e.right, cx);
    switch (e.op) {
      case "&&":
      case "||":
        this.#try("type-mismatch", e.left.loc, () => flow(l, BOOL), `${e.op} operand`);
        this.#try("type-mismatch", e.right.loc, () => flow(r, BOOL), `${e.op} operand`);
        return BOOL;
      case "==":
      case "!=": {
        if (prune(l).k === "Never" || prune(r).k === "Never") return BOOL;
        if (!this.#try("type-mismatch", e.loc, () => unify(l, r), `Cannot compare with ${e.op}`))
          return BOOL;
        const bad = incomparable(l);
        if (bad)
          this.#report(
            "not-comparable",
            `${formatType(bad)} values cannot be compared with ${e.op}`,
            e.loc,
          );
        else if (containsVar(l)) this.#deferredCompare.push({ ty: l, loc: e.loc });
        return BOOL;
      }
      default:
        this.#try("type-mismatch", e.left.loc, () => flow(l, INT), `${e.op} operand`);
        this.#try("type-mismatch", e.right.loc, () => flow(r, INT), `${e.op} operand`);
        return e.op === "+" || e.op === "-" || e.op === "*" ? INT : BOOL;
    }
  }

  #member(e: Extract<Ast.Expr, { kind: "Member" }>, cx: Cx): Ty {
    const object = prune(this.#expr(e.object, cx));
    let effect: string;
    if (object.k === "Effect" || object.k === "Live") effect = object.effect;
    else if (object.k === "Never" || object.k === "Unknown") return object;
    else if (object.k === "Var") {
      const candidates = [...this.#effects.values()].filter((s) => s.ops.has(e.name));
      const [only] = candidates;
      if (candidates.length !== 1 || !only) {
        this.#incomplete(
          `Cannot tell which effect's ${e.name} this selects; annotate the receiver with its effect`,
          e.loc,
        );
        return UNKNOWN;
      }
      unify(object, { k: "Live", effect: only.decl.name });
      effect = only.decl.name;
    } else {
      this.#report("not-callable", `Cannot select .${e.name} from ${formatType(object)}`, e.loc);
      return UNKNOWN;
    }
    const op = this.#effects.get(effect)?.ops.get(e.name);
    if (!op) {
      this.#report("unknown-operation", `${effect} has no operation ${e.name}`, e.loc);
      return UNKNOWN;
    }
    // An operation without parameters executes when selected.
    return op.params.length ? { k: "Fn", params: op.params, ret: op.answer } : op.answer;
  }

  #propagate(e: Extract<Ast.Expr, { kind: "Propagate" }>, cx: Cx): Ty {
    const t = prune(this.#expr(e.operand, cx));
    if (t.k === "Never" || t.k === "Unknown") return t;
    if (t.k === "Var") {
      const ok = this.#vars.fresh();
      const row = this.#vars.row();
      unify(t, { k: "Result", ok, err: row });
      this.#fail(row, cx, e.loc);
      return ok;
    }
    if (t.k !== RESULT_TYPE) {
      this.#report("propagate-non-result", `! expects a Result, got ${formatType(t)}`, e.loc);
      return UNKNOWN;
    }
    this.#fail(t.err, cx, e.loc);
    return t.ok;
  }

  #isPreludeErr(callee: Ast.Expr, cx: Cx): boolean {
    return (
      callee.kind === "Var" &&
      callee.name === "Err" &&
      !cx.scope.lookup("Err") &&
      !this.#decls.has("Err")
    );
  }

  #call(e: Extract<Ast.Expr, { kind: "Call" }>, cx: Cx, capture: boolean): Ty {
    if (this.#isPreludeErr(e.callee, cx)) return this.#err(e, cx);
    const callee = prune(this.#expr(e.callee, cx));
    const holes = e.args.filter((a) => a === null).length;
    const args = e.args.map((a) => (a ? { ty: this.#expr(a, cx), loc: a.loc } : null));
    let params: ReadonlyArray<Ty>;
    let ret: Ty;
    let what: string;
    switch (callee.k) {
      case "Never":
      case "Unknown":
        return callee;
      case "Var": {
        params = e.args.map(() => this.#vars.fresh());
        ret = this.#vars.fresh();
        unify(callee, { k: "Fn", params, ret });
        what = "this function";
        break;
      }
      case "Fn":
        params = callee.params;
        ret = callee.ret;
        what =
          e.callee.kind === "Var"
            ? e.callee.name
            : e.callee.kind === "Member"
              ? `operation ${e.callee.name}`
              : "this function";
        break;
      case "Handler":
        params = callee.params;
        ret = { k: "Config", name: callee.name, effect: callee.effect, answer: callee.answer };
        what = callee.name;
        break;
      default:
        this.#report("not-callable", `${formatType(callee)} is not callable`, e.loc);
        return UNKNOWN;
    }
    if (params.length !== e.args.length) {
      this.#report(
        "arity",
        holes
          ? "Invalid partial application: account for every parameter"
          : `${what} expects ${params.length} argument(s), got ${e.args.length}`,
        e.loc,
      );
      return UNKNOWN;
    }
    const rest: Array<Ty> = [];
    let diverges = false;
    args.forEach((arg, i) => {
      const param = params[i] ?? UNKNOWN;
      if (!arg) return void rest.push(param);
      if (prune(arg.ty).k === "Never") diverges = true;
      this.#try(
        "type-mismatch",
        arg.loc,
        () => flow(arg.ty, param),
        `Argument ${i + 1} of ${what}`,
      );
    });
    if (holes) return { k: "Fn", params: rest, ret };
    if (diverges) return NEVER;
    return this.#raiseIfError(ret, cx, e.loc, capture);
  }

  /** `Err(e)` captures an error construction or bound occurrence instead of raising it (§8.2). */
  #err(e: Extract<Ast.Expr, { kind: "Call" }>, cx: Cx): Ty {
    const [arg] = e.args;
    const row = this.#vars.row();
    const result: Ty = { k: "Result", ok: this.#vars.fresh(), err: row };
    if (e.args.length !== 1 || !arg) {
      this.#report(
        "err-operand",
        "Err takes exactly one error operand, written directly (no partial application)",
        e.loc,
      );
      for (const a of e.args) if (a) this.#expr(a, cx);
      return result;
    }
    if (arg.kind !== "Var" && arg.kind !== "Call") {
      this.#expr(arg, cx);
      this.#report(
        "err-operand",
        "Err expects an error construction or a bound error, not a computation",
        arg.loc,
      );
      return result;
    }
    const t = prune(this.#expr(arg, cx, true));
    if (t.k === "Never" || t.k === "Unknown") return result;
    if (t.k === "Var") unify(t, { k: "Error", row });
    else if (t.k === "Error") unifyRows(t.row, row);
    else this.#report("err-operand", `Err expects a declared error, got ${formatType(t)}`, arg.loc);
    return result;
  }

  #with(e: Ast.With, cx: Cx): Ty {
    const impl = prune(this.#expr(e.implementation, cx));
    let effect: string | null = null;
    let answer: Ty | null = null;
    switch (impl.k) {
      case "Config":
        effect = impl.effect;
        answer = impl.answer;
        break;
      case "Handler":
        effect = impl.effect;
        answer = impl.answer;
        if (impl.params.length)
          this.#report(
            "handler",
            `${impl.name} expects ${impl.params.length} configuration argument(s); write ${impl.name}(...)`,
            e.implementation.loc,
          );
        break;
      case "Live":
        effect = impl.effect;
        break;
      case "Never":
      case "Unknown":
        break;
      case "Var":
        this.#incomplete(
          "The implementation supplied here has a generic type; which effect it handles is not checked",
          e.implementation.loc,
        );
        break;
      default:
        this.#report(
          "handler",
          `with expects a configured implementation or live reference, got ${formatType(impl)}`,
          e.implementation.loc,
        );
    }
    const scope = new Scope(cx.scope);
    if (e.alias) scope.define(e.alias, effect ? { k: "Live", effect } : UNKNOWN);
    const body = this.#expr(e.body, { ...cx, scope });
    if (!answer) return body;
    let result: Ty = UNKNOWN;
    this.#try(
      "type-mismatch",
      e.loc,
      () => {
        result = join(this.#vars, body, answer);
      },
      "The handled body and the clauses that do not resume disagree",
    );
    return result;
  }

  #match(e: Ast.Match, cx: Cx): Ty {
    const scrutinee = this.#expr(e.scrutinee, cx);
    let result: Ty = NEVER;
    let patternsOk = true;
    for (const arm of e.arms) {
      const scope = new Scope(cx.scope);
      if (!this.#pattern(arm.pattern, scrutinee, scope, cx.ctors, arm.loc)) patternsOk = false;
      this.#reuse(
        () => "pattern",
        arm.loc,
        () => checkBinders([arm.pattern], arm.loc),
      );
      const body = this.#expr(arm.body, { ...cx, scope });
      this.#try(
        "type-mismatch",
        arm.body.loc,
        () => {
          result = join(this.#vars, result, body);
        },
        "This match arm disagrees with the earlier arms",
      );
    }
    if (!patternsOk || !e.arms.length) return result;
    const ctors = this.#typedCtors(
      [scrutinee],
      e.arms.map((a) => a.pattern),
      cx.ctors,
      e.loc,
    );
    try {
      const { unreachable, missing } = analyzeCoverage(
        e.arms.map((a) => [a.pattern]),
        ctors,
        { literalsAssumedComplete: false, loc: e.loc },
      );
      const [first] = unreachable;
      const arm = first === undefined ? undefined : e.arms[first];
      if (arm)
        this.#report(
          "unreachable",
          `This match arm ${formatPattern(arm.pattern)} is unreachable; earlier arms match first`,
          arm.loc,
        );
      if (missing)
        this.#report(
          "non-exhaustive",
          `This match does not cover ${missing.join(", ")}; add an arm for it or a catch-all _`,
          e.loc,
        );
    } catch (err) {
      if (!(err instanceof TelosError)) throw err;
      this.#report("pattern", err.reason, err.loc ?? e.loc);
    }
    return result;
  }

  // --- patterns ----------------------------------------------------------------------------------------

  /**
   * Constructor families for coverage. Error identities are an open family
   * in src/patterns.ts; when the matched type fixes one error set, its
   * members become a closed family so a missing error case is reported.
   */
  #typedCtors(
    columns: ReadonlyArray<Ty>,
    patterns: ReadonlyArray<Ast.Pattern>,
    sigs: ReadonlyMap<string, CtorSig>,
    loc: Loc,
  ): Constructors {
    const out = new Map<string, ConstructorInfo>();
    for (const [name, sig] of sigs) out.set(name, sig.info);
    const named = new Set<string>();
    const visit = (p: Ast.Pattern): void => {
      if (p.kind === "PCtor") {
        if (sigs.get(p.name)?.error) named.add(p.name);
        p.args.forEach(visit);
      } else if (p.kind === "PTuple") p.items.forEach(visit);
      else if (p.kind === "PAlias") visit(p.pattern);
      else if (p.kind === "POr") p.alternatives.forEach(visit);
    };
    patterns.forEach(visit);
    if (!named.size) return out;
    const rows = new Set<RowVar>();
    const collect = (t: Ty): void => {
      const x = prune(t);
      if (x.k === "Result") {
        rows.add(findRow(x.err));
        collect(x.ok);
      } else if (x.k === "Error") rows.add(findRow(x.row));
      else if (x.k === "Tuple") x.items.forEach(collect);
      else if (x.k === "Option") collect(x.item);
    };
    columns.forEach(collect);
    const [row] = rows;
    if (rows.size !== 1 || !row) {
      this.#incomplete(
        "These patterns name errors from several error sets; whether every error is handled is not checked",
        loc,
      );
      return out;
    }
    const family = `errors ${[...row.names].sort().join(" | ")}`;
    for (const name of row.names) {
      const info = out.get(name);
      if (info) out.set(name, { family, arity: info.arity });
    }
    return out;
  }

  /** Type a pattern against `ty` and bind its names in `scope`. False if it cannot match. */
  #pattern(
    p: Ast.Pattern,
    ty: Ty,
    scope: Scope,
    ctors: ReadonlyMap<string, CtorSig>,
    fallback: Loc,
  ): boolean {
    const loc = "loc" in p ? p.loc : fallback;
    const expect = (t: Ty) =>
      this.#try("pattern", loc, () => unify(ty, t), `Pattern ${formatPattern(p)} cannot match`);
    switch (p.kind) {
      case "PWild":
        return true;
      case "PBind":
        scope.define(p.name, ty);
        return true;
      case "PLit":
        return expect(
          typeof p.value === "bigint" ? INT : typeof p.value === "string" ? STRING : BOOL,
        );
      case "PTuple": {
        const items = p.items.map(() => this.#vars.fresh());
        if (!expect(tuple(items))) return false;
        return p.items.every((item, i) =>
          this.#pattern(item, items[i] ?? UNKNOWN, scope, ctors, loc),
        );
      }
      case "PAlias": {
        const ok = this.#pattern(p.pattern, ty, scope, ctors, loc);
        scope.define(p.name, ty);
        return ok;
      }
      case "POr": {
        const alts = p.alternatives.map((alt) => {
          const s = new Scope(null);
          return { s, ok: this.#pattern(alt, ty, s, ctors, loc) };
        });
        const [first] = alts;
        for (const [name, binding] of first?.s.vars ?? []) {
          for (const other of alts.slice(1)) {
            const b = other.s.vars.get(name);
            if (b)
              this.#try(
                "pattern",
                loc,
                () => unify(binding.ty, b.ty),
                `${name} in the alternatives of ${formatPattern(p)}`,
              );
          }
          scope.define(name, binding.ty);
        }
        return alts.every((a) => a.ok);
      }
      case "PCtor": {
        const sig = ctors.get(p.name);
        if (!sig) {
          this.#report("pattern", `Unknown constructor ${p.name} in a pattern`, p.loc);
          return false;
        }
        if (sig.info.arity !== p.args.length) {
          this.#report(
            "pattern",
            `${p.name} has ${sig.info.arity} field(s) but the pattern gives ${p.args.length}`,
            p.loc,
          );
          return false;
        }
        const { fields, result } = sig.make(this.#vars);
        if (sig.error) {
          const t = prune(ty);
          if (t.k === "Error") {
            if (
              !this.#try(
                "pattern",
                p.loc,
                () => addToRow(t.row, [sig.error ?? p.name]),
                `Pattern ${p.name} can never match`,
              )
            )
              return false;
          } else if (!expect(result)) return false;
        } else if (!expect(result)) return false;
        return p.args.every((a, i) => this.#pattern(a, fields[i] ?? UNKNOWN, scope, ctors, p.loc));
      }
    }
  }
}

// --- helpers -----------------------------------------------------------------------------------------

/** The part of a type that cannot be compared with `==`, if any. */
function incomparable(t: Ty): Ty | null {
  const p = prune(t);
  switch (p.k) {
    case "Fn":
    case "Handler":
    case "Config":
    case "Effect":
    case "Live":
      return p;
    case "Tuple":
      for (const i of p.items) {
        const bad = incomparable(i);
        if (bad) return bad;
      }
      return null;
    case "Result":
      return incomparable(p.ok);
    case "Option":
      return incomparable(p.item);
    default:
      return null;
  }
}

function containsVar(t: Ty): boolean {
  const p = prune(t);
  if (p.k === "Var") return true;
  if (p.k === "Tuple") return p.items.some(containsVar);
  if (p.k === "Result") return containsVar(p.ok);
  if (p.k === "Option") return containsVar(p.item);
  return false;
}

/** Names a declaration's bodies mention (an over-approximation of its global dependencies). */
function mentions(decl: Checked): Set<string> {
  const out = new Set<string>();
  const expr = (e: Ast.Expr): void => {
    switch (e.kind) {
      case "Var":
        out.add(e.name);
        return;
      case "Tuple":
        e.items.forEach(expr);
        return;
      case "Block":
        e.stmts.forEach(stmt);
        return;
      case "Lambda":
        e.body.stmts.forEach(stmt);
        return;
      case "If":
        expr(e.cond);
        expr(e.then);
        if (e.otherwise) expr(e.otherwise);
        return;
      case "Negate":
      case "Propagate":
        expr(e.operand);
        return;
      case "Binary":
        expr(e.left);
        expr(e.right);
        return;
      case "Member":
        expr(e.object);
        return;
      case "Call":
        expr(e.callee);
        for (const a of e.args) if (a) expr(a);
        return;
      case "With":
        expr(e.body);
        expr(e.implementation);
        return;
      case "Match":
        expr(e.scrutinee);
        for (const arm of e.arms) expr(arm.body);
        return;
      default:
        return;
    }
  };
  const stmt = (s: Ast.Stmt): void =>
    expr(s.kind === "Let" ? s.init : s.kind === "Assign" ? s.value : s.expr);
  if (decl.kind === "FnDecl") decl.body.stmts.forEach(stmt);
  else {
    decl.init.forEach(stmt);
    if (decl.kind === "MachineDecl") expr(decl.initial);
    for (const c of decl.clauses) expr(c.body);
  }
  return out;
}

/** Tarjan's algorithm: groups in dependency order (a group after every group it uses). */
function stronglyConnected<T>(
  nodes: ReadonlyArray<T>,
  edges: (n: T) => ReadonlyArray<T>,
): Array<Array<T>> {
  const index = new Map<T, number>();
  const low = new Map<T, number>();
  const stack: Array<T> = [];
  const onStack = new Set<T>();
  const out: Array<Array<T>> = [];
  let next = 0;
  const visit = (v: T): void => {
    index.set(v, next);
    low.set(v, next);
    next++;
    stack.push(v);
    onStack.add(v);
    for (const w of edges(v)) {
      if (!index.has(w)) {
        visit(w);
        low.set(v, Math.min(low.get(v) ?? 0, low.get(w) ?? 0));
      } else if (onStack.has(w)) low.set(v, Math.min(low.get(v) ?? 0, index.get(w) ?? 0));
    }
    if (low.get(v) === index.get(v)) {
      const group: Array<T> = [];
      let w: T | undefined;
      do {
        w = stack.pop();
        if (w === undefined) break;
        onStack.delete(w);
        group.push(w);
      } while (w !== v);
      out.push(group);
    }
  };
  for (const n of nodes) if (!index.has(n)) visit(n);
  return out;
}
