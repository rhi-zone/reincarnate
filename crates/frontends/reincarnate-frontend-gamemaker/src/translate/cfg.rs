use std::collections::hash_map::Entry;
use std::collections::{BTreeSet, HashMap, HashSet};

use datawin::bytecode::decode::Instruction;
use datawin::bytecode::opcode::Opcode;
use datawin::bytecode::types::DataType;
use reincarnate_core::ir::block::BlockId;
use reincarnate_core::ir::builder::FunctionBuilder;
use reincarnate_core::ir::ty::Type;
use reincarnate_core::ir::value::ValueId;

use datawin::bytecode::decode::Operand;
use datawin::BytecodeVersion;

use super::operand_stack::{gml_slot_units, is_stack_top_marker, OperandStack, Slot};
use super::with_body::InlinedWith;

/// A `PopEnv` branch offset below this value is the exit sentinel (≈ -4194304)
/// the compiler emits for `break`/`exit`/`return` inside a with-block, not a
/// branch target.
pub(super) const POPENV_EXIT_SENTINEL_BELOW: i32 = -1_000_000;

/// Filter instructions to only those reachable from the entry point.
///
/// In GMS2.3+ shared bytecode blobs, the decoded byte range may extend
/// past this function's terminal instruction into sibling functions' code.
/// This function walks the control flow from instruction 0, following
/// branches and fall-through, stopping at Ret/Exit. Only reachable
/// instructions are returned.
///
/// A branch whose target is neither a decoded instruction nor `code_end` (the
/// length of the code; a branch to it ends the function) is an error: the target's
/// code cannot be followed, and ignoring the branch would silently drop it from
/// the function. The exit `PopEnv` (see [`POPENV_EXIT_SENTINEL_BELOW`]) carries a
/// sentinel instead of a target and only falls through.
pub(super) fn filter_reachable(
    instructions: &[Instruction],
    code_end: usize,
) -> Result<Vec<Instruction>, String> {
    let offset_to_idx: HashMap<usize, usize> = instructions
        .iter()
        .enumerate()
        .map(|(i, inst)| (inst.offset, i))
        .collect();

    // `Ok(None)`: the branch targets the end of the code, where there is nothing to follow.
    let branch_target_idx = |inst: &Instruction, offset: i32| -> Result<Option<usize>, String> {
        let target = (inst.offset as i64 + offset as i64) as usize;
        if target == code_end {
            return Ok(None);
        }
        offset_to_idx.get(&target).copied().map(Some).ok_or_else(|| {
            format!(
                "{:#x}: {:?} branches to {target:#x}, which is neither a decoded instruction nor the end of the code ({code_end:#x})",
                inst.offset, inst.opcode
            )
        })
    };

    let mut visited = vec![false; instructions.len()];
    let mut worklist = vec![0usize]; // start at instruction index 0

    while let Some(idx) = worklist.pop() {
        if idx >= instructions.len() || visited[idx] {
            continue;
        }
        visited[idx] = true;
        let inst = &instructions[idx];

        match inst.opcode {
            Opcode::B => {
                if let Operand::Branch(offset) = inst.operand {
                    worklist.extend(branch_target_idx(inst, offset)?);
                }
            }
            Opcode::Bt | Opcode::Bf | Opcode::PushEnv => {
                if let Operand::Branch(offset) = inst.operand {
                    worklist.extend(branch_target_idx(inst, offset)?);
                }
                worklist.push(idx + 1);
            }
            Opcode::PopEnv => {
                if let Operand::Branch(offset) = inst.operand {
                    if offset >= POPENV_EXIT_SENTINEL_BELOW {
                        worklist.extend(branch_target_idx(inst, offset)?);
                    }
                }
                worklist.push(idx + 1);
            }
            Opcode::Ret | Opcode::Exit => {
                // Terminal — don't follow.
            }
            _ => {
                worklist.push(idx + 1);
            }
        }
    }

    Ok(instructions
        .iter()
        .enumerate()
        .filter(|(i, _)| visited[*i])
        .map(|(_, inst)| inst.clone())
        .collect())
}

