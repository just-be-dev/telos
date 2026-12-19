//! The `File` capability (spec §4.2, §6.2; audit R11): `File.open(path, use)`,
//! defined with `bracket` (provisional: audit decision P4) over host operations.
//!
//! The spec uses `File.open` without defining it, and it is not syntax: [`link`]
//! lowers each call after parsing (the parser keeps the call as written, so its tree
//! matches the reference) and adds the declarations below when a program uses it.
//! A program that declares its own `File` is left alone.
//!
//! ```text
//! File.open(path, use)
//! // becomes
//! {
//!     let #file_path = path
//!     let #file_use = use              // a `fn(file)` gets `file: OpenFile`
//!     bracket(
//!         fn() { File.Open(#file_path) },
//!         fn(#file) { File.Close(#file) },
//!         fn(#file) { #file_use(#file_capability) with #opened(#file) as #file_capability },
//!     )
//! }
//! ```
//!
//! So opening failure skips `use` and is the call's `Err`; once opened the file is
//! closed exactly once on every exit but worker loss (cancellation, failure, a
//! defect or limit, a discarded continuation), and `use` returns into `Ok`. `use`
//! receives an installation of [`OPEN_FILE`]: `file.ReadLine`, `file.ReadAll` and
//! `file.Write(text)` forward to the host operations with the opened handle.
//!
//! The host side is the effect [`FILE`] (granted like any capability; the portable
//! crates touch no file system):
//!
//! - `Open(path) -> Result<Int, FileError>`: open an existing file for reading from
//!   its start and appending; the `Int` is a handle the host chose.
//!   `FileNotFound(path)` or `PermissionDenied(path)` (also for a path outside what
//!   the host grants).
//! - `ReadLine(handle) -> Result<String, FileError>`: the next line without its line
//!   ending; `""` at the end of the file.
//! - `ReadAll(handle) -> Result<String, FileError>`: the rest of the file.
//! - `Write(handle, text) -> Unit`: append `text` (infallible as in §6.2; a host that
//!   cannot write fails the request as a defect).
//! - `Close(handle) -> Unit`: close it; the release of the scope.

use telos_core::{Source, Span};

use crate::ast::{
    Arg, Block, Decl, Else, Expr, ExprKind, Ident, ImplDecl, InterpPart, Lambda, LoopKind,
    MachineDecl, Param, Program, RecordEntry, Selector, Stmt, StmtKind, Type, TypeKind, With,
};

/// The host effect of the file capability.
pub const FILE: &str = "File";
/// The effect of an opened file, the type of the value `File.open` passes to `use`.
pub const OPEN_FILE: &str = "OpenFile";
/// The implementation of [`OPEN_FILE`] for a handle; `#` keeps it out of reach.
const OPENED: &str = "#opened";

const DECLARATIONS: &str = "\
error FileError {
    FileNotFound(path: String)
    PermissionDenied(path: String)
}

effect File =
    | Open(path: String) -> Result<Int, FileError>
    | ReadLine(handle: Int) -> Result<String, FileError>
    | ReadAll(handle: Int) -> Result<String, FileError>
    | Write(handle: Int, text: String) -> Unit
    | Close(handle: Int) -> Unit

effect OpenFile =
    | ReadLine -> Result<String, FileError>
    | ReadAll -> Result<String, FileError>
    | Write(text: String) -> Unit

impl opened(handle: Int) for OpenFile {
    ReadLine => File.ReadLine(handle)
    ReadAll => File.ReadAll(handle)
    Write(text) => File.Write(handle, text)
}
";

/// The declarations [`link`] adds, as parsed from their own text. Their spans are
/// positions in that text, not in the program's source.
///
/// # Panics
///
/// Never: the text is fixed and parses (a test checks it).
#[must_use]
pub fn declarations() -> Vec<Decl> {
    #[allow(clippy::expect_used)]
    let source = Source::new("<telos library: File>", DECLARATIONS).expect("small");
    #[allow(clippy::expect_used)]
    let mut program = crate::parse(&source).expect("the library parses");
    for decl in &mut program.decls {
        if let Decl::Impl(d) = decl {
            d.name.name = OPENED.to_owned();
        }
    }
    program.decls
}

