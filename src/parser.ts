import type * as Ast from "./ast.ts";
import { syntaxError, type Loc } from "./errors.ts";
import { tokenize, type Token, type WordType } from "./lexer.ts";

// Recursive-descent parser for the subset documented in README.md.
// Types are parsed into a small tree and kept for host-boundary checks and
// requirement inference; there is no type checker.

const BINARY_PRECEDENCE: Readonly<Record<Ast.BinaryOp, number>> = {
  "||": 1,
  "&&": 2,
  "==": 3,
  "!=": 3,
  "<": 4,
  "<=": 4,
  ">": 4,
  ">=": 4,
  "+": 5,
  "-": 5,
  "*": 6,
};

const isBinaryOp = (value: string): value is Ast.BinaryOp =>
  Object.hasOwn(BINARY_PRECEDENCE, value);

export function parse(source: string): Ast.Program {
  return new Parser(tokenize(source)).program();
}

const UNIT_TYPE: Ast.TypeName = { kind: "TypeName", name: "Unit", args: [] };

class Parser {
  readonly #tokens: ReadonlyArray<Token>;
  readonly #eof: Token;
  #pos = 0;

  constructor(tokens: ReadonlyArray<Token>) {
    this.#tokens = tokens;
    const last = tokens[tokens.length - 1];
    this.#eof = last ?? { type: "eof", value: null, line: 1, col: 1, nl: true };
  }

  // --- token helpers -------------------------------------------------------

  peek(offset = 0): Token {
    return this.#tokens[Math.min(this.#pos + offset, this.#tokens.length - 1)] ?? this.#eof;
  }
  next(): Token {
    const t = this.peek();
    if (t.type !== "eof") this.#pos++;
    return t;
  }
  is(type: Token["type"], value?: string, offset = 0): boolean {
    const t = this.peek(offset);
    return t.type === type && (value === undefined || t.value === value);
  }
  isSym(value: string, offset = 0): boolean {
    return this.is("symbol", value, offset);
  }
  isKw(value: string, offset = 0): boolean {
    return this.is("keyword", value, offset);
  }
  /** Consume a word-like token (identifier, keyword, symbol, ...) and return its text. */
  expect(type: WordType, value?: string): string {
    const t = this.peek();
    if (t.type !== type || (value !== undefined && t.value !== value)) {
      throw syntaxError(`Expected ${value ?? type} but found ${describe(t)}`, t);
    }
    this.next();
    return t.value;
  }
  expectSym(value: string): Loc {
    const loc = this.loc();
    this.expect("symbol", value);
    return loc;
  }
  expectKw(value: string): Loc {
    const loc = this.loc();
    this.expect("keyword", value);
    return loc;
  }
  /** Consume a word token and return its text and position. */
  word(type: WordType): { readonly value: string; readonly loc: Loc } {
    const loc = this.loc();
    return { value: this.expect(type), loc };
  }
  loc(t: Token = this.peek()): Loc {
    return { line: t.line, col: t.col };
  }

  // --- declarations --------------------------------------------------------

  program(): Ast.Program {
    const decls: Array<Ast.Decl> = [];
    while (!this.is("eof")) {
      const t = this.peek();
      if (!t.nl && decls.length > 0) {
        throw syntaxError("Expected a new line before the next declaration", t);
      }
      if (this.isKw("effect")) decls.push(this.effectDecl());
      else if (this.isKw("impl")) decls.push(this.implDecl());
      else if (this.isKw("fn")) decls.push(this.fnDecl());
      // `error` and `machine` are contextual so that existing scripts may keep
      // them as ordinary names.
      else if (this.is("ident", "error") && this.is("upper", undefined, 1))
        decls.push(this.errorDecl());
      else if (this.is("ident", "machine")) decls.push(this.machineDecl());
      else if (this.is("ident", "type")) {
        throw syntaxError("Type declarations are not supported by this prototype", t);
      } else {
        throw syntaxError(
          `Expected a declaration (effect, error, impl, machine or fn) but found ${describe(t)}`,
          t,
        );
      }
    }
    return { kind: "Program", decls };
  }

  effectDecl(): Ast.EffectDecl {
    const start = this.expectKw("effect");
    const name = this.expect("upper");
    if (this.isSym("<")) {
      throw syntaxError("Generic effects are not supported by this prototype", this.peek());
    }
    this.expectSym("=");
    const cases = this.opCases(name);
    if (cases.length === 0) throw syntaxError(`Effect ${name} declares no operations`, start);
    return { kind: "EffectDecl", name, cases, loc: start };
  }