/// Pass 1: Identify basic block start offsets.
///
/// `entry_offset` is the bytecode offset of the first instruction in the slice.
/// For top-level functions this is 0; for with-body closures it is the first
/// body instruction's offset.
pub(super) fn find_block_starts(
    instructions: &[Instruction],
    entry_offset: usize,
) -> BTreeSet<usize> {
    let mut starts = BTreeSet::new();
    starts.insert(entry_offset);

    for (i, inst) in instructions.iter().enumerate() {
        match inst.opcode {
            Opcode::B | Opcode::Bt | Opcode::Bf | Opcode::PushEnv | Opcode::PopEnv => {
                if let datawin::bytecode::decode::Operand::Branch(offset) = inst.operand {
                    let target = (inst.offset as i64 + offset as i64) as usize;
                    // The exit PopEnv carries a sentinel, not a target.
                    if inst.opcode != Opcode::PopEnv || offset >= POPENV_EXIT_SENTINEL_BELOW {
                        starts.insert(target);
                    }
                }
                // Fall-through for conditional branches.
                if matches!(
                    inst.opcode,
                    Opcode::Bt | Opcode::Bf | Opcode::PushEnv | Opcode::PopEnv
                ) {
                    if let Some(next) = instructions.get(i + 1) {
                        starts.insert(next.offset);
                    }
                }
                // Unconditional branch: next instruction is a block start too
                // (it might be a jump target from elsewhere).
                if inst.opcode == Opcode::B {
                    if let Some(next) = instructions.get(i + 1) {
                        starts.insert(next.offset);
                    }
                }
            }
            Opcode::Ret | Opcode::Exit => {
                // Don't create a block start after Ret/Exit. If the code
                // after is reachable (e.g., after a conditional early return),
                // some branch already targets it and that branch creates the
                // block start. Adding one here would cause spurious blocks
                // from trailing bytecode of sibling functions in GMS2.3+
                // shared bytecode blobs.
            }
            _ => {}
        }
    }

    starts
}

/// The operand stack a block is entered with: what is known of each slot
/// without its value.
pub(super) type EntryStack = Vec<Slot<()>>;

/// The IR blocks of a set of instructions.
pub(super) struct Blocks {
    /// The IR block of each block start.
    pub map: HashMap<usize, BlockId>,
    /// The IR parameters of each block that has any: one per slot of its entry
    /// stack that carries a value, bottom first.
    pub params: HashMap<usize, Vec<ValueId>>,
    /// The entry stack of each reachable block start.
    pub entry_stacks: HashMap<usize, EntryStack>,
}

impl Blocks {
    /// The arguments of a branch to `target` from code whose stack is `stack`:
    /// the values of the slots `target` is entered with.
    pub fn branch_args(&self, stack: &OperandStack<ValueId>, target: usize) -> Vec<ValueId> {
        let depth = self.entry_stacks.get(&target).map_or(0, Vec::len);
        stack
            .slots()
            .iter()
            .take(depth)
            .filter(|slot| !slot.stack_top_marker)
            .map(|slot| slot.value)
            .collect()
    }

    /// The operand stack at the start of the block at `offset`, holding its
    /// parameters. A stack-top marker is not passed as a parameter: it is the
    /// same constant on every path.
    pub fn enter(&self, offset: usize, fb: &mut FunctionBuilder) -> OperandStack<ValueId> {
        let mut params = self.params.get(&offset).into_iter().flatten().copied();
        let slots = self
            .entry_stacks
            .get(&offset)
            .into_iter()
            .flatten()
            .map(|slot| Slot {
                value: if slot.stack_top_marker {
                    fb.const_float(-9.0)
                } else {
                    params
                        .next()
                        .expect("setup_blocks makes a parameter for every slot with a value")
                },
                units: slot.units,
                stack_top_marker: slot.stack_top_marker,
            })
            .collect();
        OperandStack::from_slots(slots)
    }
}

