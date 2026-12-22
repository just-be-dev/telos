//! Spans, source positions, rejected syntax and the nesting limit.

use telos_core::{Diagnostic, Source, Span};
use telos_syntax::ast::*;
use telos_syntax::{DEFAULT_MAX_DEPTH, NESTING_TOO_DEEP, ParseOptions, SYNTAX, parse, parse_with};

fn source(text: &str) -> Source {
    Source::new("test.telos", text).expect("small")
}

fn ok(text: &str) -> (Source, Program) {
    let source = source(text);
    let program = parse(&source).unwrap_or_else(|e| panic!("{}", e.render(&source)));
    (source, program)
}

fn err(text: &str) -> (Source, Diagnostic) {
    let source = source(text);
    let error = parse(&source).expect_err("should not parse");
    (source, error)
}

fn rendered(text: &str) -> String {
    let (source, error) = err(text);
    error.render(&source)
}

fn slice(source: &Source, span: Span) -> &str {
    source.slice(span).expect("span inside the source")
}

fn main_body(program: &Program) -> &Block {
    match program.decls.last() {
        Some(Decl::Fn(f)) => &f.body,
        other => panic!("expected a fn, got {other:?}"),
    }
}

fn last_expr(program: &Program) -> &Expr {
    match main_body(program).stmts.last().map(|s| &s.kind) {
        Some(StmtKind::Expr(e)) => e,
        other => panic!("expected an expression statement, got {other:?}"),
    }
}

// --- spans -------------------------------------------------------------------

#[test]
fn declarations_and_names_carry_spans() {
    let text = "effect Ask =\n  | Read(key: String, Int) -> Int?\n  | Ping\n\nfn get(x: Int, y) -> Result<Int, E1 | E2> requires { Ask, Log } {\n  x\n}\n";
    let (s, program) = ok(text);
    let Decl::Effect(effect) = &program.decls[0] else { panic!("effect") };
    assert_eq!(
        slice(&s, effect.span),
        "effect Ask =\n  | Read(key: String, Int) -> Int?\n  | Ping"
    );
    assert_eq!(slice(&s, effect.name.span), "Ask");
    let read = &effect.cases[0];
    assert_eq!(slice(&s, read.span), "Read(key: String, Int) -> Int?");
    assert_eq!(slice(&s, read.params[0].span), "key: String");
    assert_eq!(read.params[1].name, None);
    let answer = read.answer.as_ref().expect("answer");
    assert_eq!(slice(&s, answer.span), "Int?");
    let TypeKind::Name { name, args } = &answer.kind else { panic!("name") };
    assert_eq!((name.name.as_str(), slice(&s, name.span)), ("Option", "?"));
    assert_eq!(slice(&s, args[0].span), "Int");
    assert_eq!(effect.cases[1].answer, None, "no `->` is kept as absent");

    let Decl::Fn(get) = &program.decls[1] else { panic!("fn") };
    assert_eq!(slice(&s, get.span), &text[text.find("fn get").expect("fn")..text.len() - 1]);
    assert_eq!(slice(&s, get.params[1].span), "y");
    assert_eq!(get.params[1].ty, None);
    let ret = get.ret.as_ref().expect("ret");
    let TypeKind::Name { args, .. } = &ret.kind else { panic!("name") };
    assert!(matches!(&args[1].kind, TypeKind::Union(items) if items.len() == 2));
    assert_eq!(slice(&s, args[1].span), "E1 | E2");
    let requires = get.requires.as_ref().expect("requires");
    assert_eq!(slice(&s, requires.span), "requires { Ask, Log }");
    let names: Vec<_> =
        Requires::bound(Some(requires)).expect("row").iter().map(Ident::as_str).collect();
    assert_eq!(names, ["Ask", "Log"]);
}

#[test]
fn requires_forms_are_distinguished() {
    let (_, program) = ok("fn a() { 1 }\nfn b() requires _ { 1 }\nfn c() requires {} { 1 }");
    let requires: Vec<_> = program
        .decls
        .iter()
        .map(|d| match d {
            Decl::Fn(f) => f.requires.as_ref().map(|r| r.effects.as_ref().map(Vec::len)),
            _ => panic!("fn"),
        })
        .collect();
    assert_eq!(requires, [None, Some(None), Some(Some(0))]);
    for d in &program.decls[..2] {
        let Decl::Fn(f) = d else { panic!("fn") };
        assert_eq!(Requires::bound(f.requires.as_ref()), None, "both are inferred");
    }
}

#[test]
fn expressions_have_extents_and_reference_anchors() {
    let (s, program) = ok("fn main() {\n  f(1, _).field! + -x * 2 given h(1) as alias\n}");
    let e = last_expr(&program);
    assert_eq!(slice(&s, e.span), "f(1, _).field! + -x * 2 given h(1) as alias");
    let ExprKind::With(with) = &e.kind else { panic!("with") };
    assert_eq!(slice(&s, e.anchor()), "given");
    assert_eq!(with.alias.as_ref().map(|a| slice(&s, a.span)), Some("alias"));
    assert_eq!(slice(&s, with.implementation.span), "h(1)");
    let sum = &with.body;
    assert_eq!(slice(&s, sum.anchor()), "+");
    let ExprKind::Binary { op: BinaryOp::Add, left, right, .. } = &sum.kind else { panic!("+") };
    assert_eq!(slice(&s, left.span), "f(1, _).field!");
    assert_eq!(slice(&s, left.anchor()), "!");
    let ExprKind::Propagate { operand, .. } = &left.kind else { panic!("!") };
    assert_eq!(slice(&s, operand.anchor()), "field");
    let ExprKind::Member { object, .. } = &operand.kind else { panic!(".") };
    assert_eq!(slice(&s, object.span), "f(1, _)");
    assert_eq!(slice(&s, object.anchor()), "(");
    let ExprKind::Call { args, .. } = &object.kind else { panic!("call") };
    assert!(matches!(args[1], Arg::Hole(span) if slice(&s, span) == "_"));
    assert_eq!(slice(&s, right.span), "-x * 2");
    let ExprKind::Binary { op: BinaryOp::Mul, left: negated, .. } = &right.kind else {
        panic!("*")
    };
    assert_eq!(slice(&s, negated.span), "-x");
}

