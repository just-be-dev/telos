//! Lexical environments in a per-run heap with a precise mark-and-sweep collector
//! (spec §2.5's proposed implementation).
//!
//! A [`Scope`] holds the bindings one block, call or (later) handler introduces, in
//! order, and its parent. An [`EnvPtr`] names a scope **and how many of its bindings
//! are visible**: `let` appends to the scope of the running block and bumps that
//! block's pointer, while a closure created earlier keeps its shorter pointer and so
//! never sees a later `let` that shadows a name. A `mut` binding is a slot that every
//! pointer to its scope shares, which is how closures share a mutable location
//! (§2.1).
//!
//! Pointers are generational indices, not counted references: a scope that holds a
//! closure capturing the same scope is an ordinary cycle that the collector reclaims,
//! and a pointer that outlives its scope (a value kept after its run ended) is detected
//! instead of reading another scope.

use std::collections::HashSet;

use crate::value::{Name, Value};

/// A scope's index and generation in its [`Heap`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct ScopeId {
    index: u32,
    generation: u32,
}

/// A view of an environment: a scope and the number of its bindings in view.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct EnvPtr {
    pub(crate) scope: ScopeId,
    pub(crate) len: u32,
}

/// One binding.
#[derive(Clone, Debug)]
pub(crate) struct Binding {
    pub(crate) name: Name,
    pub(crate) value: Value,
    pub(crate) mutable: bool,
}

/// The bindings of one block, call or installation.
#[derive(Debug)]
pub(crate) struct Scope {
    pub(crate) parent: Option<EnvPtr>,
    pub(crate) bindings: Vec<Binding>,
}

#[derive(Debug)]
struct Slot {
    generation: u32,
    scope: Option<Scope>,
    marked: bool,
}

/// Where a name was found: the binding's scope and index.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Location {
    pub(crate) scope: ScopeId,
    pub(crate) index: u32,
}

/// The scopes of one run.
#[derive(Debug, Default)]
pub struct Heap {
    slots: Vec<Slot>,
    free: Vec<u32>,
    live: usize,
    allocated_since_collection: usize,
    collections: u64,
}

/// The least number of allocations between two collections.
const MIN_COLLECTION_INTERVAL: usize = 4096;

impl Heap {
    /// The number of live scopes (reachable or not yet collected).
    #[must_use]
    pub fn live(&self) -> usize {
        self.live
    }

    /// How many collections ran.
    #[must_use]
    pub fn collections(&self) -> u64 {
        self.collections
    }

    /// Allocate a scope with `bindings`, all in view.
    pub(crate) fn alloc(&mut self, parent: Option<EnvPtr>, bindings: Vec<Binding>) -> EnvPtr {
        let len = u32::try_from(bindings.len()).unwrap_or(u32::MAX);
        let scope = Scope { parent, bindings };
        self.live += 1;
        self.allocated_since_collection += 1;
        let id = if let Some(index) = self.free.pop() {
            let slot = &mut self.slots[index as usize];
            slot.scope = Some(scope);
            ScopeId { index, generation: slot.generation }
        } else {
            let index = u32::try_from(self.slots.len()).unwrap_or(u32::MAX);
            self.slots.push(Slot { generation: 0, scope: Some(scope), marked: false });
            ScopeId { index, generation: 0 }
        };
        EnvPtr { scope: id, len }
    }

