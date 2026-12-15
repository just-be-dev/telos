// Static types for the checker (src/check/checker.ts). Plain mutable data:
// type variables and error-row variables are union-find cells with levels for
// let-generalization of top-level declarations (Hindley–Milner style).
//
// Error rows are sets of declared error names. A row from an annotation is
// `fixed` (closed); an inferred row grows as failures and `Err` constructions
// flow into it. Widening a fixed row into a wider one is allowed where the
// spec allows it (§8.3.2): arguments, returns and clause answers.

export class TVar {
  static #next = 0;
  readonly id = TVar.#next++;
  ref: Ty | null = null;
  level: number;
  constructor(level: number) {
    this.level = level;
  }
}

export class RowVar {
  static #next = 0;
  readonly id = RowVar.#next++;
  link: RowVar | null = null;
  names: Set<string>;
  fixed: boolean;
  level: number;
  constructor(names: Set<string>, fixed: boolean, level: number) {
    this.names = names;
    this.fixed = fixed;
    this.level = level;
  }
}

export type Ty =
  | { readonly k: "Int" }
  | { readonly k: "String" }
  | { readonly k: "Bool" }
  | { readonly k: "Unit" }
  /** No value: a failure, or an unreachable branch. */
  | { readonly k: "Never" }
  | { readonly k: "Tuple"; readonly items: ReadonlyArray<Ty> }
  | { readonly k: "Result"; readonly ok: Ty; readonly err: RowVar }
  | { readonly k: "Option"; readonly item: Ty }
  /** A reified error occurrence; only `Err(...)` and patterns hold one without raising it. */
  | { readonly k: "Error"; readonly row: RowVar }
  | { readonly k: "Fn"; readonly params: ReadonlyArray<Ty>; readonly ret: Ty }
  /** The private state of a machine (`state = | A | B(x: T)`). */
  | { readonly k: "State"; readonly machine: string }
  /** An effect name used as a value: `Bank.Withdraw` selects through the default route. */
  | { readonly k: "Effect"; readonly effect: string }
  /** A live installation reference (`with h as r`, or a parameter typed with an effect name). */
  | { readonly k: "Live"; readonly effect: string }
  /** An `impl` or `machine` before configuration. `answer` is the installation answer of `with resume` clauses. */
  | {
      readonly k: "Handler";
      readonly name: string;
      readonly effect: string;
      readonly params: ReadonlyArray<Ty>;
      readonly answer: Ty | null;
    }
  /** A configured implementation, ready for `with`. */
  | {
      readonly k: "Config";
      readonly name: string;
      readonly effect: string;
      readonly answer: Ty | null;
    }
  | { readonly k: "Var"; readonly v: TVar }
  /** Not checked. Always introduced together with an `incomplete` or `error` diagnostic. */
  | { readonly k: "Unknown" };

export const INT: Ty = { k: "Int" };
export const STRING: Ty = { k: "String" };
export const BOOL: Ty = { k: "Bool" };
export const UNIT: Ty = { k: "Unit" };
export const NEVER: Ty = { k: "Never" };
export const UNKNOWN: Ty = { k: "Unknown" };

export const tuple = (items: ReadonlyArray<Ty>): Ty =>
  items.length ? { k: "Tuple", items } : UNIT;

// --- variables -------------------------------------------------------------------

export class Vars {
  level = 0;
  fresh(): Ty {
    return { k: "Var", v: new TVar(this.level) };
  }
  row(names: Iterable<string> = [], fixed = false): RowVar {
    return new RowVar(new Set(names), fixed, this.level);
  }
}

export function prune(t: Ty): Ty {
  while (t.k === "Var" && t.v.ref) t = t.v.ref;
  return t;
}

export function findRow(r: RowVar): RowVar {
  while (r.link) r = r.link;
  return r;
}

// --- errors raised by unification -----------------------------------------------------

/** A failed constraint; the checker turns it into a located diagnostic. */
export class Mismatch {
  readonly message: string;
  constructor(message: string) {
    this.message = message;
  }
}

const rowText = (names: Iterable<string>): string => {
  const list = [...names].sort();
  return list.length ? list.join(" | ") : "Never";
};

