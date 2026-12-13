import { tokenize } from "./lexer.js";
import { syntaxError } from "./errors.js";

// Recursive-descent parser for the subset documented in README.md.
// Types are parsed into a small tree and kept for host-boundary checks and
// workflow classification; there is no type checker.

const BINARY_PRECEDENCE = {
  "||": 1,
  "&&": 2,
  "==": 3, "!=": 3,
  "<": 4, "<=": 4, ">": 4, ">=": 4,
  "+": 5, "-": 5,
  "*": 6,
};

export function parse(source) {
  return new Parser(tokenize(source)).program();
}

class Parser {
  constructor(tokens) {
    this.tokens = tokens;
    this.pos = 0;
  }

  // --- token helpers -------------------------------------------------------

  peek(offset = 0) {
    return this.tokens[Math.min(this.pos + offset, this.tokens.length - 1)];
  }
  next() {
    const t = this.peek();
    if (t.type !== "eof") this.pos++;
    return t;
  }
  is(type, value, offset = 0) {
    const t = this.peek(offset);
    return t.type === type && (value === undefined || t.value === value);
  }
  isSym(value, offset = 0) {
    return this.is("symbol", value, offset);
  }
  isKw(value, offset = 0) {
    return this.is("keyword", value, offset);
  }
  expect(type, value) {
    const t = this.peek();
    if (t.type !== type || (value !== undefined && t.value !== value)) {
      throw syntaxError(`Expected ${value ?? type} but found ${describe(t)}`, t);
    }
    return this.next();
  }
  expectSym(value) {
    return this.expect("symbol", value);
  }
  loc(t = this.peek()) {
    return { line: t.line, col: t.col };
  }

  // --- declarations --------------------------------------------------------

  program() {
    const decls = [];
    while (!this.is("eof")) {
      const t = this.peek();
      if (!t.nl && decls.length > 0) throw syntaxError("Expected a new line before the next declaration", t);
      if (this.isKw("effect")) decls.push(this.effectDecl());
      else if (this.isKw("impl")) decls.push(this.implDecl());
      else if (this.isKw("fn")) decls.push(this.fnDecl());
      else if (this.is("ident", "type")) {
        throw syntaxError("Type declarations are not supported by this prototype", t);
      } else {
        throw syntaxError(`Expected a declaration (effect, impl or fn) but found ${describe(t)}`, t);
      }
    }
    return { kind: "Program", decls };
  }

  effectDecl() {
    const start = this.expect("keyword", "effect");
    const name = this.expect("upper").value;
    if (this.isSym("<")) throw syntaxError("Generic effects are not supported by this prototype", this.peek());
    this.expectSym("=");
    const cases = [];
    while (this.isSym("|")) {
      this.next();
      if (this.isSym("..")) throw syntaxError("Interface inclusion (| ..Name) is not supported by this prototype", this.peek());
      const caseTok = this.expect("upper");
      const params = [];
      if (this.isSym("(") && !this.peek().nl) {
        this.next();
        while (!this.isSym(")")) {
          // Either `name: Type` or a positional `Type`.
          if (this.is("ident") && this.isSym(":", 1)) {
            const pname = this.next().value;
            this.next();
            params.push({ name: pname, type: this.type() });
          } else {
            params.push({ name: null, type: this.type() });
          }
          if (!this.isSym(")")) this.expectSym(",");
        }
        this.expectSym(")");
      }
      let answer = { kind: "TypeName", name: "Unit", args: [] };
      if (this.isSym("->")) {
        this.next();
        answer = this.type();
      }
      if (cases.some((c) => c.name === caseTok.value)) {
        throw syntaxError(`Duplicate operation ${name}.${caseTok.value}`, caseTok);
      }
      cases.push({ name: caseTok.value, params, answer, loc: this.loc(caseTok) });
    }
    if (cases.length === 0) throw syntaxError(`Effect ${name} declares no operations`, start);
    return { kind: "EffectDecl", name, cases, loc: this.loc(start) };
  }