    pub(crate) fn get(&self, id: ScopeId) -> Option<&Scope> {
        self.slots
            .get(id.index as usize)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.scope.as_ref())
    }

    fn get_mut(&mut self, id: ScopeId) -> Option<&mut Scope> {
        self.slots
            .get_mut(id.index as usize)
            .filter(|s| s.generation == id.generation)
            .and_then(|s| s.scope.as_mut())
    }

    /// Append a binding to the scope `env` views and widen `env` to include it. The
    /// caller owns `env` (the block that created the scope), so it views every binding.
    /// Returns `false` if the scope is gone.
    pub(crate) fn push(&mut self, env: &mut EnvPtr, binding: Binding) -> bool {
        let Some(scope) = self.get_mut(env.scope) else { return false };
        debug_assert_eq!(scope.bindings.len(), env.len as usize, "only the owner appends");
        scope.bindings.truncate(env.len as usize);
        scope.bindings.push(binding);
        env.len += 1;
        true
    }

    /// The innermost binding of `name` in view of `env`, or `None` (look in the
    /// globals). `Err(())` if a scope on the chain is gone.
    pub(crate) fn lookup(&self, env: Option<EnvPtr>, name: &str) -> Result<Option<Location>, ()> {
        let mut cursor = env;
        while let Some(ptr) = cursor {
            let scope = self.get(ptr.scope).ok_or(())?;
            let visible = &scope.bindings[..(ptr.len as usize).min(scope.bindings.len())];
            if let Some(index) = visible.iter().rposition(|b| &*b.name == name) {
                return Ok(Some(Location { scope: ptr.scope, index: index as u32 }));
            }
            cursor = scope.parent;
        }
        Ok(None)
    }

    pub(crate) fn binding(&self, at: Location) -> Option<&Binding> {
        self.get(at.scope).and_then(|s| s.bindings.get(at.index as usize))
    }

    pub(crate) fn set(&mut self, at: Location, value: Value) -> bool {
        match self.get_mut(at.scope).and_then(|s| s.bindings.get_mut(at.index as usize)) {
            Some(b) => {
                b.value = value;
                true
            }
            None => false,
        }
    }

    /// Whether enough was allocated since the last collection to collect again: at
    /// least [`MIN_COLLECTION_INTERVAL`] and as many scopes as were live after it.
    pub(crate) fn wants_collection(&self) -> bool {
        self.allocated_since_collection >= MIN_COLLECTION_INTERVAL.max(self.live / 2)
    }

    /// Free every scope not reachable from what `roots` reports.
    pub(crate) fn collect(&mut self, roots: impl FnOnce(&mut Tracer)) {
        let mut tracer = Tracer::default();
        roots(&mut tracer);
        loop {
            // Handler values (installations, continuations) are traced from this loop,
            // not where they are found, so nesting never becomes native recursion.
            let Some(id) = tracer.scopes.pop() else {
                match tracer.deferred.pop() {
                    Some(Value::Handler(h)) => crate::handlers::trace_value(&h, &mut tracer),
                    Some(_) => {}
                    None => break,
                }
                continue;
            };
            let Some(slot) = self.slots.get_mut(id.index as usize) else { continue };
            if slot.generation != id.generation || slot.marked {
                continue;
            }
            slot.marked = true;
            if let Some(scope) = &slot.scope {
                if let Some(parent) = scope.parent {
                    tracer.scopes.push(parent.scope);
                }
                for b in &scope.bindings {
                    tracer.value(&b.value);
                }
            }
        }
        for (index, slot) in self.slots.iter_mut().enumerate() {
            if std::mem::take(&mut slot.marked) {
                continue;
            }
            if let Some(scope) = slot.scope.take() {
                slot.generation = slot.generation.wrapping_add(1);
                self.free.push(index as u32);
                self.live -= 1;
                // Dropping may release deep values; `Value`'s drop is iterative.
                drop(scope);
            }
        }
        self.allocated_since_collection = 0;
        self.collections += 1;
    }
}

/// Collects the roots of a collection: scopes and the values that may reach scopes.
#[derive(Default)]
pub(crate) struct Tracer {
    scopes: Vec<ScopeId>,
    /// Containers already traced, by address, so that shared structure is traced once.
    seen: HashSet<usize>,
    /// Handler values still to trace.
    deferred: Vec<Value>,
    /// The work list of [`Tracer::value`], kept between calls so that tracing a
    /// value allocates only when the list must grow.
    work: Vec<Value>,
    /// The compiled code, for the live registers of fast frames.
    pub(crate) fast: Option<std::rc::Rc<crate::fast::Table>>,
}