  opCases(name: string): Array<Ast.OpCase> {
    const cases: Array<Ast.OpCase> = [];
    while (this.isSym("|")) {
      this.next();
      if (this.isSym("..")) {
        throw syntaxError(
          "Interface inclusion (| ..Name) is not supported by this prototype",
          this.peek(),
        );
      }
      const caseTok = this.word("upper");
      const params: Array<Ast.OpParam> = [];
      if (this.isSym("(") && !this.peek().nl) {
        this.next();
        while (!this.isSym(")")) {
          // Either `name: Type` or a positional `Type`.
          if (this.is("ident") && this.isSym(":", 1)) {
            const pname = this.expect("ident");
            this.next();
            params.push({ name: pname, type: this.type() });
          } else {
            params.push({ name: null, type: this.type() });
          }
          if (!this.isSym(")")) this.expectSym(",");
        }
        this.expectSym(")");
      }
      let answer: Ast.TypeNode = UNIT_TYPE;
      if (this.isSym("->")) {
        this.next();
        answer = this.type();
      }
      if (cases.some((c) => c.name === caseTok.value)) {
        throw syntaxError(`Duplicate operation ${name}.${caseTok.value}`, caseTok.loc);
      }
      cases.push({ name: caseTok.value, params, answer, loc: caseTok.loc });
    }
    return cases;
  }

  errorDecl(): Ast.ErrorDecl {
    const start = this.loc();
    this.expect("ident", "error");
    const name = this.expect("upper");
    const fields = this.isSym("(") && !this.peek().nl ? this.paramList() : [];
    return { kind: "ErrorDecl", name, fields, loc: start };
  }

  // --- machines (spec §6.5) ------------------------------------------------

  machineDecl(): Ast.MachineDecl {
    const start = this.loc();
    this.expect("ident", "machine");
    if (!this.is("ident")) {
      throw syntaxError(
        `A machine needs a lower-case name, found ${describe(this.peek())}`,
        this.peek(),
      );
    }
    const name = this.expect("ident");
    if (!this.isSym("(")) {
      throw syntaxError(
        `machine ${name} needs a parameter list; write ${name}() for none`,
        this.peek(),
      );
    }
    const params = this.paramList();
    let effect: string | null = null;
    let requires: ReadonlyArray<string> | null = null;
    if (this.isKw("for")) {
      this.next();
      effect = this.expect("upper");
      requires = this.requirements();
    }
    this.expectSym("{");
    let inlineEffect: Ast.EffectDecl | null = null;
    if (this.isKw("effect")) {
      const loc = this.expectKw("effect");
      if (effect !== null) {
        throw syntaxError(
          `machine ${name} implements ${effect}; drop \`for ${effect}\` or the inline \`effect =\``,
          loc,
        );
      }
      effect = name.charAt(0).toUpperCase() + name.slice(1);
      this.expectSym("=");
      const cases = this.opCases(effect);
      if (cases.length === 0) throw syntaxError(`machine ${name} declares no operations`, loc);
      inlineEffect = { kind: "EffectDecl", name: effect, cases, loc };
    }
    if (effect === null) {
      throw syntaxError(
        `machine ${name} needs \`for Effect\` or an inline \`effect =\` declaration`,
        this.peek(),
      );
    }
    if (!(this.is("ident", "state") && this.isSym("=", 1))) {
      throw syntaxError(`Expected \`state =\` but found ${describe(this.peek())}`, this.peek());
    }
    this.next();
    this.next();
    let stateCases: Array<Ast.StateCase> | null = null;
    let stateType: Ast.TypeNode | null = null;
    if (this.isSym("|")) {
      stateCases = [];
      while (this.isSym("|")) {
        this.next();
        const tok = this.word("upper");
        if (stateCases.some((c) => c.name === tok.value)) {
          throw syntaxError(`Duplicate state ${tok.value}`, tok.loc);
        }
        const fields = this.isSym("(") && !this.peek().nl ? this.paramList() : [];
        stateCases.push({ name: tok.value, fields, loc: tok.loc });
      }
    } else {
      stateType = this.type();
    }
    const init: Array<Ast.Stmt> = [];
    while (!(this.is("ident", "initial") && !this.isSym("=", 1))) {
      // A clause (`_, Op` or `State, Op`) or a group (`State {`) before `initial`.
      const clauseAhead =
        this.isSym("_") ||
        (this.is("upper") &&
          (this.isSym(",", 1) || this.isSym("|", 1) || this.isSym("{", 1) || this.isKw("as", 1)));
      if (this.isSym("}") || this.is("eof") || clauseAhead) {
        throw syntaxError(`machine ${name} needs an \`initial\` state`, this.peek());
      }
      init.push(this.statement());
      this.expectNewLine();
    }
    this.next();
    const initial = this.expression();
    this.expectNewLine();
    const clauses: Array<Ast.MachineClause> = [];
    while (!this.isSym("}")) {
      if (this.is("eof")) throw syntaxError(`Unterminated machine ${name}`, this.peek());
      // Each item starts on its own line, so `initial` ends at its line.
      clauses.push(...this.machineItem());
      this.expectNewLine();
    }
    this.expectSym("}");
    if (clauses.length === 0) throw syntaxError(`machine ${name} has no clauses`, start);
    return {
      kind: "MachineDecl",
      name,
      params,
      effect,
      inlineEffect,
      requires,
      stateCases,
      stateType,
      init,
      initial,
      clauses,
      loc: start,
    };
  }