/// Lower every `File.open(path, use)` call of `program` and, if there was one, add
/// the library declarations. Returns whether it did. A program that declares a
/// `File` of its own is not changed.
pub fn link(program: &mut Program) -> bool {
    if program.decls.iter().any(|d| declared_name(d) == Some(FILE)) {
        return false;
    }
    let mut used = false;
    visit_expressions(program, &mut |e| used |= lower(e));
    if used {
        program.decls.extend(declarations());
    }
    used
}

// --- the traversal prelude ----------------------------------------------------

/// The traversal effect `for` loops use (spec §2.2, §5.6.6).
pub const ITERATE: &str = "Iterate";
/// The effect of sources that can be traversed last item first (spec §2.3.8).
pub const REVERSE: &str = "Reverse";
/// The effects of the traversal prelude. No host provides them: a request of one
/// that no evidence answers is an error at check time.
pub const TRAVERSAL_EFFECTS: [&str; 2] = [ITERATE, REVERSE];

/// The prefix of the names of the standard `Iterate` implementations, which `for`
/// may lower to the runtime's built-in traversal (iteration design D.9). No program
/// can write a name with `#`.
pub const STANDARD_ITERATE: &str = "impl Iterate#std/";
/// The prefix of the names of the standard `Reverse` implementations.
pub const STANDARD_REVERSE: &str = "impl Reverse#std/";

/// The built-in first state of a standard traversal: `0` for a list or the scalars
/// of a string (an index, a byte offset), the first integer of a range or an `Int`
/// view. Reachable only from the declarations below.
pub const ITERATE_START: &str = "#iterate_start";
/// The built-in step of a standard traversal: `(item, next state)` or `None`.
pub const ITERATE_STEP: &str = "#iterate_step";
/// The built-in first state of a standard reverse traversal: the last index of a
/// list, the last item of a range or `Range.by` view.
pub const REVERSE_START: &str = "#reverse_start";
/// The built-in step of a standard reverse traversal: `(item, previous state)` or
/// `None`.
pub const REVERSE_STEP: &str = "#reverse_step";
/// The constructor of `Reversed<S>`, which only `reversed` applies.
pub const REVERSED_VIEW: &str = "#reversed";
/// The view type `reversed` returns.
pub const REVERSED: &str = "Reversed";

const ITERATE_DECLARATIONS: &str = "\
effect Iterate<Source -> Item, State> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?

effect Reverse<Source -> Item, State> =
    | Start(source: Source) -> State
    | Next(source: Source, state: State) -> (Item, State)?

type Reversed<S> = | ReversedView(S)

fn reversed<S>(source: S) -> Reversed<S> requires Reverse<S> {
    ReversedView(source)
}

impl<T> Iterate<List<T>, T, Int> {
    Start(source) => iterate_start(source)
    Next(source, state) => iterate_step(source, state)
}

impl Iterate<Range, Int, Int> {
    Start(source) => iterate_start(source)
    Next(source, state) => iterate_step(source, state)
}

impl Iterate<Stepped, Int, Int> {
    Start(source) => iterate_start(source)
    Next(source, state) => iterate_step(source, state)
}

impl Iterate<Scalars, String, Int> {
    Start(source) => iterate_start(source)
    Next(source, state) => iterate_step(source, state)
}

impl<S, T, St> Iterate<Reversed<S>, T, St> requires Reverse<S, T, St> {
    Start(ReversedView(source)) => Reverse.Start(source)
    Next(ReversedView(source), state) => Reverse.Next(source, state)
}

