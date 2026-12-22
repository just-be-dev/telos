//! The syntax tree, a port of `src/ast.ts` with a byte [`Span`] on every node.
//!
//! This is the contract between the parser and its consumers (the checker and the
//! runtime). It mirrors the TypeScript reference node for node, so the reference's
//! checker and evaluator port directly, and adds what that tree drops:
//!
//! - a `span` on every node and name ([`Ident`]), covering the node's source text;
//! - the absence of annotations (`ret: None`, an operation without `->`) instead of
//!   a filled-in `Unit`, and `requires _` apart from no `requires` ([`Requires`]);
//! - partial-application holes as [`Arg::Hole`] with their span;
//! - the group a machine clause came from ([`MachineClause::group`]).
//!
//! # Where the TypeScript reference reports a node
//!
//! The reference's `loc` is the start of one token, not always the node's first.
//! [`Expr::anchor`] and [`Pattern::anchor`] return the span whose start is that
//! `loc` (the operator of a binary expression, the `(` of a call, the name of a
//! member access, the `!` of a propagation, the `given` of a handler and the `as` of
//! an alias); for every other node it is the node's own span. Diagnostics that must
//! render exactly as the reference does should point at the anchor.
//!
//! # Desugaring done by the parser
//!
//! As in the reference, these forms do not appear in the tree:
//!
//! - **Pipes** (`|>`, `<|`, `->`, `<-`) are lowered to calls. A value pipe
//!   `x |> f(a)` becomes the block `{ let #input = x; f(#input, a) }` ([`PIPE_INPUT`]
//!   is a name no program can write); a closure pipe `x -> f(a)` becomes
//!   `f(fn { x }, a)`. A hole `_` in the stage receives the input instead of the
//!   first (`|>`, `->`) or last (`<|`, `<-`) argument. A parenthesized stage is called
//!   as a whole. Every node built this way has the operator's span.
//! - **`T?`** is the type `Option<T>`; its `Option` name has the span of the `?`.
//! - **`(e)`, `(T)`, `(P)`** are `e`, `T` and `P` (spans without the parentheses);
//!   `()` is the unit value, unit type or empty tuple pattern.
//! - **Clause groups** `S { Op => e ... }` in a machine become one
//!   [`MachineClause`] per inner clause, each with a copy of the head pattern `S`.
//! - **Inline machine effects** (`effect = | Op ...` inside a machine) stay in
//!   [`MachineDecl::inline_effect`], named after the machine with its first letter
//!   upper-cased.
//! - **Compound assignment** `x += e` (also `-=`, `*=`, `/=`, `%=`) is the
//!   assignment `x = x + e`, the operator and the read of `x` with the span of the
//!   compound operator.

use telos_core::Span;

pub use crate::int::IntLiteral;

/// The variable a value pipe binds its input to. `#` cannot start a Telos name,
/// so no program can refer to or shadow it.
pub const PIPE_INPUT: &str = "#input";

/// A name and where it is written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Ident {
    /// The name.
    pub name: String,
    /// Its span; for a name the parser made up, the construct it stands for.
    pub span: Span,
}

impl Ident {
    /// The parameter of a computed record label. Brackets cannot occur in an
    /// ordinary identifier, so symbolic and concrete fields are disjoint.
    pub fn label(&self) -> Option<&str> {
        self.name.strip_prefix('[')?.strip_suffix(']')
    }

    /// The name as a string slice.
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.name
    }
}

// --- types -------------------------------------------------------------------

/// A type annotation: parsed, not checked.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Type {
    /// What it says.
    pub kind: TypeKind,
    /// Its source text.
    pub span: Span,
}

/// The forms of [`Type`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeKind {
    /// `Int`, `List<Int>`, `Result<T, E1 | E2>`, `Option<T>` (also written `T?`).
    Name {
        /// The type constructor.
        name: Ident,
        /// The arguments in `<...>`; empty without them.
        args: Vec<Type>,
    },
    /// `(A, B)`; `()` is the unit type.
    Tuple(Vec<Type>),
    /// `_`: left to inference.
    Hole,
    /// `A | B` inside type arguments: error alternatives or a requirement row.
    Union(Vec<Type>),
    /// `{ name: T, ..R }` (spec §2.3.2): a structural record type; `rest` names a row
    /// variable standing for further fields.
    Record {
        /// The written fields, in source order.
        fields: Vec<FieldType>,
        /// `..R`, if written.
        rest: Option<Ident>,
    },
    /// `fn(A, B) -> C requires R` (spec §2.3.3): a callable. Without `->` the
    /// result is `Unit`; without `requires` the requirement row is inferred.
    Fn {
        /// The parameter types.
        params: Vec<Type>,
        /// The result, if written; a full row (`-> B ..R`) is [`TypeKind::Full`].
        ret: Option<Box<Type>>,
        /// The `requires` clause, if written.
        requires: Option<Requires>,
    },
    /// `..R` inside a row: an error-set or requirement-row variable spread into it
    /// (spec §5.8).
    Spread(Ident),
    /// `B ..R` in a result position (spec §5.8.1): the payload `B` and the full
    /// computation rows spread around it, in source order.
    Full {
        /// The successful payload.
        payload: Box<Type>,
        /// The full-row variables.
        rows: Vec<Ident>,
    },
}

/// `name: T` in a record type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldType {
    /// The field name.
    pub name: Ident,
    /// Its type.
    pub ty: Type,
}

