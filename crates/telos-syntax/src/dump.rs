//! A one-line-per-declaration S-expression rendering of a [`Program`].
//!
//! It exists to compare this parser with the TypeScript reference, whose trees the
//! frozen corpus fixture (`tests/fixtures/corpus.txt`) records in this format, and
//! with the Tree-sitter grammar (`tree-sitter-telos/scripts/check-fixtures.mjs`, through
//! the `dump` example). It prints what the reference's tree
//! holds, so it leaves out what only this tree has (most spans, `requires _` apart
//! from no `requires`, the group span of a machine clause) and prints a missing
//! operation answer as `Unit`. A node that the reference gives a `loc` prints it as
//! `@line:col` (UTF-16 column), taken from [`Expr::anchor`] or [`Pattern::anchor`].
//!
//! The format, by example: `(fn main @1:1 (params (x Int) (y -)) - - (block @1:21 ...))`.
//! `-` is an absent optional part, `_` a wildcard, hole or type hole; strings and
//! string literals are JSON.

use std::fmt::Write;

use telos_core::{Source, Span};

use crate::ast::*;

/// Render `program`, parsed from `source`, one declaration per line.
#[must_use]
pub fn dump(program: &Program, source: &Source) -> String {
    let mut printer = Printer { source, out: String::new() };
    for (i, decl) in program.decls.iter().enumerate() {
        if i > 0 {
            printer.out.push('\n');
        }
        printer.decl(decl);
    }
    printer.out
}

/// `value` as a JSON string, escaped as JavaScript's `JSON.stringify` escapes it.
#[must_use]
pub fn json_string(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

struct Printer<'s> {
    source: &'s Source,
    out: String,
}