impl<T> Reverse<List<T>, T, Int> {
    Start(source) => reverse_start(source)
    Next(source, state) => reverse_step(source, state)
}

impl Reverse<Range, Int, Int> {
    Start(source) => reverse_start(source)
    Next(source, state) => reverse_step(source, state)
}

impl Reverse<Stepped, Int, Int> {
    Start(source) => reverse_start(source)
    Next(source, state) => reverse_step(source, state)
}
";

/// The names of the standard implementations, in declaration order.
const STANDARD_IMPLS: [&str; 8] = [
    "impl Iterate#std/List",
    "impl Iterate#std/Range",
    "impl Iterate#std/Stepped",
    "impl Iterate#std/Scalars",
    "impl Iterate#std/Reversed",
    "impl Reverse#std/List",
    "impl Reverse#std/Range",
    "impl Reverse#std/Stepped",
];

/// The traversal prelude: `Iterate`, `Reverse`, `Reversed` and `reversed`, and the
/// standard implementations, with spans from `base` on.
///
/// # Panics
///
/// Never: the text is fixed and parses (a test checks it).
#[must_use]
pub fn iterate_declarations(base: u32) -> Vec<Decl> {
    #[allow(clippy::expect_used)]
    let source = Source::new("<telos prelude: traversal>", ITERATE_DECLARATIONS).expect("small");
    #[allow(clippy::expect_used)]
    let mut program =
        crate::parse_with(&source, crate::ParseOptions::default().at_base(base)).expect("parses");
    let mut names = STANDARD_IMPLS.iter();
    for decl in &mut program.decls {
        match decl {
            Decl::Impl(d) => {
                if let Some(name) = names.next() {
                    d.name.name = (*name).to_owned();
                }
                for c in &mut d.clauses {
                    c.patterns.iter_mut().for_each(hide_view_ctor);
                }
            }
            Decl::Type(d) => {
                if let crate::ast::TypeBody::Union(variants) = &mut d.body {
                    for v in variants {
                        if let crate::ast::Alternative::Ctor { name, .. } = v
                            && name.name == "ReversedView"
                        {
                            name.name = REVERSED_VIEW.to_owned();
                        }
                    }
                }
            }
            _ => {}
        }
    }
    visit_expressions(&mut program, &mut |e| {
        if let ExprKind::Var(name) = &mut e.kind
            && let Some(hidden) = match name.as_str() {
                "iterate_start" => Some(ITERATE_START),
                "iterate_step" => Some(ITERATE_STEP),
                "reverse_start" => Some(REVERSE_START),
                "reverse_step" => Some(REVERSE_STEP),
                "ReversedView" => Some(REVERSED_VIEW),
                _ => None,
            }
        {
            *name = hidden.to_owned();
        }
    });
    program.decls
}

fn hide_view_ctor(p: &mut crate::ast::Pattern) {
    if let crate::ast::PatternKind::Ctor { name, .. } = &mut p.kind
        && name.name == "ReversedView"
    {
        name.name = REVERSED_VIEW.to_owned();
    }
}