// --- patterns ----------------------------------------------------------------

/// A literal in a pattern or an expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Literal {
    /// An integer; patterns may be negative (`-1`).
    Int(IntLiteral),
    /// A string, escapes decoded.
    Str(String),
    /// `true` or `false`.
    Bool(bool),
}

/// An inclusive interval of integers, `(first, last)`: what a literal or range
/// pattern matches, for coverage.
pub type IntInterval = (IntLiteral, IntLiteral);

/// The non-empty intervals that `within` splits into at the boundaries of `cuts`,
/// in ascending order: each piece lies wholly inside or wholly outside every interval
/// of `cuts`. Without `within`, the pieces of the union of `cuts`. Coverage uses the
/// pieces as the cases of an `Int` position holding range patterns (spec §2.3.7).
#[must_use]
pub fn split_intervals(within: Option<&IntInterval>, cuts: &[IntInterval]) -> Vec<IntInterval> {
    let mut points: Vec<IntLiteral> = Vec::new();
    for (first, last) in cuts.iter().chain(within) {
        if first <= last {
            points.push(first.clone());
            points.push(last.succ());
        }
    }
    if let Some((lo, hi)) = within {
        if lo > hi {
            return Vec::new();
        }
        let end = hi.succ();
        points.retain(|p| lo <= p && *p <= end);
    }
    points.sort();
    points.dedup();
    points
        .windows(2)
        .map(|w| (w[0].clone(), w[1].pred()))
        .filter(|(a, b)| within.is_some() || cuts.iter().any(|(c, d)| c <= a && b <= d))
        .collect()
}

/// A pattern in a `match` arm, an operation clause or a machine clause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Pattern {
    /// What it matches.
    pub kind: PatternKind,
    /// Its source text.
    pub span: Span,
}

/// The forms of [`Pattern`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PatternKind {
    /// `_`.
    Wild,
    /// `x`: matches anything and binds it.
    Bind(Ident),
    /// `1`, `-1`, `"s"`, `true`.
    Lit(Literal),
    /// `1..3`, `-5..-1` (spec §2.3.7): an `Int` from `start` to `end`, both included.
    /// Empty when `start > end`; the checker reports such a pattern.
    Range {
        /// The first matched integer.
        start: IntLiteral,
        /// The last matched integer.
        end: IntLiteral,
    },
    /// `(P, Q)`; `()` matches unit.
    Tuple(Vec<Pattern>),
    /// `Locked` or `Authenticated(account)`: a machine state, `Ok`/`Err` or an error.
    Ctor {
        /// The constructor.
        name: Ident,
        /// Its argument patterns; empty without parentheses.
        args: Vec<Pattern>,
    },
    /// `Effect.Op(P, ...)` or `Effect.Op` (spec §5.9.1): a request description
    /// (`Effect<F, A>`) for that operation, its stored arguments matched in order.
    /// Matching never performs the operation.
    Request {
        /// The effect.
        effect: Ident,
        /// The operation.
        op: Ident,
        /// The argument patterns; empty without parentheses.
        args: Vec<Pattern>,
    },
    /// `P as name` (spec §2.3.6): match `P` and bind the whole matched value.
    Alias {
        /// The aliased pattern.
        pattern: Box<Pattern>,
        /// The bound name.
        name: Ident,
        /// The `as` keyword (the reference's `loc`).
        as_span: Span,
    },
    /// `P1 | P2`: the first alternative that matches; all bind the same names.
    Or(Vec<Pattern>),
    /// `{ name, id: p, ..rest }` (spec §2.3.2): named fields, and optionally the
    /// record of the remaining fields.
    Record {
        /// The named fields, in source order.
        fields: Vec<FieldPattern>,
        /// `..rest` (or `.._`), if written.
        rest: Option<Ident>,
    },
}

/// `name` or `name: pattern` in a record pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FieldPattern {
    /// The field name.
    pub name: Ident,
    /// The field's pattern; `None` binds the field to its own name.
    pub pattern: Option<Pattern>,
}

impl Pattern {
    /// The span whose start is where the TypeScript reference reports this pattern:
    /// the `as` of an alias, otherwise [`span`](Self::span).
    #[must_use]
    pub fn anchor(&self) -> Span {
        match &self.kind {
            PatternKind::Alias { as_span, .. } => *as_span,
            _ => self.span,
        }
    }
}

// --- expressions -------------------------------------------------------------

/// A positional parameter. The parser lowers a destructuring parameter to a
/// private name and a pattern binding at the start of the body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Param {
    /// The parameter name.
    pub name: Ident,
    /// The annotation, if written.
    pub ty: Option<Type>,
    /// Its source text.
    pub span: Span,
}

/// A `requires` clause on a function, lambda or machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requires {
    /// `None` for `requires _` (inferred); otherwise the effects of the row, in
    /// source order without duplicates (`requires {}` is the empty row). A written
    /// type parameter here (`requires R`) names a requirement row variable.
    pub effects: Option<Vec<Ident>>,
    /// The type arguments of each entry of `effects`, in the same order: `Display<T>`
    /// (spec §5.6); empty for a non-generic effect.
    pub args: Box<[Vec<Type>]>,
    /// Optional local name for each entry.
    pub bindings: Box<[Option<Ident>]>,
    /// `..R` entries: requirement row variables spread into the row (spec §5.8).
    pub spreads: Box<[Ident]>,
    /// From `requires` to the end of the row.
    pub span: Span,
}

