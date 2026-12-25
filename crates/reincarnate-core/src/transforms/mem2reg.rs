use std::collections::{BTreeSet, HashMap, HashSet, VecDeque};

use crate::entity::EntityRef;
use crate::error::CoreError;
use crate::ir::block::BlockParam;
use crate::ir::func::FuncId;
use crate::ir::structurize::{build_cfg, compute_dominators_lt};
use crate::ir::{BlockId, Function, InstId, Module, Op, Type, ValueId};
use crate::pipeline::{Transform, TransformResult};

use super::util::{
    append_branch_arg_for_target, clear_unreachable_blocks, compute_dominance_frontiers,
    dom_tree_preorder, substitute_values_in_op, value_operands,
};

/// Mem2Reg transform — promotes Alloc/Store/Load patterns into direct value
/// references using SSA construction.
///
/// Two sub-passes:
/// 1. Single-store promotion — fast path for allocs stored to exactly once
///    whose store dominates every load
/// 2. Multi-store SSA — full Cytron-style phi placement + rename for every
///    remaining promotable alloc with at least one store
pub struct Mem2Reg;

/// Promote alloc/store/load chains in a function.
fn promote_function(func: &mut Function) -> Result<bool, CoreError> {
    // Promotion follows the paths from the entry. It gives code that no path
    // leads to neither the stored values nor arguments for new parameters.
    let cleared = clear_unreachable_blocks(func);
    let single_changed = promote_single_store(func);
    let multi_changed = promote_multi_store(func)?;
    Ok(cleared || single_changed || multi_changed)
}

// -------------------------------------------------------------------------
// Sub-pass 1: Single-store promotion
// -------------------------------------------------------------------------

/// Returns true if block `a` dominates block `b` given the immediate-dominator map.
fn dominates(a: BlockId, b: BlockId, idom: &HashMap<BlockId, BlockId>) -> bool {
    let mut cur = b;
    loop {
        if cur == a {
            return true;
        }
        match idom.get(&cur) {
            Some(&parent) if parent != cur => cur = parent,
            _ => return false,
        }
    }
}