/// Add the traversal prelude to `program`, after its own declarations, with spans
/// past the end of its text. Does nothing when it is there already, or when the
/// program declares `Iterate` or `Reverse` itself (the checker rejects that
/// declaration). A program's own `reversed` or `Reversed` keeps its name: the
/// prelude's `reversed` is then left out, and a program that declares a type
/// `Reversed` gets no reversal at all (its own type would be ambiguous with the
/// prelude's).
///
/// The consumers and adapters are not here: they are the ordinary module
/// `std/iterate`, which a program imports.
///
/// Returns the names of the declarations added, which are the prelude's, not the
/// program's (the checker does not report their types).
pub fn link_iterate(program: &mut Program) -> Vec<String> {
    let declares = |d: &Decl| match d {
        Decl::Effect(e) => e.name.name == ITERATE || e.name.name == REVERSE,
        Decl::Impl(i) => i.name.name.starts_with(STANDARD_ITERATE),
        _ => false,
    };
    if program.decls.iter().any(declares) {
        return Vec::new();
    }
    let declared: std::collections::HashSet<String> =
        program.decls.iter().filter_map(declared_name).map(str::to_owned).collect();
    let mut added = Vec::new();
    let base = program.decls.iter().map(|d| d.span().end).max().unwrap_or(0).saturating_add(1);
    let own_type = declared.contains(REVERSED);
    for decl in iterate_declarations(base) {
        let reversal = match &decl {
            Decl::Effect(e) => e.name.name == REVERSE,
            Decl::Type(_) => true,
            Decl::Fn(_) => true,
            Decl::Impl(i) => {
                i.name.name.starts_with(STANDARD_REVERSE) || i.name.name.ends_with("Reversed")
            }
            _ => false,
        };
        if reversal && own_type {
            continue;
        }
        if matches!(&decl, Decl::Fn(f) if declared.contains(&f.name.name)) {
            continue;
        }
        added.extend(declared_name(&decl).map(str::to_owned));
        program.decls.push(decl);
    }
    added
}

/// Visit every expression in the program, children before parents.
pub fn visit_expressions(program: &mut Program, f: &mut dyn FnMut(&mut Expr)) {
    for decl in &mut program.decls {
        match decl {
            Decl::Fn(d) => block(&mut d.body, f),
            Decl::Impl(d) => impl_(d, f),
            Decl::Machine(MachineDecl { init, initial, clauses, .. }) => {
                stmts(init, f);
                expr(initial, f);
                for c in clauses {
                    expr(&mut c.body, f);
                }
            }
            Decl::Effect(_) | Decl::Error(_) | Decl::ErrorSet(_) | Decl::Type(_) => {}
        }
    }
}

fn declared_name(d: &Decl) -> Option<&str> {
    Some(match d {
        Decl::Effect(d) => &d.name.name,
        Decl::Error(d) => &d.name.name,
        Decl::ErrorSet(d) => &d.name.name,
        Decl::Impl(d) => &d.name.name,
        Decl::Fn(d) => &d.name.name,
        Decl::Machine(d) => &d.name.name,
        Decl::Type(d) => &d.name.name,
    })
}

/// Lower `e` if it is `File.open(path, use)`.
fn lower(e: &mut Expr) -> bool {
    let ExprKind::Call { callee, args, open } = &mut e.kind else { return false };
    let ExprKind::Member { object, name } = &callee.kind else { return false };
    if name.name != "open" || !matches!(&object.kind, ExprKind::Var(n) if n == FILE) {
        return false;
    }
    let [Arg::Expr(_), Arg::Expr(_)] = args.as_slice() else { return false };
    let (at, open) = (e.span, *open);
    let mut taken = std::mem::take(args).into_iter();
    let (Some(Arg::Expr(path)), Some(Arg::Expr(mut use_))) = (taken.next(), taken.next()) else {
        return false;
    };
    // The value `use` receives is an `OpenFile` installation; say so on a literal.
    if let ExprKind::Lambda(l) = &mut use_.kind
        && let [p] = l.params.as_mut_slice()
        && p.ty.is_none()
    {
        p.ty = Some(Type {
            kind: TypeKind::Name { name: ident(OPEN_FILE, p.span), args: Vec::new() },
            span: p.span,
        });
    }
    let node = |kind| Expr { kind, span: at };
    let var = |n: &str| node(ExprKind::Var(n.to_owned()));
    let call = |callee: Expr, args: Vec<Expr>| {
        node(ExprKind::Call {
            callee: Box::new(callee),
            args: args.into_iter().map(Arg::Expr).collect(),
            open,
        })
    };
    let op =
        |name: &str| node(ExprKind::Member { object: Box::new(var(FILE)), name: ident(name, at) });
    let lambda = |params: &[&str], body: Expr| {
        let params =
            params.iter().map(|n| Param { name: ident(n, at), ty: None, span: at }).collect();
        let body = Block { stmts: vec![stmt(StmtKind::Expr(body), at)], span: at };
        node(ExprKind::Lambda(Box::new(Lambda { params, ret: None, requires: None, body })))
    };
    let acquire = lambda(&[], call(op("Open"), vec![var("#file_path")]));
    let release = lambda(&["#file"], call(op("Close"), vec![var("#file")]));
    let installed = With {
        body: call(var("#file_use"), vec![var("#file_capability")]),
        implementation: call(var(OPENED), vec![var("#file")]),
        alias: Some(ident("#file_capability", at)),
        with_span: at,
        only: None,
    };
    let body = lambda(&["#file"], node(ExprKind::With(Box::new(installed))));
    let bracket = call(var("bracket"), vec![acquire, release, body]);
    let bind = |name: &str, init: Expr| {
        stmt(StmtKind::Let { name: ident(name, at), mutable: false, ty: None, init }, at)
    };
    let stmts =
        vec![bind("#file_path", path), bind("#file_use", use_), stmt(StmtKind::Expr(bracket), at)];
    e.kind = ExprKind::Block(Block { stmts, span: at });
    true
}

