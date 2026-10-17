use std::collections::{HashMap, HashSet, VecDeque};

use crate::error::CoreError;
use crate::ir::func::FuncId;
use crate::ir::inst::Terminator;
use crate::ir::{BlockId, Constant, Function, InstId, Module, Op, ValueId};
use crate::pipeline::{Transform, TransformResult};

use super::util::{branch_targets, terminator_operands, value_operands};

/// Dead code elimination transform — removes unused instructions and unreachable blocks.
///
/// Five phases per function:
/// 1. Simplify constant branches (`BrIf`/`Switch` with known conditions → `Br`)
/// 2. Mark reachable blocks via CFG walk from entry
/// 3. Mark live instructions backward from side-effectful roots
/// 4. Remove dead instructions and clear unreachable blocks
/// 5. Remove dead block parameters from reachable blocks
pub struct DeadCodeElimination;

/// Build a map from ValueId → Constant for all `Op::Const` instructions.
fn build_const_map(func: &Function) -> HashMap<ValueId, Constant> {
    let mut map = HashMap::new();
    for (_, inst) in func.insts.iter() {
        if let (Op::Const(c), Some(result)) = (&inst.op, inst.result) {
            map.insert(result, c.clone());
        }
    }
    map
}

/// Returns true if the given constant is truthy for branch purposes.
fn is_truthy(c: &Constant) -> bool {
    match c {
        Constant::Bool(b) => *b,
        Constant::Int(n) => *n != 0,
        Constant::Int64(n) => *n != 0,
        Constant::UInt(n) => *n != 0,
        Constant::Float(f) => *f != 0.0,
        Constant::String(s) => !s.is_empty(),
        Constant::Null => false,
    }
}

/// Phase 1: Simplify branches with constant conditions to unconditional branches.
fn simplify_constant_branches(func: &mut Function) {
    let consts = build_const_map(func);

    for block_id in func.blocks.keys().collect::<Vec<_>>() {
        let new_term = match &func.blocks[block_id].terminator {
            Terminator::BrIf {
                cond,
                then_target,
                then_args,
                else_target,
                else_args,
            } => {
                if let Some(c) = consts.get(cond) {
                    if is_truthy(c) {
                        Some(Terminator::Br {
                            target: *then_target,
                            args: then_args.clone(),
                        })
                    } else {
                        Some(Terminator::Br {
                            target: *else_target,
                            args: else_args.clone(),
                        })
                    }
                } else {
                    None
                }
            }
            Terminator::Switch {
                value,
                cases,
                default,
            } => {
                if let Some(c) = consts.get(value) {
                    let matched = cases.iter().find(|(case_val, _, _)| case_val == c);
                    if let Some((_, target, args)) = matched {
                        Some(Terminator::Br {
                            target: *target,
                            args: args.clone(),
                        })
                    } else {
                        Some(Terminator::Br {
                            target: default.0,
                            args: default.1.clone(),
                        })
                    }
                } else {
                    None
                }
            }
            _ => None,
        };

        if let Some(term) = new_term {
            func.blocks[block_id].terminator = term;
        }
    }
}

/// Phase 2: Find all blocks reachable from the entry block via CFG walk.
fn find_reachable_blocks(func: &Function) -> HashSet<BlockId> {
    let mut reachable = HashSet::new();
    let mut worklist = VecDeque::new();
    worklist.push_back(func.entry);
    reachable.insert(func.entry);

    while let Some(block_id) = worklist.pop_front() {
        for target in branch_targets(&func.blocks[block_id].terminator) {
            if reachable.insert(target) {
                worklist.push_back(target);
            }
        }
    }

    reachable
}

/// Returns true if the instruction has side effects and must be kept.
///
/// `pure_fids` is the set of `FuncId`s for core builtin functions (from
/// `Module::core_builtin_fids`). Such calls have no side effects and can be
/// eliminated if their result is unused.
fn has_side_effects(op: &Op, pure_fids: &HashSet<FuncId>) -> bool {
    match op {
        // Pure builtin arithmetic/logic ops — no side effects.
        Op::Call { func: fid, .. } if pure_fids.contains(fid) => false,
        Op::Yield(_)
            // Mutation
            | Op::Store { .. }
            | Op::SetField { .. }
            | Op::SetIndex { .. }
            // Calls (may have arbitrary side effects)
            | Op::Call { .. }
            | Op::CallIndirect { .. }
            | Op::SystemCall { .. }
            | Op::MethodCall { .. }
            // Coroutine operations
            | Op::CoroutineCreate { .. }
            | Op::CoroutineResume(_) => true,
        _ => false,
    }
}