impl Requires {
    /// The declared bound as the reference reads it: `None` when inferred (no
    /// `requires` or `requires _`), otherwise the row's effects.
    #[must_use]
    pub fn bound(requires: Option<&Self>) -> Option<&[Ident]> {
        requires.and_then(|r| r.effects.as_deref())
    }
}

/// `{ stmt ... }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    /// The statements; the value of the last one is the block's value.
    pub stmts: Vec<Stmt>,
    /// From `{` to `}`.
    pub span: Span,
}

/// `fn(params) -> T requires R { body }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Lambda {
    /// The parameters.
    pub params: Vec<Param>,
    /// The result annotation, if written.
    pub ret: Option<Type>,
    /// The `requires` clause, if written.
    pub requires: Option<Requires>,
    /// The body.
    pub body: Block,
}

/// Shared lowering of conditional operators and subjectless matches.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct If {
    /// The condition.
    pub cond: Expr,
    /// The value when the predicate holds.
    pub then: Block,
    /// With no fallback, construct an option around the selected value.
    pub otherwise: Option<Else>,
    /// The complete expression, including the predicate in either order.
    pub span: Span,
}

/// The fallback of an [`If`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Else {
    /// The fallback value.
    Block(Block),
    /// Another predicate in a subjectless match.
    If(Box<If>),
}

/// `pattern => body`: one arm of a `match`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchArm {
    /// The pattern.
    pub pattern: Pattern,
    /// `?> cond` after the pattern (provisional: audit decision P1): a pure,
    /// infallible `Bool` run after the pattern matched, with its names bound. A
    /// guarded arm never counts toward coverage (§2.3.4).
    pub guard: Option<Expr>,
    /// The body.
    pub body: Expr,
    /// From the pattern to the end of the body.
    pub span: Span,
}

/// A binary operator, in the reference's precedence classes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[allow(missing_docs)]
pub enum BinaryOp {
    Or,
    And,
    Eq,
    NotEq,
    Lt,
    LtEq,
    Gt,
    GtEq,
    Add,
    Sub,
    Mul,
    /// `/`: Int division truncating toward zero, or Float division.
    Div,
    /// `%`: Int remainder with the sign of the dividend.
    Rem,
    /// `..`: the inclusive `Range` from the left operand to the right (spec §2.3.7).
    /// Non-associative: `a..b..c` is a syntax error.
    Range,
}

impl BinaryOp {
    /// The operator's source text.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Or => "||",
            Self::And => "&&",
            Self::Eq => "==",
            Self::NotEq => "!=",
            Self::Lt => "<",
            Self::LtEq => "<=",
            Self::Gt => ">",
            Self::GtEq => ">=",
            Self::Add => "+",
            Self::Sub => "-",
            Self::Mul => "*",
            Self::Div => "/",
            Self::Rem => "%",
            Self::Range => "..",
        }
    }

    /// Binding strength: higher binds tighter. Every operator but `..` associates to
    /// the left; `..` does not associate (spec §2.3.7). It binds looser than the
    /// arithmetic operators and tighter than the comparisons: `0..n - 1 == r` is
    /// `(0..(n - 1)) == r`.
    #[must_use]
    pub const fn precedence(self) -> u8 {
        match self {
            Self::Or => 1,
            Self::And => 2,
            Self::Eq | Self::NotEq => 3,
            Self::Lt | Self::LtEq | Self::Gt | Self::GtEq => 4,
            Self::Range => 5,
            Self::Add | Self::Sub => 6,
            Self::Mul | Self::Div | Self::Rem => 7,
        }
    }
}

/// One argument of a call.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Arg {
    /// An expression.
    Expr(Expr),
    /// `_`: a partial-application hole.
    Hole(Span),
}

/// An expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Expr {
    /// What it computes.
    pub kind: ExprKind,
    /// Its source text (for nodes made by pipe lowering, the pipe operator).
    pub span: Span,
}