fn promote_single_store(func: &mut Function) -> bool {
    let mut subst: HashMap<ValueId, ValueId> = HashMap::new();
    let mut dead_insts: HashSet<InstId> = HashSet::new();

    let mut alloc_results: HashSet<ValueId> = HashSet::new();
    let mut store_count: HashMap<ValueId, usize> = HashMap::new();
    let mut store_value: HashMap<ValueId, ValueId> = HashMap::new();
    let mut store_inst_map: HashMap<ValueId, InstId> = HashMap::new();
    let mut alloc_inst_map: HashMap<ValueId, InstId> = HashMap::new();

    for (inst_id, inst) in func.insts.iter() {
        match &inst.op {
            Op::Alloc(_) => {
                if let Some(r) = inst.result {
                    alloc_results.insert(r);
                    alloc_inst_map.insert(r, inst_id);
                }
            }
            Op::Store { ptr, value } => {
                if alloc_results.contains(ptr) {
                    *store_count.entry(*ptr).or_default() += 1;
                    store_value.insert(*ptr, *value);
                    store_inst_map.insert(*ptr, inst_id);
                }
            }
            // Other ops don't produce Alloc/Store — only those two matter for initial scan.
            _ => {}
        }
    }

    // Escape analysis: any use of the alloc ptr that isn't Store{ptr} or Load(ptr).
    let mut escaped: HashSet<ValueId> = HashSet::new();
    for (_inst_id, inst) in func.insts.iter() {
        match &inst.op {
            Op::Store { ptr: _, value } => {
                // Value position means escape (stored into another location).
                if alloc_results.contains(value) {
                    escaped.insert(*value);
                }
            }
            Op::Load(_) => {}
            op => {
                for operand in value_operands(op) {
                    if alloc_results.contains(&operand) {
                        escaped.insert(operand);
                    }
                }
            }
        }
    }

    // Candidates: exactly 1 store, not escaped.
    let single_store_candidates: HashSet<ValueId> = store_count
        .iter()
        .filter(|(_, &c)| c == 1)
        .filter(|(ptr, _)| !escaped.contains(ptr))
        .map(|(&ptr, _)| ptr)
        .collect();

    if single_store_candidates.is_empty() {
        return false;
    }

    // Build inst→block map and dominators so we can verify the single store
    // dominates every load site. This is necessary for correctness: if the
    // store is inside a loop body and a load exists after the loop (e.g. a
    // closure capture), the store does NOT dominate the load — promoting would
    // move the stored value (defined only inside the loop) to an outer scope
    // where it is not in scope, producing TS2304 "cannot find name" errors.
    // Each instruction's block and its index within that block (for
    // same-block ordering checks), recorded together.
    let mut inst_loc: HashMap<InstId, (BlockId, usize)> = HashMap::new();
    for (block_id, block) in func.blocks.iter() {
        for (pos, &inst_id) in block.insts.iter().enumerate() {
            inst_loc.insert(inst_id, (block_id, pos));
        }
    }
    let cfg = build_cfg(func);
    let idom = compute_dominators_lt(func.entry, &cfg.preds, &cfg.succs);

    // Collect load results per alloc so we can check for circular deps.
    let mut load_results_for: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    for (_, inst) in func.insts.iter() {
        if let Op::Load(ptr) = &inst.op {
            if single_store_candidates.contains(ptr) {
                if let Some(r) = inst.result {
                    load_results_for.entry(*ptr).or_default().push(r);
                }
            }
        }
    }

    // Build result→operands map for transitive circularity checks.
    let mut result_operands: HashMap<ValueId, Vec<ValueId>> = HashMap::new();
    for (_, inst) in func.insts.iter() {
        if let Some(r) = inst.result {
            result_operands.insert(r, value_operands(&inst.op));
        }
    }

    /// Returns true if `target` is reachable in the value dependency graph
    /// (i.e., `root` was computed from `target` directly or transitively).
    fn depends_on(
        root: ValueId,
        target: ValueId,
        result_operands: &HashMap<ValueId, Vec<ValueId>>,
    ) -> bool {
        let mut visited: HashSet<ValueId> = HashSet::new();
        let mut stack = vec![root];
        while let Some(v) = stack.pop() {
            if v == target {
                return true;
            }
            if visited.insert(v) {
                if let Some(ops) = result_operands.get(&v) {
                    stack.extend_from_slice(ops);
                }
            }
        }
        false
    }

    let single_store: HashSet<ValueId> = single_store_candidates
        .into_iter()
        .filter(|ptr| {
            let store_inst = match store_inst_map.get(ptr) {
                Some(&id) => id,
                None => return false,
            };
            let (store_block, store_pos) = match inst_loc.get(&store_inst) {
                Some(&loc) => loc,
                None => return false,
            };
            // Every load of this alloc must be in a block dominated by store_block.
            // When store_block == load_block, also require the store comes before
            // the load in instruction order (block-level dominance is trivially true
            // for same-block comparisons, but forward references are invalid).
            for (inst_id, inst) in func.insts.iter() {
                if let Op::Load(p) = &inst.op {
                    if p == ptr {
                        let (load_block, load_pos) = match inst_loc.get(&inst_id) {
                            Some(&loc) => loc,
                            None => return false,
                        };
                        if !dominates(store_block, load_block, &idom) {
                            return false;
                        }
                        if store_block == load_block && store_pos > load_pos {
                            return false;
                        }
                    }
                }
            }
            // Reject if store_value transitively depends on any load result of
            // this alloc. Substituting load → store_value would create a circular
            // definition: store_value = f(…f(store_value)…). This covers both
            // direct patterns (`_x = _x.method()`) and chained ones
            // (`_x = _x[0].toUpperCase() + _x.substring(1)`).
            let sv = store_value[ptr];
            if let Some(loads) = load_results_for.get(ptr) {
                if loads
                    .iter()
                    .any(|&load_r| depends_on(sv, load_r, &result_operands))
                {
                    return false;
                }
            }
            true
        })
        .collect();

    for (inst_id, inst) in func.insts.iter() {
        if let Op::Load(ptr) = &inst.op {
            if single_store.contains(ptr) {
                if let Some(r) = inst.result {
                    subst.insert(r, store_value[ptr]);
                    dead_insts.insert(inst_id);
                }
            }
        }
    }

    for ptr in &single_store {
        if let Some(&id) = alloc_inst_map.get(ptr) {
            dead_insts.insert(id);
        }
        if let Some(&id) = store_inst_map.get(ptr) {
            dead_insts.insert(id);
        }
    }

    if subst.is_empty() {
        return false;
    }

    resolve_transitive(&mut subst);

    // Transfer names: alloc pointer name → stored value.
    for ptr in &single_store {
        if let Some(name) = func.value_names.remove(ptr) {
            let target = store_value[ptr];
            func.value_names.entry(target).or_insert(name);
        }
    }

    apply_subst_and_remove(func, &subst, &dead_insts);
    true
}

// -------------------------------------------------------------------------
// Sub-pass 2: Multi-store SSA promotion (Cytron et al.)
// -------------------------------------------------------------------------

/// Info about a promotable alloc with multiple stores.
struct AllocInfo {
    alloc_inst: InstId,
    ty: Type,
    stores: Vec<(InstId, BlockId)>,
    loads: Vec<(InstId, BlockId)>,
}