/// Create IR blocks for a set of instructions, skipping with-body offsets.
///
/// - `entry_offset`: the bytecode offset that maps to the entry block (0 for
///   outer functions, the first body instruction's offset for inner closures).
/// - The bodies of the with-blocks not in `inlined_withs` (the instructions of
///   their range in `with_ranges`, PopEnv included) get no block — they are
///   separate closure functions and must not appear as dead blocks in the outer
///   function's CFG.
pub(super) fn setup_blocks(
    fb: &mut FunctionBuilder,
    instructions: &[Instruction],
    with_ranges: &HashMap<usize, usize>,
    inlined_withs: &HashMap<usize, InlinedWith>,
    entry_offset: usize,
    version: BytecodeVersion,
) -> Result<Blocks, String> {
    let block_starts = find_block_starts(instructions, entry_offset);
    let entry_stacks = compute_entry_stacks(instructions, &block_starts, version, entry_offset)?;

    let body_offsets: HashSet<usize> = with_ranges
        .iter()
        .filter(|(pushenv_idx, _)| !inlined_withs.contains_key(pushenv_idx))
        .flat_map(|(&pi, &popi)| instructions[pi + 1..=popi].iter().map(|i| i.offset))
        .collect();

    let mut map: HashMap<usize, BlockId> = HashMap::new();
    let mut params: HashMap<usize, Vec<ValueId>> = HashMap::new();
    map.insert(entry_offset, fb.entry_block());
    for &off in &block_starts {
        if off != entry_offset && !body_offsets.contains(&off) {
            let block = fb.create_block();
            map.insert(off, block);
            let types: Vec<Type> = entry_stacks
                .get(&off)
                .into_iter()
                .flatten()
                .filter(|slot| !slot.stack_top_marker)
                .map(|_| fb.fresh_var())
                .collect();
            if !types.is_empty() {
                params.insert(off, fb.add_block_params(block, &types));
            }
        }
    }
    Ok(Blocks {
        map,
        params,
        entry_stacks,
    })
}

/// Record the operand stack on entry to the block at `offset`, as seen from one
/// predecessor path. Two paths that disagree leave the block with no single set
/// of block arguments, which is an error.
fn record_entry(
    entries: &mut HashMap<usize, EntryStack>,
    offset: usize,
    stack: &OperandStack<()>,
) -> Result<(), String> {
    match entries.entry(offset) {
        Entry::Occupied(e) if e.get().len() != stack.slots().len() => Err(format!(
            "the operand stack depth on entry to the block at {offset:#x} is {} on one path and {} on another",
            e.get().len(),
            stack.slots().len()
        )),
        Entry::Occupied(e) if e.get() != stack.slots() => Err(format!(
            "the operand stack slots on entry to the block at {offset:#x} differ between two paths"
        )),
        Entry::Occupied(_) => Ok(()),
        Entry::Vacant(e) => {
            e.insert(stack.slots().to_vec());
            Ok(())
        }
    }
}

/// Compute the operand stack every block is entered with, on the stack model the
/// translator uses ([`OperandStack`]).
pub(super) fn compute_entry_stacks(
    instructions: &[Instruction],
    block_starts: &BTreeSet<usize>,
    version: BytecodeVersion,
    entry_offset: usize,
) -> Result<HashMap<usize, EntryStack>, String> {
    let mut entries: HashMap<usize, EntryStack> = HashMap::new();
    entries.insert(entry_offset, Vec::new());

    let mut stack: OperandStack<()> = OperandStack::new();
    let mut terminated = false;

    for (i, inst) in instructions.iter().enumerate() {
        if block_starts.contains(&inst.offset) && i > 0 {
            if !terminated {
                record_entry(&mut entries, inst.offset, &stack)?;
            }
            // A block no edge has reached yet has no entry stack: unreachable.
            terminated = match entries.get(&inst.offset) {
                Some(entry) => {
                    stack = OperandStack::from_slots(entry.clone());
                    false
                }
                None => true,
            };
        }
        if terminated {
            continue;
        }

        apply_stack_effect(&mut stack, inst, version)?;

        // Record the stack at branch targets.
        let record_target = |entries: &mut HashMap<usize, EntryStack>, offset: i32| {
            let target = (inst.offset as i64 + i64::from(offset)) as usize;
            record_entry(entries, target, &stack)
        };
        match (inst.opcode, &inst.operand) {
            (Opcode::B, Operand::Branch(offset)) => {
                record_target(&mut entries, *offset)?;
                terminated = true;
            }
            (
                Opcode::Bt | Opcode::Bf | Opcode::PushEnv | Opcode::PopEnv,
                Operand::Branch(offset),
            ) => {
                if inst.opcode != Opcode::PopEnv || *offset >= POPENV_EXIT_SENTINEL_BELOW {
                    record_target(&mut entries, *offset)?;
                }
                if let Some(next) = instructions.get(i + 1) {
                    record_entry(&mut entries, next.offset, &stack)?;
                }
                terminated = true;
            }
            (Opcode::Ret | Opcode::Exit, _) => terminated = true,
            _ => {}
        }
    }

    Ok(entries)
}

