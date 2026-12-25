//! Phase 2: resolve — what each value is, for phase 3
//!
//! Counts uses and definitions, finds dead code, and finds the values that
//! are used outside the scope that defines them.

use std::collections::{HashMap, HashSet};

use super::{is_removable_if_unused, LinearStmt};
use crate::ir::func::Function;
use crate::ir::inst::{InstId, Op};
use crate::ir::value::{Constant, ValueId};
use crate::transforms::util::value_operands;

// -----------------------------------------------------------------------
// ResolveCtx — output of Phase 2
// -----------------------------------------------------------------------

/// Output of Phase 2, read by Phase 3.
pub(crate) struct ResolveCtx {
    /// Use counts after dead-code fixpoint.
    pub use_counts: HashMap<ValueId, usize>,
    /// How many statements give each value: more than one when the
    /// structurizer duplicated its block, or for a block parameter.
    pub def_counts: HashMap<ValueId, usize>,
    /// Constants — always inlined, not consumed on read.
    pub constant_inlines: HashMap<ValueId, Constant>,
    /// Alloc results with merged immediately-following Store.
    pub alloc_inits: HashMap<ValueId, ValueId>,
    /// Store InstIds merged into their preceding Alloc.
    pub skip_stores: HashSet<InstId>,
    /// Values with a use that no definition's scope encloses. Their variable
    /// is declared at the top of the function.
    pub cross_scope: HashSet<ValueId>,
}

impl ResolveCtx {
    pub fn use_count(&self, v: ValueId) -> usize {
        self.use_counts.get(&v).copied().unwrap_or(0)
    }

    /// Whether `v` has one definition and one use, in the scope of the
    /// definition or a scope nested in it.
    pub fn is_single_use(&self, v: ValueId) -> bool {
        self.use_count(v) == 1
            && self.def_counts.get(&v) == Some(&1)
            && !self.cross_scope.contains(&v)
    }
}

/// Classify all values in linearized IR.
///
/// Computes use counts from LinearStmt (not raw IR — terminators like
/// Br/BrIf/Switch are absent, so their operand uses aren't counted) and runs
/// dead-code elimination to fixpoint.
pub(crate) fn resolve(
    func: &Function,
    stmts: &[LinearStmt],
    pure_fids: &HashSet<crate::ir::func::FuncId>,
) -> ResolveCtx {
    let mut walk = Walk {
        func,
        scopes: vec![0],
        uses: HashMap::new(),
        defs: HashMap::new(),
        insts: Vec::new(),
    };
    walk.stmts(stmts, 0);
    let Walk {
        scopes,
        uses,
        defs,
        insts,
        ..
    } = walk;

    let mut use_counts: HashMap<ValueId, usize> =
        uses.iter().map(|(&v, at)| (v, at.len())).collect();

    // Dead code: an unused instruction without side effects does not use its
    // operands.
    let mut dead: HashSet<ValueId> = HashSet::new();
    loop {
        let mut changed = false;
        for &(result, inst_id) in &insts {
            let op = &func.insts[inst_id].op;
            if dead.contains(&result)
                || use_counts.get(&result).is_some_and(|&c| c > 0)
                || !is_removable_if_unused(op, pure_fids)
            {
                continue;
            }
            dead.insert(result);
            let copies = defs.get(&result).map_or(1, Vec::len);
            for v in value_operands(op) {
                if let Some(c) = use_counts.get_mut(&v) {
                    *c = c.saturating_sub(copies);
                }
            }
            changed = true;
        }
        if !changed {
            break;
        }
    }

    let constant_inlines = insts
        .iter()
        .filter_map(|&(result, inst_id)| match &func.insts[inst_id].op {
            Op::Const(c) => Some((result, c.clone())),
            _ => None,
        })
        .collect();

    let encloses = |outer: usize, mut inner: usize| loop {
        if outer == inner {
            return true;
        }
        if inner == 0 {
            return false;
        }
        inner = scopes[inner];
    };
    let cross_scope = defs
        .iter()
        .filter(|(v, defs)| {
            uses.get(v).is_some_and(|uses| {
                uses.iter()
                    .any(|&at| !defs.iter().any(|&def| encloses(def, at)))
            })
        })
        .map(|(&v, _)| v)
        .collect();

    let (alloc_inits, skip_stores) = find_alloc_store_merges(func, stmts);

    ResolveCtx {
        use_counts,
        def_counts: defs.iter().map(|(&v, at)| (v, at.len())).collect(),
        constant_inlines,
        alloc_inits,
        skip_stores,
        cross_scope,
    }
}