  expectNewLine(): void {
    if (!this.isSym("}") && !this.peek().nl) {
      throw syntaxError(`Expected a new line but found ${describe(this.peek())}`, this.peek());
    }
  }

  /**
   * One machine item: a paired clause `P1 | P2, Op(p, ...) => body`, or a
   * clause group `P1 | P2 { Op(p, ...) => body ... }`, which expands in place
   * to one paired clause per group clause (spec §6.5). After the state
   * pattern, `,` chooses a paired clause and `{` a group.
   */
  machineItem(): Array<Ast.MachineClause> {
    const loc = this.loc();
    const state = this.pattern();
    if (this.isSym(",")) {
      this.next();
      const op = this.operationHead("machine");
      return [{ state, ...op, body: this.expression(), loc, grouped: false }];
    }
    if (!this.isSym("{")) {
      throw syntaxError(
        `Expected ',' (a clause) or '{' (a clause group) after the state pattern, found ${describe(this.peek())}`,
        this.peek(),
      );
    }
    const open = this.expectSym("{");
    if (this.isSym("}")) throw syntaxError("A clause group needs at least one clause", open);
    const clauses: Array<Ast.MachineClause> = [];
    while (!this.isSym("}")) {
      if (this.is("eof")) throw syntaxError("Unterminated clause group", this.peek());
      const clauseLoc = this.loc();
      const form = this.groupClauseForm();
      if (form === "{") throw syntaxError("Clause groups cannot be nested", clauseLoc);
      if (form === ",") {
        throw syntaxError(
          "A group clause takes no state pattern; the group's head is its state",
          clauseLoc,
        );
      }
      const op = this.operationHead("machine");
      clauses.push({ state, ...op, body: this.expression(), loc: clauseLoc, grouped: true });
      this.expectNewLine();
    }
    this.expectSym("}");
    return clauses;
  }

  /** Scan the rest of a group clause's head: `=>`, `{` or `,` at paren depth 0. */
  groupClauseForm(): "=>" | "{" | "," | null {
    let depth = 0;
    for (let k = 0; ; k++) {
      const t = this.peek(k);
      if (t.type === "eof" || (k > 0 && t.nl)) return null;
      if (t.type !== "symbol") continue;
      if (t.value === "(") depth++;
      else if (t.value === ")") depth--;
      else if (depth === 0 && (t.value === "=>" || t.value === "{" || t.value === ","))
        return t.value;
    }
  }

  /**
   * `Op(p, ...) =>` (or `with resume =>` in an impl). The argument patterns
   * may carry `as`; the operation pattern as a whole is a request, not a
   * value, and may not (spec §2.3.6).
   */
  operationHead(where: "machine" | "impl"): {
    readonly op: string;
    readonly patterns: Array<Ast.Pattern>;
    readonly resume: string | null;
  } {
    const opTok = this.peek();
    if (opTok.type !== "upper") {
      throw syntaxError(`Expected an operation but found ${describe(opTok)}`, opTok);
    }
    this.next();
    const patterns: Array<Ast.Pattern> = [];
    if (this.isSym("(") && !this.peek().nl) {
      this.next();
      while (!this.isSym(")")) {
        patterns.push(this.pattern());
        if (!this.isSym(")")) this.expectSym(",");
      }
      this.expectSym(")");
    }
    if (this.isKw("as")) {
      throw syntaxError(
        `An operation pattern cannot take \`as\`; alias its arguments instead, as in ${opTok.value}(x as y)`,
        this.peek(),
      );
    }
    let resume: string | null = null;
    if (this.isKw("with")) {
      if (where === "machine") {
        throw syntaxError(
          "A machine clause cannot take `with resume`; its value is the transition",
          this.peek(),
        );
      }
      this.next();
      resume = this.expect("ident");
    }
    this.expectSym("=>");
    return { op: opTok.value, patterns, resume };
  }