fn promote_multi_store(func: &mut Function) -> Result<bool, CoreError> {
    // Step 1: Find promotable multi-store allocs.
    // An alloc is promotable if its pointer only appears in Store(ptr) and Load(ptr) positions.
    let mut alloc_ptrs: HashMap<ValueId, (InstId, Type)> = HashMap::new();
    for (inst_id, inst) in func.insts.iter() {
        if let Op::Alloc(ty) = &inst.op {
            if let Some(r) = inst.result {
                alloc_ptrs.insert(r, (inst_id, ty.clone()));
            }
        }
    }

    if alloc_ptrs.is_empty() {
        return Ok(false);
    }

    // Check for escaping: any use of the alloc ptr that isn't Store{ptr} or Load(ptr).
    let mut escaped: HashSet<ValueId> = HashSet::new();
    for (_inst_id, inst) in func.insts.iter() {
        match &inst.op {
            Op::Store { ptr, value } => {
                // ptr position is fine; value position means escape
                if alloc_ptrs.contains_key(value) {
                    escaped.insert(*value);
                }
                // ptr must be the alloc — if ptr is an alloc, that's fine
                let _ = ptr;
            }
            Op::Load(_) => {
                // Load(ptr) is fine
            }
            op => {
                // Any other op using an alloc ptr means it escapes.
                for operand in value_operands(op) {
                    if alloc_ptrs.contains_key(&operand) {
                        escaped.insert(operand);
                    }
                }
            }
        }
    }

    // Build inst→block map.
    let mut inst_block: HashMap<InstId, BlockId> = HashMap::new();
    for (block_id, block) in func.blocks.iter() {
        for &inst_id in &block.insts {
            inst_block.insert(inst_id, block_id);
        }
    }

    // Collect per-alloc info for multi-store candidates.
    let mut alloc_infos: Vec<(ValueId, AllocInfo)> = Vec::new();
    for (&ptr, &(alloc_inst, ref ty)) in &alloc_ptrs {
        if escaped.contains(&ptr) {
            continue;
        }

        let mut stores = Vec::new();
        let mut loads = Vec::new();
        let mut store_count = 0usize;

        for (inst_id, inst) in func.insts.iter() {
            match &inst.op {
                Op::Store { ptr: p, .. } if *p == ptr => {
                    store_count += 1;
                    if let Some(&blk) = inst_block.get(&inst_id) {
                        stores.push((inst_id, blk));
                    }
                }
                Op::Load(p) if *p == ptr => {
                    if let Some(&blk) = inst_block.get(&inst_id) {
                        loads.push((inst_id, blk));
                    }
                }
                // Other ops don't affect this alloc's Store/Load tracking.
                _ => {}
            }
        }

        // Handle allocs with ≥1 store. Single-store allocs whose store does
        // not dominate all loads reach here too; those are left unpromoted
        // below because they have a path with no reaching store.
        if store_count >= 1 {
            alloc_infos.push((
                ptr,
                AllocInfo {
                    alloc_inst,
                    ty: ty.clone(),
                    stores,
                    loads,
                },
            ));
        }
    }

    if alloc_infos.is_empty() {
        return Ok(false);
    }

    // Sort by ptr ValueId index for deterministic processing order.
    alloc_infos.sort_by_key(|(ptr, _)| ptr.index());

    // Step 2: Build CFG, dominators, dominance frontiers.
    let cfg = build_cfg(func);
    let idom = compute_dominators_lt(func.entry, &cfg.preds, &cfg.succs);
    let df = compute_dominance_frontiers(&cfg.preds, &idom);
    let dom_order = dom_tree_preorder(func.entry, &idom);

    let mut subst: HashMap<ValueId, ValueId> = HashMap::new();
    let mut dead_insts: HashSet<InstId> = HashSet::new();
    // Track phi placements: (block, alloc_index) → phi ValueId
    let mut phi_values: HashMap<(BlockId, usize), ValueId> = HashMap::new();

    // Step 3: Phi placement per alloc.
    for (alloc_idx, (ptr, info)) in alloc_infos.iter().enumerate() {
        let effective_ty = info.ty.clone();

        let store_blocks: HashSet<BlockId> = info.stores.iter().map(|(_, b)| *b).collect();

        // Iterated dominance frontier worklist.
        let mut phi_blocks: HashSet<BlockId> = HashSet::new();
        let mut worklist: VecDeque<BlockId> = store_blocks.iter().copied().collect();
        while let Some(block) = worklist.pop_front() {
            if let Some(df_set) = df.get(&block) {
                for &df_block in df_set {
                    if phi_blocks.insert(df_block) {
                        worklist.push_back(df_block);
                    }
                }
            }
        }

        // A load reachable without a dominating store would read an
        // uninitialized slot. What that evaluates to is defined by the source
        // engine and the IR has no representation for it, so the alloc is not
        // promoted: it keeps its Alloc/Store/Load ops.
        if !info.loads.is_empty()
            && reaches_uninitialized_read(func, ptr, &phi_blocks, &dom_order, &idom)
        {
            continue;
        }

        // Insert block params for phi nodes.
        for &phi_block in &phi_blocks {
            let phi_value = func.value_types.push(effective_ty.clone());
            func.blocks[phi_block].params.push(BlockParam {
                value: phi_value,
                ty: effective_ty.clone(),
            });
            phi_values.insert((phi_block, alloc_idx), phi_value);
        }

        // Dead stores alloc.
        if info.loads.is_empty() {
            dead_insts.insert(info.alloc_inst);
            for &(store_id, _) in &info.stores {
                dead_insts.insert(store_id);
            }
            // Remove phi block params we just added (no loads means no need).
            for &phi_block in &phi_blocks {
                if let Some(val) = phi_values.remove(&(phi_block, alloc_idx)) {
                    func.blocks[phi_block].params.retain(|p| p.value != val);
                }
            }
            continue;
        }

        // Step 4: Rename — preorder dom-tree walk.
        // Track the reaching definition at exit of each block so children in the
        // dom tree can restore the correct state.
        let mut reaching_at_exit: HashMap<BlockId, Option<ValueId>> = HashMap::new();

        for &block in &dom_order {
            // Restore the reaching def from this block's idom.
            let mut current_def: Option<ValueId> = match idom.get(&block) {
                Some(idom_block) if block != func.entry => {
                    reaching_at_exit.get(idom_block).copied().flatten()
                }
                _ => None,
            };

            // If this block has a phi for this alloc, use the phi value.
            if let Some(&phi_val) = phi_values.get(&(block, alloc_idx)) {
                current_def = Some(phi_val);
                // Transfer name from alloc to phi.
                if let Some(name) = func.value_names.get(ptr).cloned() {
                    func.value_names.entry(phi_val).or_insert(name);
                }
            }

            // Process instructions in order.
            let block_insts: Vec<InstId> = func.blocks[block].insts.clone();
            for &inst_id in &block_insts {
                let op = func.insts[inst_id].op.clone();
                match &op {
                    Op::Store { ptr: p, value } if *p == *ptr => {
                        current_def = Some(*value);
                        dead_insts.insert(inst_id);
                        // Transfer name from alloc to stored value so the
                        // instruction result keeps the source-level variable
                        // name (e.g. v11 = Math.round(damage) → "damage").
                        if let Some(name) = func.value_names.get(ptr).cloned() {
                            func.value_names.entry(*value).or_insert(name);
                        }
                    }
                    Op::Load(p) if *p == *ptr => {
                        if let Some(r) = func.insts[inst_id].result {
                            let def = current_def.ok_or_else(|| {
                                uninitialized_read_error(
                                    &func.name,
                                    "a load with no reaching store",
                                )
                            })?;
                            subst.insert(r, def);
                            dead_insts.insert(inst_id);
                        }
                    }
                    // Other ops don't participate in the SSA rename for this alloc.
                    _ => {}
                }
            }

            reaching_at_exit.insert(block, current_def);

            // For each successor with a phi: append the current value to the
            // arguments of every edge to it.
            let targets: BTreeSet<BlockId> =
                super::util::branch_targets(&func.blocks[block].terminator)
                    .into_iter()
                    .collect();
            for succ in targets {
                if phi_values.contains_key(&(succ, alloc_idx)) {
                    let def = current_def.ok_or_else(|| {
                        uninitialized_read_error(&func.name, "a phi input with no reaching store")
                    })?;
                    append_branch_arg_for_target(&mut func.blocks[block].terminator, succ, def);
                }
            }
        }

        // Mark alloc dead.
        dead_insts.insert(info.alloc_inst);
    }

    if subst.is_empty() && dead_insts.is_empty() {
        return Ok(false);
    }

    resolve_transitive(&mut subst);
    apply_subst_and_remove(func, &subst, &dead_insts);
    Ok(true)
}