// -----------------------------------------------------------------------
// Uses and definitions, with the scope each is in
// -----------------------------------------------------------------------

/// A scope is a statement list that is emitted as one block; scope 0 is the
/// body of the function.
struct Walk<'a> {
    func: &'a Function,
    /// The parent of each scope (scope 0 is its own).
    scopes: Vec<usize>,
    uses: HashMap<ValueId, Vec<usize>>,
    defs: HashMap<ValueId, Vec<usize>>,
    /// Every `Def`, once per value, in order.
    insts: Vec<(ValueId, InstId)>,
}

impl Walk<'_> {
    fn nested(&mut self, parent: usize) -> usize {
        self.scopes.push(parent);
        self.scopes.len() - 1
    }

    fn use_at(&mut self, v: ValueId, scope: usize) {
        self.uses.entry(v).or_default().push(scope);
    }

    fn def_at(&mut self, v: ValueId, scope: usize) {
        self.defs.entry(v).or_default().push(scope);
    }

    fn stmts(&mut self, stmts: &[LinearStmt], scope: usize) {
        for stmt in stmts {
            self.stmt(stmt, scope);
        }
    }

    fn body(&mut self, stmts: &[LinearStmt], parent: usize) {
        let scope = self.nested(parent);
        self.stmts(stmts, scope);
    }

    fn stmt(&mut self, stmt: &LinearStmt, scope: usize) {
        match stmt {
            LinearStmt::Def { result, inst_id } => {
                for v in value_operands(&self.func.insts[*inst_id].op) {
                    self.use_at(v, scope);
                }
                if !self.defs.contains_key(result) {
                    self.insts.push((*result, *inst_id));
                }
                self.def_at(*result, scope);
            }
            LinearStmt::Effect { inst_id } => {
                for v in value_operands(&self.func.insts[*inst_id].op) {
                    self.use_at(v, scope);
                }
            }
            LinearStmt::Assign { copies } => {
                for &(dst, src) in copies {
                    self.use_at(src, scope);
                    self.def_at(dst, scope);
                }
            }
            LinearStmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.use_at(*cond, scope);
                self.body(then_body, scope);
                self.body(else_body, scope);
            }
            // The header is emitted inside the loop, as are the condition and
            // the update.
            LinearStmt::While {
                header, cond, body, ..
            } => {
                let inner = self.nested(scope);
                self.stmts(header, inner);
                self.use_at(*cond, inner);
                self.stmts(body, inner);
            }
            LinearStmt::For {
                init,
                header,
                cond,
                update,
                body,
                ..
            } => {
                self.stmts(init, scope);
                let inner = self.nested(scope);
                self.stmts(header, inner);
                self.use_at(*cond, inner);
                self.stmts(body, inner);
                self.stmts(update, inner);
            }
            LinearStmt::Loop { body } => self.body(body, scope),
            LinearStmt::Return { value } => {
                if let Some(v) = value {
                    self.use_at(*v, scope);
                }
            }
            LinearStmt::LogicalOr {
                cond,
                phi,
                rhs_body,
                rhs,
            }
            | LinearStmt::LogicalAnd {
                cond,
                phi,
                rhs_body,
                rhs,
            } => {
                self.use_at(*cond, scope);
                let inner = self.nested(scope);
                let defs_before = self.defs.get(phi).map_or(0, Vec::len);
                self.stmts(rhs_body, inner);
                if rhs == phi {
                    // The right side is itself a logical operation that gives
                    // `phi`. It is an operand of this one, not a definition.
                    if let Some(defs) = self.defs.get_mut(phi) {
                        if defs.len() == defs_before + 1 {
                            defs.pop();
                        }
                    }
                } else {
                    self.use_at(*rhs, inner);
                }
                self.def_at(*phi, scope);
            }
            LinearStmt::Switch {
                value,
                cases,
                default_body,
            } => {
                self.use_at(*value, scope);
                for (_, body) in cases {
                    self.body(body, scope);
                }
                self.body(default_body, scope);
            }
            LinearStmt::Break | LinearStmt::Continue | LinearStmt::LabeledBreak { .. } => {}
        }
    }
}