  implDecl() {
    const start = this.expect("keyword", "impl");
    const name = this.expect("ident").value;
    const params = this.paramList();
    this.expect("keyword", "for");
    const effect = this.expect("upper").value;
    if (this.is("ident", "requires")) throw syntaxError("requires clauses are not supported by this prototype", this.peek());
    this.expectSym("{");
    const init = [];
    const clauses = [];
    while (!this.isSym("}")) {
      if (this.atClauseStart()) {
        clauses.push(this.clause());
      } else {
        if (clauses.length > 0) {
          throw syntaxError("Only operation clauses may follow the first clause of an impl", this.peek());
        }
        init.push(this.statement());
      }
      if (!this.isSym("}") && !this.peek().nl) {
        throw syntaxError(`Expected a new line but found ${describe(this.peek())}`, this.peek());
      }
    }
    this.expectSym("}");
    return { kind: "ImplDecl", name, params, effect, init, clauses, loc: this.loc(start) };
  }

  // A clause starts with `Op =>`, `Op with`, `Op(...) =>` or `Op(...) with`.
  atClauseStart() {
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
    return this.isSym("=>", k) || this.isKw("with", k);
  }

  clause() {
    const opTok = this.expect("upper");
    const patterns = [];
    if (this.isSym("(")) {
      this.next();
      while (!this.isSym(")")) {
        patterns.push(this.pattern());
        if (!this.isSym(")")) this.expectSym(",");
      }
      this.expectSym(")");
    }
    let resume = null;
    if (this.isKw("with")) {
      this.next();
      resume = this.expect("ident").value;
    }
    this.expectSym("=>");
    const body = this.expression();
    return { op: opTok.value, patterns, resume, body, loc: this.loc(opTok) };
  }

  pattern() {
    const t = this.peek();
    if (this.isSym("_")) {
      this.next();
      return { kind: "PWild" };
    }
    if (this.is("ident")) return { kind: "PBind", name: this.next().value };
    if (this.is("int")) return { kind: "PLit", value: this.next().value };
    if (this.is("string")) return { kind: "PLit", value: this.next().value };
    if (this.isKw("true") || this.isKw("false")) return { kind: "PLit", value: this.next().value === "true" };
    if (this.isSym("-") && this.is("int", undefined, 1)) {
      this.next();
      return { kind: "PLit", value: -this.next().value };
    }
    throw syntaxError(`Unsupported pattern ${describe(t)}`, t);
  }

  fnDecl() {
    const start = this.expect("keyword", "fn");
    const name = this.expect("ident").value;
    if (this.isSym("<")) throw syntaxError("Generic functions are not supported by this prototype", this.peek());
    const params = this.paramList();
    let ret = null;
    if (this.isSym("->")) {
      this.next();
      ret = this.type();
    }
    const body = this.block();
    return { kind: "FnDecl", name, params, ret, body, loc: this.loc(start) };
  }