/// The forms of [`Expr`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExprKind {
    /// An integer literal.
    Int(IntLiteral),
    /// A float literal: its source text (`1.5`).
    Float(String),
    /// A string literal, escapes decoded.
    Str(String),
    /// A string with interpolated names or field paths, `"Rolled {n}"` (provisional:
    /// audit decision P7). At least one part is [`InterpPart::Expr`].
    Interp(Vec<InterpPart>),
    /// `[a, b, ...]`, zero or more items.
    List(Vec<Expr>),
    /// `true` or `false`.
    Bool(bool),
    /// `()`.
    Unit,
    /// `(a, b, ...)`, two or more items.
    Tuple(Vec<Expr>),
    /// A name: a variable, function, effect, constructor or [`PIPE_INPUT`].
    Var(String),
    /// `{ ... }`.
    Block(Block),
    /// `fn(...) { ... }`.
    Lambda(Box<Lambda>),
    /// Conditional construction, paired selection or subjectless match.
    If(Box<If>),
    /// `-e`.
    Negate(Box<Expr>),
    /// `l op r`.
    Binary {
        /// The operator.
        op: BinaryOp,
        /// The operator token (the reference's `loc`).
        op_span: Span,
        /// The left operand.
        left: Box<Expr>,
        /// The right operand.
        right: Box<Expr>,
    },
    /// `e.name`; `name` may be upper-case (`Console.Print`).
    Member {
        /// The object.
        object: Box<Expr>,
        /// The member name (its span is the reference's `loc`).
        name: Ident,
    },
    /// `({ ... })` (§8.4): a block that is a local failure boundary. It completes with
    /// a `Result`: a failure in it becomes `Err`, normal completion becomes `Ok`.
    Capture(Block),
    /// `NewError(args) caused_by err` (§8.5, Proposed): construct `error` with `cause`
    /// attached as a diagnostic cause. Only `error` is raised or captured.
    CausedBy {
        /// The new error occurrence.
        error: Box<Expr>,
        /// The bound occurrence it replaces.
        cause: Box<Expr>,
        /// The `caused_by` keyword.
        keyword: Span,
    },
    /// Postfix `!`: unwrap `Ok(v)` or leave the enclosing completion with `Err(e)`.
    Propagate {
        /// The operand.
        operand: Box<Expr>,
        /// The `!` (the reference's `loc`).
        bang: Span,
    },
    /// `operand*` (spec §5.8.2): generic propagation of an execution checked
    /// against a full-row variable.
    Forward {
        /// The execution.
        operand: Box<Expr>,
        /// The `*`.
        star: Span,
    },
    /// `callee(args)`.
    Call {
        /// The callee.
        callee: Box<Expr>,
        /// The arguments; holes make a partial application.
        args: Vec<Arg>,
        /// The `(` (the reference's `loc`), or the pipe operator.
        open: Span,
    },
    /// `object[index]` (spec §5.3.1): the element of a `List` at a zero-based index.
    Index {
        /// The list.
        object: Box<Expr>,
        /// The index.
        index: Box<Expr>,
        /// The `[` (the reference-style `loc`).
        open: Span,
    },
    /// `body given implementation as alias`: run `body` handled by `implementation`.
    With(Box<With>),
    /// A braced list of implementation operands, used as the right side of `given`.
    Provision(Vec<Expr>),
    /// `impl Effect { ... }` or `impl<T>(params) for Effect<T> { ... }`: an
    /// implementation expression (spec §6.1.5, §6.1.7), of kind
    /// [`ImplKind::Expression`].
    Impl(Box<ImplDecl>),
    /// `match scrutinee { arms }`.
    Match(Box<Match>),
    /// `{ name: e, ..r }` (spec §2.3.2): a record, entries evaluated in source order.
    Record(Vec<RecordEntry>),
    /// Postfix `e?` (spec §2.3.1): the payload of `Some`, or leave the enclosing
    /// function with absence.
    Absent {
        /// The operand.
        operand: Box<Expr>,
        /// The `?` (the reference-style `loc`).
        question: Span,
    },
    /// `e?.name` (spec §2.3.1): `None` locally on absence, else the field, wrapped in
    /// `Some` unless it is optional itself.
    OptionalMember {
        /// The object.
        object: Box<Expr>,
        /// The field name.
        name: Ident,
        /// The `?` of `?.`.
        question: Span,
    },
    /// `value ?? fallback` (spec §2.3.1): the payload, or the fallback on absence.
    Coalesce {
        /// The optional value.
        value: Box<Expr>,
        /// Evaluated only on absence.
        fallback: Box<Expr>,
        /// The `??`.
        op_span: Span,
    },
    /// `loop { ... }`, `while cond { ... }` or `for x in items { ... }`.
    Loop(Box<Loop>),
    /// `break` or `break value`: leave the innermost loop (§2.2).
    Break(Option<Box<Expr>>),
    /// `continue`: start the innermost loop's next iteration (§2.2).
    Continue,
    /// `return` or `return value`: leave the innermost function (§2.2).
    Return(Option<Box<Expr>>),
    /// Parameterized constructor or operation qualifier and its resolved owner.
    TypePath(Box<Type>, String),
    /// Internal fully applied request and its optional source type constraint.
    Request(Box<Expr>, Option<Box<Type>>),
    /// Not written: the installation currently answering requests of this effect,
    /// captured by the checker's elaboration to route a request (spec §5.6.1).
    Evidence(String),
    /// A live requirement captured at entry.
    Incoming {
        /// Interface of this receiver.
        effect: Ident,
        /// Index among instantiations of the same interface.
        slot: usize,
    },
}

/// One entry of a record expression.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RecordEntry {
    /// `name: value`.
    Field {
        /// The field name.
        name: Ident,
        /// Its value.
        value: Expr,
    },
    /// `..record`: the fields of an existing record.
    Spread(Expr),
}

/// A part of an interpolated string.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum InterpPart {
    /// Literal text.
    Text(String),
    /// A name or a field path ([`ExprKind::Var`] or [`ExprKind::Member`]s on one).
    Expr(Expr),
}

/// A loop. A value-carrying `break` targets only [`LoopKind::Loop`] (§2.2).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Loop {
    /// Which loop.
    pub kind: LoopKind,
    /// The body, run once per iteration.
    pub body: Block,
}

/// The forms of [`Loop`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LoopKind {
    /// `loop`: until a `break`.
    Loop,
    /// `while cond`: while `cond` is `true`.
    While(Expr),
    /// `for pattern in source`: once per item the `Iterate` evidence selected for the
    /// source yields, in order (spec §2.2).
    For {
        /// The irrefutable pattern each item is bound to (`x`, `_`, `(i, x)`, ...).
        binder: Pattern,
        /// The traversed source.
        items: Expr,
        /// Set by the checker's elaboration when the loop traverses through evidence
        /// rather than the built-in traversal of a list, range or view: the requests
        /// it makes. The parser leaves it `None`.
        traversal: Option<Box<Traversal>>,
    },
}

