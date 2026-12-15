// Patterns shared by `match` (spec §2.3), `impl` clauses and machine clauses
// (§6.5): matching, the binding rules of alias and or-patterns (§2.3.6), and
// the usefulness and exhaustiveness checks of §2.3.4.
//
// The prototype has no type checker, so coverage reasons from the patterns
// alone. A position's constructor family is read from the constructors its
// patterns name. Families with a known signature (`Ok`/`Err`, a machine's
// states, `Bool`, `()`, tuples) are checked exactly. Error identities are an
// open family here (the error set of a position is not known without types),
// and `Int`/`String` literals are infinite. Each check rejects only what it
// can prove: an open family counts as complete when looking for a missing
// case and as incomplete when looking for an unreachable one. Anything that
// slips through is a runtime defect at dispatch ("no arm", "no transition").

import type * as Ast from "./ast.ts";
import { runtimeError, type Loc } from "./errors.ts";
import {
  Constructor,
  ERROR_FAMILY,
  Tuple,
  UNIT,
  Variant,
  valuesEqual,
  type Env,
  type Value,
} from "./values.ts";

export interface ConstructorInfo {
  readonly family: string;
  readonly arity: number;
}

/** Constructor names visible to patterns, with their family and field count. */
export type Constructors = ReadonlyMap<string, ConstructorInfo>;

/** What matching needs: a way to resolve a constructor name. */
export interface ConstructorLookup {
  get(name: string): ConstructorInfo | undefined;
}

/**
 * Resolve pattern constructors through the lexical environment: `Ok`, `Err`,
 * `error` declarations and, inside a machine, its private states. Used by
 * `match`, whose static check ran against the same names at load.
 */
export function envConstructors(env: Env): ConstructorLookup {
  return {
    get(name) {
      const value = env.lookup(name)?.value;
      if (value instanceof Constructor) return { family: value.family, arity: value.arity };
      if (value instanceof Variant && value.fields.length === 0)
        return { family: value.family, arity: 0 };
      return undefined;
    },
  };
}

// --- matching ----------------------------------------------------------------------

