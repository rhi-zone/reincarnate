//! The variable each value is emitted as.
//!
//! Values that come from one source variable share its name, so that
//! `x = x + 1` is printed as that and not as a new constant each time. Two
//! values may only share a variable when neither is needed after the other is
//! written.

use std::collections::{HashMap, HashSet};

use super::resolve::ResolveCtx;
use crate::entity::EntityRef;
use crate::error::CoreError;
use crate::ir::block::BlockId;
use crate::ir::func::{Function, MethodKind};
use crate::ir::inst::{Op, Terminator};
use crate::ir::ty::Type;
use crate::ir::value::ValueId;
use crate::transforms::util::{branch_targets, terminator_operands, value_operands};

pub(super) struct Names {
    /// Names for values (func.value_names + out-of-SSA coalescing). A value
    /// without one is called `v{index}`.
    pub value_names: HashMap<ValueId, String>,
    /// Variables that are declared at the top of the function and assigned
    /// where their values are computed: those that several values share, and
    /// those used outside the scope that computes them.
    pub shared_names: HashSet<String>,
    /// The type of each shared name. Values that share a name have one type.
    pub shared_types: HashMap<String, Type>,
}

pub(super) fn name_of(names: &HashMap<ValueId, String>, v: ValueId) -> String {
    names
        .get(&v)
        .cloned()
        .unwrap_or_else(|| format!("v{}", v.index()))
}