  implDecl(): Ast.ImplDecl {
    const start = this.expectKw("impl");
    const name = this.expect("ident");
    const params = this.paramList();
    this.expectKw("for");
    const effect = this.expect("upper");
    this.expectSym("{");
    const init: Array<Ast.Stmt> = [];
    const clauses: Array<Ast.Clause> = [];
    while (!this.isSym("}")) {
      if (this.atClauseStart()) {
        clauses.push(this.clause());
      } else {
        if (clauses.length > 0) {
          throw syntaxError(
            "Only operation clauses may follow the first clause of an impl",
            this.peek(),
          );
        }
        init.push(this.statement());
      }
      if (!this.isSym("}") && !this.peek().nl) {
        throw syntaxError(`Expected a new line but found ${describe(this.peek())}`, this.peek());
      }
    }
    this.expectSym("}");
    return { kind: "ImplDecl", name, params, effect, init, clauses, loc: start };
  }

  // A clause starts with `Op =>`, `Op with`, `Op(...) =>` or `Op(...) with`.
  atClauseStart(): boolean {
    if (!this.is("upper")) return false;
    let k = 1;
    if (this.isSym("(", k)) {
      let depth = 0;
      for (; ; k++) {
        const t = this.peek(k);
        if (t.type === "eof") return false;
        if (t.type === "symbol" && t.value === "(") depth++;
        if (t.type === "symbol" && t.value === ")") {
          depth--;
          if (depth === 0) {
            k++;
            break;
          }
        }
      }
    }
    // `as` is not valid here; clause() reports it.
    return this.isSym("=>", k) || this.isKw("with", k) || this.isKw("as", k);
  }

  clause(): Ast.Clause {
    const loc = this.loc();
    const { op, patterns, resume } = this.operationHead("impl");
    const body = this.expression();
    return { op, patterns, resume, body, loc };
  }

  // pattern      = alternatives
  // alternatives = aliased { "|" aliased }
  // aliased      = base [ "as" identifier ]   (`as` binds tighter than `|`)
  pattern(): Ast.Pattern {
    const loc = this.loc();
    const first = this.aliasedPattern();
    if (!this.isSym("|")) return first;
    const alternatives = [first];
    while (this.isSym("|")) {
      this.next();
      alternatives.push(this.aliasedPattern());
    }
    return { kind: "POr", alternatives, loc };
  }

  aliasedPattern(): Ast.Pattern {
    const pattern = this.basePattern();
    if (!this.isKw("as")) return pattern;
    const loc = this.expectKw("as");
    if (!this.is("ident")) {
      throw syntaxError(
        `Expected a lower-case name after \`as\` but found ${describe(this.peek())}`,
        this.peek(),
      );
    }
    return { kind: "PAlias", pattern, name: this.expect("ident"), loc };
  }

  basePattern(): Ast.Pattern {
    const t = this.next();
    if (t.type === "symbol" && t.value === "_") return { kind: "PWild" };
    if (t.type === "upper") {
      const args: Array<Ast.Pattern> = [];
      if (this.isSym("(") && !this.peek().nl) {
        this.next();
        while (!this.isSym(")")) {
          args.push(this.pattern());
          if (!this.isSym(")")) this.expectSym(",");
        }
        this.expectSym(")");
      }
      return { kind: "PCtor", name: t.value, args, loc: this.loc(t) };
    }
    if (t.type === "symbol" && t.value === "(") {
      const items: Array<Ast.Pattern> = [];
      while (!this.isSym(")")) {
        items.push(this.pattern());
        if (!this.isSym(")")) this.expectSym(",");
      }
      this.expectSym(")");
      // `()` is the unit pattern: an empty tuple pattern. `(P)` only groups.
      const [only] = items;
      return items.length === 1 && only !== undefined ? only : { kind: "PTuple", items };
    }
    if (t.type === "ident") return { kind: "PBind", name: t.value };
    if (t.type === "int" || t.type === "string") return { kind: "PLit", value: t.value };
    if (t.type === "keyword" && (t.value === "true" || t.value === "false")) {
      return { kind: "PLit", value: t.value === "true" };
    }
    if (t.type === "symbol" && t.value === "-") {
      const n = this.peek();
      if (n.type === "int") {
        this.next();
        return { kind: "PLit", value: -n.value };
      }
    }
    throw syntaxError(`Unsupported pattern ${describe(t)}`, t);
  }