export function formatRow(r: RowVar): string {
  return rowText(findRow(r).names);
}

// --- rows ----------------------------------------------------------------------------

function lowerRowLevel(r: RowVar, level: number): void {
  const root = findRow(r);
  if (root.level > level) root.level = level;
}

/** Equate two rows (invariant positions). An inferred row may grow into a fixed one. */
export function unifyRows(a: RowVar, b: RowVar): void {
  const x = findRow(a);
  const y = findRow(b);
  if (x === y) return;
  if (x.fixed && y.fixed) {
    const same = x.names.size === y.names.size && [...x.names].every((n) => y.names.has(n));
    if (!same) throw new Mismatch(`error sets differ: ${rowText(x.names)} vs ${rowText(y.names)}`);
    y.link = x;
    return;
  }
  const [keep, gone] = y.fixed ? [y, x] : [x, y];
  if (keep.fixed) {
    const extra = [...gone.names].filter((n) => !keep.names.has(n));
    if (extra.length)
      throw new Mismatch(
        `${rowText(extra)} is not in the declared error set ${rowText(keep.names)}`,
      );
  } else for (const n of gone.names) keep.names.add(n);
  keep.level = Math.min(keep.level, gone.level);
  gone.link = keep;
}

/** Let `actual` flow into `expected`, widening allowed (§8.3.2). */
export function flowRow(actual: RowVar, expected: RowVar): void {
  const a = findRow(actual);
  const e = findRow(expected);
  if (a === e) return;
  if (e.fixed) {
    const extra = [...a.names].filter((n) => !e.names.has(n));
    if (extra.length)
      throw new Mismatch(`${rowText(extra)} is not in the declared error set ${rowText(e.names)}`);
    // An inferred row that flows into a declared one is bounded by it.
    if (!a.fixed) unifyRows(a, e);
    return;
  }
  if (a.fixed) {
    for (const n of a.names) e.names.add(n);
    lowerRowLevel(e, a.level);
    return;
  }
  unifyRows(a, e);
}

/** Add failures to an inferred row, or check them against a fixed one. */
export function addToRow(r: RowVar, names: Iterable<string>): void {
  const root = findRow(r);
  const extra = [...names].filter((n) => !root.names.has(n));
  if (!extra.length) return;
  if (root.fixed)
    throw new Mismatch(`${rowText(extra)} is not in the declared error set ${rowText(root.names)}`);
  for (const n of extra) root.names.add(n);
}

// --- types -----------------------------------------------------------------------------

function occursAdjust(v: TVar, t: Ty): void {
  const p = prune(t);
  switch (p.k) {
    case "Var":
      if (p.v === v) throw new Mismatch("a value would need an infinite type");
      if (p.v.level > v.level) p.v.level = v.level;
      return;
    case "Tuple":
      p.items.forEach((i) => occursAdjust(v, i));
      return;
    case "Result":
      occursAdjust(v, p.ok);
      lowerRowLevel(p.err, v.level);
      return;
    case "Option":
      occursAdjust(v, p.item);
      return;
    case "Error":
      lowerRowLevel(p.row, v.level);
      return;
    case "Fn":
      p.params.forEach((i) => occursAdjust(v, i));
      occursAdjust(v, p.ret);
      return;
    case "Handler":
      p.params.forEach((i) => occursAdjust(v, i));
      if (p.answer) occursAdjust(v, p.answer);
      return;
    case "Config":
      if (p.answer) occursAdjust(v, p.answer);
      return;
    default:
      return;
  }
}

function bindVar(v: TVar, t: Ty): void {
  const p = prune(t);
  if (p.k === "Var" && p.v === v) return;
  occursAdjust(v, p);
  v.ref = p;
}

const mismatch = (actual: Ty, expected: Ty): Mismatch =>
  new Mismatch(`expected ${formatType(expected)}, found ${formatType(actual)}`);

type Mode = "unify" | "flow";

/**
 * `unify` equates two types. `flow` lets a value of type `actual` be used
 * where `expected` is required: `Never` flows anywhere and result error rows
 * may widen. Everything else is invariant.
 */