impl Names {
    pub fn new(func: &Function, resolve: &ResolveCtx) -> Result<Self, CoreError> {
        let mut value_names: HashMap<ValueId, String> = func
            .value_names
            .iter()
            .map(|(k, v)| (*k, v.clone()))
            .collect();

        // Out-of-SSA name coalescing: bidirectional propagation across branch edges.
        // Forward: named block param -> unnamed branch arg.
        // Reverse: when all named branch args agree -> unnamed block param.
        // Fixpoint: naming values in one direction may enable naming in the other.
        loop {
            let mut changed = false;

            // Forward: propagate block-param names to branch args.
            for (_, block) in func.blocks.iter() {
                let mut propagate_fwd = |target: BlockId, args: &[ValueId]| {
                    let target_block = &func.blocks[target];
                    for (param, &src) in target_block.params.iter().zip(args.iter()) {
                        if param.value == src || value_names.contains_key(&src) {
                            continue;
                        }
                        if let Some(name) = value_names.get(&param.value) {
                            let name = name.clone();
                            value_names.insert(src, name);
                            changed = true;
                        }
                    }
                };
                match &block.terminator {
                    Terminator::Br { target, args } => propagate_fwd(*target, args),
                    Terminator::BrIf {
                        then_target,
                        then_args,
                        else_target,
                        else_args,
                        ..
                    } => {
                        propagate_fwd(*then_target, then_args);
                        propagate_fwd(*else_target, else_args);
                    }
                    Terminator::Switch { cases, default, .. } => {
                        for (_, target, args) in cases {
                            propagate_fwd(*target, args);
                        }
                        propagate_fwd(default.0, &default.1);
                    }
                    Terminator::Return(_) => {}
                }
            }

            // Reverse: propagate branch-arg names -> unnamed block params.
            // Only assign when all named args feeding a param agree on the same name.
            let mut candidates: HashMap<ValueId, Option<String>> = HashMap::new();
            for (_, block) in func.blocks.iter() {
                let mut collect = |target: BlockId, args: &[ValueId]| {
                    let target_block = &func.blocks[target];
                    for (param, &src) in target_block.params.iter().zip(args.iter()) {
                        if value_names.contains_key(&param.value) {
                            continue;
                        }
                        if let Some(src_name) = value_names.get(&src) {
                            candidates
                                .entry(param.value)
                                .and_modify(|existing| {
                                    if let Some(prev) = existing {
                                        if prev != src_name {
                                            *existing = None; // conflict
                                        }
                                    }
                                })
                                .or_insert_with(|| Some(src_name.clone()));
                        }
                    }
                };
                match &block.terminator {
                    Terminator::Br { target, args } => collect(*target, args),
                    Terminator::BrIf {
                        then_target,
                        then_args,
                        else_target,
                        else_args,
                        ..
                    } => {
                        collect(*then_target, then_args);
                        collect(*else_target, else_args);
                    }
                    Terminator::Switch { cases, default, .. } => {
                        for (_, target, args) in cases {
                            collect(*target, args);
                        }
                        collect(default.0, &default.1);
                    }
                    Terminator::Return(_) => {}
                }
            }
            // Sort candidates by ValueId for deterministic fixpoint convergence.
            let mut sorted_candidates: Vec<_> = candidates.into_iter().collect();
            sorted_candidates.sort_by_key(|(v, _)| v.index());
            for (param_value, candidate) in sorted_candidates {
                if let Some(name) = candidate {
                    value_names.insert(param_value, name);
                    changed = true;
                }
            }

            if !changed {
                break;
            }
        }

        // Name the source of a cast after its result: Mem2Reg names the stored
        // value, which often is a cast of the value that was computed. A
        // single-use source is printed inside the cast and needs no name.
        let block_params: HashSet<ValueId> = func
            .blocks
            .values()
            .flat_map(|block| block.params.iter().map(|p| p.value))
            .collect();
        let mut from_cast: HashSet<ValueId> = HashSet::new();
        for (_, inst) in func.insts.iter() {
            let (Some(result), Op::Cast(src, ..)) = (inst.result, &inst.op) else {
                continue;
            };
            if resolve.use_count(*src) <= 1 && !block_params.contains(src) {
                continue;
            }
            if let Some(name) = value_names.get(&result).cloned() {
                if let std::collections::hash_map::Entry::Vacant(e) = value_names.entry(*src) {
                    e.insert(name);
                    from_cast.insert(*src);
                }
            }
        }

        // Deduplicate self-parameter name: values other than param 0 that share
        // the self name should use a distinct local name to avoid `this = ...`.
        let has_self = matches!(
            func.method_kind,
            MethodKind::Instance
                | MethodKind::Constructor
                | MethodKind::Getter
                | MethodKind::Setter
        );
        if has_self && !func.blocks[func.entry].params.is_empty() {
            let self_value = func.blocks[func.entry].params[0].value;
            if let Some(self_name) = value_names.get(&self_value).cloned() {
                let alt_name = format!("_{self_name}");
                for (vid, name) in value_names.iter_mut() {
                    if *vid != self_value && *name == self_name {
                        *name = alt_name.clone();
                    }
                }
            }
        }

        // A constant is printed as itself and is never in a variable.
        value_names.retain(|v, _| !resolve.constant_inlines.contains_key(v));
        separate_overlapping(func, &mut value_names, &from_cast);

        let mut by_name: HashMap<&str, Vec<ValueId>> = HashMap::new();
        for (v, name) in &value_names {
            by_name.entry(name).or_default().push(*v);
        }
        // A name taken from a cast is only a nicety: a source of another type
        // than the variable does without.
        let mut unnamed: Vec<ValueId> = Vec::new();
        let mut shared_names = HashSet::new();
        let mut shared_types = HashMap::new();
        for (name, mut values) in by_name {
            values.sort_by_key(|v| (from_cast.contains(v), v.index()));
            let ty = &func.value_types[values[0]];
            for &v in &values[1..] {
                let other = &func.value_types[v];
                if other == ty {
                    continue;
                }
                if from_cast.contains(&v) {
                    unnamed.push(v);
                    continue;
                }
                // Values that share a name are one source variable and must have
                // one type. Differing types are not reconciled.
                return Err(CoreError::ConflictingNameTypes {
                    function: func.name.clone(),
                    name: name.to_string(),
                    types: format!("{ty:?} vs {other:?}"),
                });
            }
            if values.len() - unnamed.iter().filter(|v| values.contains(v)).count() >= 2 {
                shared_names.insert(name.to_string());
                shared_types.insert(name.to_string(), ty.clone());
            }
        }
        for v in unnamed {
            value_names.remove(&v);
        }

        for &v in &resolve.cross_scope {
            if resolve.constant_inlines.contains_key(&v) || block_params.contains(&v) {
                continue;
            }
            let name = name_of(&value_names, v);
            shared_types
                .entry(name.clone())
                .or_insert_with(|| func.value_types[v].clone());
            shared_names.insert(name);
        }

        Ok(Names {
            value_names,
            shared_names,
            shared_types,
        })
    }
}