#[test]
fn parentheses_group_without_a_node() {
    let (s, program) = ok("fn main() { ((1 + 2)) * (3, 4) + () }");
    let ExprKind::Binary { left: product, right: unit, .. } = &last_expr(&program).kind else {
        panic!("+")
    };
    assert_eq!(slice(&s, unit.span), "()");
    assert_eq!(unit.kind, ExprKind::Unit);
    let ExprKind::Binary { left, right, .. } = &product.kind else { panic!("*") };
    assert_eq!(slice(&s, left.span), "1 + 2");
    assert_eq!(slice(&s, right.span), "(3, 4)");
    assert_eq!(slice(&s, product.span), "((1 + 2)) * (3, 4)");
}

#[test]
fn pipes_lower_to_calls_at_the_operator() {
    let (s, program) = ok("fn main() { x |> f(1) }");
    let e = last_expr(&program);
    assert_eq!(slice(&s, e.span), "|>");
    let ExprKind::Block(block) = &e.kind else { panic!("block") };
    let StmtKind::Let { name, init, .. } = &block.stmts[0].kind else { panic!("let") };
    assert_eq!(name.name, PIPE_INPUT);
    assert_eq!(slice(&s, init.span), "x");
    let StmtKind::Expr(call) = &block.stmts[1].kind else { panic!("call") };
    let ExprKind::Call { callee, args, .. } = &call.kind else { panic!("call") };
    assert_eq!(slice(&s, callee.span), "f");
    assert!(matches!(&args[0], Arg::Expr(Expr { kind: ExprKind::Var(v), .. }) if v == PIPE_INPUT));

    let (_, program) = ok("fn main() { x -> f }");
    let ExprKind::Call { args, .. } = &last_expr(&program).kind else { panic!("call") };
    assert!(matches!(&args[0], Arg::Expr(Expr { kind: ExprKind::Lambda(_), .. })));
}

/// The closure argument of the call `e`, and the call's other arguments.
fn trailing(e: &Expr) -> (&Lambda, &[Arg]) {
    let ExprKind::Call { args, .. } = &e.kind else { panic!("call, got {e:?}") };
    let Some((Arg::Expr(Expr { kind: ExprKind::Lambda(l), .. }), rest)) = args.split_last() else {
        panic!("closure argument")
    };
    (l, rest)
}

#[test]
fn trailing_closures_are_the_last_argument() {
    let (s, program) = ok("fn main() { List.map(xs) fn(n) { n * 2 } }");
    let call = last_expr(&program);
    assert_eq!(slice(&s, call.span), "List.map(xs) fn(n) { n * 2 }");
    assert_eq!(slice(&s, call.anchor()), "(");
    let ExprKind::Call { args, .. } = &call.kind else { panic!("call") };
    let Arg::Expr(closure) = &args[1] else { panic!("closure") };
    // The closure has its own site, distinct from the call's.
    assert_eq!(slice(&s, closure.span), "fn(n) { n * 2 }");
    assert_ne!(closure.anchor(), call.anchor());
    let (lambda, rest) = trailing(call);
    assert_eq!(rest.len(), 1);
    assert_eq!(lambda.params.len(), 1);
    assert_eq!(slice(&s, lambda.params[0].span), "n");
    assert!(lambda.params[0].ty.is_none() && lambda.ret.is_none() && lambda.requires.is_none());
    assert_eq!(slice(&s, lambda.body.span), "{ n * 2 }");
    assert_eq!(lambda.body.stmts.len(), 1);

    // Several bindings, `_`, and bindings across lines.
    let (s, program) = ok("fn main() { fold(xs, 0) fn(sum,\n _) {\n sum\n } }");
    let (lambda, rest) = trailing(last_expr(&program));
    assert_eq!(rest.len(), 2);
    let names: Vec<_> = lambda.params.iter().map(|p| slice(&s, p.span)).collect();
    assert_eq!(names, ["sum", "_"]);

    // No bindings, an empty body, and an empty argument list.
    let (_, program) = ok("fn main() {\n transaction(db) { save(user) }\n f() {}\n}");
    let body = main_body(&program);
    for stmt in &body.stmts {
        let StmtKind::Expr(e) = &stmt.kind else { panic!("expr") };
        assert!(trailing(e).0.params.is_empty());
    }

    // A first statement that is not a binding list stays a statement.
    let (_, program) = ok("fn main() { f() { a\n b } }");
    let (lambda, _) = trailing(last_expr(&program));
    assert!(lambda.params.is_empty());
    assert_eq!(lambda.body.stmts.len(), 2);

    // Selections and postfix operators after the `}` apply to the call's result.
    let (s, program) = ok("fn main() { load(p) fn(f) { f }.size }");
    let ExprKind::Member { object, .. } = &last_expr(&program).kind else { panic!("member") };
    assert_eq!(slice(&s, object.span), "load(p) fn(f) { f }");
    trailing(object);

    // Nested calls each take their own closure.
    let (s, program) = ok("fn main() { outer(a) fn(x) {\n inner(x) fn(y) { y }\n} }");
    let (lambda, _) = trailing(last_expr(&program));
    let StmtKind::Expr(inner) = &lambda.body.stmts[0].kind else { panic!("expr") };
    let (inner_lambda, _) = trailing(inner);
    assert_eq!(slice(&s, inner_lambda.body.span), "{ y }");
}