/// `reaches_uninitialized_read` mirrors the rename walk and must have ruled
/// out every alloc whose promotion needs a value with no reaching store; this
/// reports the case where it did not instead of inventing a value.
fn uninitialized_read_error(function: &str, what: &str) -> CoreError {
    CoreError::Project(format!(
        "mem2reg: in `{function}`, promotion reached {what} that \
         reaches_uninitialized_read did not rule out"
    ))
}

/// Whether promoting `ptr` would need a value on some path that has no
/// reaching store: a load with no reaching store, or a phi input from a
/// predecessor with no reaching store. Mirrors the rename walk in
/// [`promote_multi_store`] without mutating anything.
///
/// A phi input with no reaching store is reported even when the phi is never
/// loaded before a store, so the alloc is left unpromoted in that case too.
fn reaches_uninitialized_read(
    func: &Function,
    ptr: &ValueId,
    phi_blocks: &HashSet<BlockId>,
    dom_order: &[BlockId],
    idom: &HashMap<BlockId, BlockId>,
) -> bool {
    // A call of the function is an edge to the entry block that passes nothing.
    if phi_blocks.contains(&func.entry) {
        return true;
    }
    let mut defined_at_exit: HashMap<BlockId, bool> = HashMap::new();
    for &block in dom_order {
        let mut defined = match idom.get(&block) {
            Some(idom_block) if block != func.entry => {
                defined_at_exit.get(idom_block).copied().unwrap_or(false)
            }
            _ => false,
        };
        if phi_blocks.contains(&block) {
            defined = true;
        }
        for &inst_id in &func.blocks[block].insts {
            match &func.insts[inst_id].op {
                Op::Store { ptr: p, .. } if p == ptr => defined = true,
                Op::Load(p) if p == ptr && !defined => return true,
                _ => {}
            }
        }
        defined_at_exit.insert(block, defined);
        if !defined
            && super::util::branch_targets(&func.blocks[block].terminator)
                .iter()
                .any(|succ| phi_blocks.contains(succ))
        {
            return true;
        }
    }
    false
}