fn ident(name: &str, span: Span) -> Ident {
    Ident { name: name.to_owned(), span }
}

fn stmt(kind: StmtKind, span: Span) -> Stmt {
    Stmt { kind, span }
}

// --- a post-order walk over every expression ---------------------------------

type Visit<'a> = dyn FnMut(&mut Expr) + 'a;

fn block(b: &mut Block, f: &mut Visit<'_>) {
    stmts(&mut b.stmts, f);
}

fn stmts(ss: &mut [Stmt], f: &mut Visit<'_>) {
    for s in ss {
        match &mut s.kind {
            StmtKind::Let { init, .. } | StmtKind::LetPattern { init, .. } => expr(init, f),
            StmtKind::Assign { value, .. } => expr(value, f),
            StmtKind::SetField { path, value, .. } => {
                for selector in path {
                    if let Selector::Index { index, .. } = selector {
                        expr(index, f);
                    }
                }
                expr(value, f);
            }
            StmtKind::Expr(e) => expr(e, f),
        }
    }
}

fn expr(e: &mut Expr, f: &mut Visit<'_>) {
    match &mut e.kind {
        ExprKind::TypePath(..) => {}
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Str(_)
        | ExprKind::Bool(_)
        | ExprKind::Unit
        | ExprKind::Var(_)
        | ExprKind::Incoming { .. }
        | ExprKind::Evidence(_)
        | ExprKind::Continue => {}
        ExprKind::Impl(d) => impl_(d, f),
        ExprKind::Interp(parts) => {
            for p in parts {
                if let InterpPart::Expr(e) = p {
                    expr(e, f);
                }
            }
        }
        ExprKind::List(items) | ExprKind::Tuple(items) | ExprKind::Provision(items) => {
            items.iter_mut().for_each(|i| expr(i, f))
        }
        ExprKind::Block(b) => block(b, f),
        ExprKind::Lambda(l) => block(&mut l.body, f),
        ExprKind::If(i) => if_(i, f),
        ExprKind::Negate(e)
        | ExprKind::Member { object: e, .. }
        | ExprKind::Propagate { operand: e, .. }
        | ExprKind::Forward { operand: e, .. }
        | ExprKind::Absent { operand: e, .. }
        | ExprKind::OptionalMember { object: e, .. }
        | ExprKind::Request(e, _) => expr(e, f),
        ExprKind::Binary { left, right, .. }
        | ExprKind::Index { object: left, index: right, .. } => {
            expr(left, f);
            expr(right, f);
        }
        ExprKind::Catch { operand, arms, .. } => {
            expr(operand, f);
            for a in arms {
                if let Some(g) = &mut a.guard {
                    expr(g, f);
                }
                expr(&mut a.body, f);
            }
        }
        ExprKind::CausedBy { error, cause, .. } => {
            expr(error, f);
            expr(cause, f);
        }
        ExprKind::Call { callee, args, .. } => {
            expr(callee, f);
            for a in args {
                if let Arg::Expr(e) = a {
                    expr(e, f);
                }
            }
        }
        ExprKind::With(w) => {
            expr(&mut w.body, f);
            expr(&mut w.implementation, f);
        }
        ExprKind::Match(m) => {
            expr(&mut m.scrutinee, f);
            for a in &mut m.arms {
                if let Some(g) = &mut a.guard {
                    expr(g, f);
                }
                expr(&mut a.body, f);
            }
        }
        ExprKind::Record(entries) => {
            for entry in entries {
                match entry {
                    RecordEntry::Field { value, .. } | RecordEntry::Spread(value) => expr(value, f),
                }
            }
        }
        ExprKind::Coalesce { value, fallback, .. } => {
            expr(value, f);
            expr(fallback, f);
        }
        ExprKind::Loop(l) => {
            match &mut l.kind {
                LoopKind::Loop => {}
                LoopKind::While(c) => expr(c, f),
                LoopKind::For { items, traversal, .. } => {
                    expr(items, f);
                    if let Some(t) = traversal {
                        expr(&mut t.start, f);
                        expr(&mut t.next, f);
                    }
                }
            }
            block(&mut l.body, f);
        }
        ExprKind::Break(v) | ExprKind::Return(v) => {
            if let Some(v) = v {
                expr(v, f);
            }
        }
    }
    f(e);
}

