//! Phase 3: emit — LinearStmt -> Vec<Stmt>
//!
//! Converts LinearStmt sequences into the final AST (Vec<Stmt>).
//!
//! A value with one use is printed at that use, everything else gets a
//! variable. Until its use is reached such a value is *pending*: its expression
//! is built, but in no statement yet. The pending values are a list, and this
//! holds between any two statements: running what is emitted so far, then
//! evaluating the pending list in its order, does what the IR up to here does.
//!
//! An operation takes its operands out of the list, which changes what is
//! evaluated when. Where that would let two operations change places that
//! [`Effects::conflicts_with`] says can interact, the value that would be late
//! is put in a variable instead, there and then ([`EmitCtx::flush`]).

use std::collections::{HashMap, HashSet};

use super::names::{name_of, Names};
use super::resolve::ResolveCtx;
use super::{
    is_js_ident, is_removable_if_unused, strip_trailing_continue, types_coalesce_compatible,
    LinearStmt,
};
use crate::error::CoreError;
use crate::ir::ast::{Expr, Stmt};
use crate::ir::effects::{Effects, Escaped};
use crate::ir::func::{FuncId, Function};
use crate::ir::inst::{CmpKind, InstId, Op};
use crate::ir::ty::Type;
use crate::ir::value::{Constant, ValueId};
use crate::pipeline::LoweringConfig;
use crate::transforms::util::{terminator_operands, value_operands};

/// A value whose expression is built and not yet in a statement.
struct Pending {
    value: ValueId,
    /// The instruction that computes it; none for a block parameter.
    inst: Option<InstId>,
    expr: Expr,
    /// What evaluating the expression does.
    effects: Effects,
    /// The same with the assignment to its variable, which is what happens if
    /// it is flushed. Another value may have been in that variable before, and
    /// may still be read by the values pending before this one.
    flushed: Effects,
}

/// One part of an operation, in the order the emitted code evaluates them.
enum Step {
    Operand(ValueId),
    /// An operand that is only evaluated if an earlier one says so.
    Conditional(ValueId),
    /// Something the operation itself does.
    Does(Effects),
}

/// Where an operation is evaluated, relative to the values that stay pending.
enum Place {
    /// Before them: it is a statement.
    Statement,
    /// Wherever they allow: it becomes pending itself. If it is flushed later,
    /// it does this as well.
    Pending(Effects),
}

/// What an operation took.
struct Taken {
    /// The operands with what evaluating each does.
    operands: Vec<(Expr, Effects)>,
    /// What the whole operation does.
    effects: Effects,
    /// The place in the pending list for it.
    index: usize,
}

/// What a statement list uses, defines and does.
#[derive(Default)]
struct Summary {
    uses: HashSet<ValueId>,
    defs: HashSet<ValueId>,
    effects: Effects,
}

pub(super) struct EmitCtx<'a> {
    func: &'a Function,
    config: &'a LoweringConfig,
    resolve: &'a ResolveCtx,
    names: Names,
    entry_params: HashSet<ValueId>,
    /// All non-entry block-param ValueIds.
    block_params: HashSet<ValueId>,
    /// The operation each value is computed by.
    insts: HashMap<ValueId, InstId>,
    /// Names of emitted variables that are written after they are declared.
    mutable_vars: HashSet<String>,
    escaped: Escaped,
    pending: Vec<Pending>,
    /// Results of a logical operation that is itself the right side of another
    /// one with the same result. They are operands whatever their use count.
    operand_phis: HashSet<ValueId>,
    /// Block-param ValueIds referenced during emission.
    referenced_block_params: HashSet<ValueId>,
    /// Names of the temporaries that parallel copies introduced.
    hazard_temps: HashSet<String>,
    /// First lowering error recorded during emission; surfaced by
    /// `lower_function_linear` after `emit_stmts` returns.
    pub(super) error: Option<CoreError>,
}

impl<'a> EmitCtx<'a> {
    pub(super) fn new(
        func: &'a Function,
        resolve: &'a ResolveCtx,
        config: &'a LoweringConfig,
    ) -> Result<Self, CoreError> {
        let names = Names::new(func, resolve)?;
        let params_of = |entry: bool| -> HashSet<ValueId> {
            func.blocks
                .iter()
                .filter(|(id, _)| (*id == func.entry) == entry)
                .flat_map(|(_, block)| block.params.iter().map(|p| p.value))
                .collect()
        };
        let entry_params = params_of(true);
        let block_params = params_of(false);

        let mut insts = HashMap::new();
        let mut allocs = HashSet::new();
        for (inst_id, inst) in func.insts.iter() {
            if let Some(result) = inst.result {
                insts.insert(result, inst_id);
                if matches!(inst.op, Op::Alloc(_)) {
                    allocs.insert(result);
                }
            }
        }
        // A local whose pointer goes anywhere but a load or a store can be
        // written by whoever got it.
        let mut escaped = Escaped::new();
        let mut escape = |v: &ValueId| {
            if allocs.contains(v) {
                escaped.insert(name_of(&names.value_names, *v));
            }
        };
        for (_, inst) in func.insts.iter() {
            match &inst.op {
                Op::Load(_) => {}
                Op::Store { value, .. } => escape(value),
                op => value_operands(op).iter().for_each(&mut escape),
            }
        }
        for block in func.blocks.values() {
            terminator_operands(&block.terminator)
                .iter()
                .for_each(&mut escape);
        }

        let mut mutable_vars = names.shared_names.clone();
        for &v in block_params.iter().chain(&allocs) {
            mutable_vars.insert(name_of(&names.value_names, v));
        }

        Ok(Self {
            func,
            config,
            resolve,
            names,
            entry_params,
            block_params,
            insts,
            mutable_vars,
            escaped,
            pending: Vec::new(),
            operand_phis: HashSet::new(),
            referenced_block_params: HashSet::new(),
            hazard_temps: HashSet::new(),
            error: None,
        })
    }

    /// Record a lowering error. Only the first is kept.
    fn fail(&mut self, e: CoreError) {
        if self.error.is_none() {
            self.error = Some(e);
        }
    }