// -------------------------------------------------------------------------
// Shared helpers
// -------------------------------------------------------------------------

/// Resolve transitive aliases: v3 → v2 → v1 becomes v3 → v1.
fn resolve_transitive(subst: &mut HashMap<ValueId, ValueId>) {
    loop {
        let mut changed = false;
        let snapshot: Vec<_> = subst.iter().map(|(k, v)| (*k, *v)).collect();
        for (key, target) in snapshot {
            if let Some(&next) = subst.get(&target) {
                if next != subst[&key] {
                    subst.insert(key, next);
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
}

/// Apply a substitution map to all surviving instructions and remove dead ones.
fn apply_subst_and_remove(
    func: &mut Function,
    subst: &HashMap<ValueId, ValueId>,
    dead_insts: &HashSet<InstId>,
) {
    if !subst.is_empty() {
        let inst_ids: Vec<_> = func.insts.keys().collect();
        for inst_id in inst_ids {
            if dead_insts.contains(&inst_id) {
                continue;
            }
            substitute_values_in_op(&mut func.insts[inst_id].op, subst);
        }
        // Also substitute in block terminators.
        for block_id in func.blocks.keys().collect::<Vec<_>>() {
            super::util::substitute_values_in_terminator(
                &mut func.blocks[block_id].terminator,
                subst,
            );
        }
    }

    if !dead_insts.is_empty() {
        for block_id in func.blocks.keys().collect::<Vec<_>>() {
            func.blocks[block_id]
                .insts
                .retain(|id| !dead_insts.contains(id));
        }
    }
}

impl Transform for Mem2Reg {
    fn name(&self) -> &str {
        "mem2reg"
    }

    fn run_once(&self) -> bool {
        true
    }

    fn requires(&self) -> &[&str] {
        &["coroutine-lowering"]
    }

    fn invalidates(&self) -> &[&str] {
        &["constant-folding"]
    }

    fn apply(
        &self,
        mut module: Module,
        dirty: Option<&HashSet<FuncId>>,
    ) -> Result<TransformResult, CoreError> {
        let mut changed_funcs: HashSet<FuncId> = HashSet::new();
        for func_id in module.functions.keys().collect::<Vec<_>>() {
            if dirty.is_some_and(|d| !d.contains(&func_id)) {
                continue;
            }
            if promote_function(&mut module.functions[func_id])? {
                changed_funcs.insert(func_id);
            }
        }
        let changed = !changed_funcs.is_empty();
        Ok(TransformResult {
            module,
            changed,
            changed_funcs,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
    use crate::ir::inst::Terminator;
    use crate::ir::ty::FunctionSig;
    use crate::ir::TypeVarAllocator;
    use crate::ir::{FuncId, Visibility};

    fn apply_mem2reg(func: Function) -> Function {
        let mut mb = ModuleBuilder::new("test");
        mb.add_function(func).unwrap();
        let module = mb.build();
        let result = Mem2Reg.apply(module, None).unwrap();
        result.module.functions[FuncId::new(Module::NUM_CORE_BUILTINS)].clone()
    }

    #[test]
    fn single_store_alloc_promoted() {
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "identity",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let param = fb.param(0);
        let ptr = fb.alloc(Type::Int(64));
        fb.store(ptr, param);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        let entry = func.entry;
        assert_eq!(func.blocks[entry].insts.len(), 0);
        if let Terminator::Return(Some(v)) = &func.blocks[entry].terminator {
            assert_eq!(v.index(), 0, "return should reference param v0");
        } else {
            panic!("expected Return(Some(v0))");
        }
    }

    #[test]
    fn multi_store_same_block() {
        // Two stores in the same block — load should get the last stored value.
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "multi_same",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let param = fb.param(0);
        let ptr = fb.alloc(Type::Int(64));
        fb.store(ptr, param);
        let two = fb.const_int64(2);
        fb.store(ptr, two);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        let entry = func.entry;
        // Alloc, both Stores, Load removed. Const(2) remains.
        // Plus the initial Const(Null) inserted by multi-store at entry start.
        // But we should check the Return references the const 2.
        if let Terminator::Return(Some(v)) = &func.blocks[entry].terminator {
            // Should reference the const_int64(2) value, not the param.
            assert_eq!(*v, two, "return should reference const 2");
        } else {
            panic!("expected Return");
        }
    }

    #[test]
    fn multi_store_diamond_phi() {
        // Diamond CFG:
        //   entry: alloc, store(ptr, param), br_if → then, else
        //   then: store(ptr, const 10), br → merge
        //   else: store(ptr, const 20), br → merge
        //   merge: load(ptr), return
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "diamond",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);
        let _param = fb.param(1);

        let ptr = fb.alloc(Type::Int(64));
        fb.store(ptr, _param);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge_block = fb.create_block();

        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        fb.switch_to_block(then_block);
        let ten = fb.const_int64(10);
        fb.store(ptr, ten);
        fb.br(merge_block, &[]).unwrap();

        fb.switch_to_block(else_block);
        let twenty = fb.const_int64(20);
        fb.store(ptr, twenty);
        fb.br(merge_block, &[]).unwrap();

        fb.switch_to_block(merge_block);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());

        // The merge block should have a block param (phi).
        assert!(
            !func.blocks[merge_block].params.is_empty(),
            "merge block should have a phi param"
        );

        // The return should reference the phi value (a block param of merge).
        let phi_val = func.blocks[merge_block].params.last().unwrap().value;
        if let Terminator::Return(Some(v)) = &func.blocks[merge_block].terminator {
            assert_eq!(*v, phi_val, "return should reference phi value");
        } else {
            panic!("expected Return");
        }

        // The branches to merge should carry args.
        // then_block's terminator should pass const 10.
        if let Terminator::Br { args, .. } = &func.blocks[then_block].terminator {
            assert!(!args.is_empty(), "then→merge should carry branch args");
            assert_eq!(args.last().copied(), Some(ten));
        } else {
            panic!("expected Br from then block");
        }

        // else_block's terminator should pass const 20.
        if let Terminator::Br { args, .. } = &func.blocks[else_block].terminator {
            assert!(!args.is_empty(), "else→merge should carry branch args");
            assert_eq!(args.last().copied(), Some(twenty));
        } else {
            panic!("expected Br from else block");
        }
    }

    #[test]
    fn multi_store_loop_phi() {
        // Loop:
        //   entry: alloc, store(ptr, 0), br → header
        //   header: load(ptr), br_if(cond) → body, exit
        //   body: store(ptr, load+1), br → header
        //   exit: return loaded
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "loop_phi",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);

        let ptr = fb.alloc(Type::Float(64));
        let zero = fb.const_float(0.0);
        fb.store(ptr, zero);

        let header = fb.create_block();
        let body = fb.create_block();
        let exit = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        let loaded = fb.load(ptr, Type::Float(64));
        fb.br_if(cond, body, &[], exit, &[]).unwrap();

        fb.switch_to_block(body);
        let one = fb.const_float(1.0);
        let sum = fb.add(loaded, one).unwrap();
        fb.store(ptr, sum);
        fb.br(header, &[]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());

        // Header should have a phi param (loop carries value back).
        assert!(
            !func.blocks[header].params.is_empty(),
            "header should have a phi param for loop variable"
        );

        // No Load or Store instructions should remain in any block.
        for (_blk_id, block) in func.blocks.iter() {
            for &inst_id in &block.insts {
                assert!(
                    !matches!(func.insts[inst_id].op, Op::Load(_)),
                    "no Load should remain after promotion"
                );
                assert!(
                    !matches!(func.insts[inst_id].op, Op::Store { .. }),
                    "no Store should remain after promotion"
                );
            }
        }
    }

    /// Store value depends (directly or transitively) on the load result of the
    /// same alloc (`x = f(x)` pattern). Promoting would create a circular
    /// substitution `x = f(x)`, so single-store rejects it. The first load has
    /// no reaching store (an uninitialized read the IR cannot represent), so
    /// multi-store leaves the alloc unpromoted too.
    #[test]
    fn single_store_circular_dep_not_promoted() {
        // entry: alloc, load(ptr) → v_load, add(v_load, 1) → v_result,
        //        store(ptr, v_result), load(ptr) → v_ret, return
        // v_result directly depends on v_load (same alloc).
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let ptr = fb.alloc(Type::Float(64));
        let v_load = fb.load(ptr, Type::Float(64)); // load before store
        let one = fb.const_float(1.0);
        let v_result = fb.add(v_load, one).unwrap(); // computed from load result
        fb.store(ptr, v_result); // 1 store
        let v_ret = fb.load(ptr, Type::Float(64)); // load after store
        fb.ret(Some(v_ret));

        let func = apply_mem2reg(fb.build());

        let has_raw_load = func.blocks[func.entry]
            .insts
            .iter()
            .any(|&id| matches!(func.insts[id].op, Op::Load(_)));
        assert!(
            has_raw_load,
            "alloc with a load before any store must stay unpromoted"
        );
    }

    #[test]
    fn escaped_alloc_not_promoted() {
        // Alloc whose pointer is passed to a Call — should not be promoted.
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut mb_setup = ModuleBuilder::new("test");
        mb_setup
            .register_runtime(
                "consume",
                FunctionSig {
                    params: vec![Type::Int(64)],
                    return_ty: Type::Void,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut fb = FunctionBuilder::new(
            "escaped",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        fb.set_registry(mb_setup.runtime_registry().clone());
        let ptr = fb.alloc(Type::Int(64));
        let one = fb.const_int64(1);
        fb.store(ptr, one);
        let two = fb.const_int64(2);
        fb.store(ptr, two);
        // Pass the alloc ptr to a call — this escapes it.
        let _call_result = fb.try_call_named("consume", &[ptr], Type::Void).unwrap();
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        let entry = func.entry;
        // Should still have Load and Store since alloc escaped.
        let has_load = func.blocks[entry]
            .insts
            .iter()
            .any(|&id| matches!(func.insts[id].op, Op::Load(_)));
        assert!(has_load, "escaped alloc should keep Load");
    }

    #[test]
    fn no_store_alloc_skipped() {
        // Alloc with loads but no stores — should not crash.
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "no_store",
            sig,
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        let ptr = fb.alloc(Type::Int(64));
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        // Should not panic.
        let _func = apply_mem2reg(fb.build());
    }

    // ---- Identity & idempotency tests ----

    /// Idempotent: second run reports no change after arena compaction.
    ///
    /// Mem2Reg leaves dead instructions in the arena (the pipeline's compact_insts
    /// handles cleanup). We compact between runs to test semantic idempotency.
    #[test]
    fn idempotent_after_transform() {
        // Test with alloc/store/load — the full promotion path.
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let p = fb.param(0);
        let ptr = fb.alloc(Type::Int(64));
        fb.store(ptr, p);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(fb.build()).unwrap();
        let module = mb.build();
        let r1 = Mem2Reg.apply(module, None).unwrap();
        assert!(r1.changed);
        // Compact to remove dead instructions left by promotion.
        let mut module = r1.module;
        for func in module.functions.values_mut() {
            func.compact_insts();
        }
        let r2 = Mem2Reg.apply(module, None).unwrap();
        assert!(!r2.changed, "mem2reg should be idempotent after compaction");
    }

    #[test]
    fn unchanged_returns_false() {
        let sig = FunctionSig {
            params: vec![Type::Float(64), Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("add", sig, Visibility::Private, &TypeVarAllocator::new());
        let a = fb.param(0);
        let b = fb.param(1);
        let sum = fb.add(a, b).unwrap();
        fb.ret(Some(sum));

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(fb.build()).unwrap();
        let module = mb.build();
        let result = Mem2Reg.apply(module, None).unwrap();
        assert!(!result.changed, "no alloc/copy to eliminate → unchanged");
    }

    // ---- Edge case tests ----

    /// Alloc with only a load (no store) — load remains (undef).
    #[test]
    fn alloc_no_store_load_remains() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let ptr = fb.alloc(Type::Int(64));
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        // Single-store promotion requires exactly 1 store — 0 stores means
        // neither sub-pass handles it. Load should remain or get a null init.
        let entry = func.entry;
        assert!(
            matches!(func.blocks[entry].terminator, Terminator::Return(Some(_))),
            "function should still return a value"
        );
    }

    /// Multiple stores in the same block — last store wins.
    #[test]
    fn alloc_multiple_stores_same_block_last_wins() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let ptr = fb.alloc(Type::Int(64));
        let a = fb.const_int64(10);
        fb.store(ptr, a);
        let b = fb.const_int64(20);
        fb.store(ptr, b);
        let c = fb.const_int64(30);
        fb.store(ptr, c);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        let entry = func.entry;
        if let Terminator::Return(Some(v)) = &func.blocks[entry].terminator {
            assert_eq!(*v, c, "should return last stored value");
        } else {
            panic!("expected Return");
        }
    }

    // ---- Adversarial tests ----

    /// Alloc passed to call (escapes) — should not be promoted.
    #[test]
    fn alloc_escapes_via_call() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut mb_setup = ModuleBuilder::new("test");
        mb_setup
            .register_runtime(
                "escape",
                FunctionSig {
                    params: vec![Type::Int(64)],
                    return_ty: Type::Void,
                    ..Default::default()
                },
            )
            .unwrap();
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        fb.set_registry(mb_setup.runtime_registry().clone());
        let ptr = fb.alloc(Type::Int(64));
        let one = fb.const_int64(1);
        fb.store(ptr, one);
        let _call = fb.try_call_named("escape", &[ptr], Type::Void).unwrap();
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        let entry = func.entry;
        let has_load = func.blocks[entry]
            .insts
            .iter()
            .any(|&id| matches!(func.insts[id].op, Op::Load(_)));
        assert!(has_load, "escaped alloc should keep Load");
    }

    /// Diamond with stores in both arms → phi at merge.
    #[test]
    fn diamond_store_merge() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let cond = fb.param(0);
        let ptr = fb.alloc(Type::Int(64));
        let init = fb.const_int64(0);
        fb.store(ptr, init);

        let then_b = fb.create_block();
        let else_b = fb.create_block();
        let merge = fb.create_block();

        fb.br_if(cond, then_b, &[], else_b, &[]).unwrap();

        fb.switch_to_block(then_b);
        let ten = fb.const_int64(10);
        fb.store(ptr, ten);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(else_b);
        let twenty = fb.const_int64(20);
        fb.store(ptr, twenty);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        // Merge should have a phi param.
        assert!(
            !func.blocks[merge].params.is_empty(),
            "merge block should have phi from diamond stores"
        );
        // No Load should remain.
        for (_, block) in func.blocks.iter() {
            for &inst_id in &block.insts {
                assert!(
                    !matches!(func.insts[inst_id].op, Op::Load(_)),
                    "no Load should remain"
                );
            }
        }
    }

    /// Single store inside a loop body, load after the loop: the load is
    /// reachable without a reaching store (header entered from entry, loop
    /// never taken). The IR has no value for an uninitialized slot, so the
    /// alloc must stay as Alloc/Store/Load, with no phi invented for it.
    #[test]
    fn single_store_in_loop_not_promoted() {
        // CFG:
        //   entry: alloc, br → header
        //   header: br_if(cond) → body, exit
        //   body: store(ptr, 42), br → header   ← only store
        //   exit: load(ptr), return              ← load not dominated by body
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let cond = fb.param(0);
        let ptr = fb.alloc(Type::Int(64));

        let header = fb.create_block();
        let body = fb.create_block();
        let exit = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        fb.br_if(cond, body, &[], exit, &[]).unwrap();

        fb.switch_to_block(body);
        let val = fb.const_int64(42);
        fb.store(ptr, val);
        fb.br(header, &[]).unwrap();

        fb.switch_to_block(exit);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());

        let ops: Vec<&Op> = func
            .blocks
            .values()
            .flat_map(|b| b.insts.iter().map(|&id| &func.insts[id].op))
            .collect();
        assert!(ops.iter().any(|op| matches!(op, Op::Alloc(_))));
        assert!(ops.iter().any(|op| matches!(op, Op::Store { .. })));
        assert!(ops.iter().any(|op| matches!(op, Op::Load(_))));
        assert!(
            func.blocks[header].params.is_empty(),
            "no phi may be invented for an alloc with an uninitialized path"
        );
    }

    /// Store in loop — phi placement for back-edge.
    #[test]
    fn alloc_store_in_loop_phi() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let cond = fb.param(0);
        let ptr = fb.alloc(Type::Int(64));
        let init = fb.const_int64(0);
        fb.store(ptr, init);

        let header = fb.create_block();
        let body = fb.create_block();
        let exit = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        fb.br_if(cond, body, &[], exit, &[]).unwrap();

        fb.switch_to_block(body);
        let one = fb.const_int64(1);
        fb.store(ptr, one);
        fb.br(header, &[]).unwrap();

        fb.switch_to_block(exit);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        // Header should have a phi param from the back-edge.
        assert!(
            !func.blocks[header].params.is_empty(),
            "header should have phi params from loop back-edge"
        );
    }

    /// A block that nothing leads to loads, stores and goes to a join.
    #[test]
    fn unreachable_block_uses_the_alloc() {
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        let (cond, init) = (fb.param(0), fb.param(1));
        let ptr = fb.alloc(Type::Int(64));
        fb.store(ptr, init);
        let [then, unreachable, join] = std::array::from_fn(|_| fb.create_block());
        fb.br_if(cond, then, &[], join, &[]).unwrap();
        fb.switch_to_block(then);
        let one = fb.const_int64(1);
        fb.store(ptr, one);
        fb.br(join, &[]).unwrap();
        fb.switch_to_block(unreachable);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.store(ptr, loaded);
        fb.br(join, &[]).unwrap();
        fb.switch_to_block(join);
        let loaded = fb.load(ptr, Type::Int(64));
        fb.ret(Some(loaded));

        let func = apply_mem2reg(fb.build());
        assert!(func.blocks[unreachable].insts.is_empty());
        assert!(matches!(
            func.blocks[unreachable].terminator,
            Terminator::Return(None)
        ));
        assert_eq!(func.blocks[join].params.len(), 1);
    }
}