fn impl_(d: &mut ImplDecl, f: &mut Visit<'_>) {
    stmts(&mut d.init, f);
    for c in &mut d.clauses {
        expr(&mut c.body, f);
    }
    if let Some(c) = &mut d.completion {
        expr(&mut c.body, f);
    }
}

fn if_(i: &mut crate::ast::If, f: &mut Visit<'_>) {
    expr(&mut i.cond, f);
    block(&mut i.then, f);
    match &mut i.otherwise {
        None => {}
        Some(Else::Block(b)) => block(b, f),
        Some(Else::If(i)) => if_(i, f),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_declarations_parse() {
        let decls = declarations();
        assert_eq!(
            decls.iter().filter_map(declared_name).collect::<Vec<_>>(),
            ["FileNotFound", "PermissionDenied", "FileError", "File", "OpenFile", OPENED]
        );
    }

    fn linked(text: &str) -> (bool, Program) {
        let source = Source::new("t", text).expect("small");
        let mut program = crate::parse(&source).expect("parses");
        let used = link(&mut program);
        (used, program)
    }

    /// The first declaration of `p`, dumped against `text`.
    fn first(p: &Program, text: &str) -> String {
        let source = Source::new("t", text).expect("small");
        crate::dump::dump(&Program { decls: vec![p.decls[0].clone()] }, &source)
    }

    #[test]
    fn a_program_without_file_open_is_unchanged() {
        let (used, p) = linked("fn main() { 1 }\n");
        assert!(!used);
        assert_eq!(p.decls.len(), 1);
    }

    #[test]
    fn a_program_declaring_file_is_unchanged() {
        let (used, _) = linked(
            "effect File =\n    | Open(p: String) -> Unit\n\nfn main() { File.open(1, 2) }\n",
        );
        assert!(!used);
    }

    #[test]
    fn nested_calls_are_lowered() {
        let text =
            "fn main() {\n    File.open(\"a\", fn(a) { File.open(\"b\", fn(b) { 1 }) })\n}\n";
        let (used, p) = linked(text);
        assert!(used);
        let dumped = first(&p, text);
        assert!(!dumped.contains("member open"), "{dumped}");
        assert_eq!(dumped.matches("(var bracket").count(), 2, "{dumped}");
    }
}