impl Tracer {
    /// Report an environment as live.
    pub(crate) fn env(&mut self, env: Option<EnvPtr>) {
        if let Some(ptr) = env {
            self.scopes.push(ptr.scope);
        }
    }

    /// Whether the object at `ptr` is seen for the first time in this collection.
    pub(crate) fn first_visit<T>(&mut self, ptr: *const T) -> bool {
        self.seen.insert(ptr as usize)
    }

    /// Whether the object at `ptr` was visited in this collection already.
    pub(crate) fn visited<T>(&self, ptr: *const T) -> bool {
        self.seen.contains(&(ptr as usize))
    }

    /// Report a value as live.
    pub(crate) fn value(&mut self, value: &Value) {
        if !value.may_hold_env() {
            return;
        }
        if let Value::Closure(c) = value {
            self.env(c.env);
            return;
        }
        let mut stack = std::mem::take(&mut self.work);
        stack.push(value.clone());
        while let Some(v) = stack.pop() {
            if !v.may_hold_env() {
                continue;
            }
            match &v {
                Value::Closure(c) => self.env(c.env),
                Value::Tuple(t) | Value::List(t) => {
                    if self.seen.insert(std::rc::Rc::as_ptr(t) as usize) {
                        stack.extend(t.items().iter().cloned());
                    }
                }
                Value::Variant(x) => {
                    if self.seen.insert(std::rc::Rc::as_ptr(x) as usize) {
                        stack.extend(x.fields().iter().cloned());
                    }
                }
                Value::Record(r) => {
                    if self.seen.insert(std::rc::Rc::as_ptr(r) as usize) {
                        stack.extend(r.fields().iter().map(|(_, v)| v.clone()));
                    }
                }
                Value::Partial(p) => {
                    if self.seen.insert(std::rc::Rc::as_ptr(p) as usize) {
                        stack.push(p.callee.clone());
                        stack.extend(p.args.iter().flatten().cloned());
                    }
                }
                Value::Handler(h) => {
                    if crate::handlers::may_hold_env(h) {
                        self.deferred.push(v.clone());
                    }
                }
                Value::Unit
                | Value::Bool(_)
                | Value::Int(_)
                | Value::Float(_)
                | Value::Str(_)
                | Value::Range(_)
                | Value::View(_)
                | Value::Constructor(_)
                | Value::Builtin(_) => {}
            }
        }
        self.work = stack;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bind(name: &str, value: Value) -> Binding {
        Binding { name: name.into(), value, mutable: false }
    }

    #[test]
    fn shorter_pointers_do_not_see_later_bindings() {
        let mut heap = Heap::default();
        let mut env = heap.alloc(None, vec![bind("x", Value::int(1))]);
        let early = env;
        assert!(heap.push(&mut env, bind("x", Value::int(2))));
        let at = |heap: &Heap, e| heap.lookup(Some(e), "x").ok().flatten().map(|l| l.index);
        assert_eq!(at(&heap, early), Some(0));
        assert_eq!(at(&heap, env), Some(1));
        assert_eq!(heap.lookup(Some(env), "y"), Ok(None));
    }

    #[test]
    fn collection_frees_unreachable_scopes_and_detects_stale_pointers() {
        let mut heap = Heap::default();
        let kept = heap.alloc(None, vec![]);
        let child = heap.alloc(Some(kept), vec![]);
        let dropped = heap.alloc(None, vec![]);
        heap.collect(|t| t.env(Some(child)));
        assert_eq!(heap.live(), 2);
        assert!(heap.get(dropped.scope).is_none());
        assert!(heap.get(kept.scope).is_some());
        let reused = heap.alloc(None, vec![]);
        assert_eq!(reused.scope.index, dropped.scope.index);
        assert!(heap.get(dropped.scope).is_none(), "the old generation stays invalid");
        assert_eq!(heap.lookup(Some(dropped), "x"), Err(()));
    }
}