/// Phase 3 & 4: Mark live instructions and rewrite the function.
/// Returns true if any changes were made.
fn eliminate_dead_code(func: &mut Function, pure_fids: &HashSet<FuncId>) -> bool {
    // Phase 1: Simplify constant branches.
    simplify_constant_branches(func);

    // Phase 2: Find reachable blocks.
    let reachable = find_reachable_blocks(func);

    // Build producer map: ValueId → InstId (which instruction produces each value).
    let mut producer: HashMap<ValueId, InstId> = HashMap::new();
    for block_id in func.blocks.keys() {
        if !reachable.contains(&block_id) {
            continue;
        }
        for &inst_id in &func.blocks[block_id].insts {
            if let Some(result) = func.insts[inst_id].result {
                producer.insert(result, inst_id);
            }
        }
    }

    // Phase 3: Mark live instructions via backward worklist.
    let mut live = HashSet::new();
    let mut worklist: VecDeque<InstId> = VecDeque::new();

    // Seed with side-effectful instructions in reachable blocks.
    for &block_id in &reachable.iter().copied().collect::<Vec<_>>() {
        for &inst_id in &func.blocks[block_id].insts {
            if has_side_effects(&func.insts[inst_id].op, pure_fids) && live.insert(inst_id) {
                worklist.push_back(inst_id);
            }
        }
        // Mark terminator operands as live (terminators are always live).
        for operand in terminator_operands(&func.blocks[block_id].terminator) {
            if let Some(&prod_id) = producer.get(&operand) {
                if live.insert(prod_id) {
                    worklist.push_back(prod_id);
                }
            }
        }
    }

    // Propagate liveness to operand producers.
    while let Some(inst_id) = worklist.pop_front() {
        for operand in value_operands(&func.insts[inst_id].op) {
            if let Some(&prod_id) = producer.get(&operand) {
                if live.insert(prod_id) {
                    worklist.push_back(prod_id);
                }
            }
        }
    }

    // Phase 4: Rewrite — filter instructions in reachable blocks, clear unreachable blocks.
    let mut changed = false;
    for block_id in func.blocks.keys().collect::<Vec<_>>() {
        if reachable.contains(&block_id) {
            let before = func.blocks[block_id].insts.len();
            func.blocks[block_id]
                .insts
                .retain(|inst_id| live.contains(inst_id));
            if func.blocks[block_id].insts.len() != before {
                changed = true;
            }
        } else {
            if !func.blocks[block_id].insts.is_empty() || !func.blocks[block_id].params.is_empty() {
                changed = true;
            }
            func.blocks[block_id].insts.clear();
            func.blocks[block_id].params.clear();
        }
    }

    // Phase 5: Remove unused block parameters from reachable blocks.
    //
    // A block parameter is dead if its value is never used by any non-branch-arg
    // operand (conditions, computations, stores, calls, returns, etc.). Values
    // that only appear as branch arguments forwarding to other block params form
    // dead chains — iterate until no more dead params are found.
    changed |= eliminate_dead_block_params(func, &reachable);

    changed
}

