//! The lowered form the machine runs: the AST flattened into one [`Code`] table per
//! program, nodes referring to each other by [`NodeId`].
//!
//! Frames hold node ids, not references into the AST, so a run owns everything it
//! needs (an `Rc<Code>`) and can be suspended, stored and resumed without borrowing
//! the parsed program. Lowering resolves nothing by name: variables are looked up at
//! run time, as in the reference, so an unknown name is a runtime failure at the point
//! it is evaluated.

use telos_core::Span;
use telos_ir::ast::BinaryOp;

use crate::completion::{Target, Wrap};
use crate::data::DataNode;
use crate::fallible::Fallible;
use crate::handlers::HandlerNode;
use crate::patterns::{Pat, PatternNode};
use crate::value::{Name, Value};

/// A node in [`Code`].
pub(crate) type NodeId = u32;

/// A function body in [`Code::fns`].
pub(crate) type FnId = u32;

/// The lowered program.
#[derive(Debug, Default)]
pub(crate) struct Code {
    pub(crate) nodes: Vec<Node>,
    /// Where the reference reports each node (its `loc`): [`telos_ir::ast::Expr::anchor`].
    pub(crate) spans: Vec<Span>,
    pub(crate) fns: Vec<FnCode>,
}

impl Code {
    pub(crate) fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id as usize]
    }

    pub(crate) fn span(&self, id: NodeId) -> Span {
        self.spans[id as usize]
    }

    pub(crate) fn fun(&self, id: FnId) -> &FnCode {
        &self.fns[id as usize]
    }

    pub(crate) fn add(&mut self, node: Node, span: Span) -> NodeId {
        let id = NodeId::try_from(self.nodes.len()).unwrap_or(NodeId::MAX);
        self.nodes.push(node);
        self.spans.push(span);
        id
    }
}

/// A function or lambda.
#[derive(Debug)]
pub(crate) struct FnCode {
    pub(crate) params: Box<[Name]>,
    /// A [`Node::Block`].
    pub(crate) body: NodeId,
    /// When a normal completion is wrapped in `Ok`.
    pub(crate) fallible: Fallible,
}

/// An expression.
#[derive(Debug)]
pub(crate) enum Node {
    /// A literal or `()`.
    Const(Value),
    /// `(a, b, ...)`.
    Tuple(Box<[NodeId]>),
    /// A name.
    Var(Name),
    /// `{ ... }`.
    Block(Block),
    /// `fn(...) { ... }`.
    Lambda(FnId),
    /// `if cond { then } else { otherwise }`; without `else`, `()`.
    If { cond: NodeId, then: NodeId, otherwise: Option<NodeId> },
    /// `-operand`.
    Negate(NodeId),
    /// The operator `inner`, whose result must fit the type (§2.3.9).
    Fit { ty: telos_ir::FixedInt, inner: NodeId },
    /// `left op right`.
    Binary { op: BinaryOp, left: NodeId, right: NodeId },
    /// `operand!`.
    Propagate(NodeId),
    /// `operand*` (§5.8.2): consume the layers of the enclosing function's row
    /// evidence, returning a failure or absence from that function unchanged.
    Forward(NodeId),
    /// A tail of a full-row function: add the layers of its row evidence.
    RowComplete(NodeId),
    /// `callee(args)`; `None` is a hole.
    Call { callee: NodeId, args: Box<[Option<NodeId>]> },
    /// Effects, operations and `given`, owned by [`handlers`](crate::handlers).
    Handler(HandlerNode),
    /// `({ ... })` (§8.4): a failure in the block completes this with `Err`. The checker
    /// completed its tails; without one (`infer`), a value that is no result is
    /// wrapped in `Ok`.
    Capture { body: NodeId, infer: bool },
    /// `match`, owned by [`patterns`](crate::patterns).
    Pattern(PatternNode),
    /// Records and absence, owned by [`data`](crate::data).
    Data(DataNode),
    /// A tail whose value the checker completes (spec §8.3.2): evaluate `inner`, then
    /// add `wrap` around it (or around the reply of its `(state, reply)` pair).
    Complete { wrap: Wrap, target: Target, inner: NodeId },
    /// `[a, b, ...]`.
    List(Box<[NodeId]>),
    /// `object[index]` (§5.3.1); the node's span is the `[`.
    Index { object: NodeId, index: NodeId },
    /// A string with interpolated parts (provisional: audit decision P7).
    Interp(Box<[InterpNode]>),
    /// `loop`, `while` or `for` (§2.2); `body` is a [`Node::Block`].
    Loop { kind: LoopNode, body: NodeId },
    /// `break` or `break value`: leave the innermost loop.
    Break(Option<NodeId>),
    /// `continue`: start the innermost loop's next iteration.
    Continue,
    /// `return` or `return value`: complete the innermost function.
    Return(Option<NodeId>),
}

/// A part of [`Node::Interp`].
#[derive(Debug)]
pub(crate) enum InterpNode {
    /// Literal text.
    Text(Name),
    /// A value to display.
    Expr(NodeId),
}

/// The forms of [`Node::Loop`].
#[derive(Debug)]
pub(crate) enum LoopNode {
    /// `loop`.
    Loop,
    /// `while cond`.
    While(NodeId),
    /// `for binder in items` (spec §2.2). `traversal` is `None` for the runtime's
    /// built-in traversal of a list, a range or a view (the standard implementation
    /// was selected, iteration design D.9), otherwise the loop's `Iterate.Start` and
    /// `Iterate.Next` requests, which read the source as `#source` and the state as
    /// `#state`.
    For { binder: Pat, items: NodeId, traversal: Option<(NodeId, NodeId)> },
}

/// A block's statements.
#[derive(Debug)]
pub(crate) struct Block {
    pub(crate) stmts: Box<[Stmt]>,
}

/// A statement.
#[derive(Debug)]
pub(crate) struct Stmt {
    pub(crate) kind: StmtKind,
    /// The statement's start is the reference's `loc` for `let` and assignment.
    pub(crate) span: Span,
}

/// The forms of [`Stmt`].
#[derive(Debug)]
pub(crate) enum StmtKind {
    /// `let`/`mut`; `name` is `None` for `let _`.
    Let { name: Option<Name>, mutable: bool, init: NodeId },
    /// `name = value`.
    Assign { name: Name, value: NodeId },
    /// `let pattern = init` with an irrefutable pattern.
    LetPattern { pattern: Pat, init: NodeId },
    /// `root.a[i] = value` (§5.3, §5.3.1): replace a field or element of the value in
    /// the `mut` binding `root`. The index operands run in order, then `value`, then
    /// the commit reads `root`, checks every index and stores, or stores nothing.
    SetField { root: Name, path: Box<[PlaceStep]>, value: NodeId },
    /// An expression statement.
    Expr(NodeId),
}

/// One selector of a [`StmtKind::SetField`] place.
#[derive(Debug)]
pub(crate) enum PlaceStep {
    /// `.name`.
    Field(Name),
    /// `[index]`; `open` is the `[`, where an out-of-range index is reported.
    Index { index: NodeId, open: Span },
}

impl PlaceStep {
    /// The index operand, for an index selector.
    pub(crate) fn index(&self) -> Option<NodeId> {
        match self {
            Self::Field(_) => None,
            Self::Index { index, .. } => Some(*index),
        }
    }
}