/// The requests of a `for` loop that traverses through `Iterate` evidence (spec §2.2),
/// elaborated with the routing of the evidence chosen for the loop. They read the
/// evaluated source as [`TRAVERSAL_SOURCE`] and the current state as
/// [`TRAVERSAL_STATE`], which the loop binds; no program can name either.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Traversal {
    /// The anchor both requests share: the `for` keyword. The checker records the
    /// loop's one resolution site there and routes both requests alike.
    pub anchor: Span,
    /// `Iterate.Start(#source)`, made once.
    pub start: Expr,
    /// `Iterate.Next(#source, #state)`, made before each iteration.
    pub next: Expr,
}

/// The name a traversal's requests read the evaluated source through.
pub const TRAVERSAL_SOURCE: &str = "#source";
/// The name a traversal's `Next` request reads the current state through.
pub const TRAVERSAL_STATE: &str = "#state";

/// `body given implementation as alias`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct With {
    /// The handled computation.
    pub body: Expr,
    /// The handler expression.
    pub implementation: Expr,
    /// `as name`, if written.
    pub alias: Option<Ident>,
    /// The `given` keyword (the reference's `loc`).
    pub with_span: Span,
    /// Not written: an elaborated rebinding of a live reference that answers only
    /// this effect (spec §5.6.1).
    pub only: Option<String>,
}

/// `match scrutinee { pattern => body ... }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Match {
    /// The required nominal subject and any narrowed remainder binder.
    pub selected_row: Option<(String, Option<Span>)>,
    /// Operations ruled out by the checked answer index during label expansion.
    pub impossible_operations: Vec<String>,
    /// The matched value.
    pub scrutinee: Expr,
    /// The arms, at least one.
    pub arms: Vec<MatchArm>,
}

impl Pattern {
    /// Whether the pattern names the constructor `ctor` at any depth.
    #[must_use]
    pub fn names(&self, ctor: &str) -> bool {
        match &self.kind {
            PatternKind::Ctor { name, args } => {
                name.name == ctor || args.iter().any(|p| p.names(ctor))
            }
            PatternKind::Tuple(ps) | PatternKind::Or(ps) => ps.iter().any(|p| p.names(ctor)),
            PatternKind::Request { args, .. } => args.iter().any(|p| p.names(ctor)),
            PatternKind::Alias { pattern, .. } => pattern.names(ctor),
            PatternKind::Record { fields, .. } => {
                fields.iter().filter_map(|f| f.pattern.as_ref()).any(|p| p.names(ctor))
            }
            _ => false,
        }
    }
}

impl Expr {
    /// The span whose start is where the TypeScript reference reports this
    /// expression (see the module documentation).
    #[must_use]
    pub fn anchor(&self) -> Span {
        match &self.kind {
            ExprKind::Binary { op_span, .. } => *op_span,
            ExprKind::Member { name, .. } => name.span,
            ExprKind::Propagate { bang, .. } => *bang,
            ExprKind::Forward { star, .. } => *star,
            ExprKind::CausedBy { keyword, .. } => *keyword,
            ExprKind::Absent { question, .. } => *question,
            ExprKind::OptionalMember { name, .. } => name.span,
            ExprKind::Coalesce { op_span, .. } => *op_span,
            ExprKind::Call { open, .. } | ExprKind::Index { open, .. } => *open,
            ExprKind::With(with) => with.with_span,
            _ => self.span,
        }
    }
}

// --- statements --------------------------------------------------------------

/// A statement in a block, an impl's or machine's setup, or a function body.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Stmt {
    /// What it does.
    pub kind: StmtKind,
    /// Its source text.
    pub span: Span,
}

/// The forms of [`Stmt`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum StmtKind {
    /// `let x = e`, `let x: T = e`, `mut x = e` or `let _ = e`.
    Let {
        /// The bound name (`_` discards).
        name: Ident,
        /// `mut`.
        mutable: bool,
        /// The annotation; not checked when running, the static checker checks it.
        ty: Option<Type>,
        /// The value.
        init: Expr,
    },
    /// `x = e`.
    Assign {
        /// The assigned variable.
        name: Ident,
        /// The value.
        value: Expr,
    },
    /// An expression evaluated for its value or effects.
    Expr(Expr),
    /// Destructure a value with an irrefutable pattern (§2.1).
    LetPattern {
        /// An irrefutable record pattern.
        pattern: Pattern,
        /// The value.
        init: Expr,
    },
    /// `root.a[i].b = e` (spec §5.3, §5.3.1): replace a field or element of the
    /// value in the `mut` binding `root`; other copies of the value are unchanged.
    SetField {
        /// The updated binding.
        root: Ident,
        /// The selectors, at least one, outermost first.
        path: Vec<Selector>,
        /// The new field or element value.
        value: Expr,
    },
}

/// One selector of an assignment place (spec §5.3.1).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Selector {
    /// `.name`: a record field.
    Field(Ident),
    /// `[index]`: a list element.
    Index {
        /// The index expression.
        index: Expr,
        /// The `[`, where an out-of-range index is reported.
        open: Span,
    },
}

// --- declarations ------------------------------------------------------------

