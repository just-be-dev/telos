// Syntax tree produced by the parser. Plain readonly objects discriminated by
// `kind`; nothing here depends on the runtime.

import type { Loc } from "./errors.ts";

// --- types (parsed, not checked) ---------------------------------------------

export interface TypeName {
  readonly kind: "TypeName";
  readonly name: string;
  readonly args: ReadonlyArray<TypeNode>;
}
export interface TypeTuple {
  readonly kind: "TypeTuple";
  readonly items: ReadonlyArray<TypeNode>;
}
export interface TypeHole {
  readonly kind: "TypeHole";
}
export interface TypeUnion {
  readonly kind: "TypeUnion";
  readonly items: ReadonlyArray<TypeNode>;
}
export type TypeNode = TypeName | TypeTuple | TypeHole | TypeUnion;

// --- patterns ------------------------------------------------------------------

export type Literal = bigint | string | boolean;

export type Pattern =
  | { readonly kind: "PWild" }
  | { readonly kind: "PBind"; readonly name: string }
  | { readonly kind: "PLit"; readonly value: Literal }
  | { readonly kind: "PTuple"; readonly items: ReadonlyArray<Pattern> }
  // `Locked` or `Authenticated(account)`: a machine state, `Ok`/`Err` or an error.
  | {
      readonly kind: "PCtor";
      readonly name: string;
      readonly args: ReadonlyArray<Pattern>;
      readonly loc: Loc;
    }
  // `P as name` (spec §2.3.6): match `P` and bind the whole matched value.
  | { readonly kind: "PAlias"; readonly pattern: Pattern; readonly name: string; readonly loc: Loc }
  // `P1 | P2`: the first alternative that matches; all bind the same names.
  | { readonly kind: "POr"; readonly alternatives: ReadonlyArray<Pattern>; readonly loc: Loc };

// --- expressions -----------------------------------------------------------------

export interface Param {
  readonly name: string;
  readonly type: TypeNode | null;
}

export interface Block {
  readonly kind: "Block";
  readonly stmts: ReadonlyArray<Stmt>;
  readonly loc: Loc;
}

export interface Lambda {
  readonly kind: "Lambda";
  readonly params: ReadonlyArray<Param>;
  readonly ret: TypeNode | null;
  readonly body: Block;
  readonly requires: ReadonlyArray<string> | null;
  readonly loc: Loc;
}

export interface If {
  readonly kind: "If";
  readonly cond: Expr;
  readonly then: Block;
  readonly otherwise: Block | If | null;
  readonly loc: Loc;
}

export interface With {
  readonly kind: "With";
  readonly body: Expr;
  readonly implementation: Expr;
  readonly alias: string | null;
  readonly loc: Loc;
}

/** `pattern => body`: one arm of a `match`. */
export interface MatchArm {
  readonly pattern: Pattern;
  readonly body: Expr;
  readonly loc: Loc;
}

export interface Match {
  readonly kind: "Match";
  readonly scrutinee: Expr;
  readonly arms: ReadonlyArray<MatchArm>;
  readonly loc: Loc;
}

export type BinaryOp = "||" | "&&" | "==" | "!=" | "<" | "<=" | ">" | ">=" | "+" | "-" | "*";

export type Expr =
  | { readonly kind: "Int"; readonly value: bigint; readonly loc: Loc }
  | { readonly kind: "Str"; readonly value: string; readonly loc: Loc }
  | { readonly kind: "Bool"; readonly value: boolean; readonly loc: Loc }
  | { readonly kind: "Unit"; readonly loc: Loc }
  | { readonly kind: "Tuple"; readonly items: ReadonlyArray<Expr>; readonly loc: Loc }
  | { readonly kind: "Var"; readonly name: string; readonly loc: Loc }
  | Block
  | Lambda
  | If
  | { readonly kind: "Negate"; readonly operand: Expr; readonly loc: Loc }
  | {
      readonly kind: "Binary";
      readonly op: BinaryOp;
      readonly left: Expr;
      readonly right: Expr;
      readonly loc: Loc;
    }
  | { readonly kind: "Member"; readonly object: Expr; readonly name: string; readonly loc: Loc }
  // Postfix `!`: unwrap `Ok(v)` or leave the enclosing completion with `Err(e)`.
  | { readonly kind: "Propagate"; readonly operand: Expr; readonly loc: Loc }
  | {
      readonly kind: "Call";
      readonly callee: Expr;
      // A null argument is a partial application hole.
      readonly args: ReadonlyArray<Expr | null>;
      readonly loc: Loc;
    }
  | With
  | Match;

