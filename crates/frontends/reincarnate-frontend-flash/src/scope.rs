//! Scope chain tracking for AVM2 translation.
//!
//! AVM2 maintains a scope stack parallel to the operand stack.
//! `PushScope` adds an entry; `PopScope` removes it.
//! `GetScopeObject` and `GetGlobalScope` read from it.
//!
//! A method's own scope stack starts empty; the scopes captured when the
//! method was created (`init_scope_depth` of them) are only reachable through
//! `GetOuterScope`, and the global scope is the bottom of the full chain.

use reincarnate_core::ir::ValueId;

/// Tracks the scope chain during bytecode translation.
#[derive(Debug, Clone, Default)]
pub struct ScopeStack {
    /// Number of captured outer scopes below this method's own stack.
    outer_depth: usize,
    values: Vec<ValueId>,
}

impl ScopeStack {
    pub fn new(outer_depth: usize) -> Self {
        Self {
            outer_depth,
            values: Vec::new(),
        }
    }

    pub fn push(&mut self, value: ValueId) {
        self.values.push(value);
    }

    pub fn pop(&mut self) -> Option<ValueId> {
        self.values.pop()
    }

    pub fn get(&self, index: usize) -> Option<ValueId> {
        self.values.get(index).copied()
    }

    /// The global scope: the bottom of the whole chain, which is this
    /// method's own entry 0 only when no outer scopes were captured.
    pub fn global(&self) -> Option<ValueId> {
        if self.outer_depth == 0 {
            self.values.first().copied()
        } else {
            None
        }
    }
}