  fnDecl(): Ast.FnDecl {
    const start = this.expectKw("fn");
    const name = this.expect("ident");
    if (this.isSym("<")) {
      throw syntaxError("Generic functions are not supported by this prototype", this.peek());
    }
    const params = this.paramList();
    let ret: Ast.TypeNode | null = null;
    if (this.isSym("->")) {
      this.next();
      ret = this.type();
    }
    const requires = this.requirements();
    const body = this.block();
    return { kind: "FnDecl", requires, name, params, ret, body, loc: start };
  }

  requirements(): ReadonlyArray<string> | null {
    if (!this.isKw("requires")) return null;
    this.next();
    if (this.isSym("_")) {
      this.next();
      return null;
    }
    if (this.isSym("{")) {
      this.next();
      this.expectSym("}");
      return [];
    }
    const names = new Set([this.expect("upper")]);
    while (this.isSym("|")) {
      this.next();
      names.add(this.expect("upper"));
    }
    return [...names];
  }

  paramList(): Array<Ast.Param> {
    this.expectSym("(");
    const params: Array<Ast.Param> = [];
    while (!this.isSym(")")) {
      const name = this.expect("ident");
      let type: Ast.TypeNode | null = null;
      if (this.isSym(":")) {
        this.next();
        type = this.type();
      }
      params.push({ name, type });
      if (!this.isSym(")")) this.expectSym(",");
    }
    this.expectSym(")");
    return params;
  }

  // --- types (parsed, not checked) -----------------------------------------

  type(): Ast.TypeNode {
    let t: Ast.TypeNode;
    if (this.isSym("(")) {
      this.next();
      const items: Array<Ast.TypeNode> = [];
      while (!this.isSym(")")) {
        items.push(this.type());
        if (!this.isSym(")")) this.expectSym(",");
      }
      this.expectSym(")");
      const [only] = items;
      t = items.length === 1 && only !== undefined ? only : { kind: "TypeTuple", items };
    } else if (this.isSym("_")) {
      this.next();
      t = { kind: "TypeHole" };
    } else {
      const name = this.expect("upper");
      if (name === "Effect" && this.isSym("<"))
        throw syntaxError(
          "Use a direct result type and requires instead of Effect<...>",
          this.peek(),
        );
      const args: Array<Ast.TypeNode> = [];
      if (this.isSym("<")) {
        this.next();
        while (!this.isSym(">")) {
          args.push(this.typeUnion());
          if (!this.isSym(">")) this.expectSym(",");
        }
        this.expectSym(">");
      }
      t = { kind: "TypeName", name, args };
    }
    while (this.isSym("?")) {
      this.next();
      t = { kind: "TypeName", name: "Option", args: [t] };
    }
    return t;
  }

  // `A | B` inside type arguments: error alternatives or requirement rows.
  typeUnion(): Ast.TypeNode {
    const first = this.typeRowItem();
    const items: Array<Ast.TypeNode> = [first];
    while (this.isSym("|")) {
      this.next();
      items.push(this.typeRowItem());
    }
    return items.length === 1 ? first : { kind: "TypeUnion", items };
  }

  typeRowItem(): Ast.TypeNode {
    if (this.isSym("..")) {
      throw syntaxError("Row spreads are not supported by this prototype", this.peek());
    }
    return this.type();
  }

  // --- statements and blocks -----------------------------------------------

  block(): Ast.Block {
    const open = this.expectSym("{");
    const stmts = this.blockBody();
    this.expectSym("}");
    return { kind: "Block", stmts, loc: open };
  }

