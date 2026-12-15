//! Data (spec §2.3): records, union constructors and absence (`expr?`, `?.`, `??`).
//!
//! | Hook | Called by | For |
//! | --- | --- | --- |
//! | [`globals`] | [`lower::load`](crate::lower) | the constructors a `type` declares |
//! | [`lower_member`], [`lower_record`], ... | [`Lowerer::expr`] | the expressions below; `Effect.op` goes on to [`handlers::lower_member`] |
//! | [`eval`] | `Machine::eval` for [`Node::Data`] | starting one |
//! | [`resume`] | `Machine::resume` for `Frame::Data` | an operand's value |
//! | [`set_path`] | the machine's block for `root.a.b = v` | rebuilding the record |
//! | [`trace_frame`] | the collector | what a frame keeps |
//!
//! Records are immutable values compared structurally; a field update builds a new
//! record and stores it in the `mut` binding. Union values are [`Variant`]s whose
//! family is the declaring union (its identity, §2.3.3), so a constructor spread into
//! another union keeps matching as itself.
//!
//! `expr?` on `None` leaves the enclosing function like a return: with the value the
//! checker decided (`None`, or `Ok(None)` for a `Result<T?, E>` target, recorded as an
//! [`Insertion`](crate::completion::Insertion) at the `?` expression). Without a
//! checker the function's run-time `Ok`-wrapping applies to the `None`.

use std::collections::HashMap;
use std::rc::Rc;

use telos_core::{Diagnostic, Span};
use telos_syntax::ast::{self, Decl, ExprKind, RecordEntry, TypeBody};

use crate::codes;
use crate::completion::{Target, Wrap};
use crate::handlers;
use crate::heap::Tracer;
use crate::ir::{Node, NodeId};
use crate::lower::{Global, Lowerer};
use crate::machine::{Env, Frame, Machine, defect};
use crate::patterns::CtorInfo;
use crate::value::{Constructor, Family, Name, Record, Value, Variant, format_value};

/// A lowered data expression.
#[derive(Debug)]
pub(crate) enum DataNode {
    /// `{ name: e, ..r }`, entries in source order.
    Record(Box<[Entry]>),
    /// `object.name` on a record.
    Field { object: NodeId, name: Name },
    /// `object?.name`.
    OptionalField { object: NodeId, name: Name },
    /// `value ?? fallback`.
    Coalesce { value: NodeId, fallback: NodeId },
    /// `operand?`; `wrap` is added around the `None` the function returns.
    Absent { operand: NodeId, wrap: Option<Wrap> },
}

/// One entry of a record expression.
#[derive(Debug)]
pub(crate) enum Entry {
    Field(Name, NodeId),
    Spread(NodeId),
}

/// A data expression waiting for an operand.
#[derive(Debug)]
pub(crate) enum DataFrame {
    /// Record `node` is evaluating entry `next`; `fields` holds the earlier ones.
    Record { node: NodeId, env: Env, next: u32, fields: Vec<(Name, Value)> },
    /// The object of a field read.
    Field { node: NodeId },
    /// The value of `??`.
    Coalesce { node: NodeId, env: Env },
    /// The operand of `?`.
    Absent { node: NodeId },
}

// --- loading -------------------------------------------------------------------------

/// The family of union `owner`'s constructors.
fn family(owner: &str) -> Family {
    Family::Named(owner.into())
}

/// Whether `decl` restates a built-in union (`type Option<T> = | Some(T) | None`).
fn builtin(decl: &ast::TypeDecl) -> bool {
    matches!(decl.name.name.as_str(), "Option" | "Result")
}

/// The constructors every union declares, for patterns, each under its declaring
/// union.
pub(crate) fn ctors(program: &ast::Program) -> Vec<(Name, CtorInfo)> {
    let mut out: Vec<(Name, CtorInfo)> = Vec::new();
    for decl in &program.decls {
        let Decl::Type(t) = decl else { continue };
        let TypeBody::Union(alts) = &t.body else { continue };
        if builtin(t) {
            continue;
        }
        for alt in alts {
            if let ast::Alternative::Ctor { name, fields, .. } = alt {
                let info =
                    CtorInfo { family: family(&t.name.name), arity: fields.len(), union: true };
                out.push((name.as_str().into(), info));
            }
        }
    }
    out
}