/// Apply the effect of one instruction to a stack without values.
fn apply_stack_effect(
    stack: &mut OperandStack<()>,
    inst: &Instruction,
    version: BytecodeVersion,
) -> Result<(), String> {
    // The result of a binary operation is as large as its larger operand type.
    let result_units = gml_slot_units(inst.type1).max(gml_slot_units(inst.type2));
    match inst.opcode {
        Opcode::PushI | Opcode::Push | Opcode::PushLoc | Opcode::PushGlb | Opcode::PushBltn => {
            if matches!(inst.operand, Operand::Variable { .. }) {
                stack.pop_reference(inst)?;
                stack.push_variable(());
            } else {
                stack.push_slot(Slot {
                    value: (),
                    units: gml_slot_units(inst.type1),
                    stack_top_marker: is_stack_top_marker(inst, version),
                });
            }
        }
        Opcode::Add
        | Opcode::Sub
        | Opcode::Mul
        | Opcode::Div
        | Opcode::Rem
        | Opcode::Mod
        | Opcode::And
        | Opcode::Or
        | Opcode::Xor
        | Opcode::Shl
        | Opcode::Shr => {
            stack.pop(inst)?;
            stack.pop(inst)?;
            stack.push((), result_units);
        }
        Opcode::Cmp => {
            stack.pop(inst)?;
            stack.pop(inst)?;
            stack.push((), gml_slot_units(DataType::Bool));
        }
        // The second type of a unary instruction is not an operand type
        // (Underanalyzer `UnaryNode`: the result has the operand's type).
        Opcode::Neg | Opcode::Not => {
            stack.pop(inst)?;
            stack.push((), gml_slot_units(inst.type1));
        }
        Opcode::Conv => {
            stack.pop(inst)?;
            stack.push((), gml_slot_units(inst.type2));
        }
        Opcode::Dup => stack.dup(inst)?,
        Opcode::Popz | Opcode::Bt | Opcode::Bf | Opcode::Ret => {
            stack.pop(inst)?;
        }
        Opcode::PushEnv => {
            stack.pop_instance(inst)?;
        }
        Opcode::Pop => {
            stack.pop_store(inst)?;
        }
        Opcode::Call | Opcode::CallV => {
            // `CallV` also takes the function and the instance it is called on.
            let callee = if inst.opcode == Opcode::CallV { 2 } else { 0 };
            let Operand::Call { argc, .. } = inst.operand else {
                return Err(format!(
                    "{:#x}: {:?} without a call operand",
                    inst.offset, inst.opcode
                ));
            };
            for _ in 0..usize::from(argc) + callee {
                stack.pop(inst)?;
            }
            stack.push_variable(());
        }
        Opcode::B | Opcode::Exit | Opcode::PopEnv => {}
        Opcode::Break => {
            if let Operand::Break { signal, .. } = inst.operand {
                match signal {
                    // pushaf, pushac: array and index, then the element.
                    0xFFFE | 0xFFFC => {
                        stack.pop(inst)?;
                        stack.pop(inst)?;
                        stack.push_variable(());
                    }
                    // popaf: value, array and index.
                    0xFFFD => {
                        stack.pop(inst)?;
                        stack.pop(inst)?;
                        stack.pop(inst)?;
                    }
                    // setowner
                    0xFFFB => {
                        stack.pop(inst)?;
                    }
                    // chknullish, isstaticok: a Boolean.
                    0xFFF6 | 0xFFFA => stack.push((), gml_slot_units(DataType::Bool)),
                    // pushref
                    0xFFF5 => stack.push_variable(()),
                    // chkindex, setstatic, savearef, restorearef. An unknown signal is
                    // an error of the translator.
                    _ => {}
                }
            }
        }
    }
    Ok(())
}