  blockBody(): Array<Ast.Stmt> {
    const stmts: Array<Ast.Stmt> = [];
    while (!this.isSym("}")) {
      if (this.is("eof")) throw syntaxError("Unterminated block", this.peek());
      stmts.push(this.statement());
      if (!this.isSym("}") && !this.peek().nl) {
        throw syntaxError(`Expected a new line but found ${describe(this.peek())}`, this.peek());
      }
    }
    return stmts;
  }

  statement(): Ast.Stmt {
    const t = this.peek();
    const loc = this.loc(t);
    if (this.isKw("let") || this.isKw("mut")) {
      const mutable = this.next().value === "mut";
      let name: string;
      if (this.isSym("_")) {
        if (mutable) throw syntaxError("mut requires a name", this.peek());
        this.next();
        name = "_";
      } else {
        name = this.expect("ident");
      }
      let type: Ast.TypeNode | undefined;
      if (this.isSym(":")) {
        this.next();
        type = this.type();
      }
      this.expectSym("=");
      const init = this.expression();
      return type
        ? { kind: "Let", name, mutable, type, init, loc }
        : { kind: "Let", name, mutable, init, loc };
    }
    if (this.is("ident") && this.isSym("=", 1)) {
      const name = this.expect("ident");
      this.next();
      const value = this.expression();
      return { kind: "Assign", name, value, loc };
    }
    if (this.is("ident", "return") || this.is("ident", "break") || this.is("ident", "loop")) {
      throw syntaxError(`'${String(t.value)}' is not supported by this prototype`, t);
    }
    return { kind: "ExprStmt", expr: this.expression(), loc };
  }

  // --- expressions ---------------------------------------------------------

  readonly #grouped = new WeakSet<Ast.Expr>();

  expression(): Ast.Expr {
    let left = this.binary(0);
    while (this.isSym("|>") || this.isSym("<|") || this.isSym("->") || this.isSym("<-")) {
      const op = this.next();
      const loc = this.loc(op);
      const stage = this.binary(0);
      const call = stage.kind === "Call" && !this.#grouped.has(stage) ? stage : null;
      const args = [...(call?.args ?? [])];
      const delayed = op.value === "->" || op.value === "<-";
      const hole = args.indexOf(null);
      if (hole !== -1 && (delayed || args.lastIndexOf(null) !== hole)) {
        throw syntaxError(
          delayed
            ? "Closure pipe stages cannot have immediate holes"
            : "A value pipe can fill only one hole",
          op,
        );
      }
      // Lower before evaluation: a closure wraps the whole chain so far.
      // A value pipe needs an inaccessible temporary even for last-slot insertion.
      const name = "#input";
      const input: Ast.Expr = delayed
        ? {
            kind: "Lambda",
            params: [],
            requires: null,
            ret: null,
            body: { kind: "Block", stmts: [{ kind: "ExprStmt", expr: left, loc }], loc },
            loc,
          }
        : { kind: "Var", name, loc };
      if (hole !== -1) args[hole] = input;
      else if (op.value === "|>" || op.value === "->") args.unshift(input);
      else args.push(input);
      const invoke: Ast.Expr = { kind: "Call", callee: call?.callee ?? stage, args, loc };
      left = delayed
        ? invoke
        : {
            kind: "Block",
            loc,
            stmts: [
              { kind: "Let", name, mutable: false, init: left, loc },
              { kind: "ExprStmt", expr: invoke, loc },
            ],
          };
    }
    while (this.isKw("with")) {
      const loc = this.expectKw("with");
      const implementation = this.postfix();
      let alias = null;
      if (this.isKw("as")) {
        this.next();
        alias = this.expect("ident");
      }
      left = { kind: "With", body: left, implementation, alias, loc };
    }
    return left;
  }

  binary(minPrec: number): Ast.Expr {
    let left = this.unary();
    for (;;) {
      const t = this.peek();
      if (t.type !== "symbol" || t.nl) break;
      const op = t.value;
      if (!isBinaryOp(op)) break;
      const prec = BINARY_PRECEDENCE[op];
      if (prec <= minPrec) break;
      this.next();
      const right = this.binary(prec);
      left = { kind: "Binary", op, left, right, loc: this.loc(t) };
    }
    return left;
  }

  unary(): Ast.Expr {
    const t = this.peek();
    if (this.isSym("-")) {
      this.next();
      return { kind: "Negate", operand: this.unary(), loc: this.loc(t) };
    }
    return this.postfix();
  }