/// Every union's alternatives, spreads expanded: what `Union.Ctor` can name. A
/// spread cycle (rejected by the checker) contributes nothing.
pub(crate) fn unions(program: &ast::Program) -> HashMap<Name, Vec<(Name, CtorInfo)>> {
    let decls: HashMap<&str, &ast::TypeDecl> = program
        .decls
        .iter()
        .filter_map(|d| match d {
            Decl::Type(t) if matches!(t.body, TypeBody::Union(_)) && !builtin(t) => {
                Some((t.name.name.as_str(), t))
            }
            _ => None,
        })
        .collect();
    let mut out = HashMap::new();
    for (&name, decl) in &decls {
        let mut alts: Vec<(Name, CtorInfo)> = Vec::new();
        let mut visiting = vec![name];
        let mut work: Vec<&ast::TypeDecl> = vec![decl];
        while let Some(d) = work.pop() {
            let TypeBody::Union(items) = &d.body else { continue };
            for item in items.iter().rev() {
                match item {
                    ast::Alternative::Ctor { name: ctor, fields, .. } => {
                        let info = CtorInfo {
                            family: family(&d.name.name),
                            arity: fields.len(),
                            union: true,
                        };
                        alts.push((ctor.as_str().into(), info));
                    }
                    ast::Alternative::Spread(ty) => {
                        if let ast::TypeKind::Name { name: inner, .. } = &ty.kind
                            && let Some(target) = decls.get(inner.name.as_str())
                            && !visiting.contains(&inner.name.as_str())
                        {
                            visiting.push(inner.name.as_str());
                            work.push(target);
                        }
                    }
                }
            }
        }
        out.insert(Name::from(name), alts);
    }
    out
}

/// The globals of union constructors: a constructor function, or the value itself
/// without payload. A short name several unions declare has no global: it is written
/// qualified (`Shape.Circle`, §2.3.3).
pub(crate) fn globals(program: &ast::Program) -> Vec<(Name, Global)> {
    let all = ctors(program);
    all.iter()
        .filter(|(n, _)| all.iter().filter(|(m, _)| m == n).count() == 1)
        .map(|(name, info)| (name.clone(), Global::Value(ctor_value(name, info))))
        .collect()
}

pub(crate) fn ctor_value(name: &Name, info: &CtorInfo) -> Value {
    if info.arity == 0 {
        Value::Variant(Rc::new(Variant::new(info.family.clone(), name.clone(), vec![])))
    } else {
        let ctor =
            Constructor { family: info.family.clone(), tag: name.clone(), arity: info.arity };
        Value::Constructor(Rc::new(ctor))
    }
}

// --- lowering ------------------------------------------------------------------------

/// Lower `object.name`: a qualified union constructor, an effect operation (a
/// capitalized name), or a field of a record.
pub(crate) fn lower_member(lw: &mut Lowerer, object: &ast::Expr, name: &ast::Ident) -> Node {
    if let ExprKind::Var(owner) = &object.kind
        && let Some(info) = lw.union_ctor(owner, &name.name)
    {
        return Node::Const(ctor_value(&name.as_str().into(), &info));
    }
    // Operations are capitalized (`Ask.Get`, `h.Put`); a lower-case name is a field.
    if name.name.starts_with(char::is_uppercase) {
        return handlers::lower_member(lw, object, name);
    }
    Node::Data(DataNode::Field { object: lw.expr(object), name: name.as_str().into() })
}

/// Lower a record expression.
pub(crate) fn lower_record(lw: &mut Lowerer, entries: &[RecordEntry]) -> Node {
    let entries = entries
        .iter()
        .map(|e| match e {
            RecordEntry::Field { name, value } => {
                Entry::Field(name.as_str().into(), lw.expr(value))
            }
            RecordEntry::Spread(e) => Entry::Spread(lw.expr(e)),
        })
        .collect();
    Node::Data(DataNode::Record(entries))
}

/// Lower `operand?`, the expression spanning `span`.
pub(crate) fn lower_absent(lw: &mut Lowerer, operand: &ast::Expr, span: Span) -> Node {
    let wrap = lw.completion_at(span, Target::Value);
    Node::Data(DataNode::Absent { operand: lw.expr(operand), wrap })
}