/** Match `value` against `pattern`, extending `env` with its binders, or return null. */
export function matchPattern(
  pattern: Ast.Pattern,
  value: Value,
  env: Env,
  ctors: ConstructorLookup,
): Env | null {
  switch (pattern.kind) {
    case "PWild":
      return env;
    case "PBind":
      return env.define(pattern.name, value);
    case "PLit":
      return valuesEqual(pattern.value, value) ? env : null;
    case "PAlias": {
      // Bound once the whole subpattern has matched; matching evaluates nothing.
      const out = matchPattern(pattern.pattern, value, env, ctors);
      return out && out.define(pattern.name, value);
    }
    case "POr": {
      for (const alternative of pattern.alternatives) {
        const out = matchPattern(alternative, value, env, ctors);
        if (out) return out;
      }
      return null;
    }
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

/** Match a sequence of patterns against a sequence of values, left to right. */
export function matchAll(
  patterns: ReadonlyArray<Ast.Pattern>,
  values: ReadonlyArray<Value>,
  env: Env,
  ctors: ConstructorLookup,
): Env | null {
  let out: Env | null = env;
  for (let i = 0; i < patterns.length && out; i++) {
    const p = patterns[i];
    if (p) out = matchPattern(p, values[i], out, ctors);
  }
  return out;
}

// --- binders ------------------------------------------------------------------------

/**
 * The names a pattern binds, in order, for one alternative. Rejects
 * alternatives that bind different names and duplicates inside one
 * alternative (§2.3.6).
 */
export function binders(pattern: Ast.Pattern, loc: Loc | null): Array<string> {
  switch (pattern.kind) {
    case "PWild":
    case "PLit":
      return [];
    case "PBind":
      return [pattern.name];
    case "PAlias":
      return [...binders(pattern.pattern, loc), pattern.name];
    case "PTuple":
      return pattern.items.flatMap((p) => binders(p, loc));
    case "PCtor":
      return pattern.args.flatMap((p) => binders(p, loc));
    case "POr": {
      const sets = pattern.alternatives.map((p) => {
        const names = binders(p, loc);
        rejectDuplicates(names, loc);
        return names;
      });
      const [first = [], ...rest] = sets;
      const key = (names: ReadonlyArray<string>) => [...names].sort().join(", ");
      for (const names of rest) {
        if (key(names) !== key(first)) {
          throw runtimeError(
            `The alternatives of a pattern must bind the same names: {${key(first)}} vs {${key(names)}}`,
            pattern.loc,
          );
        }
      }
      return first;
    }
  }
}

function rejectDuplicates(names: ReadonlyArray<string>, loc: Loc | null): void {
  const seen = new Set<string>();
  for (const name of names) {
    if (seen.has(name)) {
      throw runtimeError(`${name} is bound twice in one pattern; use a different name`, loc);
    }
    seen.add(name);
  }
}

/**
 * Check the patterns of one arm or clause taken as a whole (a machine
 * clause's state and argument patterns together): a name is bound at most
 * once per alternative. Returns the bound names.
 */
export function checkBinders(patterns: ReadonlyArray<Ast.Pattern>, loc: Loc | null): string[] {
  const names = patterns.flatMap((p) => binders(p, loc));
  rejectDuplicates(names, loc);
  return names;
}

/** Check that every constructor a pattern names exists and gets its fields. */
export function checkPattern(pattern: Ast.Pattern, ctors: ConstructorLookup): void {
  switch (pattern.kind) {
    case "PTuple":
      for (const p of pattern.items) checkPattern(p, ctors);
      return;
    case "PAlias":
      checkPattern(pattern.pattern, ctors);
      return;
    case "POr":
      for (const p of pattern.alternatives) checkPattern(p, ctors);
      return;
    case "PCtor": {
      const ctor = ctors.get(pattern.name);
      if (!ctor)
        throw runtimeError(`Unknown constructor ${pattern.name} in a pattern`, pattern.loc);
      if (ctor.arity !== pattern.args.length) {
        throw runtimeError(
          `${pattern.name} has ${ctor.arity} field(s) but the pattern gives ${pattern.args.length}`,
          pattern.loc,
        );
      }
      for (const p of pattern.args) checkPattern(p, ctors);
      return;
    }
    default:
      return;
  }
}

/** The alternatives of a pattern with aliases removed, flattening nested or-patterns. */
export function topAlternatives(pattern: Ast.Pattern): Array<Ast.Pattern> {
  if (pattern.kind === "PAlias") return topAlternatives(pattern.pattern);
  if (pattern.kind === "POr") return pattern.alternatives.flatMap(topAlternatives);
  return [pattern];
}

export function formatPattern(pattern: Ast.Pattern): string {
  switch (pattern.kind) {
    case "PWild":
      return "_";
    case "PBind":
      return pattern.name;
    case "PLit":
      return typeof pattern.value === "string" ? JSON.stringify(pattern.value) : `${pattern.value}`;
    case "PAlias": {
      const inner = formatPattern(pattern.pattern);
      return `${pattern.pattern.kind === "POr" ? `(${inner})` : inner} as ${pattern.name}`;
    }
    case "POr":
      return pattern.alternatives.map(formatPattern).join(" | ");
    case "PTuple":
      return `(${pattern.items.map(formatPattern).join(", ")})`;
    case "PCtor":
      return pattern.args.length
        ? `${pattern.name}(${pattern.args.map(formatPattern).join(", ")})`
        : pattern.name;
  }
}

// --- coverage (§2.3.4) ----------------------------------------------------------------

interface Head {
  readonly family: string;
  readonly key: string;
  readonly label: string;
  readonly arity: number;
}
type Norm =
  | { readonly k: "wild" }
  | (Head & { readonly k: "ctor"; readonly args: ReadonlyArray<Norm> })
  | { readonly k: "or"; readonly alts: ReadonlyArray<Norm> };

const WILD: Norm = { k: "wild" };
const wilds = (n: number): Array<Norm> => Array.from({ length: n }, () => WILD);

const INFINITE = new Set(["Int", "String"]);

interface Mode {
  /** Treat open and infinite families as complete over the cases written. */
  readonly assumeOpenComplete: boolean;
  readonly assumeLiteralsComplete: boolean;
}

class Coverage {
  readonly #ctors: Constructors;
  readonly #loc: Loc | null;
  constructor(ctors: Constructors, loc: Loc | null) {
    this.#ctors = ctors;
    this.#loc = loc;
  }

  normalize(p: Ast.Pattern): Norm {
    switch (p.kind) {
      case "PWild":
      case "PBind":
        return WILD;
      case "PAlias":
        // Aliases do not change what a pattern matches.
        return this.normalize(p.pattern);
      case "POr":
        return { k: "or", alts: p.alternatives.map((a) => this.normalize(a)) };
      case "PLit": {
        const v = p.value;
        const family = typeof v === "bigint" ? "Int" : typeof v === "string" ? "String" : "Bool";
        const label = typeof v === "string" ? JSON.stringify(v) : `${v}`;
        return { k: "ctor", family, key: label, label, arity: 0, args: [] };
      }
      case "PTuple":
        return p.items.length
          ? {
              k: "ctor",
              family: `tuple/${p.items.length}`,
              key: "tuple",
              label: "",
              arity: p.items.length,
              args: p.items.map((i) => this.normalize(i)),
            }
          : { k: "ctor", family: "Unit", key: "()", label: "()", arity: 0, args: [] };
      case "PCtor": {
        const info = this.#ctors.get(p.name);
        const arity = info?.arity ?? p.args.length;
        return {
          k: "ctor",
          family: info?.family ?? `unknown ${p.name}`,
          key: p.name,
          label: p.name,
          arity,
          args: p.args.map((a) => this.normalize(a)),
        };
      }
    }
  }

  /** The complete list of cases of a family, or null when open or infinite. */
  signature(family: string, mode: Mode, written: ReadonlyArray<Head>): ReadonlyArray<Head> | null {
    if (family === "Bool")
      return ["true", "false"].map((key) => ({ family, key, label: key, arity: 0 }));
    if (family === "Unit" || family.startsWith("tuple/")) return written.slice(0, 1);
    const open = family === ERROR_FAMILY || INFINITE.has(family);
    if (open) {
      const assume = INFINITE.has(family) ? mode.assumeLiteralsComplete : mode.assumeOpenComplete;
      return assume ? written : null;
    }
    const out: Array<Head> = [];
    for (const [key, info] of this.#ctors)
      if (info.family === family) out.push({ family, key, label: key, arity: info.arity });
    return out;
  }

  /** The constructors heading the first column, checking they share one family. */
  heads(rows: ReadonlyArray<ReadonlyArray<Norm>>, extra: Norm | undefined): Array<Head> {
    const out = new Map<string, Head>();
    let family: string | null = null;
    const visit = (p: Norm | undefined): void => {
      if (!p || p.k === "wild") return;
      if (p.k === "or") {
        p.alts.forEach(visit);
        return;
      }
      if (family !== null && family !== p.family) {
        const other = [...out.values()][0];
        throw runtimeError(
          `Patterns of different kinds in one position: ${other?.label || "(…)"} and ${p.label || "(…)"}`,
          this.#loc,
        );
      }
      family = p.family;
      if (!out.has(p.key)) out.set(p.key, p);
    };
    for (const row of rows) visit(row[0]);
    visit(extra);
    return [...out.values()];
  }

  expand(rows: ReadonlyArray<ReadonlyArray<Norm>>): Array<ReadonlyArray<Norm>> {
    const out: Array<ReadonlyArray<Norm>> = [];
    for (const row of rows) {
      const [h, ...rest] = row;
      if (h?.k === "or") out.push(...this.expand(h.alts.map((a) => [a, ...rest])));
      else out.push(row);
    }
    return out;
  }

  specialize(rows: ReadonlyArray<ReadonlyArray<Norm>>, c: Head): Array<ReadonlyArray<Norm>> {
    const out: Array<ReadonlyArray<Norm>> = [];
    for (const row of this.expand(rows)) {
      const [h, ...rest] = row;
      if (!h) continue;
      if (h.k === "wild") out.push([...wilds(c.arity), ...rest]);
      else if (h.k === "ctor" && h.key === c.key) out.push([...h.args, ...rest]);
    }
    return out;
  }

  defaults(rows: ReadonlyArray<ReadonlyArray<Norm>>): Array<ReadonlyArray<Norm>> {
    return this.expand(rows).flatMap(([h, ...rest]) => (h?.k === "wild" ? [rest] : []));
  }

  /** A value vector `q` matches but no row does (Maranget's usefulness), or null. */
  useful(
    rows: ReadonlyArray<ReadonlyArray<Norm>>,
    q: ReadonlyArray<Norm>,
    mode: Mode,
  ): Array<Norm> | null {
    const [h, ...rest] = q;
    if (!h) return rows.length === 0 ? [] : null;
    if (h.k === "or") {
      for (const alt of h.alts) {
        const w = this.useful(rows, [alt, ...rest], mode);
        if (w) return w;
      }
      return null;
    }
    const heads = this.heads(rows, h);
    const rebuild = (c: Head, w: Array<Norm>): Array<Norm> => [
      { k: "ctor", ...c, args: w.slice(0, c.arity) },
      ...w.slice(c.arity),
    ];
    if (h.k === "ctor") {
      const w = this.useful(this.specialize(rows, h), [...h.args, ...rest], mode);
      return w && rebuild(h, w);
    }
    const first = heads[0];
    const sig = first ? this.signature(first.family, mode, heads) : null;
    const complete = sig !== null && sig.every((c) => heads.some((x) => x.key === c.key));
    if (complete) {
      for (const c of sig) {
        const w = this.useful(this.specialize(rows, c), [...wilds(c.arity), ...rest], mode);
        if (w) return rebuild(c, w);
      }
      return null;
    }
    const w = this.useful(this.defaults(rows), rest, mode);
    if (!w) return null;
    const missing = sig?.find((c) => !heads.some((x) => x.key === c.key));
    return [missing ? { k: "ctor", ...missing, args: wilds(missing.arity) } : WILD, ...w];
  }
}

function formatNorm(p: Norm): string {
  if (p.k === "wild") return "_";
  if (p.k === "or") return p.alts.map(formatNorm).join(" | ");
  if (p.family.startsWith("tuple/")) return `(${p.args.map(formatNorm).join(", ")})`;
  return p.arity ? `${p.label}(${p.args.map(formatNorm).join(", ")})` : p.label;
}

export interface CoverageResult {
  /** Indexes of rows that no value can reach, because earlier rows match first. */
  readonly unreachable: ReadonlyArray<number>;
  /** One uncovered value vector, formatted per column, or null when covered. */
  readonly missing: ReadonlyArray<string> | null;
}

/**
 * Usefulness and exhaustiveness for rows of patterns (one row per arm or
 * clause, one column per matched position). `literalsAssumedComplete`
 * leaves uncovered `Int`/`String` literals to dispatch, which machines use
 * for operation arguments and literal states.
 */
export function analyzeCoverage(
  rows: ReadonlyArray<ReadonlyArray<Ast.Pattern>>,
  ctors: Constructors,
  options: { readonly literalsAssumedComplete: boolean; readonly loc: Loc | null },
): CoverageResult {
  const cov = new Coverage(ctors, options.loc);
  const width = rows[0]?.length ?? 0;
  const norm = rows.map((r) => r.map((p) => cov.normalize(p)));
  const reach: Mode = { assumeOpenComplete: false, assumeLiteralsComplete: false };
  const unreachable: Array<number> = [];
  norm.forEach((row, i) => {
    if (!cov.useful(norm.slice(0, i), row, reach)) unreachable.push(i);
  });
  const exhaust: Mode = {
    assumeOpenComplete: true,
    assumeLiteralsComplete: options.literalsAssumedComplete,
  };
  const witness = cov.useful(norm, wilds(width), exhaust);
  return { unreachable, missing: witness && witness.map(formatNorm) };
}

// --- `match` (§2.2, §2.3.4) -----------------------------------------------------------

/**
 * Load-time checks for one `match`: its constructors exist, each arm binds
 * a name once and its alternatives agree, no arm is unreachable, and no
 * value of the families its patterns name is left uncovered. `Int` and
 * `String` literals are infinite here: matching them needs a catch-all arm.
 */
export function checkMatch(node: Ast.Match, ctors: Constructors): void {
  for (const arm of node.arms) {
    checkPattern(arm.pattern, ctors);
    checkBinders([arm.pattern], arm.loc);
  }
  const { unreachable, missing } = analyzeCoverage(
    node.arms.map((a) => [a.pattern]),
    ctors,
    { literalsAssumedComplete: false, loc: node.loc },
  );
  const [first] = unreachable;
  const arm = first === undefined ? undefined : node.arms[first];
  if (arm) {
    throw runtimeError(
      `This match arm ${formatPattern(arm.pattern)} is unreachable; earlier arms match first`,
      arm.loc,
    );
  }
  if (missing) {
    throw runtimeError(
      `This match does not cover ${missing.join(", ")}; add an arm for it or a catch-all _`,
      node.loc,
    );
  }
}

/** Run `checkMatch` on every `match` in a statement list or expression, lambdas included. */
export function checkMatches(node: Ast.Expr | ReadonlyArray<Ast.Stmt>, ctors: Constructors): void {
  const stmt = (s: Ast.Stmt): void =>
    expr(s.kind === "Let" ? s.init : s.kind === "Assign" ? s.value : s.expr);
  const expr = (e: Ast.Expr): void => {
    switch (e.kind) {
      case "Int":
      case "Str":
      case "Bool":
      case "Unit":
      case "Var":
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
        checkMatch(e, ctors);
        expr(e.scrutinee);
        for (const arm of e.arms) expr(arm.body);
        return;
    }
  };
  if ("kind" in node) expr(node);
  else node.forEach(stmt);
}