/// Give a value its own name when it shares one with a value that is still
/// needed when it is written.
fn separate_overlapping(
    func: &Function,
    names: &mut HashMap<ValueId, String>,
    from_cast: &HashSet<ValueId>,
) {
    let mut counts: HashMap<&str, usize> = HashMap::new();
    for name in names.values() {
        *counts.entry(name).or_default() += 1;
    }
    let shared: HashSet<ValueId> = names
        .iter()
        .filter(|(_, name)| counts[name.as_str()] >= 2)
        .map(|(&v, _)| v)
        .collect();
    if shared.is_empty() {
        return;
    }

    // Which of `shared` are needed at the start of each block, its own
    // parameters excluded.
    let before_terminator = |block: BlockId, live_in: &HashMap<BlockId, HashSet<ValueId>>| {
        let terminator = &func.blocks[block].terminator;
        let mut live: HashSet<ValueId> = branch_targets(terminator)
            .iter()
            .filter_map(|target| live_in.get(target))
            .flatten()
            .copied()
            .collect();
        live.extend(
            terminator_operands(terminator)
                .into_iter()
                .filter(|v| shared.contains(v)),
        );
        live
    };
    let blocks: Vec<BlockId> = func.blocks.keys().collect();
    let mut live_in: HashMap<BlockId, HashSet<ValueId>> = HashMap::new();
    loop {
        let mut changed = false;
        for &block in blocks.iter().rev() {
            let mut live = before_terminator(block, &live_in);
            for &inst_id in func.blocks[block].insts.iter().rev() {
                let inst = &func.insts[inst_id];
                if let Some(result) = inst.result {
                    live.remove(&result);
                }
                live.extend(
                    value_operands(&inst.op)
                        .into_iter()
                        .filter(|v| shared.contains(v)),
                );
            }
            for param in &func.blocks[block].params {
                live.remove(&param.value);
            }
            if live_in.get(&block) != Some(&live) {
                live_in.insert(block, live);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }

    let params: HashSet<ValueId> = func
        .blocks
        .values()
        .flat_map(|block| block.params.iter().map(|p| p.value))
        .collect();
    let entry_params: HashSet<ValueId> = func.blocks[func.entry]
        .params
        .iter()
        .map(|p| p.value)
        .collect();
    // The higher of two values keeps the name: a parameter is assigned in
    // several places, and each source of it that has another name costs an
    // assignment.
    let rank = |v: ValueId| {
        (
            !from_cast.contains(&v),
            entry_params.contains(&v),
            params.contains(&v),
            std::cmp::Reverse(v.index()),
        )
    };
    let mut overlap = |written: ValueId, live: &HashSet<ValueId>| {
        let mut others: Vec<ValueId> = live.iter().copied().filter(|&v| v != written).collect();
        others.sort_by_key(|v| v.index());
        for other in others {
            if names.get(&written).is_some() && names.get(&written) == names.get(&other) {
                let renamed = if rank(written) < rank(other) {
                    written
                } else {
                    other
                };
                names.remove(&renamed);
            }
        }
    };
    for &block in &blocks {
        let mut live = before_terminator(block, &live_in);
        for &inst_id in func.blocks[block].insts.iter().rev() {
            let inst = &func.insts[inst_id];
            if let Some(result) = inst.result {
                if shared.contains(&result) {
                    overlap(result, &live);
                }
                live.remove(&result);
            }
            live.extend(
                value_operands(&inst.op)
                    .into_iter()
                    .filter(|v| shared.contains(v)),
            );
        }
        // The parameters are written together, also those nothing reads.
        // Those of the entry block are declared, not written: a repeated name
        // there is `build_params`' to resolve.
        if block == func.entry {
            continue;
        }
        live.extend(
            func.blocks[block]
                .params
                .iter()
                .map(|p| p.value)
                .filter(|v| shared.contains(v)),
        );
        for param in &func.blocks[block].params {
            if shared.contains(&param.value) {
                overlap(param.value, &live);
            }
        }
    }
}