function relate(actual: Ty, expected: Ty, mode: Mode): void {
  const a = prune(actual);
  const e = prune(expected);
  if (a === e) return;
  if (a.k === "Unknown" || e.k === "Unknown") return;
  if (a.k === "Var") return bindVar(a.v, e);
  if (e.k === "Var") {
    // `Never` carries no information about the expected type.
    if (mode === "flow" && a.k === "Never") return;
    return bindVar(e.v, a);
  }
  if (mode === "flow" && a.k === "Never") return;
  const fail = () => mismatch(a, e);
  switch (a.k) {
    case "Int":
    case "String":
    case "Bool":
    case "Unit":
    case "Never":
      if (e.k !== a.k) throw fail();
      return;
    case "Tuple":
      if (e.k !== "Tuple" || e.items.length !== a.items.length) throw fail();
      a.items.forEach((t, i) => relateIn(t, e.items[i] ?? UNKNOWN, mode, a, e));
      return;
    case "Result":
      if (e.k !== "Result") throw fail();
      relateIn(a.ok, e.ok, mode, a, e);
      try {
        if (mode === "flow") flowRow(a.err, e.err);
        else unifyRows(a.err, e.err);
      } catch (m) {
        if (m instanceof Mismatch)
          throw new Mismatch(`${m.message} (expected ${formatType(e)}, found ${formatType(a)})`);
        throw m;
      }
      return;
    case "Option":
      if (e.k !== "Option") throw fail();
      relateIn(a.item, e.item, mode, a, e);
      return;
    case "Error":
      if (e.k !== "Error") throw fail();
      if (mode === "flow") flowRow(a.row, e.row);
      else unifyRows(a.row, e.row);
      return;
    case "Fn":
      if (e.k !== "Fn") throw fail();
      if (e.params.length !== a.params.length)
        throw new Mismatch(
          `expected a function of ${e.params.length} argument(s), found one of ${a.params.length}`,
        );
      a.params.forEach((t, i) => relateIn(t, e.params[i] ?? UNKNOWN, "unify", a, e));
      relateIn(a.ret, e.ret, mode, a, e);
      return;
    case "State":
      if (e.k !== "State" || e.machine !== a.machine) throw fail();
      return;
    case "Effect":
    case "Live":
      // A namespace and a live reference select the same operations.
      if ((e.k !== "Effect" && e.k !== "Live") || e.effect !== a.effect) throw fail();
      return;
    case "Handler":
      if (e.k !== "Handler" || e.name !== a.name) throw fail();
      a.params.forEach((t, i) => relateIn(t, e.params[i] ?? UNKNOWN, "unify", a, e));
      if (a.answer && e.answer) relateIn(a.answer, e.answer, "unify", a, e);
      return;
    case "Config":
      if (e.k !== "Config" || e.name !== a.name) throw fail();
      if (a.answer && e.answer) relateIn(a.answer, e.answer, "unify", a, e);
      return;
  }
}

function relateIn(actual: Ty, expected: Ty, mode: Mode, outerA: Ty, outerE: Ty): void {
  try {
    relate(actual, expected, mode);
  } catch (m) {
    if (m instanceof Mismatch && !m.message.includes("(expected "))
      throw new Mismatch(
        `${m.message} (expected ${formatType(outerE)}, found ${formatType(outerA)})`,
      );
    throw m;
  }
}

export const unify = (a: Ty, b: Ty): void => relate(a, b, "unify");
export const flow = (actual: Ty, expected: Ty): void => relate(actual, expected, "flow");

/**
 * The common type of two branches. `Never` gives way to the other branch.
 * Two results join their error rows into a fresh inferred row.
 */
export function join(vars: Vars, a: Ty, b: Ty): Ty {
  const x = prune(a);
  const y = prune(b);
  if (x.k === "Never") return y;
  if (y.k === "Never") return x;
  if (x.k === "Result" && y.k === "Result") {
    unify(x.ok, y.ok);
    const rx = findRow(x.err);
    const ry = findRow(y.err);
    if (rx === ry) return x;
    if (!rx.fixed && !ry.fixed) {
      unifyRows(rx, ry);
      return x;
    }
    const merged = vars.row([...rx.names, ...ry.names]);
    if (!rx.fixed) unifyRows(rx, merged);
    if (!ry.fixed) unifyRows(ry, merged);
    return { k: "Result", ok: x.ok, err: merged };
  }
  unify(x, y);
  return x;
}