impl Printer<'_> {
    fn w(&mut self, text: &str) {
        self.out.push_str(text);
    }

    fn at(&mut self, span: Span) {
        let p = self.source.position(span.start);
        let _ = write!(self.out, " @{}:{}", p.line, p.utf16_column);
    }

    fn open(&mut self, head: &str) {
        self.out.push('(');
        self.out.push_str(head);
    }

    fn sp(&mut self) {
        self.out.push(' ');
    }

    fn list<T>(&mut self, head: &str, items: &[T], mut item: impl FnMut(&mut Self, &T)) {
        self.open(head);
        for i in items {
            self.sp();
            item(self, i);
        }
        self.w(")");
    }

    fn opt<T>(&mut self, value: Option<&T>, item: impl FnOnce(&mut Self, &T)) {
        match value {
            Some(v) => item(self, v),
            None => self.w("-"),
        }
    }

    fn decl(&mut self, decl: &Decl) {
        match decl {
            Decl::Effect(d) => self.effect(d),
            Decl::Error(d) => {
                self.open("error ");
                self.w(&d.name.name);
                self.at(d.span);
                self.sp();
                self.params(&d.fields);
                self.w(")");
            }
            Decl::Impl(d) => self.impl_decl(d),
            Decl::Fn(d) => {
                self.open("fn ");
                self.w(&d.name.name);
                self.at(d.span);
                self.sp();
                self.params(&d.params);
                self.sp();
                self.opt(d.ret.as_ref(), Self::ty);
                self.sp();
                self.requires(d.requires.as_ref());
                self.sp();
                self.block(&d.body);
                self.w(")");
            }
            Decl::Machine(d) => self.machine(d),
            Decl::Type(d) => self.type_decl(d),
            Decl::ErrorSet(d) => {
                self.open(if d.grouped { "errorgroup " } else { "errorset " });
                self.w(&d.name.name);
                self.at(d.span);
                for m in &d.members {
                    self.sp();
                    if m.spread {
                        self.w("..");
                    }
                    self.w(&m.name.name);
                }
                self.w(")");
            }
        }
    }

    fn arms(&mut self, arms: &[MatchArm]) {
        for arm in arms {
            self.sp();
            self.open("arm");
            self.at(arm.span);
            self.sp();
            self.pattern(&arm.pattern);
            if let Some(guard) = &arm.guard {
                self.sp();
                self.open("if");
                self.sp();
                self.expr(guard);
                self.w(")");
            }
            self.sp();
            self.expr(&arm.body);
            self.w(")");
        }
    }

    fn impl_decl(&mut self, d: &ImplDecl) {
        self.open("impl ");
        self.w(&d.display_name());
        self.at(d.span);
        self.sp();
        self.params(&d.params);
        self.sp();
        self.w(&d.effect.name);
        self.sp();
        if !d.spreads.is_empty() {
            self.list("spreads", &d.spreads, |p, s| p.w(&s.name));
            self.sp();
        }
        self.list("init", &d.init, Self::stmt);
        for c in &d.clauses {
            self.sp();
            self.open("clause ");
            self.w(&c.op.name);
            self.at(c.span);
            self.sp();
            self.list("pats", &c.patterns, Self::pattern);
            self.sp();
            self.opt(c.resume.as_ref(), |p, r| p.w(&r.name));
            self.sp();
            self.expr(&c.body);
            self.w(")");
        }
        if let Some(c) = &d.completion {
            self.sp();
            self.open("completion");
            self.at(c.span);
            self.sp();
            self.pattern(&c.pattern);
            self.sp();
            self.expr(&c.body);
            self.w(")");
        }
        self.w(")");
    }

    fn type_decl(&mut self, d: &TypeDecl) {
        self.open("type ");
        self.w(&d.name.name);
        self.at(d.span);
        self.sp();
        self.list("tparams", &d.params, |p, t| p.w(&t.name));
        self.sp();
        match &d.body {
            TypeBody::Alias(ty) => self.ty(ty),
            TypeBody::Union(alts) => self.list("union", alts, |p, alt| match alt {
                Alternative::Ctor { name, fields, span } => {
                    p.open("alt ");
                    p.w(&name.name);
                    p.at(*span);
                    for field in fields {
                        p.sp();
                        p.w("(");
                        p.w(field.name.as_ref().map_or("_", |n| n.name.as_str()));
                        p.sp();
                        p.ty(&field.ty);
                        p.w(")");
                    }
                    p.w(")");
                }
                Alternative::Spread(ty) => {
                    p.open("spread ");
                    p.ty(ty);
                    p.w(")");
                }
            }),
        }
        self.w(")");
    }

    fn rest(&mut self, rest: Option<&Ident>) {
        if let Some(rest) = rest {
            self.w(" ..");
            self.w(&rest.name);
        }
    }

    fn effect(&mut self, d: &EffectDecl) {
        self.open("effect ");
        self.w(&d.name.name);
        self.at(d.span);
        for case in &d.cases {
            self.sp();
            self.open("op ");
            self.w(&case.name.name);
            self.at(case.span);
            self.sp();
            self.list("params", &case.params, |p, param| {
                p.w("(");
                p.w(param.name.as_ref().map_or("_", |n| n.name.as_str()));
                p.sp();
                p.ty(&param.ty);
                p.w(")");
            });
            self.sp();
            match &case.answer {
                Some(answer) => self.ty(answer),
                None => self.w("Unit"),
            }
            self.w(")");
        }
        self.w(")");
    }

    fn machine(&mut self, d: &MachineDecl) {
        self.open("machine ");
        self.w(&d.name.name);
        self.at(d.span);
        self.sp();
        self.params(&d.params);
        self.sp();
        self.w(&d.effect.name);
        self.sp();
        self.opt(d.inline_effect.as_ref(), Self::effect);
        self.sp();
        self.requires(d.requires.as_ref());
        self.sp();
        match &d.state {
            MachineState::Cases(cases) => {
                self.list("states", cases, |p, case| {
                    p.open("state ");
                    p.w(&case.name.name);
                    p.at(case.span);
                    p.sp();
                    p.params(&case.fields);
                    p.w(")");
                });
                self.w(" -");
            }
            MachineState::Type(ty) => {
                self.w("- ");
                self.ty(ty);
            }
        }
        self.sp();
        self.list("init", &d.init, Self::stmt);
        self.sp();
        self.expr(&d.initial);
        for c in &d.clauses {
            self.sp();
            self.open("mclause");
            self.at(c.span);
            self.sp();
            self.pattern(&c.state);
            self.sp();
            self.w(&c.op.name);
            self.sp();
            self.list("pats", &c.patterns, Self::pattern);
            self.sp();
            self.expr(&c.body);
            self.w(if c.group.is_some() { " grouped)" } else { " paired)" });
        }
        self.w(")");
    }

    fn params(&mut self, params: &[Param]) {
        self.list("params", params, |p, param| {
            p.w("(");
            p.w(&param.name.name);
            p.sp();
            p.opt(param.ty.as_ref(), Self::ty);
            p.w(")");
        });
    }

    fn requires(&mut self, requires: Option<&Requires>) {
        match Requires::bound(requires) {
            Some(effects) => self.list("requires", effects, |p, e| p.w(&e.name)),
            None => self.w("-"),
        }
    }

    fn ty(&mut self, ty: &Type) {
        match &ty.kind {
            TypeKind::Name { name, args } if args.is_empty() => self.w(&name.name),
            TypeKind::Name { name, args } => self.list(&name.name, args, Self::ty),
            TypeKind::Tuple(items) => self.list("tuple", items, Self::ty),
            TypeKind::Hole => self.w("_"),
            TypeKind::Union(items) => self.list("union", items, Self::ty),
            TypeKind::Record { fields, rest } => {
                self.open("record");
                for field in fields {
                    self.sp();
                    self.w("(");
                    self.w(&field.name.name);
                    self.sp();
                    self.ty(&field.ty);
                    self.w(")");
                }
                self.rest(rest.as_ref());
                self.w(")");
            }
            TypeKind::Spread(name) => {
                self.w("..");
                self.w(&name.name);
            }
            TypeKind::Fn { params, ret, requires } => {
                self.open("fn");
                self.list("params", params, Self::ty);
                self.sp();
                self.opt(ret.as_deref(), Self::ty);
                self.sp();
                self.requires(requires.as_ref());
                self.w(")");
            }
            TypeKind::Full { payload, rows } => {
                self.open("full");
                self.ty(payload);
                for row in rows {
                    self.sp();
                    self.w("..");
                    self.w(&row.name);
                }
                self.w(")");
            }
        }
    }

    fn literal(&mut self, literal: &Literal) {
        match literal {
            Literal::Int(value) => self.w(&value.to_string()),
            Literal::Str(value) => self.w(&json_string(value)),
            Literal::Bool(value) => self.w(if *value { "true" } else { "false" }),
        }
    }

    fn pattern(&mut self, pattern: &Pattern) {
        match &pattern.kind {
            PatternKind::Wild => self.w("_"),
            PatternKind::Bind(name) => {
                self.open("bind ");
                self.w(&name.name);
                self.w(")");
            }
            PatternKind::Lit(literal) => {
                self.open("lit ");
                self.literal(literal);
                self.w(")");
            }
            PatternKind::Range { start, end } => {
                self.open("range ");
                self.w(&start.to_string());
                self.sp();
                self.w(&end.to_string());
                self.w(")");
            }
            PatternKind::Tuple(items) => self.list("ptuple", items, Self::pattern),
            PatternKind::Ctor { name, args } => {
                self.open("ctor ");
                self.w(&name.name);
                self.at(pattern.anchor());
                for arg in args {
                    self.sp();
                    self.pattern(arg);
                }
                self.w(")");
            }
            PatternKind::Request { effect, op, args } => {
                self.open("request ");
                self.w(&effect.name);
                self.w(".");
                self.w(&op.name);
                self.at(pattern.anchor());
                for arg in args {
                    self.sp();
                    self.pattern(arg);
                }
                self.w(")");
            }
            PatternKind::Alias { pattern: inner, name, .. } => {
                self.open("alias");
                self.at(pattern.anchor());
                self.sp();
                self.w(&name.name);
                self.sp();
                self.pattern(inner);
                self.w(")");
            }
            PatternKind::Or(alternatives) => {
                self.open("or");
                self.at(pattern.anchor());
                for alt in alternatives {
                    self.sp();
                    self.pattern(alt);
                }
                self.w(")");
            }
            PatternKind::Record { fields, rest } => {
                self.open("precord");
                for field in fields {
                    self.sp();
                    self.w("(");
                    self.w(&field.name.name);
                    self.sp();
                    self.opt(field.pattern.as_ref(), Self::pattern);
                    self.w(")");
                }
                self.rest(rest.as_ref());
                self.w(")");
            }
        }
    }

    fn block(&mut self, block: &Block) {
        self.open("block");
        self.at(block.span);
        for stmt in &block.stmts {
            self.sp();
            self.stmt(stmt);
        }
        self.w(")");
    }

    fn if_expr(&mut self, e: &If) {
        self.open("if");
        self.at(e.span);
        self.sp();
        self.expr(&e.cond);
        self.sp();
        self.block(&e.then);
        self.sp();
        match &e.otherwise {
            Some(Else::Block(block)) => self.block(block),
            Some(Else::If(inner)) => self.if_expr(inner),
            None => self.w("-"),
        }
        self.w(")");
    }

    fn expr(&mut self, e: &Expr) {
        let at = e.anchor();
        match &e.kind {
            ExprKind::Int(value) => {
                self.open("int ");
                self.w(&value.to_string());
                self.at(at);
                self.w(")");
            }
            ExprKind::Str(value) => {
                self.open("str ");
                self.w(&json_string(value));
                self.at(at);
                self.w(")");
            }
            ExprKind::Float(text) => {
                self.open("float ");
                self.w(text);
                self.at(at);
                self.w(")");
            }
            ExprKind::Interp(parts) => {
                self.open("interp");
                self.at(at);
                for part in parts {
                    self.sp();
                    match part {
                        InterpPart::Text(text) => self.w(&json_string(text)),
                        InterpPart::Expr(e) => self.expr(e),
                    }
                }
                self.w(")");
            }
            ExprKind::List(items) => {
                self.open("list");
                self.at(at);
                for item in items {
                    self.sp();
                    self.expr(item);
                }
                self.w(")");
            }
            ExprKind::Loop(l) => {
                match &l.kind {
                    LoopKind::Loop => {
                        self.open("loop");
                        self.at(at);
                    }
                    LoopKind::While(cond) => {
                        self.open("while");
                        self.at(at);
                        self.sp();
                        self.expr(cond);
                    }
                    LoopKind::For { binder, items, .. } => {
                        self.open("for ");
                        match &binder.kind {
                            PatternKind::Bind(name) => self.w(&name.name),
                            PatternKind::Wild => self.w("_"),
                            _ => self.pattern(binder),
                        }
                        self.at(at);
                        self.sp();
                        self.expr(items);
                    }
                }
                self.sp();
                self.block(&l.body);
                self.w(")");
            }
            ExprKind::Break(value) | ExprKind::Return(value) => {
                self.open(if matches!(e.kind, ExprKind::Break(_)) { "break" } else { "return" });
                self.at(at);
                self.sp();
                match value {
                    Some(value) => self.expr(value),
                    None => self.w("-"),
                }
                self.w(")");
            }
            ExprKind::Incoming { effect, .. } => {
                self.open("incoming");
                self.sp();
                self.w(&effect.name);
                self.w(")");
            }
            ExprKind::Evidence(effect) => {
                self.open("evidence");
                self.at(at);
                self.sp();
                self.w(effect);
                self.w(")");
            }
            ExprKind::TypePath(t, _) => {
                self.open("type-path");
                self.sp();
                self.ty(t);
                self.w(")");
            }
            ExprKind::Request(operand, _) => {
                self.open("request");
                self.at(at);
                self.sp();
                self.expr(operand);
                self.w(")");
            }
            ExprKind::Continue => {
                self.open("continue");
                self.at(at);
                self.w(")");
            }
            ExprKind::Bool(value) => {
                self.open(if *value { "bool true" } else { "bool false" });
                self.at(at);
                self.w(")");
            }
            ExprKind::Unit => {
                self.open("unit");
                self.at(at);
                self.w(")");
            }
            ExprKind::Tuple(items) => {
                self.open("tuple");
                self.at(at);
                for item in items {
                    self.sp();
                    self.expr(item);
                }
                self.w(")");
            }
            ExprKind::Var(name) => {
                self.open("var ");
                self.w(name);
                self.at(at);
                self.w(")");
            }
            ExprKind::Block(block) => self.block(block),
            ExprKind::Lambda(lambda) => {
                self.open("lambda");
                self.at(at);
                self.sp();
                self.params(&lambda.params);
                self.sp();
                self.opt(lambda.ret.as_ref(), Self::ty);
                self.sp();
                self.requires(lambda.requires.as_ref());
                self.sp();
                self.block(&lambda.body);
                self.w(")");
            }
            ExprKind::If(e) => self.if_expr(e),
            ExprKind::Negate(operand) => {
                self.open("neg");
                self.at(at);
                self.sp();
                self.expr(operand);
                self.w(")");
            }
            ExprKind::Binary { op, left, right, .. } => {
                self.open("binary ");
                self.w(op.as_str());
                self.at(at);
                self.sp();
                self.expr(left);
                self.sp();
                self.expr(right);
                self.w(")");
            }
            ExprKind::Member { object, name } => {
                self.open("member ");
                self.w(&name.name);
                self.at(at);
                self.sp();
                self.expr(object);
                self.w(")");
            }
            ExprKind::Propagate { operand, .. } => {
                self.open("prop");
                self.at(at);
                self.sp();
                self.expr(operand);
                self.w(")");
            }
            ExprKind::Index { object, index, .. } => {
                self.open("index");
                self.at(at);
                self.sp();
                self.expr(object);
                self.sp();
                self.expr(index);
                self.w(")");
            }
            ExprKind::Forward { operand, .. } => {
                self.open("forward");
                self.at(at);
                self.sp();
                self.expr(operand);
                self.w(")");
            }
            ExprKind::Call { callee, args, .. } => {
                self.open("call");
                self.at(at);
                self.sp();
                self.expr(callee);
                for arg in args {
                    self.sp();
                    match arg {
                        Arg::Expr(arg) => self.expr(arg),
                        Arg::Hole(_) => self.w("_"),
                    }
                }
                self.w(")");
            }
            ExprKind::Impl(d) => self.impl_decl(d),
            ExprKind::Provision(items) => {
                self.open("provision");
                self.at(at);
                for item in items {
                    self.sp();
                    self.expr(item);
                }
                self.w(")");
            }
            ExprKind::With(with) => {
                self.open("given");
                self.at(at);
                self.sp();
                self.expr(&with.body);
                self.sp();
                self.expr(&with.implementation);
                self.sp();
                self.opt(with.alias.as_ref(), |p, a| p.w(&a.name));
                self.w(")");
            }
            ExprKind::Match(m) => {
                self.open("match");
                self.at(at);
                self.sp();
                self.expr(&m.scrutinee);
                self.arms(&m.arms);
                self.w(")");
            }
            ExprKind::Catch { operand, arms, .. } => {
                self.open("catch");
                self.at(at);
                self.sp();
                self.expr(operand);
                self.arms(arms);
                self.w(")");
            }
            ExprKind::CausedBy { error, cause, .. } => {
                self.open("caused_by");
                self.at(at);
                self.sp();
                self.expr(error);
                self.sp();
                self.expr(cause);
                self.w(")");
            }
            ExprKind::Record(entries) => {
                self.open("record");
                self.at(at);
                for entry in entries {
                    self.sp();
                    match entry {
                        RecordEntry::Field { name, value } => {
                            self.w("(");
                            self.w(&name.name);
                            self.sp();
                            self.expr(value);
                            self.w(")");
                        }
                        RecordEntry::Spread(value) => {
                            self.open(".. ");
                            self.expr(value);
                            self.w(")");
                        }
                    }
                }
                self.w(")");
            }
            ExprKind::Absent { operand, .. } => {
                self.open("absent");
                self.at(at);
                self.sp();
                self.expr(operand);
                self.w(")");
            }
            ExprKind::OptionalMember { object, name, .. } => {
                self.open("optmember ");
                self.w(&name.name);
                self.at(at);
                self.sp();
                self.expr(object);
                self.w(")");
            }
            ExprKind::Coalesce { value, fallback, .. } => {
                self.open("coalesce");
                self.at(at);
                self.sp();
                self.expr(value);
                self.sp();
                self.expr(fallback);
                self.w(")");
            }
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match &stmt.kind {
            StmtKind::Let { name, mutable, ty, init } => {
                self.open(if *mutable { "let-mut " } else { "let " });
                self.w(&name.name);
                self.at(stmt.span);
                self.sp();
                self.opt(ty.as_ref(), Self::ty);
                self.sp();
                self.expr(init);
            }
            StmtKind::Assign { name, value } => {
                self.open("assign ");
                self.w(&name.name);
                self.at(stmt.span);
                self.sp();
                self.expr(value);
            }
            StmtKind::LetPattern { pattern, init } => {
                self.open("let-pattern");
                self.at(stmt.span);
                self.sp();
                self.pattern(pattern);
                self.sp();
                self.expr(init);
            }
            StmtKind::SetField { root, path, value } => {
                self.open("set ");
                self.w(&root.name);
                for selector in path {
                    match selector {
                        Selector::Field(name) => {
                            self.w(".");
                            self.w(&name.name);
                        }
                        Selector::Index { .. } => self.w("[_]"),
                    }
                }
                self.at(stmt.span);
                for selector in path {
                    if let Selector::Index { index, .. } = selector {
                        self.sp();
                        self.expr(index);
                    }
                }
                self.sp();
                self.expr(value);
            }
            StmtKind::Expr(e) => {
                self.open("expr");
                self.at(stmt.span);
                self.sp();
                self.expr(e);
            }
        }
        self.w(")");
    }
}
