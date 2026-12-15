//! Prelude functions the runtime implements: `List.each`, `List.map` and `boundary`
//! (provisional: audit decision P6).
//!
//! Each runs its callbacks through ordinary frames, so a long list or a deep
//! `boundary` takes no native stack. `boundary(f)` calls `f` with an exit function;
//! calling it unwinds to that `boundary`'s frame, which completes with the exit's
//! argument (§7.1). An exit called after its `boundary` completed is a defect.

use std::rc::Rc;

use telos_core::{Diagnostic, Span};

use crate::codes;
use crate::heap::Tracer;
use crate::machine::{Frame, Machine, Transfer, defect};
use crate::value::{Tuple, Value, format_value};

/// A prelude function value.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Builtin {
    /// `List.each(list, f)`.
    ListEach,
    /// `List.map(list, f)`.
    ListMap,
    /// `boundary(f)`.
    Boundary,
    /// `Op.invoke(request)` (spec §5.9).
    OpInvoke,
    /// The exit function of the `boundary` frame with this id.
    Exit(u64),
    /// `error caused_by cause` (§8.5): yields `error`; the cause is diagnostic only.
    /// Produced by lowering, never named by a program.
    CausedBy,
}

impl Builtin {
    /// The `List.<name>` function, if the prelude has one.
    pub(crate) fn list_function(name: &str) -> Option<Self> {
        match name {
            "each" => Some(Self::ListEach),
            "map" => Some(Self::ListMap),
            _ => None,
        }
    }

    /// How the value prints: `<fn List.each>`.
    #[must_use]
    pub fn name(&self) -> &'static str {
        match self {
            Self::ListEach => "List.each",
            Self::ListMap => "List.map",
            Self::Boundary => "boundary",
            Self::OpInvoke => "Op.invoke",
            Self::Exit(_) => "exit",
            Self::CausedBy => "caused_by",
        }
    }

    /// The number of arguments.
    pub(crate) fn arity(&self) -> usize {
        match self {
            Self::ListEach | Self::ListMap => 2,
            Self::Boundary | Self::Exit(_) | Self::OpInvoke => 1,
            Self::CausedBy => 2,
        }
    }
}

/// A running prelude function.
#[derive(Debug)]
pub(crate) enum BuiltinFrame {
    /// `List.each` or `List.map` has called `f` on the item before `next`; `out` holds
    /// `List.map`'s results so far.
    Each { f: Value, list: Rc<Tuple>, next: usize, out: Option<Vec<Value>> },
    /// The body of `boundary` whose exit has this id.
    Boundary { id: u64 },
}

/// Call `b` with `args`.
pub(crate) fn apply(
    m: &mut Machine,
    b: &Builtin,
    args: Vec<Value>,
    site: Option<Span>,
    capture: bool,
) -> Result<(), Diagnostic> {
    if args.len() != b.arity() {
        return Err(defect(
            codes::ARITY_MISMATCH,
            format!("{} expects {} argument(s), got {}", b.name(), b.arity(), args.len()),
            site,
        ));
    }
    let mut args = args.into_iter();
    let mut arg = || args.next().unwrap_or(Value::Unit);
    match b {
        Builtin::ListEach | Builtin::ListMap => {
            let list = match arg() {
                Value::List(list) => list,
                other => {
                    return Err(defect(
                        codes::TYPE_MISMATCH,
                        format!("{} expects a List, got {}", b.name(), format_value(&other)),
                        site,
                    ));
                }
            };
            let out = (*b == Builtin::ListMap).then(Vec::new);
            each(m, arg(), list, 0, out)
        }
        Builtin::Boundary => {
            let id = m.next_boundary();
            m.push(Frame::Builtin(Box::new(BuiltinFrame::Boundary { id })));
            m.apply(arg(), vec![Value::Builtin(Builtin::Exit(id))], site, false)
        }
        Builtin::OpInvoke => crate::handlers::invoke(m, arg(), site, capture),
        Builtin::Exit(id) => {
            m.transfer(Transfer::Exit { id: *id, value: arg() });
            Ok(())
        }
        Builtin::CausedBy => {
            m.give_checked(arg(), capture);
            Ok(())
        }
    }
}

/// Call `f` on item `next` of `list`, or complete.
fn each(
    m: &mut Machine,
    f: Value,
    list: Rc<Tuple>,
    next: usize,
    out: Option<Vec<Value>>,
) -> Result<(), Diagnostic> {
    let Some(item) = list.items().get(next).cloned() else {
        m.give(out.map_or(Value::Unit, Value::list));
        return Ok(());
    };
    let callee = f.clone();
    m.push(Frame::Builtin(Box::new(BuiltinFrame::Each { f, list, next: next + 1, out })));
    m.apply(callee, vec![item], None, false)
}

/// Continue `frame` with the value its callback produced.
pub(crate) fn resume(m: &mut Machine, frame: BuiltinFrame, value: Value) -> Result<(), Diagnostic> {
    match frame {
        BuiltinFrame::Each { f, list, next, mut out } => {
            if let Some(out) = &mut out {
                out.push(value);
            }
            each(m, f, list, next, out)
        }
        BuiltinFrame::Boundary { .. } => {
            m.give(value);
            Ok(())
        }
    }
}

/// Report the values `frame` keeps alive.
pub(crate) fn trace_frame(frame: &BuiltinFrame, t: &mut Tracer) {
    match frame {
        BuiltinFrame::Each { f, list, out, .. } => {
            t.value(f);
            list.items().iter().for_each(|v| t.value(v));
            out.iter().flatten().for_each(|v| t.value(v));
        }
        BuiltinFrame::Boundary { .. } => {}
    }
}