// --- schemes -----------------------------------------------------------------------------

/** A generalized type: variables deeper than `level` are copied on each use. */
export interface Scheme {
  readonly level: number;
  readonly ty: Ty;
}

export const mono = (ty: Ty): Scheme => ({ level: Number.POSITIVE_INFINITY, ty });

export function instantiate(vars: Vars, scheme: Scheme): Ty {
  const tmap = new Map<TVar, Ty>();
  const rmap = new Map<RowVar, RowVar>();
  const row = (r: RowVar): RowVar => {
    const root = findRow(r);
    if (root.fixed || root.level <= scheme.level) return root;
    let copy = rmap.get(root);
    if (!copy) {
      copy = vars.row(root.names);
      rmap.set(root, copy);
    }
    return copy;
  };
  const go = (t: Ty): Ty => {
    const p = prune(t);
    switch (p.k) {
      case "Var": {
        if (p.v.level <= scheme.level) return p;
        let copy = tmap.get(p.v);
        if (!copy) {
          copy = vars.fresh();
          tmap.set(p.v, copy);
        }
        return copy;
      }
      case "Tuple":
        return { k: "Tuple", items: p.items.map(go) };
      case "Result":
        return { k: "Result", ok: go(p.ok), err: row(p.err) };
      case "Option":
        return { k: "Option", item: go(p.item) };
      case "Error":
        return { k: "Error", row: row(p.row) };
      case "Fn":
        return { k: "Fn", params: p.params.map(go), ret: go(p.ret) };
      case "Handler":
        return { ...p, params: p.params.map(go), answer: p.answer && go(p.answer) };
      case "Config":
        return { ...p, answer: p.answer && go(p.answer) };
      default:
        return p;
    }
  };
  return go(scheme.ty);
}

// --- printing ------------------------------------------------------------------------------

export function formatType(t: Ty, names: Map<TVar, string> = new Map()): string {
  const go = (x: Ty): string => {
    const p = prune(x);
    switch (p.k) {
      case "Int":
      case "String":
      case "Bool":
      case "Never":
        return p.k;
      case "Unit":
        return "()";
      case "Unknown":
        return "?unchecked";
      case "Tuple":
        return `(${p.items.map(go).join(", ")})`;
      case "Result":
        return `Result<${go(p.ok)}, ${formatRow(p.err)}>`;
      case "Option":
        return `${go(p.item)}?`;
      case "Error":
        return `error ${formatRow(p.row)}`;
      case "Fn":
        return `fn(${p.params.map(go).join(", ")}) -> ${go(p.ret)}`;
      case "State":
        return `state of ${p.machine}`;
      case "Effect":
        return `effect ${p.effect}`;
      case "Live":
        return p.effect;
      case "Handler":
        return `${p.name}(${p.params.map(go).join(", ")}) for ${p.effect}`;
      case "Config":
        return `${p.name}(…) for ${p.effect}`;
      case "Var": {
        let n = names.get(p.v);
        if (!n) {
          n = names.size < 26 ? `'${String.fromCharCode(97 + names.size)}` : `'t${names.size}`;
          names.set(p.v, n);
        }
        return n;
      }
    }
  };
  return go(t);
}

/** True when the type, once resolved, mentions `Unknown`. */
export function hasUnknown(t: Ty): boolean {
  const p = prune(t);
  switch (p.k) {
    case "Unknown":
      return true;
    case "Tuple":
      return p.items.some(hasUnknown);
    case "Result":
      return hasUnknown(p.ok);
    case "Option":
      return hasUnknown(p.item);
    case "Fn":
      return p.params.some(hasUnknown) || hasUnknown(p.ret);
    case "Handler":
      return p.params.some(hasUnknown) || (p.answer !== null && hasUnknown(p.answer));
    case "Config":
      return p.answer !== null && hasUnknown(p.answer);
    default:
      return false;
  }
}