/// One parameter of an operation: `name: Type` or a positional `Type`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpParam {
    /// The name, if written.
    pub name: Option<Ident>,
    /// The type.
    pub ty: Type,
    /// Its source text.
    pub span: Span,
}

/// `| Name(params) -> Answer`: one operation of an effect.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OpCase {
    /// The operation name.
    pub name: Ident,
    /// The parameters.
    pub params: Vec<OpParam>,
    /// The answer type; `None` without `->`, which means `Unit`.
    pub answer: Option<Type>,
    /// From the name to the end of the answer type (the `|` is not included).
    pub span: Span,
}

/// `effect Name = | Op ...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EffectDecl {
    /// The effect name.
    pub name: Ident,
    /// `<T, ...>`: the effect's type parameters (spec §5.6), key parameters first.
    pub type_params: Vec<Ident>,
    /// How many of `type_params` are key parameters: those before `->` in
    /// `effect Iterate<Source -> Item, State>` (spec §5.6.6). The rest are
    /// determined by the key. Equal to `type_params.len()` without an arrow.
    pub keys: usize,
    /// Its own operations, names unique. With no inclusion, at least one.
    pub cases: Vec<OpCase>,
    /// `| ..Name`: the interfaces it includes (spec §5.6.5), in source order.
    pub includes: Vec<Include>,
    /// From `effect` to the end of the last operation.
    pub span: Span,
}

/// `| ..Name<Args>` in an effect declaration: an included interface (spec §5.6.5).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Include {
    /// The included effect.
    pub name: Ident,
    /// Its type arguments, if written.
    pub args: Vec<Type>,
    /// From `..` to the end of the arguments.
    pub span: Span,
}

/// `error Name` or `error Name(field: T, ...)`: a nominal error constructor.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorDecl {
    /// The error name.
    pub name: Ident,
    /// Its fields.
    pub fields: Vec<Param>,
    /// From `error` to the end of the fields.
    pub span: Span,
}

/// `error Name = A | ..Set` or `error Name { A(..) B }` (§8.5): a named error set, a
/// transparent alias for a union of errors. The grouped form also declares each
/// member as an [`ErrorDecl`] (the parser emits those before the set).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorSetDecl {
    /// The set's name.
    pub name: Ident,
    /// Its members, in source order.
    pub members: Vec<ErrorSetMember>,
    /// Whether it was written as a group (`error Name { ... }`).
    pub grouped: bool,
    /// From `error` to the end of the members.
    pub span: Span,
}

/// One member of an [`ErrorSetDecl`]: an error, or `..Set` expanding another set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ErrorSetMember {
    /// The named error or set.
    pub name: Ident,
    /// `..Name`: expands a named set.
    pub spread: bool,
}

/// `Op(patterns), k => body`: one clause of an impl.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Clause {
    /// The handled operation.
    pub op: Ident,
    /// The argument patterns; empty without parentheses.
    pub patterns: Vec<Pattern>,
    /// The explicit continuation binder, if written; `_` discards without binding.
    pub resume: Option<Ident>,
    /// The body.
    pub body: Expr,
    /// From the operation to the end of the body.
    pub span: Span,
}

/// Which form of `impl` this is (spec §5.6, §6.1.5–§6.1.7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ImplKind {
    /// `impl name(params) for Effect { ... }`, or a module-level
    /// `let name = impl(params) for Effect { ... }`: an installer bound to a name.
    Named,
    /// A module-level `impl Effect<Args> { ... }` without a name: a canonical
    /// implementation (spec §5.6). Its name is made up and cannot be referenced.
    Canonical,
    /// `impl Effect { ... }` or `impl(params) for Effect { ... }` in expression
    /// position (spec §6.1.5, §6.1.7). Its name is made up.
    Expression,
}

/// `impl name(params) for Effect { setup clauses }`, and the unnamed forms.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImplDecl {
    /// Structural pattern in the canonical key, before specialization.
    pub row: Option<Box<RowPattern>>,
    /// The form.
    pub kind: ImplKind,
    /// The impl name; for an unnamed form, a made-up name no program can write
    /// (`impl Effect#offset`), its span the `impl` keyword.
    pub name: Ident,
    /// The parameters.
    pub params: Vec<Param>,
    /// `<T>` after the name: type parameters of a generic installer (spec §5.6).
    pub type_params: Vec<Ident>,
    /// The implemented effect.
    pub effect: Ident,
    /// The effect's type arguments, `for Display<Int>` (spec §5.6).
    pub effect_args: Vec<Type>,
    /// `requires R` after the header: a canonical implementation's prerequisites
    /// (spec §5.6.2).
    pub requires: Option<Requires>,
    /// `..base` and `..Effect` before the first clause: the evidence whose routes
    /// supply the operations without a clause (spec §6.1.2), in source order.
    pub spreads: Vec<Ident>,
    /// Setup statements before the first clause.
    pub init: Vec<Stmt>,
    /// The operation clauses.
    pub clauses: Vec<Clause>,
    /// `return(pattern) => body`, the completion clause (provisional syntax, §7,
    /// §13.1): maps the handled expression's normal result to the
    /// installation's answer. `None` is the identity.
    pub completion: Option<Completion>,
    /// From `impl` to `}`.
    pub span: Span,
}

impl ImplDecl {
    /// How messages name it: its name, or `impl Effect` for an unnamed form.
    #[must_use]
    pub fn display_name(&self) -> String {
        match self.kind {
            ImplKind::Named => self.name.name.clone(),
            ImplKind::Canonical | ImplKind::Expression => format!("impl {}", self.effect.name),
        }
    }
}