/// Lower `object?.name`.
pub(crate) fn lower_optional_field(
    lw: &mut Lowerer,
    object: &ast::Expr,
    name: &ast::Ident,
) -> Node {
    Node::Data(DataNode::OptionalField { object: lw.expr(object), name: name.as_str().into() })
}

/// Lower `value ?? fallback`.
pub(crate) fn lower_coalesce(lw: &mut Lowerer, value: &ast::Expr, fallback: &ast::Expr) -> Node {
    let (value, fallback) = (lw.expr(value), lw.expr(fallback));
    Node::Data(DataNode::Coalesce { value, fallback })
}

// --- evaluation ----------------------------------------------------------------------

/// Start evaluating `node` (with `id`) in `env`.
pub(crate) fn eval(
    m: &mut Machine,
    id: NodeId,
    node: &DataNode,
    env: Env,
) -> Result<(), Diagnostic> {
    match node {
        DataNode::Record(entries) => {
            let Some(first) = entries.first() else {
                m.give(Value::Record(Rc::new(Record::new(vec![]))));
                return Ok(());
            };
            m.push(Frame::Data(DataFrame::Record { node: id, env, next: 0, fields: Vec::new() }));
            m.eval_next(entry_node(first), env, false);
        }
        DataNode::Field { object, .. } | DataNode::OptionalField { object, .. } => {
            m.push(Frame::Data(DataFrame::Field { node: id }));
            m.eval_next(*object, env, false);
        }
        DataNode::Coalesce { value, .. } => {
            m.push(Frame::Data(DataFrame::Coalesce { node: id, env }));
            m.eval_next(*value, env, false);
        }
        DataNode::Absent { operand, .. } => {
            m.push(Frame::Data(DataFrame::Absent { node: id }));
            m.eval_next(*operand, env, false);
        }
    }
    Ok(())
}

fn entry_node(entry: &Entry) -> NodeId {
    match entry {
        Entry::Field(_, n) | Entry::Spread(n) => *n,
    }
}

/// Deliver `value` to `frame`, just popped from the stack.
pub(crate) fn resume(m: &mut Machine, frame: DataFrame, value: Value) -> Result<(), Diagnostic> {
    let code = Rc::clone(&m.code);
    let node_of = |id: NodeId| match code.node(id) {
        Node::Data(d) => Ok(d),
        _ => Err(defect(codes::INTERNAL, "not a data expression", None)),
    };
    match frame {
        DataFrame::Record { node, env, next, mut fields } => {
            let DataNode::Record(entries) = node_of(node)? else {
                return Err(defect(codes::INTERNAL, "not a record", None));
            };
            match &entries[next as usize] {
                Entry::Field(name, _) => fields.push((name.clone(), value)),
                Entry::Spread(at) => match value {
                    Value::Record(r) => fields.extend(r.fields().iter().cloned()),
                    other => {
                        let message =
                            format!("Only a record can be spread, got {}", format_value(&other));
                        return Err(defect(codes::TYPE_MISMATCH, message, Some(code.span(*at))));
                    }
                },
            }
            let next = next + 1;
            match entries.get(next as usize) {
                Some(entry) => {
                    m.push(Frame::Data(DataFrame::Record { node, env, next, fields }));
                    m.eval_next(entry_node(entry), env, false);
                }
                None => m.give(Value::Record(Rc::new(Record::new(fields)))),
            }
        }
        DataFrame::Field { node } => {
            let span = Some(code.span(node));
            match node_of(node)? {
                DataNode::Field { name, .. } => m.give(field(&value, name.as_ref(), span)?),
                DataNode::OptionalField { name, .. } => match option(&value, "?.", span)? {
                    None => m.give(Value::none()),
                    Some(object) => {
                        let f = field(&object, name.as_ref(), span)?;
                        m.give(if is_option(&f) { f } else { Value::some(f) });
                    }
                },
                _ => return Err(defect(codes::INTERNAL, "not a field read", span)),
            }
        }
        DataFrame::Coalesce { node, env } => {
            let &DataNode::Coalesce { fallback, .. } = node_of(node)? else {
                return Err(defect(codes::INTERNAL, "not ??", None));
            };
            match option(&value, "??", Some(code.span(node)))? {
                Some(v) => m.give(v),
                None => m.eval_next(fallback, env, false),
            }
        }
        DataFrame::Absent { node } => {
            let DataNode::Absent { wrap, .. } = node_of(node)? else {
                return Err(defect(codes::INTERNAL, "not ?", None));
            };
            match option(&value, "?", Some(code.span(node)))? {
                Some(v) => m.give(v),
                None => {
                    let none = Value::none();
                    m.exit(wrap.map_or(none.clone(), |w| w.apply(none)))?;
                }
            }
        }
    }
    Ok(())
}