// --- statements --------------------------------------------------------------------

export type Stmt =
  | {
      readonly kind: "Let";
      readonly name: string;
      readonly mutable: boolean;
      /** `let x: T = ...`: not checked when running; the static checker checks it. */
      readonly type?: TypeNode;
      readonly init: Expr;
      readonly loc: Loc;
    }
  | { readonly kind: "Assign"; readonly name: string; readonly value: Expr; readonly loc: Loc }
  | { readonly kind: "ExprStmt"; readonly expr: Expr; readonly loc: Loc };

// --- declarations --------------------------------------------------------------------

export interface OpParam {
  readonly name: string | null;
  readonly type: TypeNode;
}

export interface OpCase {
  readonly name: string;
  readonly params: ReadonlyArray<OpParam>;
  readonly answer: TypeNode;
  readonly loc: Loc;
}

export interface EffectDecl {
  readonly kind: "EffectDecl";
  readonly name: string;
  readonly cases: ReadonlyArray<OpCase>;
  readonly loc: Loc;
}

export interface Clause {
  readonly op: string;
  readonly patterns: ReadonlyArray<Pattern>;
  readonly resume: string | null;
  readonly body: Expr;
  readonly loc: Loc;
}

export interface ImplDecl {
  readonly kind: "ImplDecl";
  readonly name: string;
  readonly params: ReadonlyArray<Param>;
  readonly effect: string;
  readonly init: ReadonlyArray<Stmt>;
  readonly clauses: ReadonlyArray<Clause>;
  readonly loc: Loc;
}

export interface FnDecl {
  readonly requires: ReadonlyArray<string> | null;
  readonly kind: "FnDecl";
  readonly name: string;
  readonly params: ReadonlyArray<Param>;
  readonly ret: TypeNode | null;
  readonly body: Block;
  readonly loc: Loc;
}

// `error Name` or `error Name(field: T, ...)`: a nominal error constructor.
export interface ErrorDecl {
  readonly kind: "ErrorDecl";
  readonly name: string;
  readonly fields: ReadonlyArray<Param>;
  readonly loc: Loc;
}

// --- machines (spec §6.5) -----------------------------------------------------------

/** `| Authenticated(account: Account)`: one case of a machine's private state. */
export interface StateCase {
  readonly name: string;
  readonly fields: ReadonlyArray<Param>;
  readonly loc: Loc;
}

/**
 * `P1 | P2, Op(p, ...) => body`. A clause group `Head { Op(p) => body ... }`
 * is expanded by the parser into one such clause per group clause, in source
 * order, each with the group's head as its state pattern.
 */
export interface MachineClause {
  /** The state pattern; alternatives are a `POr`. */
  readonly state: Pattern;
  readonly op: string;
  readonly patterns: ReadonlyArray<Pattern>;
  readonly body: Expr;
  readonly loc: Loc;
  /** True when the clause came from a clause group (diagnostics name the head). */
  readonly grouped: boolean;
}

export interface MachineDecl {
  readonly kind: "MachineDecl";
  readonly name: string;
  readonly params: ReadonlyArray<Param>;
  /** The implemented effect's name. */
  readonly effect: string;
  /**
   * The inline form's `effect = | Op ...`, which declares the effect named
   * after the machine. It stays inside the machine so that `decls` lists the
   * source's declarations; `declarationsInScope` adds it to the global scope.
   */
  readonly inlineEffect: EffectDecl | null;
  /** Optional `requires` bound after `for E`; null when inferred. */
  readonly requires: ReadonlyArray<string> | null;
  /** `state = | A | B(x: T)`: private constructors. Null for `state = T`. */
  readonly stateCases: ReadonlyArray<StateCase> | null;
  readonly stateType: TypeNode | null;
  /** Setup statements between `state` and `initial`. */
  readonly init: ReadonlyArray<Stmt>;
  readonly initial: Expr;
  readonly clauses: ReadonlyArray<MachineClause>;
  readonly loc: Loc;
}

export type Decl = EffectDecl | ImplDecl | FnDecl | ErrorDecl | MachineDecl;

export interface Program {
  readonly kind: "Program";
  readonly decls: ReadonlyArray<Decl>;
}