#[test]
fn trailing_closures_need_the_same_line() {
    let (_, program) = ok("fn main() { f(x)\n fn(y) { y } }");
    assert_eq!(main_body(&program).stmts.len(), 2);
    // On the next line, a `{` starts a block statement.
    let (_, program) = ok("fn main() {\n f(x)\n { 1 }\n}");
    let body = main_body(&program);
    assert_eq!(body.stmts.len(), 2);
    let StmtKind::Expr(call) = &body.stmts[0].kind else { panic!("expr") };
    let ExprKind::Call { args, .. } = &call.kind else { panic!("call") };
    assert_eq!(args.len(), 1);
    let StmtKind::Expr(block) = &body.stmts[1].kind else { panic!("expr") };
    assert!(matches!(block.kind, ExprKind::Block(_)));
}

#[test]
fn headers_end_before_a_block() {
    for text in [
        "fn main() { ready(x) ? { 1 } ?? { 2 } }",
        "fn main() { while more(it) { step(it) } }",
        "fn main() { for x in items(xs) { use(x) } }",
        "fn main() { match find(x) { Some(v) => v\n None => 0\n } }",
        "fn main() { (a |> ready()) ? { 1 } }",
        "fn main() { ready(x) ? { 1 } ?? ready(y) ? { 2 } }",
    ] {
        let (_, program) = ok(text);
        let e = last_expr(&program);
        let header = match &e.kind {
            ExprKind::If(i) => &i.cond,
            ExprKind::Match(m) => &m.scrutinee,
            ExprKind::Loop(l) => match &l.kind {
                LoopKind::While(cond) => cond,
                LoopKind::For { items, .. } => items,
                LoopKind::Loop => panic!("loop"),
            },
            other => panic!("{text}: {other:?}"),
        };
        let mut calls = vec![header];
        while let Some(e) = calls.pop() {
            match &e.kind {
                ExprKind::Call { args, .. } => {
                    assert!(
                        !args.iter().any(|a| matches!(
                            a,
                            Arg::Expr(Expr { kind: ExprKind::Lambda(_), .. })
                        )),
                        "{text}"
                    );
                }
                ExprKind::Block(b) => {
                    for st in &b.stmts {
                        if let StmtKind::Expr(e) | StmtKind::Let { init: e, .. } = &st.kind {
                            calls.push(e);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    // Inside brackets of a header, and in the body, trailing closures are back.
    let (_, program) = ok("fn main() { any(xs) fn(x) { x } ? { all(xs) fn(x) { x } } }");
    let ExprKind::If(i) = &last_expr(&program).kind else { panic!("if") };
    trailing(&i.cond);
    let StmtKind::Expr(e) = &i.then.stmts[0].kind else { panic!("expr") };
    trailing(e);
    let (_, program) = ok("fn main() { any(xs, fn(x) { f(x) fn(y) { y } }) ? { 1 } }");
    let ExprKind::If(i) = &last_expr(&program).kind else { panic!("if") };
    let ExprKind::Call { args, .. } = &i.cond.kind else { panic!("call") };
    assert_eq!(args.len(), 2);
    // A match arm's value is not a header.
    let (_, program) = ok("fn main() { match x { Some(v) => f(v) fn(w) { w }\n None => 0\n } }");
    let ExprKind::Match(m) = &last_expr(&program).kind else { panic!("match") };
    trailing(&m.arms[0].body);
}

#[test]
fn trailing_closures_in_pipes() {
    // `|>` and `->` insert before the closure, which stays last.
    let (s, program) = ok("fn main() { xs |> List.map() fn(n) { n } }");
    let ExprKind::Block(block) = &last_expr(&program).kind else { panic!("block") };
    let StmtKind::Expr(call) = &block.stmts[1].kind else { panic!("call") };
    let (lambda, rest) = trailing(call);
    assert_eq!(rest.len(), 1);
    assert_eq!(slice(&s, lambda.params[0].span), "n");
    let (_, program) = ok("fn main() { work() -> retry(3) fn(e) { e } }");
    let (_, rest) = trailing(last_expr(&program));
    assert_eq!(rest.len(), 2);
    // `<|` and `<-` would append after it.
    for text in ["fn main() { xs <| f() fn(n) { n } }", "fn main() { x <- f() { 1 } }"] {
        assert!(rendered(text).contains("trailing closure is its call's last argument"), "{text}");
    }
    // A parenthesized stage is called as a whole.
    ok("fn main() { x <| (f() { 1 }) }");
}

#[test]
fn trailing_closure_errors() {
    assert!(rendered("fn main() { f() { a: 1 } }").contains("not a record"));
    assert!(rendered("fn main() { f() { ..r } }").contains("not a record"));
    assert!(rendered("fn main() { f() { 1 } { 2 } }").contains("one trailing closure"));
    assert!(rendered("fn main() { f() fn(x) { x } {} }").contains("one trailing closure"));
    // Bindings need `fn(...)`; a shorthand record belongs inside the call.
    assert!(rendered("fn main() { f() { a, b } }").contains("not a record"));
    for text in [
        "fn main() { f() { x => x } }",
        "fn main() { fn() { 1 } }",
        "fn main() { f() fn() { 1 } }",
        "fn main() { fn() -> Int { 1 } }",
        "fn main() { while ready() fn(n) { n } { 1 } }",
        "fn main() { for x in items() fn(n) { n } {} }",
    ] {
        rendered(text);
    }
    // ...but a `match` scrutinee's `{` starts arms, whose patterns may be names.
    ok("fn main() { match find() { v => v\n } }");
    assert!(rendered("fn main() { f { 1 } { 2 } }").contains("one trailing closure"));
    assert!(rendered("fn main() { f { a: 1 } }").contains("not a record"));
    assert!(rendered("fn main() { x <| f { 1 } }").contains("last argument"));
}

#[test]
fn closure_only_calls() {
    for name in ["f", "ui.on_key"] {
        let (s, program) = ok(&format!("fn main() {{ {name} fn(key) {{ key }} }}"));
        let call = last_expr(&program);
        let (lambda, rest) = trailing(call);
        assert!(rest.is_empty());
        assert_eq!(lambda.params.len(), 1);
        assert_eq!(slice(&s, call.anchor()), "fn");
    }
    ok("fn main() { ui.main_ { ui.h1 { ui.text(1) } } }");
    ok("fn main() { while ready {}\nfor x in xs {}\nmatch x { _ => 1 } }");
    ok("fn main() { while (ready { true }) {} }");
    ok("fn main() { xs |> List.map fn(x) { x } }");
}

#[test]
fn patterns_keep_aliases_alternatives_and_negative_literals() {
    let (s, program) =
        ok("fn main() {\n  match x {\n    Some(y as z) | None as w => 1\n    -5 => 2\n  }\n}");
    let ExprKind::Match(m) = &last_expr(&program).kind else { panic!("match") };
    let first = &m.arms[0].pattern;
    assert_eq!(slice(&s, first.span), "Some(y as z) | None as w");
    let PatternKind::Or(alternatives) = &first.kind else { panic!("or") };
    assert_eq!(slice(&s, alternatives[1].anchor()), "as");
    let PatternKind::Ctor { args, .. } = &alternatives[0].kind else { panic!("ctor") };
    assert_eq!(slice(&s, args[0].span), "y as z");
    let second = &m.arms[1].pattern;
    assert_eq!(slice(&s, second.span), "-5");
    let PatternKind::Lit(Literal::Int(n)) = &second.kind else { panic!("int") };
    assert_eq!(n.to_i64(), Some(-5));
    assert_eq!(slice(&s, m.arms[1].span), "-5 => 2");
}

#[test]
fn machine_groups_expand_and_remember_their_group() {
    let text = "machine door() for Door {\n  state = | Open | Closed(n: Int)\n  initial Open\n  Open, Close => Closed(1)\n  Closed(n) | Open {\n    Knock => Open\n    Close => Closed(n)\n  }\n}";
    let (s, program) = ok(text);
    let Decl::Machine(m) = &program.decls[0] else { panic!("machine") };
    assert_eq!(m.effect.name, "Door");
    let MachineState::Cases(cases) = &m.state else { panic!("cases") };
    assert_eq!(slice(&s, cases[1].span), "Closed(n: Int)");
    assert_eq!(m.clauses.len(), 3);
    assert_eq!(slice(&s, m.clauses[0].span), "Open, Close => Closed(1)");
    assert_eq!(m.clauses[0].group, None);
    let group = "Closed(n) | Open {\n    Knock => Open\n    Close => Closed(n)\n  }";
    for clause in &m.clauses[1..] {
        assert_eq!(clause.group.map(|g| slice(&s, g)), Some(group));
        assert_eq!(slice(&s, clause.state.span), "Closed(n) | Open");
    }
    assert_eq!(slice(&s, m.clauses[2].span), "Close => Closed(n)");
}

#[test]
fn inline_machine_effects_are_named_after_the_machine() {
    let (s, program) = ok(
        "machine counter() {\n  effect = | Inc\n  state = Int\n  initial 0\n  n, Inc => n + 1\n}",
    );
    let Decl::Machine(m) = &program.decls[0] else { panic!("machine") };
    assert_eq!(m.effect.name, "Counter");
    assert_eq!(slice(&s, m.effect.span), "effect");
    let inline = m.inline_effect.as_ref().expect("inline effect");
    assert_eq!(slice(&s, inline.span), "effect = | Inc");
    assert!(matches!(&m.state, MachineState::Type(t) if slice(&s, t.span) == "Int"));
}

#[test]
fn the_first_operation_case_may_omit_its_pipe() {
    // Each pair differs only in the first `|` (replaced by a space, so the
    // positions in the dumps line up): both spellings parse to the same tree.
    let pairs = [
        ("effect Default<T> =   Value -> T", "effect Default<T> = | Value -> T"),
        (
            "effect E =   A(x: Int) -> Int\n    | B\n    | C(String)",
            "effect E = | A(x: Int) -> Int\n    | B\n    | C(String)",
        ),
        ("effect E =   A -> Int | B", "effect E = | A -> Int | B"),
        ("effect E =   a -> Int | B", "effect E = | a -> Int | B"),
        ("effect E =   ..F\n    | A", "effect E = | ..F\n    | A"),
        (
            "machine m() {\n  effect =   Inc -> Int\n  state = Int\n  initial 0\n  n, Inc => (n + 1, n)\n}",
            "machine m() {\n  effect = | Inc -> Int\n  state = Int\n  initial 0\n  n, Inc => (n + 1, n)\n}",
        ),
    ];
    for (bare, piped) in pairs {
        assert_eq!(dumped(bare), dumped(piped), "{bare}");
    }
    let (s, program) = ok("effect Default<T> = Value -> T");
    let Decl::Effect(effect) = &program.decls[0] else { panic!("effect") };
    assert_eq!(slice(&s, effect.span), "effect Default<T> = Value -> T");
    assert_eq!(slice(&s, effect.cases[0].span), "Value -> T");
}

#[test]
fn errors_and_impls() {
    let (s, program) = ok(
        "error Oops(code: Int)\nimpl h(n: Int) for Ask {\n  mut count = n\n  Read(k), resume => resume(count)\n}",
    );
    let Decl::Error(e) = &program.decls[0] else { panic!("error") };
    assert_eq!(slice(&s, e.span), "error Oops(code: Int)");
    let Decl::Impl(i) = &program.decls[1] else { panic!("impl") };
    assert!(matches!(&i.init[0].kind, StmtKind::Let { mutable: true, .. }));
    assert_eq!(slice(&s, i.clauses[0].span), "Read(k), resume => resume(count)");
    assert_eq!(i.clauses[0].resume.as_ref().map(|r| slice(&s, r.span)), Some("resume"));
}

// --- positions and rejected syntax -------------------------------------------

#[test]
fn errors_render_like_the_reference_with_utf16_columns() {
    assert_eq!(
        rendered("fn main() { \"😀é\" x }"),
        "test.telos:1:19: error[syntax]: Expected a new line but found 'x'"
    );
    assert_eq!(
        rendered("// 中文\nfn main() {\n\t\"ü\" + #\n}"),
        "test.telos:3:8: error[syntax]: Unexpected character '#'"
    );
    assert_eq!(rendered("fn main() {"), "test.telos:1:12: error[syntax]: Unterminated block");
    assert_eq!(
        rendered("fn main() {}\r\nfn"),
        "test.telos:2:3: error[syntax]: Expected ident but found end of input"
    );
}

fn dumped(text: &str) -> String {
    let (source, program) = ok(text);
    telos_syntax::dump::dump(&program, &source)
}

#[test]
fn control_flow_lists_floats_and_interpolation() {
    // A transfer's value must start on the keyword's line (audit P2).
    assert_eq!(
        dumped("fn f() {\n  return\n  1\n}"),
        "(fn f @1:1 (params) - - (block @1:8 (expr @2:3 (return @2:3 -)) (expr @3:3 (int 1 @3:3))))"
    );
    assert_eq!(
        dumped("fn f() { loop { break 1 + 2 } }"),
        "(fn f @1:1 (params) - - (block @1:8 (expr @1:10 (loop @1:10 (block @1:15 (expr @1:17 (break @1:17 (binary + @1:25 (int 1 @1:23) (int 2 @1:27)))))))))"
    );
    assert_eq!(
        dumped("fn f() { c ? { break } ?? { continue } }"),
        "(fn f @1:1 (params) - - (block @1:8 (expr @1:10 (if @1:10 (var c @1:10) (block @1:14 (expr @1:16 (break @1:16 -))) (block @1:27 (expr @1:29 (continue @1:29)))))))"
    );
    assert_eq!(
        dumped("fn f() { while i < 3 { i += 1 } }"),
        "(fn f @1:1 (params) - - (block @1:8 (expr @1:10 (while @1:10 (binary < @1:18 (var i @1:16) (int 3 @1:20)) (block @1:22 (assign i @1:24 (binary + @1:26 (var i @1:26) (int 1 @1:29))))))))"
    );
    assert_eq!(
        dumped("fn f() { for _ in [1, 2.5,] { } }"),
        "(fn f @1:1 (params) - - (block @1:8 (expr @1:10 (for _ @1:10 (list @1:19 (int 1 @1:20) (float 2.5 @1:23)) (block @1:29)))))"
    );
    assert_eq!(
        dumped("fn f() { 7 % 2 / -1 }"),
        "(fn f @1:1 (params) - - (block @1:8 (expr @1:10 (binary / @1:16 (binary % @1:12 (int 7 @1:10) (int 2 @1:14)) (neg @1:18 (int 1 @1:19))))))"
    );
    assert_eq!(
        dumped("fn f() { \"x{a.b}\" }"),
        "(fn f @1:1 (params) - - (block @1:8 (expr @1:10 (interp @1:10 \"x\" (member b @1:15 (var a @1:13))))))"
    );
}

#[test]
fn rejected_syntax_reports_a_syntax_diagnostic() {
    let cases = [
        (
            "type t = Int",
            "Expected a declaration (effect, error, impl, machine or fn) but found 'type'",
            (1, 1),
        ),
        ("type T = | ..", "Expected upper but found end of input", (1, 14)),
        ("fn main() { { a: 1 b: 2 } }", "Expected , but found 'b'", (1, 20)),
        ("effect E = | A(..R)", "Expected upper but found '..'", (1, 16)),
        (
            "effect E = | A\neffect F = | B(x: List<..R>)",
            "Row spreads are not supported by this prototype",
            (2, 24),
        ),
        (
            "impl h() for E {\n  A ?> true => 1\n}",
            "Guards are allowed on match arms only, not on operation clauses",
            (2, 5),
        ),
        ("fn main() {\n  let loop = 1\n}", "Expected ident but found 'loop'", (2, 7)),
        // A `for` binder is a pattern (N7); the checker rejects a refutable one.
        ("fn main() { for 1 xs { } }", "Expected in but found 'xs'", (1, 19)),
        (
            "impl h() for E { A as a => 1 }",
            "An operation pattern cannot take `as`; alias its arguments instead, as in A(x as y)",
            (1, 20),
        ),
        ("fn main() { x |> f(_, _) }", "A value pipe can fill only one hole", (1, 15)),
        ("fn main() { x -> f(_) }", "Closure pipe stages cannot have immediate holes", (1, 15)),
        (
            "machine m() for E {\n  state = Int\n  initial 0\n  S { S { A => 1 } }\n}",
            "Clause groups cannot be nested",
            (4, 7),
        ),
        // Only the first case's `|` is optional; later cases still need one.
        ("effect E = A B", "Expected a new line before the next declaration", (1, 14)),
        ("effect E = A -> Int B", "Expected a new line before the next declaration", (1, 21)),
        ("effect E = A | | B", "Expected a member name but found '|'", (1, 16)),
        ("effect E = | | A", "Expected a member name but found '|'", (1, 14)),
        ("effect E = A |", "Expected a member name but found end of input", (1, 15)),
        (
            "effect E = A\nB",
            "Expected a declaration (effect, error, impl, machine or fn) but found 'B'",
            (2, 1),
        ),
        // A case on its own line keeps its `|`, the first one included.
        ("effect E =\n    A -> Int", "An operation case on its own line starts with `|`", (2, 5)),
        ("effect E =\n    A\n    | B", "An operation case on its own line starts with `|`", (2, 5)),
        ("effect E =\n    ..F", "An operation case on its own line starts with `|`", (2, 5)),
        (
            "machine m() {\n  effect =\n    Inc -> Int\n  state = Int\n  initial 0\n  n, Inc => (n + 1, n)\n}",
            "An operation case on its own line starts with `|`",
            (3, 5),
        ),
        ("effect E =", "Effect E declares no operations", (1, 1)),
    ];
    for (text, message, at) in cases {
        let (s, error) = err(text);
        assert_eq!(error.code, SYNTAX, "{text}");
        assert_eq!((error.message.as_str(), error.js_location(&s)), (message, Some(at)), "{text}");
    }
}

// --- guards and recovery ------------------------------------------------------

#[test]
fn match_arms_take_guards() {
    let (s, program) = ok("fn main() { match x { y ?> y > 0 => 1\n _ => 0 } }");
    let ExprKind::Match(m) = &last_expr(&program).kind else { panic!("match") };
    let guard = m.arms[0].guard.as_ref().expect("a guard");
    assert_eq!(slice(&s, guard.span), "y > 0");
    assert!(m.arms[1].guard.is_none());
}

#[test]
fn catch_shows_the_match_form() {
    for (text, subject) in [
        ("fn main() { f(1) catch { E => 1 } }", "result"),
        ("fn main() { (f(1)) catch { E => 1 } }", "result"),
        ("fn main() { { f(1)! } catch { E => 1 } }", "({ ... })"),
    ] {
        let (_, error) = err(text);
        assert_eq!(error.code, SYNTAX, "{text}");
        assert!(
            error.message.contains(&format!(
                "match {subject} {{ Ok(value) => value, Err(pattern) => ... }}"
            )),
            "{text}: {}",
            error.message
        );
    }
    // An ordinary name everywhere else.
    ok("fn catch(n) { n }\nfn main() { let catch = catch(1)\n catch }");
}

#[test]
fn only_a_block_that_fills_the_parentheses_captures() {
    let captures = |text: &str| {
        let (source, program) = ok(text);
        telos_syntax::dump::dump(&program, &source).contains("(capture")
    };
    assert!(captures("fn main() { ({ 1 }) }"));
    assert!(captures("fn main() { f(({ 1 })) }"));
    for text in ["f({ 1 })", "({ 1 }, 1)", "({ 1 } given h())", "{ 1 }", "(1)", "({ 1 } + 1)"] {
        assert!(!captures(&format!("fn main() {{ {text} }}")), "{text}");
    }
}

// --- nesting limit -------------------------------------------------------------

/// Programs nesting one construct `n` times.
fn deep_cases(n: usize) -> Vec<(&'static str, String)> {
    let wrap = |body: String| format!("fn main() {{\n  {body}\n}}");
    let around = |open: &str, inner: &str, close: &str| {
        wrap(format!("{}{inner}{}", open.repeat(n), close.repeat(n)))
    };
    vec![
        ("parens", around("(", "1", ")")),
        ("tuples", around("(1, ", "1", ")")),
        ("blocks", around("{", "1", "}")),
        ("lets", around("{ let x = ", "1", " }")),
        ("negation", around("-", "1", "")),
        ("sum", around("", "1", " + 1")),
        ("arguments", around("f(", "1", ")")),
        ("calls", around("", "f", "()")),
        ("members", around("", "x", ".y")),
        ("propagation", around("", "x", "!")),
        ("pipes", around("", "x", " |> f")),
        ("given", around("(", "x", " given h)")),
        ("lambdas", around("fn { ", "1", " }")),
        ("conditionals", around("a ? { ", "1", " }")),
        ("matches", around("match x { _ => ", "1", " }")),
        ("types", format!("fn f(x: {}Int{}) {{ 1 }}", "List<".repeat(n), ">".repeat(n))),
        ("options", format!("fn f(x: Int{}) {{ 1 }}", "?".repeat(n))),
        (
            "patterns",
            wrap(format!("match x {{\n {}y{} => 1\n}}", "Some(".repeat(n), ")".repeat(n))),
        ),
        (
            "alternatives",
            wrap(format!("match x {{\n {}y{} => 1\n}}", "(A | ".repeat(n), ")".repeat(n))),
        ),
    ]
}

#[test]
fn pathological_nesting_fails_with_a_diagnostic() {
    // Far past the limit: without the limit these overflow the stack.
    for (name, text) in deep_cases(100_000) {
        let (s, error) = err(&text);
        assert_eq!(error.code, NESTING_TOO_DEEP, "{name}: {}", error.render(&s));
        assert_eq!(error.message, format!("Nesting is deeper than {DEFAULT_MAX_DEPTH} levels"));
        assert!(error.span.is_some(), "{name}");
    }
}

#[test]
fn nesting_up_to_the_limit_fits_in_a_small_stack() {
    // For each construct, the deepest program under the limit parses, and parsing,
    // dumping and dropping it fits in 2 MiB in an unoptimized build. (Optimized
    // builds need about a third of that, well inside the 1 MiB default Wasm stack.)
    let handle = std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            for index in 0..deep_cases(1).len() {
                let attempt = |n: usize| {
                    let (name, text) = deep_cases(n).swap_remove(index);
                    let source = source(&text);
                    match parse(&source) {
                        Ok(program) => {
                            let _ = telos_syntax::dump::dump(&program, &source);
                            Ok(())
                        }
                        Err(e) if e.code == NESTING_TOO_DEEP => Err(name),
                        Err(e) => panic!("{name} x{n}: {}", e.render(&source)),
                    }
                };
                let (mut ok, mut too_deep) = (1, DEFAULT_MAX_DEPTH as usize + 1);
                assert!(attempt(ok).is_ok() && attempt(too_deep).is_err());
                while too_deep - ok > 1 {
                    let mid = (ok + too_deep) / 2;
                    if attempt(mid).is_ok() {
                        ok = mid;
                    } else {
                        too_deep = mid;
                    }
                }
                // Every construct allows at least a quarter of the limit: one `if` level
                // nests an `if`, its block and the expression in it.
                assert!(
                    ok >= DEFAULT_MAX_DEPTH as usize / 4,
                    "{:?} allows only {ok}",
                    attempt(too_deep)
                );
            }
        })
        .expect("spawn");
    handle.join().expect("no stack overflow");
}

#[test]
fn the_limit_is_configurable() {
    let text = "fn main() { ((((1)))) }";
    let s = source(text);
    let mut options = ParseOptions::default();
    options.max_depth = 4;
    let error = parse_with(&s, options).expect_err("too deep");
    assert_eq!(error.code, NESTING_TOO_DEEP);
    assert_eq!(error.message, "Nesting is deeper than 4 levels");
    options.max_depth = 16;
    assert!(parse_with(&s, options).is_ok());
}

#[test]
fn types_records_and_absence_parse() {
    let text = "type User = { id: Int, name: String? }\ntype Shape<A> =\n    | Circle(r: Int)\n    | ..Other<A>\n    | Dot\n\nfn f(u: { name: String, ..R }) {\n    let { name, id: i, ..rest } = u\n    mut a = { ..u, id: 1 }\n    a.inner.x = 2\n    (u?, u?.name ?? \"x\" ?? \"y\", (u?)?, Some(u)!?)\n}\n";
    let (s, program) = ok(text);
    assert_eq!(
        telos_syntax::dump::dump(&program, &s),
        [
            "(type User @1:1 (tparams) (record (id Int) (name (Option String))))",
            "(type Shape @2:1 (tparams A) (union (alt Circle @3:7 (r Int)) (spread (Other A)) (alt Dot @5:7)))",
            "(fn f @7:1 (params (u (record (name String) ..R))) - - (block @7:32 (let-pattern @8:5 (precord (name -) (id (bind i)) ..rest) (var u @8:35)) (let-mut a @9:5 - (record @9:13 (.. (var u @9:17)) (id (int 1 @9:24)))) (set a.inner.x @10:5 (int 2 @10:17)) (expr @11:5 (tuple @11:5 (absent @11:7 (var u @11:6)) (coalesce @11:18 (optmember name @11:13 (var u @11:10)) (coalesce @11:25 (str \"x\" @11:21) (str \"y\" @11:28))) (absent @11:37 (absent @11:35 (var u @11:34))) (absent @11:48 (prop @11:47 (call @11:44 (var Some @11:40) (var u @11:45))))))))",
        ]
        .join("\n")
    );
}

#[test]
fn answer_contracts_and_request_descriptions() {
    // Completion clause, type parameters, `Effect<F, A>`, request patterns and `Effect<F>`
    // (§5.9, §13.1; provisional spellings).
    let text = "effect D =\n    | Find(id: Int) -> Int\nimpl h() for D {\n    Find(id) => id\n    return(v) => (v, 1)\n}\nfn f<A>(r: Effect<D, A>) -> A {\n    match r {\n        D.Find(x) => x\n    }\n}\nfn g() { Effect<D>.Find(1) }\n";
    let out = dumped(text);
    assert!(out.contains("(completion"), "{out}");
    assert!(out.contains("(request D.Find"), "{out}");
    assert!(out.contains("(type-path"), "{out}");
    let (_, program) = ok(text);
    let Decl::Fn(f) = &program.decls[2] else { panic!("fn") };
    assert_eq!(f.type_params.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["A"]);
    let text = "fn f<a>() { 1 }";
    assert!(
        rendered(text).contains("A lowercase parameter must select a record field"),
        "{text}: {}",
        rendered(text)
    );
}

#[test]
fn generic_effects_callable_types_and_row_spreads() {
    let (_, program) = ok("effect E<T> = | A(value: T) -> T\n\
         impl shown<T>() for E<T?> { A(value) => value }\n\
         fn twice<R>(f: fn() -> Int requires { Logger, ..R }) -> Int requires R { f() + f() }\n\
         fn through<A, R>(work: fn() -> A ..R) -> A ..R { work()* }");
    let Decl::Effect(e) = &program.decls[0] else { panic!("effect") };
    assert_eq!(e.type_params.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), ["T"]);
    let Decl::Impl(i) = &program.decls[1] else { panic!("impl") };
    assert_eq!(i.type_params.len(), 1);
    assert_eq!(i.effect_args.len(), 1);
    let Decl::Fn(twice) = &program.decls[2] else { panic!("fn") };
    let Some(TypeKind::Fn { requires: Some(r), .. }) = twice.params[0].ty.as_ref().map(|t| &t.kind)
    else {
        panic!("callable parameter type");
    };
    assert_eq!(r.spreads.iter().map(|s| s.name.as_str()).collect::<Vec<_>>(), ["R"]);
    let Decl::Fn(through) = &program.decls[3] else { panic!("fn") };
    assert!(matches!(through.ret.as_ref().map(|t| &t.kind), Some(TypeKind::Full { .. })));
}

#[test]
fn given_and_continuations_use_the_current_spelling() {
    let (_, program) = ok(
        "impl h() for Ask {\n Get, _ => 7\n Put(v), k => k(v)\n}\nfn f() { Ask.Get\n given h() }",
    );
    let Decl::Impl(i) = &program.decls[0] else { panic!("impl") };
    assert_eq!(i.clauses[0].resume.as_ref().map(|r| r.name.as_str()), Some("_"));
    assert_eq!(i.clauses[1].resume.as_ref().map(|r| r.name.as_str()), Some("k"));
    assert_eq!(i.clauses[1].patterns.len(), 1);
    // The former keyword and the conventional continuation name are identifiers.
    ok("fn with(resume: Int) { resume }");
    assert!(rendered("fn f() { Ask.Get with h() }").contains("error[syntax]"));
    assert!(rendered("impl h() for Ask { Get with k => k(1) }").contains("error[syntax]"));
    assert!(
        rendered("machine m() for Ask {\n state = Int\n initial 0\n _, Get, _ => 1\n}")
            .contains("explicit continuation")
    );
}

#[test]
fn provisions_replace_chains_in_surface_syntax() {
    ok("fn f() { work() given { a(), b, } }");
    ok("fn f() { work() given {} }");
    ok("fn f() { work()\n given {\n a(),\n b()\n } }");
    ok("fn f() { (work() given a()) given b() }");
    ok("fn f() { work() given { (choose() given a()), b() } }");
    for source in [
        "fn f() { work() given a() given b() }",
        "fn f() { work() given a()\n given b() }",
        "fn f() { work() given { a(), b() } given c() }",
    ] {
        assert!(rendered(source).contains("Use given { a, b }"), "{source}");
    }
    assert!(rendered("fn f() { work() given { a(), b() } as x }").contains("error[syntax]"));
}

#[test]
fn indexing_is_postfix_on_the_same_line_only() {
    let (source, program) = ok("fn main() {\n    g[1][2]\n}");
    let ExprKind::Index { object, open, .. } = &last_expr(&program).kind else {
        panic!("expected an index");
    };
    assert_eq!(slice(&source, *open), "[");
    assert_eq!(source.position(open.start).utf8_column, 9);
    assert!(matches!(object.kind, ExprKind::Index { .. }));
    // The outer index is the last `[`. A `[` on the next line starts a list literal statement.
    let (_, program) = ok("fn main() {\n    xs\n    [\n        1,\n        2\n    ]\n}");
    assert_eq!(main_body(&program).stmts.len(), 2);
    assert!(matches!(last_expr(&program).kind, ExprKind::List(_)));
}

#[test]
fn places_mix_fields_and_indices() {
    let (source, program) = ok("fn main() {\n    mut r = { a: [[0]] }\n    r.a[0][i + 1] = 2\n}");
    let Some(StmtKind::SetField { root, path, .. }) =
        main_body(&program).stmts.last().map(|s| &s.kind)
    else {
        panic!("expected a place");
    };
    assert_eq!(root.as_str(), "r");
    assert!(matches!(&path[0], Selector::Field(f) if f.as_str() == "a"));
    assert!(matches!(&path[1], Selector::Index { .. }));
    let Selector::Index { index, open } = &path[2] else { panic!("expected an index") };
    assert_eq!(slice(&source, index.span), "i + 1");
    assert_eq!(slice(&source, *open), "[");
}

#[test]
fn there_is_no_optional_indexing() {
    assert_eq!(
        rendered("fn main(xs) {\n    xs?[0]\n}"),
        "test.telos:2:8: error[syntax]: There is no optional indexing: write `(xs?)[i]` to \
         propagate absence, or use `List.get(xs, i)`"
    );
}

#[test]
fn named_and_grouped_requirements() {
    ok("fn f() requires db: Database { db.Get() }");
    ok("fn f<R>() requires { db: Database, Logger, ..R, } { () }");
    for invalid in [
        "fn f() requires A | B { () }",
        "fn f() requires { A B } { () }",
        "fn f() requires { db: A, db: B } { () }",
        "fn f() requires { db: A, other: A } { () }",
        "fn f(db: Int) requires db: A { () }",
    ] {
        err(invalid);
    }
}