fn is_option(v: &Value) -> bool {
    matches!(v, Value::Variant(x) if x.family() == &Family::Option)
}

/// The payload of an option: `Some(x)` is `Some(x)`, `None` is `None`.
fn option(v: &Value, what: &str, span: Option<Span>) -> Result<Option<Value>, Diagnostic> {
    match v {
        Value::Variant(x) if x.family() == &Family::Option => Ok(x.fields().first().cloned()),
        other => Err(defect(
            codes::TYPE_MISMATCH,
            format!("{what} expects an option, got {}", format_value(other)),
            span,
        )),
    }
}

/// Field `name` of `object`.
fn field(object: &Value, name: &str, span: Option<Span>) -> Result<Value, Diagnostic> {
    match object {
        Value::Record(r) => r.get(name).cloned().ok_or_else(|| {
            defect(
                codes::TYPE_MISMATCH,
                format!("{} has no field {name}", format_value(object)),
                span,
            )
        }),
        other => Err(defect(
            codes::TYPE_MISMATCH,
            format!("Cannot read .{name} from {}", format_value(other)),
            span,
        )),
    }
}

/// `root` with the field at `path` replaced by `value`: every record on the path is
/// copied, the rest shared.
pub(crate) fn set_path(
    root: &Value,
    path: &[Name],
    value: Value,
    span: Option<Span>,
) -> Result<Value, Diagnostic> {
    let mut chain: Vec<Rc<Record>> = Vec::with_capacity(path.len());
    let mut current = root.clone();
    for (i, name) in path.iter().enumerate() {
        let Value::Record(r) = &current else {
            return Err(field(&current, name, span)
                .err()
                .unwrap_or_else(|| defect(codes::INTERNAL, "not a record", span)));
        };
        let r = Rc::clone(r);
        if i + 1 < path.len() {
            current = field(&current, name, span)?;
        } else if r.get(name).is_none() {
            field(&current, name, span)?;
        }
        chain.push(r);
    }
    let mut out = value;
    for (record, name) in chain.into_iter().zip(path).rev() {
        let mut fields = record.fields().to_vec();
        if let Some(slot) = fields.iter_mut().find(|(n, _)| n == name) {
            slot.1 = out;
        }
        out = Value::Record(Rc::new(Record::new(fields)));
    }
    Ok(out)
}

/// Report the scopes and values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &DataFrame, tracer: &mut Tracer) {
    match frame {
        DataFrame::Record { env, fields, .. } => {
            tracer.env(*env);
            for (_, v) in fields {
                tracer.value(v);
            }
        }
        DataFrame::Coalesce { env, .. } => tracer.env(*env),
        DataFrame::Field { .. } | DataFrame::Absent { .. } => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rec(fields: Vec<(&str, Value)>) -> Value {
        Value::Record(Rc::new(Record::new(
            fields.into_iter().map(|(n, v)| (n.into(), v)).collect(),
        )))
    }

    #[test]
    fn a_nested_update_copies_the_path_and_keeps_the_rest() {
        let inner = rec(vec![("x", Value::int(1)), ("y", Value::int(2))]);
        let root = rec(vec![("pos", inner), ("name", Value::str("a"))]);
        let path: Vec<Name> = vec!["pos".into(), "x".into()];
        let out = set_path(&root, &path, Value::int(9), None).expect("updated");
        assert_eq!(format_value(&out), "{ name: \"a\", pos: { x: 9, y: 2 } }");
        assert_eq!(format_value(&root), "{ name: \"a\", pos: { x: 1, y: 2 } }");
        assert!(set_path(&root, &["nope".into()], Value::Unit, None).is_err());
    }
}