  postfix(): Ast.Expr {
    let expr = this.primary();
    for (;;) {
      const t = this.peek();
      if (t.nl) break;
      if (this.isSym(".")) {
        this.next();
        const nameTok = this.peek();
        if (nameTok.type !== "upper" && nameTok.type !== "ident") {
          throw syntaxError(`Expected a member name but found ${describe(nameTok)}`, nameTok);
        }
        this.next();
        expr = { kind: "Member", object: expr, name: nameTok.value, loc: this.loc(nameTok) };
      } else if (this.isSym("(")) {
        this.next();
        const args: Array<Ast.Expr | null> = [];
        while (!this.isSym(")")) {
          if (this.isSym("_")) {
            this.next();
            args.push(null);
          } else args.push(this.expression());
          if (!this.isSym(")")) this.expectSym(",");
        }
        this.expectSym(")");
        expr = { kind: "Call", callee: expr, args, loc: this.loc(t) };
      } else if (this.isSym("!")) {
        this.next();
        expr = { kind: "Propagate", operand: expr, loc: this.loc(t) };
      } else if (this.isSym("?")) {
        throw syntaxError("The absence suffix ? is not supported by this prototype", t);
      } else {
        break;
      }
    }
    return expr;
  }

  primary(): Ast.Expr {
    const t = this.peek();
    const loc = this.loc(t);
    switch (t.type) {
      case "int":
        this.next();
        return { kind: "Int", value: t.value, loc };
      case "string":
        this.next();
        return { kind: "Str", value: t.value, loc };
      case "ident":
      case "upper":
        this.next();
        return { kind: "Var", name: t.value, loc };
      case "keyword":
        if (t.value === "true" || t.value === "false") {
          this.next();
          return { kind: "Bool", value: t.value === "true", loc };
        }
        if (t.value === "if") return this.ifExpr();
        if (t.value === "match") return this.matchExpr();
        if (t.value === "fn") return this.lambda();
        break;
      case "symbol":
        if (t.value === "(") return this.parenthesized();
        if (t.value === "{") return this.block();
        break;
      case "eof":
        break;
    }
    throw syntaxError(`Unexpected ${describe(t)}`, t);
  }

  parenthesized(): Ast.Expr {
    const open = this.expectSym("(");
    if (this.isSym(")")) {
      this.next();
      return { kind: "Unit", loc: open };
    }
    const first = this.expression();
    const items: Array<Ast.Expr> = [first];
    while (this.isSym(",")) {
      this.next();
      items.push(this.expression());
    }
    this.expectSym(")");
    if (items.length === 1) {
      this.#grouped.add(first);
      return first;
    }
    return { kind: "Tuple", items, loc: open };
  }

  ifExpr(): Ast.If {
    const loc = this.expectKw("if");
    const cond = this.expression();
    const then = this.block();
    let otherwise: Ast.Block | Ast.If | null = null;
    if (this.isKw("else")) {
      this.next();
      otherwise = this.isKw("if") ? this.ifExpr() : this.block();
    }
    return { kind: "If", cond, then, otherwise, loc };
  }

  // `match scrutinee { pattern => body ... }`, one arm per line.
  matchExpr(): Ast.Match {
    const loc = this.expectKw("match");
    const scrutinee = this.expression();
    const open = this.expectSym("{");
    if (this.isSym("}")) throw syntaxError("A match needs at least one arm", open);
    const arms: Array<Ast.MatchArm> = [];
    while (!this.isSym("}")) {
      if (this.is("eof")) throw syntaxError("Unterminated match", this.peek());
      const armLoc = this.loc();
      const pattern = this.pattern();
      if (this.isKw("if")) {
        throw syntaxError("Match guards are not supported by this prototype", this.peek());
      }
      this.expectSym("=>");
      arms.push({ pattern, body: this.expression(), loc: armLoc });
      this.expectNewLine();
    }
    this.expectSym("}");
    return { kind: "Match", scrutinee, arms, loc };
  }

  lambda(): Ast.Lambda {
    const loc = this.expectKw("fn");
    const params = this.paramList();
    let ret: Ast.TypeNode | null = null;
    if (this.isSym("->")) {
      this.next();
      ret = this.type();
    }
    const requires = this.requirements();
    const body = this.block();
    return { kind: "Lambda", params, ret, body, requires, loc };
  }
}

function describe(t: Token): string {
  if (t.type === "eof") return "end of input";
  if (t.type === "string") return `string "${t.value}"`;
  return `'${String(t.value)}'`;
}