/// `return(pattern) => body` in an `impl`: the normal completion clause.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    /// Matches the handled expression's value; must be irrefutable.
    pub pattern: Pattern,
    /// The installation's answer.
    pub body: Expr,
    /// From `return` to the end of the body.
    pub span: Span,
}

/// `fn name(params) -> T requires R { body }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FnDecl {
    /// The function name.
    pub name: Ident,
    /// `<A, B>`: the type parameters, rigid in the body and generalized after it.
    pub type_params: Vec<Ident>,
    /// The parameters.
    pub params: Vec<Param>,
    /// The result annotation, if written.
    pub ret: Option<Type>,
    /// The `requires` clause, if written.
    pub requires: Option<Requires>,
    /// The body.
    pub body: Block,
    /// From `fn` to `}`.
    pub span: Span,
}

/// `| Authenticated(account: Account)`: one case of a machine's private state.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct StateCase {
    /// The constructor name.
    pub name: Ident,
    /// Its fields.
    pub fields: Vec<Param>,
    /// From the name to the end of the fields (the `|` is not included).
    pub span: Span,
}

/// A machine's `state = ...`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MachineState {
    /// `state = | A | B(x: T)`: private constructors.
    Cases(Vec<StateCase>),
    /// `state = T`.
    Type(Type),
}

/// `P1 | P2, Op(p, ...) => body`: one clause of a machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineClause {
    /// The state pattern; alternatives are a [`PatternKind::Or`].
    pub state: Pattern,
    /// The handled operation.
    pub op: Ident,
    /// The argument patterns; empty without parentheses.
    pub patterns: Vec<Pattern>,
    /// The body; its value is the next state.
    pub body: Expr,
    /// A paired clause: from the state pattern to the end of the body. A group
    /// clause: from the operation to the end of the body.
    pub span: Span,
    /// For a clause written in a group `Head { ... }`, the group's span (from the
    /// head to `}`); diagnostics name the head. `None` for a paired clause.
    pub group: Option<Span>,
}

/// `machine name(params) for Effect requires R { state initial clauses }`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MachineDecl {
    /// The machine name (lower-case).
    pub name: Ident,
    /// The parameters.
    pub params: Vec<Param>,
    /// The implemented effect: the `for` effect, or the inline effect's name with
    /// the span of its `effect` keyword.
    pub effect: Ident,
    /// The inline form's `effect = | Op ...`, which declares the effect named after
    /// the machine. It stays inside the machine so that [`Program::decls`] lists the
    /// source's declarations.
    pub inline_effect: Option<EffectDecl>,
    /// The `requires` bound after `for E`, if written.
    pub requires: Option<Requires>,
    /// The private state.
    pub state: MachineState,
    /// Setup statements between `state` and `initial`.
    pub init: Vec<Stmt>,
    /// The `initial` state expression.
    pub initial: Expr,
    /// The clauses, at least one, groups expanded in source order.
    pub clauses: Vec<MachineClause>,
    /// From `machine` to `}`.
    pub span: Span,
}

/// `type Name<T> = ...` (spec §2.3): a transparent alias or a tagged union.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TypeDecl {
    /// The type name.
    pub name: Ident,
    /// The type parameters in `<...>`.
    pub params: Vec<Ident>,
    /// What it stands for.
    pub body: TypeBody,
    /// From `type` to the end of the body.
    pub span: Span,
}

/// The right-hand side of a [`TypeDecl`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeBody {
    /// `= T`: another name for `T`.
    Alias(Type),
    /// `= | A(T) | ..U<X>`: a tagged union, at least one alternative.
    Union(Vec<Alternative>),
}

/// One `| ...` of a tagged union.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Alternative {
    /// `| Name(T, ...)`: a constructor this declaration introduces.
    Ctor {
        /// The constructor name.
        name: Ident,
        /// Its payload: `T` or `name: T` per field.
        fields: Vec<OpParam>,
        /// From the name to the end of the payload.
        span: Span,
    },
    /// `| ..U<X>`: the alternatives of another union, identities preserved.
    Spread(Type),
}

/// A top-level declaration.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Decl {
    /// `effect`.
    Effect(EffectDecl),
    /// `error`.
    Error(ErrorDecl),
    /// `error Name = ...` or `error Name { ... }`: a named error set.
    ErrorSet(ErrorSetDecl),
    /// `impl`.
    Impl(ImplDecl),
    /// `fn`.
    Fn(FnDecl),
    /// `machine`.
    Machine(MachineDecl),
    /// `type`.
    Type(TypeDecl),
}

impl Decl {
    /// The declared name.
    #[must_use]
    pub fn name(&self) -> &Ident {
        match self {
            Self::Effect(d) => &d.name,
            Self::Error(d) => &d.name,
            Self::ErrorSet(d) => &d.name,
            Self::Impl(d) => &d.name,
            Self::Fn(d) => &d.name,
            Self::Machine(d) => &d.name,
            Self::Type(d) => &d.name,
        }
    }

    /// The declaration's source text; its start is the reference's `loc`.
    #[must_use]
    pub fn span(&self) -> Span {
        match self {
            Self::Effect(d) => d.span,
            Self::Error(d) => d.span,
            Self::ErrorSet(d) => d.span,
            Self::Impl(d) => d.span,
            Self::Fn(d) => d.span,
            Self::Machine(d) => d.span,
            Self::Type(d) => d.span,
        }
    }
}