  paramList() {
    this.expectSym("(");
    const params = [];
    while (!this.isSym(")")) {
      const name = this.expect("ident").value;
      let type = null;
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

  type() {
    let t;
    if (this.isSym("(")) {
      this.next();
      const items = [];
      while (!this.isSym(")")) {
        items.push(this.type());
        if (!this.isSym(")")) this.expectSym(",");
      }
      this.expectSym(")");
      t = items.length === 1 ? items[0] : { kind: "TypeTuple", items };
    } else if (this.isSym("_")) {
      this.next();
      t = { kind: "TypeHole" };
    } else {
      const name = this.expect("upper").value;
      const args = [];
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
  typeUnion() {
    const items = [this.typeRowItem()];
    while (this.isSym("|")) {
      this.next();
      items.push(this.typeRowItem());
    }
    return items.length === 1 ? items[0] : { kind: "TypeUnion", items };
  }

  typeRowItem() {
    if (this.isSym("..")) throw syntaxError("Row spreads are not supported by this prototype", this.peek());
    return this.type();
  }

  // --- statements and blocks -----------------------------------------------

  block() {
    const open = this.expectSym("{");
    const stmts = this.blockBody();
    this.expectSym("}");
    return { kind: "Block", stmts, loc: this.loc(open) };
  }

  blockBody() {
    const stmts = [];
    while (!this.isSym("}")) {
      if (this.is("eof")) throw syntaxError("Unterminated block", this.peek());
      stmts.push(this.statement());
      if (!this.isSym("}") && !this.peek().nl) {
        throw syntaxError(`Expected a new line but found ${describe(this.peek())}`, this.peek());
      }
    }
    return stmts;
  }

  statement() {
    const t = this.peek();
    if (this.isKw("let") || this.isKw("mut")) {
      const mutable = this.next().value === "mut";
      let name;
      if (this.isSym("_")) {
        if (mutable) throw syntaxError("mut requires a name", this.peek());
        this.next();
        name = "_";
      } else {
        name = this.expect("ident").value;
      }
      if (this.isSym(":")) {
        this.next();
        this.type();
      }
      this.expectSym("=");
      const init = this.expression();
      return { kind: "Let", name, mutable, init, loc: this.loc(t) };
    }
    if (this.is("ident") && this.isSym("=", 1)) {
      const name = this.next().value;
      this.next();
      const value = this.expression();
      return { kind: "Assign", name, value, loc: this.loc(t) };
    }
    if (this.is("ident", "return") || this.is("ident", "break") || this.is("ident", "loop")) {
      throw syntaxError(`'${t.value}' is not supported by this prototype`, t);
    }
    return { kind: "ExprStmt", expr: this.expression(), loc: this.loc(t) };
  }

  // --- expressions ---------------------------------------------------------

  expression(noTrailing = false) {
    return this.binary(0, noTrailing);
  }

  binary(minPrec, noTrailing) {
    let left = this.unary(noTrailing);
    for (; ;) {
      const t = this.peek();
      if (t.type !== "symbol" || t.nl) break;
      if (t.value === "|>") throw syntaxError("Pipelines (|>) are not supported by this prototype", t);
      const prec = BINARY_PRECEDENCE[t.value];
      if (prec === undefined || prec <= minPrec) break;
      if (left.kind === "Run" && !left.parenthesized) {
        throw syntaxError("Parenthesize the execution before applying an operator, e.g. (run work) + 1", t);
      }
      this.next();
      const right = this.binary(prec, noTrailing);
      if (right.kind === "Run" && !right.parenthesized && this.peek().type === "symbol" && BINARY_PRECEDENCE[this.peek().value] && !this.peek().nl) {
        throw syntaxError("Parenthesize the execution before applying an operator", this.peek());
      }
      left = { kind: "Binary", op: t.value, left, right, loc: this.loc(t) };
    }
    return left;
  }

  unary(noTrailing) {
    const t = this.peek();
    if (this.isSym("-")) {
      this.next();
      return { kind: "Negate", operand: this.unary(noTrailing), loc: this.loc(t) };
    }
    if (this.isKw("run")) {
      this.next();
      // The operand is a primary expression with its selections, calls and
      // trailing closures (spec §3.3).
      const operand = this.postfix(noTrailing);
      if (this.isSym("!") || this.isSym("?")) {
        throw syntaxError("Propagation suffixes (! and ?) are not supported by this prototype", this.peek());
      }
      return { kind: "Run", operand, loc: this.loc(t) };
    }
    return this.postfix(noTrailing);
  }

  postfix(noTrailing) {
    let expr = this.primary();
    for (; ;) {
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
        const args = [];
        while (!this.isSym(")")) {
          if (this.isSym("_") && (this.isSym(",", 1) || this.isSym(")", 1))) {
            throw syntaxError("Partial application with _ is not supported by this prototype", this.peek());
          }
          args.push(this.expression());
          if (!this.isSym(")")) this.expectSym(",");
        }
        this.expectSym(")");
        let trailing = null;
        if (!noTrailing && this.isSym("{") && !this.peek().nl) trailing = this.trailingBlock();
        expr = { kind: "Call", callee: expr, args, trailing, loc: this.loc(t) };
      } else if (this.isSym("!") || this.isSym("?")) {
        throw syntaxError("Propagation suffixes (! and ?) are not supported by this prototype", t);
      } else {
        break;
      }
    }
    return expr;
  }

  // `{ stmts }` or `{ a, b => stmts }` supplying the final argument (spec §3, §4).
  trailingBlock() {
    const open = this.expectSym("{");
    const params = [];
    let k = 0;
    let hasParams = false;
    while (this.is("ident", undefined, k)) {
      if (this.isSym("=>", k + 1)) {
        hasParams = true;
        break;
      }
      if (!this.isSym(",", k + 1)) break;
      k += 2;
    }
    if (hasParams) {
      for (; ;) {
        params.push({ name: this.expect("ident").value, type: null });
        if (this.isSym("=>")) break;
        this.expectSym(",");
      }
      this.expectSym("=>");
    }
    const stmts = this.blockBody();
    this.expectSym("}");
    return { kind: "Lambda", params, body: { kind: "Block", stmts, loc: this.loc(open) }, trailing: true, loc: this.loc(open) };
  }

  primary() {
    const t = this.peek();
    switch (t.type) {
      case "int":
        this.next();
        return { kind: "Int", value: t.value, loc: this.loc(t) };
      case "string":
        this.next();
        return { kind: "Str", value: t.value, loc: this.loc(t) };
      case "ident":
      case "upper":
        this.next();
        return { kind: "Var", name: t.value, loc: this.loc(t) };
      case "keyword":
        if (t.value === "true" || t.value === "false") {
          this.next();
          return { kind: "Bool", value: t.value === "true", loc: this.loc(t) };
        }
        if (t.value === "if") return this.ifExpr();
        if (t.value === "fn") return this.lambda();
        break;
      case "symbol":
        if (t.value === "(") return this.parenthesized();
        if (t.value === "{") return this.block();
        if (t.value === "|>") throw syntaxError("Pipelines (|>) are not supported by this prototype", t);
        if (t.value === "_") throw syntaxError("Partial application with _ is not supported by this prototype", t);
        break;
    }
    throw syntaxError(`Unexpected ${describe(t)}`, t);
  }

  parenthesized() {
    const open = this.expectSym("(");
    if (this.isSym(")")) {
      this.next();
      return { kind: "Unit", loc: this.loc(open) };
    }
    const items = [this.expression()];
    while (this.isSym(",")) {
      this.next();
      items.push(this.expression());
    }
    this.expectSym(")");
    if (items.length === 1) {
      const inner = items[0];
      return inner.kind === "Run" ? { ...inner, parenthesized: true } : inner;
    }
    return { kind: "Tuple", items, loc: this.loc(open) };
  }

  ifExpr() {
    const t = this.expect("keyword", "if");
    // Trailing blocks are disabled in the condition so that `if f(x) {` reads
    // the brace as the branch, not as a callback.
    const cond = this.expression(true);
    const then = this.block();
    let otherwise = null;
    if (this.isKw("else")) {
      this.next();
      otherwise = this.isKw("if") ? this.ifExpr() : this.block();
    }
    return { kind: "If", cond, then, otherwise, loc: this.loc(t) };
  }

  lambda() {
    const t = this.expect("keyword", "fn");
    const params = this.paramList();
    let ret = null;
    if (this.isSym("->")) {
      this.next();
      ret = this.type();
    }
    const body = this.block();
    return { kind: "Lambda", params, ret, body, trailing: false, loc: this.loc(t) };
  }
}

function describe(t) {
  if (t.type === "eof") return "end of input";
  if (t.type === "string") return `string "${t.value}"`;
  return `'${t.value}'`;
}