    fn refuse(&mut self, message: impl Into<String>) {
        self.fail(CoreError::UnsupportedLowering {
            function: self.func.name.clone(),
            message: message.into(),
        });
    }

    fn value_name(&self, v: ValueId) -> String {
        name_of(&self.names.value_names, v)
    }

    fn op(&self, v: ValueId) -> Option<&'a Op> {
        self.insts.get(&v).map(|&id| &self.func.insts[id].op)
    }

    fn type_of(&self, v: ValueId) -> &'a Type {
        &self.func.value_types[v]
    }

    /// The name of the core builtin that `func` is, if it is one.
    fn core_builtin(&self, func: FuncId) -> Option<&'a str> {
        if !self.config.pure_fids.contains(&func) {
            return None;
        }
        self.config.func_names.get(&func).map(String::as_str)
    }

    // -------------------------------------------------------------------
    // What operations do
    // -------------------------------------------------------------------

    /// What `op` does itself, once its operands are evaluated.
    fn own_effects(&self, op: &Op) -> Effects {
        match op {
            Op::Const(_) | Op::Alloc(_) | Op::GlobalRef(_) | Op::TypeCheck(..) => Effects::none(),
            Op::Load(ptr) => match self.op(*ptr) {
                // The operand is the variable, and reading it is the load.
                Some(Op::Alloc(_)) => Effects::none(),
                _ => Effects::read_member(None),
            },
            Op::Store { ptr, .. } => match self.op(*ptr) {
                Some(Op::Alloc(_)) => Effects::write_var(&self.value_name(*ptr), &self.escaped),
                _ => Effects::write_member(),
            },
            Op::GetField { object: v, .. } | Op::GetIndex { collection: v, .. } => {
                Effects::read_member(Some(self.type_of(*v)))
            }
            Op::SetField { .. } | Op::SetIndex { .. } => Effects::write_member(),
            Op::Call { func, .. } => self
                .core_builtin(*func)
                .and_then(Effects::core_builtin)
                .unwrap_or_else(Effects::unknown),
            Op::CallIndirect { .. }
            | Op::SystemCall { .. }
            | Op::MethodCall { .. }
            | Op::Yield(_)
            | Op::CoroutineResume(_) => Effects::unknown(),
            Op::Cast(v, ty, kind) => Effects::cast(self.type_of(*v), ty, *kind),
            Op::StructInit { .. }
            | Op::ArrayInit(_)
            | Op::TupleInit(_)
            | Op::MakeClosure { .. }
            | Op::CoroutineCreate { .. } => Effects::allocates(),
            Op::Spread(v) => Effects::spread(Some(self.type_of(*v))),
        }
    }

    /// The parts of `op` in the order the emitted code evaluates them: the
    /// operands in their order, then the operation.
    fn steps(&self, op: &Op) -> Vec<Step> {
        // `&&`, `||` and `?:` do not evaluate all their operands, which the
        // calls they are printed for did.
        let conditional = matches!(op, Op::Call { func, .. }
            if matches!(self.core_builtin(*func), Some("and_bool" | "or_bool" | "select")));
        let mut steps: Vec<Step> = value_operands(op)
            .into_iter()
            .enumerate()
            .map(|(i, v)| {
                if conditional && i > 0 {
                    Step::Conditional(v)
                } else {
                    Step::Operand(v)
                }
            })
            .collect();
        if let Op::MethodCall { receiver, .. } = op {
            let found = Effects::find_method(Some(self.type_of(*receiver)));
            steps.insert(1, Step::Does(found));
        }
        steps.push(Step::Does(self.own_effects(op)));
        steps
    }

    /// Whether `v` is printed as itself wherever it is used: a constant or a
    /// name that always means the same.
    fn is_atom(&self, v: ValueId) -> bool {
        self.resolve.constant_inlines.contains_key(&v)
            || matches!(self.op(v), Some(Op::GlobalRef(_)))
    }

    fn is_dead(&self, result: ValueId, inst_id: InstId) -> bool {
        self.resolve.use_count(result) == 0
            && is_removable_if_unused(&self.func.insts[inst_id].op, &self.config.pure_fids)
    }

    /// What reading `v` from its variable does.
    fn read_effects(&self, v: ValueId) -> Effects {
        let name = self.value_name(v);
        if !self.is_atom(v) && self.mutable_vars.contains(&name) {
            Effects::read_var(&name, &self.escaped)
        } else {
            Effects::none()
        }
    }

    /// What assigning `v` to its variable does.
    fn write_effects(&self, v: ValueId) -> Effects {
        Effects::write_var(&self.value_name(v), &self.escaped)
    }

    fn summarize(&self, stmts: &[LinearStmt]) -> Summary {
        let mut summary = Summary::default();
        self.summarize_into(stmts, &mut summary);
        summary
    }

    fn summarize_into(&self, stmts: &[LinearStmt], summary: &mut Summary) {
        let used = |v: ValueId, summary: &mut Summary| {
            summary.uses.insert(v);
            summary.effects.add(&self.read_effects(v));
        };
        let defined = |v: ValueId, summary: &mut Summary| {
            summary.defs.insert(v);
            summary.effects.add(&self.write_effects(v));
        };
        for stmt in stmts {
            match stmt {
                LinearStmt::Def { result, inst_id } => {
                    if self.is_atom(*result) || self.is_dead(*result, *inst_id) {
                        continue;
                    }
                    let op = &self.func.insts[*inst_id].op;
                    for v in value_operands(op) {
                        used(v, summary);
                    }
                    summary.effects.add(&self.own_effects(op));
                    defined(*result, summary);
                }
                LinearStmt::Effect { inst_id } => {
                    let op = &self.func.insts[*inst_id].op;
                    for v in value_operands(op) {
                        used(v, summary);
                    }
                    summary.effects.add(&self.own_effects(op));
                }
                LinearStmt::Assign { copies } => {
                    for &(dst, src) in copies {
                        used(src, summary);
                        defined(dst, summary);
                    }
                }
                LinearStmt::If {
                    cond,
                    then_body,
                    else_body,
                } => {
                    used(*cond, summary);
                    self.summarize_into(then_body, summary);
                    self.summarize_into(else_body, summary);
                }
                LinearStmt::While {
                    header, cond, body, ..
                } => {
                    self.summarize_into(header, summary);
                    used(*cond, summary);
                    self.summarize_into(body, summary);
                    summary.effects.add(&Effects::exits());
                }
                LinearStmt::For {
                    init,
                    header,
                    cond,
                    update,
                    body,
                    ..
                } => {
                    self.summarize_into(init, summary);
                    self.summarize_into(header, summary);
                    used(*cond, summary);
                    self.summarize_into(body, summary);
                    self.summarize_into(update, summary);
                    summary.effects.add(&Effects::exits());
                }
                LinearStmt::Loop { body } => {
                    self.summarize_into(body, summary);
                    summary.effects.add(&Effects::exits());
                }
                LinearStmt::Return { value } => {
                    if let Some(v) = value {
                        used(*v, summary);
                    }
                    summary.effects.add(&Effects::exits());
                }
                LinearStmt::Break | LinearStmt::Continue | LinearStmt::LabeledBreak { .. } => {
                    summary.effects.add(&Effects::exits());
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
                    used(*cond, summary);
                    self.summarize_into(rhs_body, summary);
                    if rhs != phi {
                        used(*rhs, summary);
                    }
                    defined(*phi, summary);
                }
                LinearStmt::Switch {
                    value,
                    cases,
                    default_body,
                } => {
                    used(*value, summary);
                    for (_, body) in cases {
                        self.summarize_into(body, summary);
                    }
                    self.summarize_into(default_body, summary);
                }
            }
        }
    }

    // -------------------------------------------------------------------
    // Pending values
    // -------------------------------------------------------------------

    fn pending_index(&self, v: ValueId) -> Option<usize> {
        self.pending.iter().position(|p| p.value == v)
    }

    /// Emit a pending value into its variable now, after those of the values
    /// before it that it cannot pass.
    fn flush(&mut self, v: ValueId, out: &mut Vec<Stmt>) {
        while let Some(index) = self.pending_index(v) {
            let blocked_by = self.pending[..index]
                .iter()
                .find(|p| p.flushed.conflicts_with(&self.pending[index].flushed))
                .map(|p| p.value);
            if let Some(earlier) = blocked_by {
                self.flush(earlier, out);
                continue;
            }
            let item = self.pending.remove(index);
            self.bind(v, item.expr, out);
        }
    }

    /// Take the operands of an operation out of the pending list, flushing
    /// whatever would otherwise change places with something it can interact
    /// with.
    fn take(&mut self, steps: &[Step], place: Place, out: &mut Vec<Stmt>) -> Taken {
        let index = loop {
            match self.fit(steps, &place) {
                Ok(index) => break index,
                Err(late) => self.flush(late, out),
            }
        };
        let mut effects = Effects::none();
        let mut operands = Vec::new();
        for step in steps {
            match step {
                Step::Does(own) => effects.add(own),
                Step::Operand(v) | Step::Conditional(v) => {
                    let (expr, does) = match self.pending_index(*v) {
                        Some(i) => {
                            let item = self.pending.remove(i);
                            (item.expr, item.effects)
                        }
                        None => (self.read(*v), self.read_effects(*v)),
                    };
                    effects.add(&does);
                    operands.push((expr, does));
                }
            }
        }
        Taken {
            operands,
            effects,
            index,
        }
    }

    /// Where in the pending list, once its operands are taken out of it, the
    /// operation may be evaluated. If there is no such place, the pending value
    /// to flush first.
    fn fit(&self, steps: &[Step], place: &Place) -> Result<usize, ValueId> {
        // What is not pending is evaluated by the IR now, after everything
        // that is.
        const NOW: usize = usize::MAX;
        let mut now = Effects::none();
        let mut parts: Vec<(usize, Effects)> = Vec::new();
        let mut taken: Vec<usize> = Vec::new();
        for step in steps {
            let (at, effects) = match step {
                Step::Does(effects) => (NOW, effects.clone()),
                Step::Operand(v) | Step::Conditional(v) => match self.pending_index(*v) {
                    Some(at) => (at, self.pending[at].effects.clone()),
                    None => (NOW, self.read_effects(*v)),
                },
            };
            if at == NOW {
                now.add(&effects);
            } else {
                if matches!(step, Step::Conditional(_)) && !effects.may_be_skipped() {
                    return Err(self.pending[at].value);
                }
                // The parts before this one are evaluated before it.
                if parts
                    .iter()
                    .any(|(other, e)| *other > at && e.conflicts_with(&effects))
                {
                    return Err(self.pending[at].value);
                }
                taken.push(at);
            }
            parts.push((at, effects));
        }
        taken.sort_unstable();
        if let Place::Pending(flushed) = place {
            now.add(flushed);
        }

        // The operation goes after each remaining value that something in it
        // came after, and before each that something in it came before.
        let mut index = 0;
        let mut last_before = None;
        let mut remaining = 0;
        for (at, item) in self.pending.iter().enumerate() {
            if taken.binary_search(&at).is_ok() {
                continue;
            }
            remaining += 1;
            let follows = now.conflicts_with(&item.flushed)
                || taken
                    .iter()
                    .any(|&t| t > at && self.pending[t].effects.conflicts_with(&item.flushed));
            if follows {
                if matches!(place, Place::Statement) {
                    return Err(item.value);
                }
                index = remaining;
                last_before = Some(at);
            }
        }
        let last_before = last_before.map_or(0, |at| at + 1);
        for &t in &taken {
            let precedes = self.pending[..last_before]
                .iter()
                .enumerate()
                .skip(t + 1)
                .any(|(at, item)| {
                    taken.binary_search(&at).is_err()
                        && self.pending[t].effects.conflicts_with(&item.flushed)
                });
            if precedes {
                return Err(self.pending[t].value);
            }
        }
        Ok(index)
    }

    /// Take the operands of a statement.
    fn run(&mut self, steps: &[Step], out: &mut Vec<Stmt>) -> std::vec::IntoIter<Expr> {
        let taken = self.take(steps, Place::Statement, out);
        let exprs: Vec<Expr> = taken.operands.into_iter().map(|(e, _)| e).collect();
        exprs.into_iter()
    }

    /// Compute `value` by an operation: as a pending value if it is printed at
    /// its use, else into its variable.
    fn compute(
        &mut self,
        value: ValueId,
        inst: Option<InstId>,
        mut steps: Vec<Step>,
        out: &mut Vec<Stmt>,
        build: impl FnOnce(&mut Self, std::vec::IntoIter<Expr>) -> Expr,
    ) {
        if self.resolve.is_single_use(value) || self.operand_phis.contains(&value) {
            let write = self.write_effects(value);
            let taken = self.take(&steps, Place::Pending(write.clone()), out);
            let exprs: Vec<Expr> = taken.operands.into_iter().map(|(e, _)| e).collect();
            let expr = build(self, exprs.into_iter());
            self.pending.insert(
                taken.index,
                Pending {
                    value,
                    inst,
                    expr,
                    flushed: write.and(&taken.effects),
                    effects: taken.effects,
                },
            );
        } else {
            steps.push(Step::Does(self.write_effects(value)));
            let operands = self.run(&steps, out);
            let expr = build(self, operands);
            self.bind(value, expr, out);
        }
    }

    /// Put a value in its variable.
    fn bind(&mut self, v: ValueId, expr: Expr, out: &mut Vec<Stmt>) {
        // `...e` is no value: its elements are kept in an array, and each use
        // spreads that.
        let expr = match expr {
            e @ Expr::Spread(_) => Expr::ArrayInit(vec![e]),
            e => e,
        };
        let name = self.value_name(v);
        if self.block_params.contains(&v) {
            self.referenced_block_params.insert(v);
        }
        if self.block_params.contains(&v) || self.names.shared_names.contains(&name) {
            // `collect_block_param_decls` declares it.
            out.push(Stmt::Assign {
                target: Expr::Var(name),
                value: expr,
            });
        } else {
            out.push(Stmt::VarDecl {
                name,
                ty: None,
                init: Some(expr),
                mutable: false,
            });
        }
    }

    /// A value that is not pending, as an expression.
    fn read(&mut self, v: ValueId) -> Expr {
        if let Some(c) = self.resolve.constant_inlines.get(&v) {
            return Expr::Literal(c.clone());
        }
        if self.block_params.contains(&v) {
            self.referenced_block_params.insert(v);
        }
        let var = Expr::Var(self.value_name(v));
        match self.op(v) {
            Some(Op::GlobalRef(name)) => Expr::GlobalRef(name.clone()),
            Some(Op::Spread(_)) => Expr::Spread(Box::new(var)),
            _ => var,
        }
    }

    // -------------------------------------------------------------------
    // Nested statement lists
    // -------------------------------------------------------------------

    /// Take the pending values that are used in one of `bodies` out of the
    /// list, for them to be pending at the start of that body.
    ///
    /// The bodies run after `cond` is evaluated. Whichever runs, runs at most
    /// once, unless `repeated`.
    fn sink(
        &mut self,
        cond: Option<ValueId>,
        bodies: &[&Summary],
        repeated: bool,
        out: &mut Vec<Stmt>,
    ) -> Vec<Vec<Pending>> {
        let body_of = |v: ValueId| {
            bodies
                .iter()
                .position(|body| Some(v) != cond && body.uses.contains(&v))
        };
        loop {
            let late = self.pending.iter().enumerate().find_map(|(at, item)| {
                let body = bodies[body_of(item.value)?];
                let may_sink = if repeated {
                    matches!(item.expr, Expr::Var(_) | Expr::Literal(_))
                        && !item.effects.conflicts_with(&body.effects)
                } else {
                    item.effects.may_be_skipped()
                };
                if !may_sink {
                    return Some(item.value);
                }
                self.pending
                    .iter()
                    .enumerate()
                    .find_map(|(other_at, other)| {
                        // `cond` is evaluated before the body, and after what
                        // precedes it.
                        let in_order = body_of(other.value).is_some()
                            || (Some(other.value) == cond && other_at < at);
                        if in_order || !other.flushed.conflicts_with(&item.effects) {
                            return None;
                        }
                        Some(self.pending[at.min(other_at)].value)
                    })
            });
            match late {
                Some(v) => self.flush(v, out),
                None => break,
            }
        }
        let mut sunk: Vec<Vec<Pending>> = bodies.iter().map(|_| Vec::new()).collect();
        for item in std::mem::take(&mut self.pending) {
            match body_of(item.value) {
                Some(body) => sunk[body].push(item),
                None => self.pending.push(item),
            }
        }
        sunk
    }

    /// Emit a nested statement list that starts with `pending`.
    fn nested<T>(
        &mut self,
        pending: Vec<Pending>,
        emit: impl FnOnce(&mut Self, &mut Vec<Stmt>) -> T,
    ) -> (Vec<Stmt>, T) {
        let outer = std::mem::replace(&mut self.pending, pending);
        let mut body = Vec::new();
        let result = emit(self, &mut body);
        self.flush_rest(&mut body);
        self.pending = outer;
        (body, result)
    }

    /// End a statement list. What is still pending has its use in code that is
    /// never reached.
    fn flush_rest(&mut self, out: &mut Vec<Stmt>) {
        while let Some(last) = self.pending.last() {
            if last.effects.may_be_skipped() {
                self.pending.pop();
            } else {
                self.flush(last.value, out);
            }
        }
    }

    // -------------------------------------------------------------------
    // Expressions
    // -------------------------------------------------------------------

    /// The expression for `op`, from those for its operands.
    fn build(&mut self, op: &Op, mut operands: std::vec::IntoIter<Expr>) -> Expr {
        // `steps` gives one expression for each of `value_operands(op)`.
        let mut next = || Box::new(operands.next().expect("an operand of the operation"));
        match op {
            Op::Const(c) => Expr::Literal(c.clone()),
            Op::Load(_) => *next(),
            Op::GetField { field, .. } => Expr::Field {
                object: next(),
                field: field.clone(),
            },
            Op::GetIndex { collection, .. } => {
                let (object, index) = (*next(), *next());
                self.element(*collection, object, index)
            }
            Op::Call { func, .. } => {
                // A callee with no name cannot be emitted and is refused.
                let name = match self.config.func_names.get(func) {
                    Some(name) => name.clone(),
                    None => {
                        self.fail(CoreError::UnresolvedBuiltin {
                            function: self.func.name.clone(),
                            name: format!("{func:?}"),
                        });
                        String::new()
                    }
                };
                // Short-circuit boolean ops and select are control flow, not
                // arithmetic: they have their own expressions.
                match self.core_builtin(*func) {
                    Some("and_bool") => Expr::LogicalAnd {
                        lhs: next(),
                        rhs: next(),
                    },
                    Some("or_bool") => Expr::LogicalOr {
                        lhs: next(),
                        rhs: next(),
                    },
                    Some("select") => Expr::Ternary {
                        cond: next(),
                        then_val: next(),
                        else_val: next(),
                    },
                    _ => Expr::Call {
                        func: name,
                        args: operands.collect(),
                    },
                }
            }
            Op::CallIndirect { .. } => Expr::CallIndirect {
                callee: next(),
                args: operands.collect(),
            },
            Op::SystemCall { system, method, .. } => Expr::SystemCall {
                system: system.clone(),
                method: method.clone(),
                args: operands.collect(),
            },
            Op::MethodCall { method, .. } => Expr::MethodCall {
                receiver: next(),
                method: method.clone(),
                args: operands.collect(),
            },
            Op::Cast(v, ty, kind) => {
                let from = self.type_of(*v);
                if from == ty {
                    *next()
                } else {
                    Expr::Cast {
                        expr: next(),
                        from: from.clone(),
                        ty: ty.clone(),
                        kind: *kind,
                    }
                }
            }
            Op::TypeCheck(_, ty) => Expr::TypeCheck {
                expr: next(),
                ty: ty.clone(),
            },
            Op::StructInit { name, fields } => Expr::StructInit {
                name: name.clone(),
                fields: fields
                    .iter()
                    .map(|(name, _)| name.clone())
                    .zip(operands)
                    .collect(),
            },
            Op::ArrayInit(_) => Expr::ArrayInit(operands.collect()),
            Op::TupleInit(_) => Expr::TupleInit(operands.collect()),
            Op::Yield(_) => Expr::Yield(operands.next().map(Box::new)),
            Op::CoroutineCreate { func, .. } => Expr::CoroutineCreate {
                func: func.clone(),
                args: operands.collect(),
            },
            Op::CoroutineResume(_) => Expr::CoroutineResume(next()),
            Op::MakeClosure { func, .. } => Expr::MakeClosure {
                func: func.clone(),
                captures: operands.collect(),
            },
            Op::GlobalRef(name) => Expr::GlobalRef(name.clone()),
            Op::Spread(_) => Expr::Spread(next()),
            Op::Alloc(_) | Op::Store { .. } | Op::SetField { .. } | Op::SetIndex { .. } => {
                unreachable!("{op:?} is a statement")
            }
        }
    }

    /// `object[index]`, or `object.index` for a constant that is a name.
    fn element(&mut self, collection: ValueId, object: Expr, index: Expr) -> Expr {
        match self.type_of(collection) {
            // The target representation of a map is a backend decision core
            // cannot make.
            Type::Map(_, _) => self.refuse("index access on a map-typed collection"),
            // The source program is ill-typed here.
            ty @ (Type::Int(_) | Type::UInt(_) | Type::Float(_)) => {
                self.refuse(format!("index access on numeric collection of type {ty:?}"));
            }
            _ => {}
        }
        let object = Box::new(object);
        match index {
            Expr::Literal(Constant::String(field)) if is_js_ident(&field) => {
                Expr::Field { object, field }
            }
            index => Expr::Index {
                collection: object,
                index: Box::new(index),
            },
        }
    }

    /// The opposite of `cond`, which `inst` computes if it was pending.
    fn negate(&self, cond: Expr, inst: Option<InstId>) -> Expr {
        let builtin = match inst.map(|id| &self.func.insts[id].op) {
            Some(Op::Call { func, args }) => self.core_builtin(*func).map(|name| (name, args)),
            _ => None,
        };
        match (builtin, cond) {
            // `not_bool(x)` is boolean NOT — unwrap the inner value instead of
            // double-negating.
            (Some(("not_bool", _)), Expr::Call { mut args, .. }) if args.len() == 1 => {
                args.remove(0)
            }
            // `cmp_*(a, b)` — flip to the inverse comparison builtin. Flipping
            // an ordered comparison is only equivalent to `!` for totally
            // ordered operands (not NaN/undefined).
            (Some((name, operands)), Expr::Call { func, args }) => {
                let inverse = CmpKind::from_builtin_name(name)
                    .filter(|kind| {
                        kind.inverse_is_exact(self.type_of(operands[0]), self.type_of(operands[1]))
                    })
                    .map(|kind| kind.inverse().builtin_name().to_string());
                match inverse {
                    Some(func) => Expr::Call { func, args },
                    None => Expr::Not(Box::new(Expr::Call { func, args })),
                }
            }
            (_, cond) => Expr::Not(Box::new(cond)),
        }
    }

    // -------------------------------------------------------------------
    // Declarations
    // -------------------------------------------------------------------

    /// Declarations of the variables that are assigned where their values are
    /// computed: the block parameters that were referenced and the shared
    /// names.
    pub(super) fn collect_block_param_decls(&self) -> Vec<Stmt> {
        let mut decls = Vec::new();
        let mut declared: HashSet<String> = self
            .entry_params
            .iter()
            .map(|&v| self.value_name(v))
            .collect();
        let mut declare = |name: String, ty: &Type| {
            if declared.insert(name.clone()) {
                decls.push(Stmt::VarDecl {
                    name,
                    ty: Some(ty.clone()),
                    init: None,
                    mutable: true,
                });
            }
        };
        for (block_id, block) in self.func.blocks.iter() {
            if block_id == self.func.entry {
                continue;
            }
            for param in &block.params {
                if self.referenced_block_params.contains(&param.value) {
                    declare(self.value_name(param.value), self.type_of(param.value));
                }
            }
        }
        let mut shared: Vec<_> = self.names.shared_types.iter().collect();
        shared.sort_by_key(|(name, _)| *name);
        for (name, ty) in shared {
            declare(name.clone(), ty);
        }
        decls
    }

    pub(super) fn build_params(&self) -> Vec<(String, Type)> {
        let mut seen = HashSet::new();
        self.func.blocks[self.func.entry]
            .params
            .iter()
            .map(|p| {
                let mut name = self.value_name(p.value);
                if !seen.insert(name.clone()) {
                    // Duplicate parameter name — append a suffix.
                    let base = name.clone();
                    let mut i = 2;
                    loop {
                        name = format!("{base}{i}");
                        if seen.insert(name.clone()) {
                            break;
                        }
                        i += 1;
                    }
                }
                (name, p.ty.clone())
            })
            .collect()
    }

    // -------------------------------------------------------------------
    // Statement emission
    // -------------------------------------------------------------------

    /// Emit the body of the function.
    pub(super) fn emit_stmts(&mut self, stmts: &[LinearStmt]) -> Vec<Stmt> {
        self.nested(Vec::new(), |ctx, out| ctx.emit_stmts_into(stmts, out))
            .0
    }

    fn emit_stmts_into(&mut self, stmts: &[LinearStmt], out: &mut Vec<Stmt>) {
        for stmt in stmts {
            self.emit_one(stmt, out);
        }
    }

    fn emit_one(&mut self, stmt: &LinearStmt, out: &mut Vec<Stmt>) {
        match stmt {
            LinearStmt::Def { result, inst_id } => self.emit_def(*result, *inst_id, out),
            LinearStmt::Effect { inst_id } => self.emit_effect(*inst_id, out),
            LinearStmt::Assign { copies } => self.emit_copies(copies, out),
            LinearStmt::Return { value } => {
                let steps: Vec<Step> = value
                    .iter()
                    .map(|&v| Step::Operand(v))
                    .chain([Step::Does(Effects::exits())])
                    .collect();
                let value = self.run(&steps, out).next();
                out.push(Stmt::Return(value));
            }
            LinearStmt::Break => self.emit_exit(Stmt::Break, out),
            LinearStmt::Continue => self.emit_exit(Stmt::Continue, out),
            LinearStmt::LabeledBreak { depth } => {
                self.emit_exit(Stmt::LabeledBreak { depth: *depth }, out);
            }
            LinearStmt::If {
                cond,
                then_body,
                else_body,
            } => self.emit_if(*cond, then_body, else_body, out),
            LinearStmt::While {
                header,
                cond,
                cond_negated,
                body,
            } => self.emit_while(header, *cond, *cond_negated, body, &[], out),
            LinearStmt::For {
                init,
                header,
                cond,
                cond_negated,
                update,
                body,
            } => {
                self.emit_stmts_into(init, out);
                self.emit_while(header, *cond, *cond_negated, body, update, out);
            }
            LinearStmt::Loop { body } => {
                let mut summary = self.summarize(body);
                summary.effects.add(&Effects::exits());
                let sunk = self.sink(None, &[&summary], true, out).remove(0);
                self.run(&[Step::Does(summary.effects)], out);
                let (body, ()) = self.nested(sunk, |ctx, out| ctx.emit_stmts_into(body, out));
                out.push(Stmt::Loop { body });
            }
            LinearStmt::LogicalOr {
                cond,
                phi,
                rhs_body,
                rhs,
            } => self.emit_logical(true, *cond, *phi, rhs_body, *rhs, out),
            LinearStmt::LogicalAnd {
                cond,
                phi,
                rhs_body,
                rhs,
            } => self.emit_logical(false, *cond, *phi, rhs_body, *rhs, out),
            LinearStmt::Switch {
                value,
                cases,
                default_body,
            } => {
                let bodies: Vec<&[LinearStmt]> = cases
                    .iter()
                    .map(|(_, body)| body.as_slice())
                    .chain([default_body.as_slice()])
                    .collect();
                let (value, _, mut emitted) = self.emit_branches(*value, &bodies, out);
                let default_body = emitted.pop().unwrap_or_default();
                out.push(Stmt::Switch {
                    value,
                    cases: cases.iter().map(|(c, _)| c.clone()).zip(emitted).collect(),
                    default_body,
                });
            }
        }
    }

    fn emit_exit(&mut self, exit: Stmt, out: &mut Vec<Stmt>) {
        self.run(&[Step::Does(Effects::exits())], out);
        out.push(exit);
    }

    fn emit_def(&mut self, result: ValueId, inst_id: InstId, out: &mut Vec<Stmt>) {
        if self.is_atom(result) || self.is_dead(result, inst_id) {
            return;
        }
        let op = &self.func.insts[inst_id].op;

        // Alloc -> VarDecl.
        if let Op::Alloc(ty) = op {
            let init = self.resolve.alloc_inits.get(&result).copied();
            let steps: Vec<Step> = init
                .iter()
                .map(|&v| Step::Operand(v))
                .chain([Step::Does(self.write_effects(result))])
                .collect();
            let value = self.run(&steps, out).next();
            if let Some(init) = init {
                let init_ty = self.type_of(init);
                if !types_coalesce_compatible(ty, init_ty) {
                    self.refuse(format!(
                        "alloc of type {ty:?} initialised with value of type {init_ty:?}"
                    ));
                }
            }
            let name = self.value_name(result);
            if !self.names.shared_names.contains(&name) {
                out.push(Stmt::VarDecl {
                    name,
                    ty: Some(ty.clone()),
                    init: value,
                    mutable: true,
                });
            } else if let Some(value) = value {
                out.push(Stmt::Assign {
                    target: Expr::Var(name),
                    value,
                });
            }
            return;
        }

        let steps = self.steps(op);
        if self.resolve.use_count(result) == 0 {
            let operands = self.run(&steps, out);
            let expr = self.build(op, operands);
            out.push(Stmt::Expr(expr));
        } else {
            self.compute(result, Some(inst_id), steps, out, |ctx, operands| {
                ctx.build(op, operands)
            });
        }
    }

    fn emit_effect(&mut self, inst_id: InstId, out: &mut Vec<Stmt>) {
        // Merged into the declaration before it.
        if self.resolve.skip_stores.contains(&inst_id) {
            return;
        }
        let op = &self.func.insts[inst_id].op;
        let mut operands = self.run(&self.steps(op), out);
        let mut next = || operands.next().expect("an operand of the operation");
        let target = match op {
            Op::Store { .. } => next(),
            Op::SetField { field, .. } => Expr::Field {
                object: Box::new(next()),
                field: field.clone(),
            },
            Op::SetIndex { collection, .. } => {
                let (object, index) = (next(), next());
                self.element(*collection, object, index)
            }
            _ => {
                let expr = self.build(op, operands);
                out.push(Stmt::Expr(expr));
                return;
            }
        };
        out.push(Stmt::Assign {
            target,
            value: next(),
        });
    }

    /// Emit the assignments to block parameters of one branch edge, which are
    /// one parallel copy: every source is read before any destination is
    /// written.
    ///
    /// A source that reads a destination assigned before it (a pending
    /// `charCodeAt(i)` after `i = i + 1`, or `b = a` after `a = b`) is
    /// evaluated into a constant before the first assignment, as are those
    /// before it that it cannot pass.
    fn emit_copies(&mut self, copies: &[(ValueId, ValueId)], out: &mut Vec<Stmt>) {
        let copies: Vec<(ValueId, ValueId)> =
            copies.iter().copied().filter(|(d, s)| d != s).collect();
        let mut writes = Effects::none();
        for &(dst, _) in &copies {
            self.referenced_block_params.insert(dst);
            writes.add(&self.write_effects(dst));
        }
        let steps: Vec<Step> = copies
            .iter()
            .map(|&(_, src)| Step::Operand(src))
            .chain([Step::Does(writes)])
            .collect();
        let taken = self.take(&steps, Place::Statement, out);
        let assigns: Vec<(String, Expr, Effects)> = copies
            .iter()
            .zip(taken.operands)
            .map(|(&(dst, _), (expr, effects))| (self.value_name(dst), expr, effects))
            .filter(|(name, expr, _)| !matches!(expr, Expr::Var(v) if v == name))
            .collect();

        let mut early = vec![false; assigns.len()];
        while let Some(i) = (0..assigns.len()).find(|&i| {
            let effects = &assigns[i].2;
            !early[i]
                && (assigns[..i].iter().any(|(dst, ..)| effects.reads_var(dst))
                    || (i + 1..assigns.len())
                        .any(|j| early[j] && effects.conflicts_with(&assigns[j].2)))
        }) {
            early[i] = true;
        }
        let mut late = Vec::new();
        for ((name, value, _), early) in assigns.into_iter().zip(early) {
            let value = if early {
                let temp = self.fresh_temp_name(&format!("{name}_next"));
                out.push(Stmt::VarDecl {
                    name: temp.clone(),
                    ty: None,
                    init: Some(value),
                    mutable: false,
                });
                Expr::Var(temp)
            } else {
                value
            };
            late.push(Stmt::Assign {
                target: Expr::Var(name),
                value,
            });
        }
        out.extend(late);
    }

    /// A name for a temporary that no value and no earlier temporary has.
    fn fresh_temp_name(&mut self, base: &str) -> String {
        let taken = |ctx: &Self, name: &str| {
            ctx.hazard_temps.contains(name) || ctx.names.value_names.values().any(|n| n == name)
        };
        let mut name = base.to_string();
        let mut i = 2;
        while taken(self, &name) {
            name = format!("{base}{i}");
            i += 1;
        }
        self.hazard_temps.insert(name.clone());
        name
    }

    /// Emit `bodies`, of which one runs, and the value that says which. Also
    /// gives the instruction of that value, if it was pending.
    fn emit_branches(
        &mut self,
        on: ValueId,
        bodies: &[&[LinearStmt]],
        out: &mut Vec<Stmt>,
    ) -> (Expr, Option<InstId>, Vec<Vec<Stmt>>) {
        let summaries: Vec<Summary> = bodies.iter().map(|body| self.summarize(body)).collect();
        let sunk = self.sink(Some(on), &summaries.iter().collect::<Vec<_>>(), false, out);
        let mut effects = Effects::none();
        for summary in &summaries {
            effects.add(&summary.effects);
        }
        let (value, inst) = self.take_condition(on, effects, out);
        let emitted = bodies
            .iter()
            .zip(sunk)
            .map(|(body, sunk)| {
                self.nested(sunk, |ctx, out| ctx.emit_stmts_into(body, out))
                    .0
            })
            .collect();
        (value, inst, emitted)
    }

    /// The value a statement branches on and its instruction, if it was
    /// pending. `then` is what the statement does afterwards.
    fn take_condition(
        &mut self,
        cond: ValueId,
        then: Effects,
        out: &mut Vec<Stmt>,
    ) -> (Expr, Option<InstId>) {
        if matches!(self.type_of(cond), Type::Void) {
            self.refuse("void-typed value used as a condition");
        }
        let inst = self
            .pending_index(cond)
            .and_then(|index| self.pending[index].inst);
        let mut operands = self.run(&[Step::Operand(cond), Step::Does(then)], out);
        (operands.next().expect("the condition"), inst)
    }

    fn emit_if(
        &mut self,
        cond: ValueId,
        then_body: &[LinearStmt],
        else_body: &[LinearStmt],
        out: &mut Vec<Stmt>,
    ) {
        let (cond, inst, mut bodies) = self.emit_branches(cond, &[then_body, else_body], out);
        let else_body = bodies.pop().unwrap_or_default();
        let then_body = bodies.pop().unwrap_or_default();
        out.push(match (then_body.is_empty(), else_body.is_empty()) {
            (true, true) => {
                if !crate::ir::effects::expr_effects(&cond, &self.escaped).changes_state() {
                    return;
                }
                Stmt::Expr(cond)
            }
            (true, false) => Stmt::If {
                cond: self.negate(cond, inst),
                then_body: else_body,
                else_body: Vec::new(),
            },
            (false, _) => Stmt::If {
                cond,
                then_body,
                else_body,
            },
        });
    }

    /// Emit a loop that runs `header`, leaves unless `cond`, and then runs
    /// `body` and `update`.
    fn emit_while(
        &mut self,
        header: &[LinearStmt],
        cond: ValueId,
        cond_negated: bool,
        body: &[LinearStmt],
        update: &[LinearStmt],
        out: &mut Vec<Stmt>,
    ) {
        let mut inner = self.summarize(body);
        self.summarize_into(update, &mut inner);
        inner.effects.add(&Effects::exits());
        let mut whole = self.summarize(header);
        whole.uses.insert(cond);
        whole.uses.extend(&inner.uses);
        whole
            .effects
            .add(&self.read_effects(cond).and(&inner.effects));
        let sunk = self.sink(None, &[&whole], true, out).remove(0);
        self.run(&[Step::Does(whole.effects)], out);

        let (mut stmts, (cond, inst, mut body)) = self.nested(sunk, |ctx, out| {
            ctx.emit_stmts_into(header, out);
            let sunk = ctx.sink(Some(cond), &[&inner], false, out).remove(0);
            let (cond, inst) = ctx.take_condition(cond, inner.effects, out);
            let (body, ()) = ctx.nested(sunk, |ctx, out| {
                ctx.emit_stmts_into(body, out);
                strip_trailing_continue(out);
                ctx.emit_stmts_into(update, out);
            });
            (cond, inst, body)
        });

        if self.config.while_condition_hoisting && stmts.is_empty() {
            let cond = if cond_negated {
                self.negate(cond, inst)
            } else {
                cond
            };
            out.push(Stmt::While { cond, body });
        } else {
            let leave = if cond_negated {
                cond
            } else {
                self.negate(cond, inst)
            };
            stmts.push(Stmt::If {
                cond: leave,
                then_body: vec![Stmt::Break],
                else_body: Vec::new(),
            });
            stmts.append(&mut body);
            out.push(Stmt::Loop { body: stmts });
        }
    }

    /// Emit `phi = cond || rhs` (`or`) or `phi = cond && rhs`.
    fn emit_logical(
        &mut self,
        or: bool,
        cond: ValueId,
        phi: ValueId,
        rhs_body: &[LinearStmt],
        rhs: ValueId,
        out: &mut Vec<Stmt>,
    ) {
        let mut summary = self.summarize(rhs_body);
        let rhs_is_nested = rhs == phi;
        if !rhs_is_nested {
            summary.uses.insert(rhs);
        }
        let sunk = self.sink(Some(cond), &[&summary], false, out).remove(0);
        for item in &sunk {
            summary.effects.add(&item.effects);
        }
        let was_operand = rhs_is_nested && !self.operand_phis.insert(phi);
        let (mut body, rhs_expr) = self.nested(sunk, |ctx, out| {
            ctx.emit_stmts_into(rhs_body, out);
            // A nested operation that needed statements has assigned `phi`.
            if rhs_is_nested && ctx.pending_index(phi).is_none() {
                return None;
            }
            ctx.take(&[Step::Operand(rhs)], Place::Statement, out)
                .operands
                .pop()
        });
        if rhs_is_nested && !was_operand {
            self.operand_phis.remove(&phi);
        }

        let (rhs_expr, rhs_effects) = match rhs_expr {
            Some((rhs, effects)) if self.config.logical_operators && body.is_empty() => {
                let steps = vec![Step::Operand(cond), Step::Does(effects)];
                self.compute(phi, None, steps, out, |_, mut operands| {
                    let lhs = Box::new(operands.next().expect("the condition"));
                    let rhs = Box::new(rhs);
                    if or {
                        Expr::LogicalOr { lhs, rhs }
                    } else {
                        Expr::LogicalAnd { lhs, rhs }
                    }
                });
                return;
            }
            Some((rhs, effects)) => (Some(rhs), effects),
            None => (None, Effects::none()),
        };

        let name = self.value_name(phi);
        if let Some(rhs) = rhs_expr {
            body.push(Stmt::Assign {
                target: Expr::Var(name.clone()),
                value: rhs,
            });
        }
        // The right side may read what the variable of `phi` held before.
        let reads_old = summary.effects.reads_var(&name)
            || (rhs_effects.reads_var(&name) && !summary.defs.contains(&rhs));
        let then = summary.effects.and(&self.write_effects(phi));
        let (cond_expr, _) = self.take_condition(cond, then, out);
        self.referenced_block_params.insert(phi);
        let assign = |value: Expr| Stmt::Assign {
            target: Expr::Var(name.clone()),
            value,
        };
        if reads_old {
            let tested = if matches!(cond_expr, Expr::Var(_) | Expr::Literal(_)) {
                cond_expr
            } else {
                self.bind(cond, cond_expr, out);
                self.read(cond)
            };
            let short = vec![assign(tested.clone())];
            let (then_body, else_body) = if or { (short, body) } else { (body, short) };
            out.push(Stmt::If {
                cond: tested,
                then_body,
                else_body,
            });
        } else {
            out.push(assign(cond_expr));
            let phi = Expr::Var(name.clone());
            out.push(Stmt::If {
                cond: if or { Expr::Not(Box::new(phi)) } else { phi },
                then_body: body,
                else_body: Vec::new(),
            });
        }
    }
}