/// A whole script: its declarations in source order.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Program {
    /// The declarations.
    pub decls: Vec<Decl>,
}

// --- modules -----------------------------------------------------------------

/// One source file as a module (spec §11.5): its imports, its declarations and their
/// visibility. `telos_syntax::parse_module_with` returns it; a module graph links modules into
/// one [`Program`] (crate `telos-modules`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Module {
    /// The `import` declarations, in source order.
    pub imports: Vec<Import>,
    /// The other declarations.
    pub program: Program,
    /// The visibility of each of `program.decls`, in the same order (the members a
    /// grouped error set declares share the set's).
    pub visibility: Vec<Visibility>,
}

/// Whether other modules can name a declaration.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Visibility {
    /// No prefix: only its own module.
    Private,
    /// `pub`: exported, with a type's constructors.
    Public {
        /// The `pub` keyword.
        span: Span,
    },
    /// `pub opaque type`: the type is exported, its constructors are not.
    Opaque {
        /// From `pub` to `opaque`.
        span: Span,
    },
}

impl Visibility {
    /// Whether other modules can name the declaration.
    #[must_use]
    pub const fn is_public(self) -> bool {
        !matches!(self, Self::Private)
    }
}

/// `import a/b`, `import a/b as c` or `import a/b.{x, Y as Z}`, optionally `pub`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Import {
    /// The `pub` keyword of a re-export.
    pub public: Option<Span>,
    /// The path's segments, at least one.
    pub path: Vec<Ident>,
    /// `as name`: the qualifier it binds instead of the last segment.
    pub alias: Option<Ident>,
    /// `.{ ... }`: the members it binds; `None` for a qualified import.
    pub items: Option<Vec<ImportItem>>,
    /// From `import` (or `pub`) to the end of the declaration.
    pub span: Span,
}

impl Import {
    /// The path as written, segments joined by `/`: the specifier a host resolves.
    #[must_use]
    pub fn specifier(&self) -> String {
        self.path.iter().map(Ident::as_str).collect::<Vec<_>>().join("/")
    }

    /// The span of the path.
    #[must_use]
    pub fn path_span(&self) -> Span {
        let first = self.path.first().map_or(self.span, |i| i.span);
        let last = self.path.last().map_or(self.span, |i| i.span);
        first.cover(last)
    }
}

/// `name` or `name as alias` in a selective import.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ImportItem {
    /// The member of the imported module.
    pub name: Ident,
    /// The local name, if renamed.
    pub alias: Option<Ident>,
}

impl ImportItem {
    /// The name it binds locally.
    #[must_use]
    pub fn local(&self) -> &Ident {
        self.alias.as_ref().unwrap_or(&self.name)
    }
}

/// Kind of member selected by a structural implementation head.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowMember {
    /// A field.
    Field,
    /// A nominal constructor.
    Constructor,
    /// An operation, binding its answer type.
    Operation(Ident),
}

/// A single labeled member in an implementation key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowPattern {
    /// Written prerequisites keyed by the selected constructor payload, before substitution.
    pub payload_requirements: Vec<usize>,
    /// Families inaccessible at the template's definition site after linking.
    pub hidden: std::collections::BTreeSet<String>,
    /// Member form. The label, payload and tail are in the key's record skeleton.
    pub member: RowMember,
    /// Optional name for the matched type.
    pub alias: Option<Ident>,
}

/// Split a compiler-only suffix name into the declaring family and the
/// number of members removed. Source identifiers cannot contain a hash.
pub fn row_family(name: &str) -> (&str, usize) {
    if let Some((base, n)) = name.rsplit_once("#row")
        && let Ok(i) = n.parse()
    {
        (base, i)
    } else {
        (name, 0)
    }
}

/// Follow just the head of a constructor path. Each alias contributes a frame
/// mapping its parameters to the arguments in the caller's scope. Keep payload
/// types unevaluated: the checker resolves those from the original source type.
/// The linker sees every traversed identity, including aliases of opaque types.
pub fn constructor_path<'a>(
    mut name: &'a str,
    mut args: &'a [Type],
    aliases: &std::collections::HashMap<&str, &'a TypeDecl>,
    mut visit: impl FnMut(&str),
) -> Option<(&'a str, Option<&'a str>)> {
    let mut frames: Vec<(&[Ident], &[Type])> = vec![];
    let mut request = false;
    loop {
        if let Some((params, actual)) = frames.last()
            && let Some(index) = params.iter().position(|p| p.name == name)
        {
            let TypeKind::Name { name: n, args: a } = &actual.get(index)?.kind else { return None };
            (name, args) = (&n.name, a);
            frames.pop();
            continue;
        }
        visit(name);
        if request {
            return Some(("Effect", Some(name)));
        }
        if name == "Effect" {
            let TypeKind::Name { name: n, args: a } = &args.first()?.kind else { return None };
            request = true;
            (name, args) = (&n.name, a);
            continue;
        }
        let Some(d) = aliases.get(name) else { return Some((name, None)) };
        if frames.len() >= aliases.len() || d.params.len() != args.len() {
            return None;
        }
        let TypeBody::Alias(Type { kind: TypeKind::Name { name: n, args: a }, .. }) = &d.body
        else {
            return None;
        };
        frames.push((&d.params, args));
        (name, args) = (&n.name, a);
    }
}