/// Iteratively remove dead block parameters until convergence.
fn eliminate_dead_block_params(func: &mut Function, reachable: &HashSet<BlockId>) -> bool {
    let mut any_changed = false;

    loop {
        // Collect values used by non-branch-arg operands in live instructions
        // plus non-branch-arg operands from terminators (e.g. BrIf cond, Switch value).
        let mut used_values: HashSet<ValueId> = reachable
            .iter()
            .flat_map(|&bid| func.blocks[bid].insts.iter())
            .flat_map(|&iid| value_operands(&func.insts[iid].op))
            .collect();
        // Add non-branch-arg terminator operands (conditions, discriminants, return values).
        for &bid in reachable {
            for v in non_branch_arg_terminator_operands(&func.blocks[bid].terminator) {
                used_values.insert(v);
            }
        }

        // Propagate liveness backward through branch-arg chains: if a block
        // param is live, all values passed to it via branch args are also live.
        // This ensures chains like `v355 → br block82(v355)` where block82's
        // param feeds a Return are correctly kept alive.
        let mut worklist: VecDeque<ValueId> = VecDeque::new();

        // Seed: all block params that are directly used.
        for &block_id in reachable {
            if block_id == func.entry {
                continue;
            }
            for param in &func.blocks[block_id].params {
                if used_values.contains(&param.value) {
                    worklist.push_back(param.value);
                }
            }
        }

        // Build a map: block param ValueId → (BlockId, param index) for lookup.
        let mut param_to_block: HashMap<ValueId, (BlockId, usize)> = HashMap::new();
        for &block_id in reachable {
            for (i, param) in func.blocks[block_id].params.iter().enumerate() {
                param_to_block.insert(param.value, (block_id, i));
            }
        }

        // Precompute: target → [block_ids that branch to it]
        let mut edges_to: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        for &block_id in reachable {
            for (tgt, _) in branch_target_args(&func.blocks[block_id].terminator) {
                edges_to.entry(tgt).or_default().push(block_id);
            }
        }

        // Propagate: for each live block param, find all branch args that feed
        // it and mark those values as live too.
        while let Some(live_val) = worklist.pop_front() {
            if let Some(&(target_block, param_idx)) = param_to_block.get(&live_val) {
                if let Some(edge_blocks) = edges_to.get(&target_block) {
                    for &src_block in edge_blocks {
                        for (tgt, args) in branch_target_args(&func.blocks[src_block].terminator) {
                            if tgt == target_block {
                                if let Some(&arg_val) = args.get(param_idx) {
                                    if used_values.insert(arg_val) {
                                        worklist.push_back(arg_val);
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        // Find blocks with dead parameters and record which indices to keep.
        let mut dead_param_indices: HashMap<BlockId, Vec<bool>> = HashMap::new();
        for &block_id in reachable {
            if block_id == func.entry {
                continue; // Entry params are function signature — always keep.
            }
            let params = &func.blocks[block_id].params;
            if params.is_empty() {
                continue;
            }
            let keep: Vec<bool> = params
                .iter()
                .map(|p| used_values.contains(&p.value))
                .collect();
            if keep.iter().any(|&k| !k) {
                dead_param_indices.insert(block_id, keep);
            }
        }

        if dead_param_indices.is_empty() {
            break;
        }

        any_changed = true;

        // Remove dead params from blocks.
        for (&block_id, keep) in &dead_param_indices {
            let mut i = 0;
            func.blocks[block_id].params.retain(|_| {
                let k = keep[i];
                i += 1;
                k
            });
        }

        // Update branch arguments in all terminators.
        for &block_id in reachable {
            strip_dead_branch_args(&mut func.blocks[block_id].terminator, &dead_param_indices);
        }
    }

    any_changed
}

/// Extract (target, args) pairs from a block terminator for liveness propagation.
fn branch_target_args(term: &Terminator) -> Vec<(BlockId, &[ValueId])> {
    match term {
        Terminator::Br { target, args } => vec![(*target, args.as_slice())],
        Terminator::BrIf {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => vec![(*then_target, then_args), (*else_target, else_args)],
        Terminator::Switch { cases, default, .. } => {
            let mut result: Vec<(BlockId, &[ValueId])> = cases
                .iter()
                .map(|(_, target, args)| (*target, args.as_slice()))
                .collect();
            result.push((default.0, &default.1));
            result
        }
        Terminator::Return(_) => vec![],
    }
}

/// Extract operands from a terminator excluding branch arguments (which only
/// forward values to block params). Returns conditions, discriminants, and
/// return values.
fn non_branch_arg_terminator_operands(term: &Terminator) -> Vec<ValueId> {
    match term {
        Terminator::Br { .. } => vec![],
        Terminator::BrIf { cond, .. } => vec![*cond],
        Terminator::Switch { value, .. } => vec![*value],
        Terminator::Return(v) => v.iter().copied().collect(),
    }
}

/// Remove branch arguments at indices where the target block's parameter was
/// eliminated.
fn strip_dead_branch_args(term: &mut Terminator, dead: &HashMap<BlockId, Vec<bool>>) {
    fn filter_args(target: BlockId, args: &mut Vec<ValueId>, dead: &HashMap<BlockId, Vec<bool>>) {
        if let Some(keep) = dead.get(&target) {
            let mut i = 0;
            args.retain(|_| {
                let k = keep.get(i).copied().unwrap_or(true);
                i += 1;
                k
            });
        }
    }

    match term {
        Terminator::Br { target, args } => {
            filter_args(*target, args, dead);
        }
        Terminator::BrIf {
            then_target,
            then_args,
            else_target,
            else_args,
            ..
        } => {
            filter_args(*then_target, then_args, dead);
            filter_args(*else_target, else_args, dead);
        }
        Terminator::Switch { cases, default, .. } => {
            for (_, target, args) in cases.iter_mut() {
                filter_args(*target, args, dead);
            }
            filter_args(default.0, &mut default.1, dead);
        }
        Terminator::Return(_) => {}
    }
}

impl Transform for DeadCodeElimination {
    fn name(&self) -> &str {
        "dead-code-elimination"
    }

    fn run_once(&self) -> bool {
        true
    }

    fn requires(&self) -> &[&str] {
        &["redundant-cast-elimination"]
    }

    fn apply(
        &self,
        mut module: Module,
        dirty: Option<&HashSet<FuncId>>,
    ) -> Result<TransformResult, CoreError> {
        // Build set of pure builtin FuncIds from core_builtin_fids.
        // These have no side effects and can be dead-code-eliminated when unused.
        let pure_fids: HashSet<FuncId> = module.core_builtin_fids.clone();

        let mut changed_funcs: HashSet<FuncId> = HashSet::new();
        for func_id in module.functions.keys().collect::<Vec<_>>() {
            if dirty.is_some_and(|d| !d.contains(&func_id)) {
                continue;
            }
            if eliminate_dead_code(&mut module.functions[func_id], &pure_fids) {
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
    use crate::ir::{Type, Visibility};

    fn apply_dce(func: Function) -> (Function, crate::ir::Module) {
        let mut mb = ModuleBuilder::new("test");
        let fid = mb.add_function(func).unwrap();
        let module = mb.build();
        let result = DeadCodeElimination.apply(module, None).unwrap();
        let func = result.module.functions[fid].clone();
        (func, result.module)
    }

    /// Create a FunctionBuilder with the core registry pre-installed.
    fn fb_with_registry(name: &str, sig: FunctionSig) -> FunctionBuilder {
        let mb = ModuleBuilder::new("test");
        let registry = mb.runtime_registry().clone();
        let mut fb = FunctionBuilder::new(name, sig, Visibility::Private, &TypeVarAllocator::new());
        fb.set_registry(registry);
        fb
    }

    /// Count non-empty instructions in a block.
    fn block_inst_count(func: &Function, block: BlockId) -> usize {
        func.blocks[block].insts.len()
    }

    /// Dead arithmetic is removed: unused add result gets eliminated.
    #[test]
    fn dead_arithmetic_removed() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_float(1.0);
        let b = fb.const_float(2.0);
        let _sum = fb.add(a, b).unwrap(); // unused
        fb.ret(None);

        let (func, _module) = apply_dce(fb.build());
        // Consts and add are dead; return is in terminator.
        let entry = func.entry;
        assert_eq!(block_inst_count(&func, entry), 0);
        assert!(matches!(
            func.blocks[entry].terminator,
            Terminator::Return(None)
        ));
    }

    /// Used arithmetic is kept: result feeds a return.
    #[test]
    fn used_arithmetic_kept() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_float(1.0);
        let b = fb.const_float(2.0);
        let sum = fb.add(a, b).unwrap();
        fb.ret(Some(sum));

        let (func, _module) = apply_dce(fb.build());
        // const 1, const 2, add — all live. Return is in terminator.
        let entry = func.entry;
        assert_eq!(block_inst_count(&func, entry), 3);
    }

    /// Side effects are kept: Call to a non-builtin function with unused result is preserved.
    #[test]
    fn side_effects_kept() {
        // Pre-register a non-builtin function (not a core builtin) so we have a FuncId.
        let mut mb = ModuleBuilder::new("test");
        let side_effect_fid = mb
            .register_runtime(
                "side_effect",
                FunctionSig {
                    params: vec![],
                    return_ty: Type::Void,
                    ..Default::default()
                },
            )
            .unwrap();

        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test", sig, Visibility::Private, &TypeVarAllocator::new());
        // Call a non-builtin — it has side effects and must be kept.
        let _call_result = fb.call(side_effect_fid, &[], Type::Void);
        fb.ret(None);

        let fid = mb.add_function(fb.build()).unwrap();
        let module = mb.build();
        let result = DeadCodeElimination.apply(module, None).unwrap();
        let func = result.module.functions[fid].clone();
        // Call kept. Return is in terminator.
        let entry = func.entry;
        assert_eq!(block_inst_count(&func, entry), 1);
    }

    /// Chained dead code: `a = const 1; b = add(a, a)` where `b` unused — both removed.
    #[test]
    fn chained_dead_code() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_float(1.0);
        let _b = fb.add(a, a).unwrap(); // unused chain
        fb.ret(None);

        let (func, _module) = apply_dce(fb.build());
        let entry = func.entry;
        assert_eq!(block_inst_count(&func, entry), 0);
    }

    /// Constant branch simplified: `BrIf(const true, A, B)` → `Br(A)`, B's dead code removed.
    #[test]
    fn constant_branch_simplified() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);

        let then_block = fb.create_block();
        let else_block = fb.create_block();

        let cond = fb.const_bool(true);
        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        // then_block returns 1
        fb.switch_to_block(then_block);
        let one = fb.const_int64(1);
        fb.ret(Some(one));

        // else_block returns 2 — should be unreachable
        fb.switch_to_block(else_block);
        let two = fb.const_int64(2);
        fb.ret(Some(two));

        let (func, _module) = apply_dce(fb.build());

        // Entry's terminator should be Br (simplified from BrIf).
        let entry = func.entry;
        assert!(matches!(
            func.blocks[entry].terminator,
            Terminator::Br { target, .. } if target == then_block
        ));

        // then_block should be reachable with its instructions.
        assert!(block_inst_count(&func, then_block) >= 1);

        // else_block should be cleared (unreachable).
        assert_eq!(block_inst_count(&func, else_block), 0);
        assert!(func.blocks[else_block].params.is_empty());
    }

    // ---- Identity & idempotency tests ----

    /// All instructions are live (feed return) → changed == false.
    #[test]
    fn identity_no_change() {
        let sig = FunctionSig {
            params: vec![Type::Float(64), Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.param(0);
        let b = fb.param(1);
        let sum = fb.add(a, b).unwrap();
        fb.ret(Some(sum));

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(fb.build()).unwrap();
        let module = mb.build();
        let result = DeadCodeElimination.apply(module, None).unwrap();
        assert!(!result.changed);
    }

    /// DCE is idempotent.
    #[test]
    fn idempotent_after_transform() {
        use crate::transforms::util::test_helpers::assert_idempotent;
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let _a = fb.const_int64(1);
        let _b = fb.const_int64(2);
        fb.ret(None);
        assert_idempotent(&DeadCodeElimination, fb.build());
    }

    /// Unreachable block is cleared: block with no predecessors has its instructions removed.
    #[test]
    fn unreachable_block_cleared() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);

        let dead_block = fb.create_block();

        // Entry returns immediately — dead_block is never targeted.
        fb.ret(None);

        // Put some instructions in the dead block.
        fb.switch_to_block(dead_block);
        let a = fb.const_int64(42);
        fb.ret(Some(a));

        let (func, _module) = apply_dce(fb.build());
        assert_eq!(block_inst_count(&func, dead_block), 0);
        assert!(func.blocks[dead_block].params.is_empty());
    }

    // ---- Edge case tests ----

    /// Void function: only `ret None` survives.
    #[test]
    fn void_function_minimal() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let _dead = fb.const_int64(99); // unused
        fb.ret(None);

        let (func, _module) = apply_dce(fb.build());
        let entry = func.entry;
        assert_eq!(block_inst_count(&func, entry), 0);
        assert!(matches!(
            func.blocks[entry].terminator,
            Terminator::Return(None)
        ));
    }

    /// Store with unused ptr is not eliminated (side effect).
    #[test]
    fn store_kept_as_side_effect() {
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let p = fb.param(0);
        let ptr = fb.alloc(Type::Int(64));
        fb.store(ptr, p);
        fb.ret(None);

        let (func, _module) = apply_dce(fb.build());
        let entry = func.entry;
        let has_store = func.blocks[entry]
            .insts
            .iter()
            .any(|&id| matches!(func.insts[id].op, Op::Store { .. }));
        assert!(has_store, "Store should be preserved as a side effect");
    }

    // ---- Adversarial tests ----

    /// 10 dead values each depending on the previous.
    #[test]
    fn dead_chain_depth() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let mut v = fb.const_float(1.0);
        for _ in 0..9 {
            let next = fb.add(v, v).unwrap();
            v = next;
        }
        // None of the chain feeds the return.
        fb.ret(None);

        let (func, _module) = apply_dce(fb.build());
        let entry = func.entry;
        assert_eq!(
            block_inst_count(&func, entry),
            0,
            "all dead chain should be removed"
        );
    }

    /// Value used by both live and dead instruction — value kept.
    #[test]
    fn shared_value_live_and_dead_uses() {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let p = fb.param(0);
        let c = fb.const_float(2.0);
        let live_use = fb.add(p, c).unwrap(); // feeds return
        let _dead_use = fb.mul(p, c).unwrap(); // unused
        fb.ret(Some(live_use));

        let (func, module) = apply_dce(fb.build());
        let entry = func.entry;
        // const 2, add, return should survive. mul should be removed.
        let has_mul = func.blocks[entry]
            .insts
            .iter()
            .any(|&id| matches!(&func.insts[id].op, Op::Call { func: fid, .. } if module.func_name(*fid).starts_with("mul_")));
        assert!(!has_mul, "dead mul should be eliminated");
        let has_add = func.blocks[entry]
            .insts
            .iter()
            .any(|&id| matches!(&func.insts[id].op, Op::Call { func: fid, .. } if module.func_name(*fid).starts_with("add_")));
        assert!(has_add, "live add should be preserved");
    }

    /// Regression: value forwarded through sequential merge blocks via block params
    /// must be kept alive. Without backward liveness propagation through branch-arg
    /// chains, intermediate params would be incorrectly eliminated. (fix: f0ac828)
    #[test]
    fn branch_arg_chain_liveness() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let cond = fb.param(0);
        let val = fb.const_int64(42);

        // Build 4 sequential merge blocks, forwarding `val` through each.
        // entry → if/else → merge1(val) → if/else → merge2(val) → ... → ret
        let mut current_val = val;
        for _ in 0..4 {
            let then_b = fb.create_block();
            let else_b = fb.create_block();
            let (merge, merge_params) = fb.create_block_with_params(&[Type::Int(64)]);
            fb.br_if(cond, then_b, &[], else_b, &[]).unwrap();

            fb.switch_to_block(then_b);
            fb.br(merge, &[current_val]).unwrap();

            fb.switch_to_block(else_b);
            fb.br(merge, &[current_val]).unwrap();

            fb.switch_to_block(merge);
            current_val = merge_params[0];
        }

        fb.ret(Some(current_val));

        let (func, _module) = apply_dce(fb.build());
        // The final merge param should still exist and feed the Return.
        let has_return_val = func
            .blocks
            .values()
            .any(|block| matches!(block.terminator, Terminator::Return(Some(_))));
        assert!(has_return_val, "return value must survive branch-arg chain");
        // All merge blocks should still have their params (not stripped as dead).
        let non_entry_blocks_with_params = func
            .blocks
            .iter()
            .filter(|(id, _)| *id != func.entry)
            .filter(|(_, b)| !b.params.is_empty())
            .count();
        assert_eq!(
            non_entry_blocks_with_params, 4,
            "all 4 merge blocks should keep their params"
        );
    }

    /// SystemCall result unused — call preserved due to side effects.
    #[test]
    fn system_call_kept() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let _result = fb.system_call("Engine", "init", &[], Type::Void);
        fb.ret(None);

        let (func, _module) = apply_dce(fb.build());
        let entry = func.entry;
        let has_syscall = func.blocks[entry]
            .insts
            .iter()
            .any(|&id| matches!(func.insts[id].op, Op::SystemCall { .. }));
        assert!(has_syscall, "SystemCall should be kept as side effect");
    }
}