// -----------------------------------------------------------------------
// Alloc+Store merging
// -----------------------------------------------------------------------

/// Find adjacent Alloc+Store pairs where the Store immediately initializes
/// the Alloc result.
fn find_alloc_store_merges(
    func: &Function,
    stmts: &[LinearStmt],
) -> (HashMap<ValueId, ValueId>, HashSet<InstId>) {
    let mut alloc_inits = HashMap::new();
    let mut skip_stores = HashSet::new();
    scan_alloc_stores(func, stmts, &mut alloc_inits, &mut skip_stores);
    (alloc_inits, skip_stores)
}

fn scan_alloc_stores(
    func: &Function,
    stmts: &[LinearStmt],
    alloc_inits: &mut HashMap<ValueId, ValueId>,
    skip_stores: &mut HashSet<InstId>,
) {
    for pair in stmts.windows(2) {
        if let (
            LinearStmt::Def {
                result: alloc_r,
                inst_id: alloc_iid,
            },
            LinearStmt::Effect { inst_id: store_iid },
        ) = (&pair[0], &pair[1])
        {
            if matches!(func.insts[*alloc_iid].op, Op::Alloc(_)) {
                if let Op::Store { ptr, value } = &func.insts[*store_iid].op {
                    if *ptr == *alloc_r {
                        alloc_inits.insert(*alloc_r, *value);
                        skip_stores.insert(*store_iid);
                    }
                }
            }
        }
    }
    // Recurse into nested bodies.
    for stmt in stmts {
        match stmt {
            LinearStmt::If {
                then_body,
                else_body,
                ..
            } => {
                scan_alloc_stores(func, then_body, alloc_inits, skip_stores);
                scan_alloc_stores(func, else_body, alloc_inits, skip_stores);
            }
            LinearStmt::While { header, body, .. } => {
                scan_alloc_stores(func, header, alloc_inits, skip_stores);
                scan_alloc_stores(func, body, alloc_inits, skip_stores);
            }
            LinearStmt::For {
                init,
                header,
                update,
                body,
                ..
            } => {
                scan_alloc_stores(func, init, alloc_inits, skip_stores);
                scan_alloc_stores(func, header, alloc_inits, skip_stores);
                scan_alloc_stores(func, update, alloc_inits, skip_stores);
                scan_alloc_stores(func, body, alloc_inits, skip_stores);
            }
            LinearStmt::Loop { body } => {
                scan_alloc_stores(func, body, alloc_inits, skip_stores);
            }
            LinearStmt::LogicalOr { rhs_body, .. } | LinearStmt::LogicalAnd { rhs_body, .. } => {
                scan_alloc_stores(func, rhs_body, alloc_inits, skip_stores);
            }
            LinearStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_stmts) in cases {
                    scan_alloc_stores(func, case_stmts, alloc_inits, skip_stores);
                }
                scan_alloc_stores(func, default_body, alloc_inits, skip_stores);
            }
            _ => {}
        }
    }
}
