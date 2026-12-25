//! The operand stack of the GameMaker VM: which operands each instruction
//! consumes, and in what order.
//!
//! The block-depth pass (`cfg`, with no value attached to a slot) and the
//! translator (with the IR value of each slot) both run on this one model, so
//! they cannot disagree about an instruction's effect.
//!
//! Source: Underanalyzer 4ff50a86. `Decompiler/AST/BlockSimulator.cs` consumes
//! the operands, `Compiler/Nodes/{AccessorNode,DotVariableNode,WithLoopNode}.cs`
//! and `Compiler/Bytecode/BytecodeContext.cs` (`ConvertToInstanceId`) emit them.
//! `docs/gamemaker-runner-probes.md` lists what was run on the real runners.

use datawin::bytecode::decode::{Instruction, Operand};
use datawin::bytecode::types::{DataType, InstanceType, VariableRef};
use datawin::BytecodeVersion;

/// Return the GML stack slot size of a DataType in 4-byte units.
///
/// The GML VM stack uses variable-width slots:
///   - Int16, Int32, Boolean, String: 4 bytes (1 unit)
///   - Double, Int64: 8 bytes (2 units)
///   - Variable (RValue): 16 bytes (4 units)
///
/// `Dup` counts in these units, not in items.
pub(super) fn gml_slot_units(dt: DataType) -> u8 {
    match dt {
        DataType::Variable => 4,
        DataType::Double | DataType::Int64 => 2,
        _ => 1, // Int16, Int32, Boolean, String
    }
}

/// Whether a push is `pushi.e -9` (`InstanceType.StackTop`) of a GameMaker 2.3+
/// file.
///
/// As the instance operand of a variable access or of `PushEnv` it says that
/// the instance is the Variable slot directly beneath it: structs have no
/// numeric id to convert to, so the compiler emits `pushi.e -9` where older
/// versions emit `conv.v.i` (`BytecodeContext.ConvertToInstanceId`). It never
/// means `self`, which is `-1`, `-6` or a call to `@@This@@`.
pub(super) fn is_stack_top_marker(inst: &Instruction, version: BytecodeVersion) -> bool {
    version >= BytecodeVersion::V17 && matches!(inst.operand, Operand::Int16(-9))
}

/// One slot of the operand stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Slot<V> {
    pub value: V,
    /// Size in 4-byte units ([`gml_slot_units`]).
    pub units: u8,
    /// Pushed by an instruction [`is_stack_top_marker`] accepts and not converted
    /// since. Only an instance operand reads it as the marker; anywhere else the
    /// slot is the number -9.
    pub stack_top_marker: bool,
}

/// The operands of a variable reference (`Push`, `Pop` with a variable operand).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct ReferenceOperands<V> {
    /// The array index, for the array reference types.
    pub index: Option<V>,
    /// The instance on the stack; `None` when the instruction's own instance
    /// field names it.
    pub instance: Option<V>,
}

/// Which operands a variable reference takes from the stack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReferenceShape {
    /// `Normal` (0xA0): none.
    Direct,
    /// `StackTop` (0x80), or a direct reference whose instance field is `StackTop`
    /// (-9): the instance.
    Instance,
    /// `Array` (0x00), `MultiPush` (0x10), `MultiPushPop` (0x90): the index on top
    /// of the instance.
    InstanceAndIndex,
}

/// Underanalyzer `IGMInstruction.VariableType`; the instance field of an array
/// reference is not the target.
fn reference_shape(inst: &Instruction) -> Result<ReferenceShape, String> {
    let Operand::Variable { var_ref, instance } = &inst.operand else {
        return Err(format!(
            "{:#x}: {:?} has no variable operand",
            inst.offset, inst.opcode
        ));
    };
    if is_array_reference(var_ref) {
        return Ok(ReferenceShape::InstanceAndIndex);
    }
    match var_ref.ref_type {
        0x80 => Ok(ReferenceShape::Instance),
        0xA0 if InstanceType::from_i16(*instance) == Some(InstanceType::Stacktop) => {
            Ok(ReferenceShape::Instance)
        }
        0xA0 => Ok(ReferenceShape::Direct),
        0xE0 => Err(format!(
            "{:#x}: {:?} of a variable of a room instance (reference type 0xe0, instance id {}) is not translated: room instances are not translated",
            inst.offset,
            inst.opcode,
            100_000 + i32::from(*instance)
        )),
        other => Err(format!(
            "{:#x}: {:?} has unknown variable reference type {other:#x}",
            inst.offset, inst.opcode
        )),
    }
}

/// Whether the reference is to an array element: its scope is an operand on the
/// stack, beneath the index.
pub(super) fn is_array_reference(var_ref: &VariableRef) -> bool {
    matches!(var_ref.ref_type, 0x00 | 0x10 | 0x90)
}

/// The operand stack. The last slot is the top.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct OperandStack<V> {
    slots: Vec<Slot<V>>,
}

impl<V: Copy> OperandStack<V> {
    pub fn new() -> Self {
        Self { slots: Vec::new() }
    }

    pub fn from_slots(slots: Vec<Slot<V>>) -> Self {
        Self { slots }
    }

    pub fn slots(&self) -> &[Slot<V>] {
        &self.slots
    }

    pub fn push(&mut self, value: V, units: u8) {
        self.push_slot(Slot {
            value,
            units,
            stack_top_marker: false,
        });
    }

    /// Push a Variable (RValue) slot.
    pub fn push_variable(&mut self, value: V) {
        self.push(value, gml_slot_units(DataType::Variable));
    }

    pub fn push_slot(&mut self, slot: Slot<V>) {
        self.slots.push(slot);
    }

    pub fn pop(&mut self, inst: &Instruction) -> Result<V, String> {
        self.pop_slot(inst).map(|s| s.value)
    }

    fn pop_slot(&mut self, inst: &Instruction) -> Result<Slot<V>, String> {
        self.slots
            .pop()
            .ok_or_else(|| format!("{:#x}: stack underflow on {:?}", inst.offset, inst.opcode))
    }

    pub fn top(&self, inst: &Instruction) -> Result<V, String> {
        self.slots
            .last()
            .map(|s| s.value)
            .ok_or_else(|| format!("{:#x}: stack underflow on {:?}", inst.offset, inst.opcode))
    }

    /// Pop an instance operand: the top slot, or, when that is the stack-top
    /// marker, the slot beneath it.
    pub fn pop_instance(&mut self, inst: &Instruction) -> Result<V, String> {
        let slot = self.pop_slot(inst)?;
        if slot.stack_top_marker {
            self.pop(inst)
        } else {
            Ok(slot.value)
        }
    }

    /// Pop the operands of the variable reference `inst` makes.
    pub fn pop_reference(&mut self, inst: &Instruction) -> Result<ReferenceOperands<V>, String> {
        let shape = reference_shape(inst)?;
        let index = match shape {
            ReferenceShape::InstanceAndIndex => Some(self.pop(inst)?),
            ReferenceShape::Direct | ReferenceShape::Instance => None,
        };
        let instance = match shape {
            ReferenceShape::Direct => None,
            ReferenceShape::Instance | ReferenceShape::InstanceAndIndex => {
                Some(self.pop_instance(inst)?)
            }
        };
        Ok(ReferenceOperands { index, instance })
    }

    /// Pop the operands and the value of a `Pop` to a variable.
    ///
    /// `pop.v.*` has the reference's operands on top of the value. `pop.i.v`, which
    /// compound assignments (`a.b += c`) end in, has the value on top
    /// (`BlockSimulator.SimulatePopVariable`).
    pub fn pop_store(&mut self, inst: &Instruction) -> Result<(ReferenceOperands<V>, V), String> {
        match inst.type1 {
            DataType::Variable => {
                let reference = self.pop_reference(inst)?;
                let value = self.pop(inst)?;
                Ok((reference, value))
            }
            DataType::Int32 => {
                let value = self.pop(inst)?;
                let reference = self.pop_reference(inst)?;
                Ok((reference, value))
            }
            // `pop.e.v 5|6` is the stack permutation pre-2.3 `x++` expressions use, and
            // has no variable operand; `datawin` decodes one for it (TODO.md).
            other => Err(format!(
                "{:#x}: Pop with first type {other:?} is not translated",
                inst.offset
            )),
        }
    }

    /// Remove the top `units` units and return their slots, bottom first.
    fn take_units(&mut self, units: usize, inst: &Instruction) -> Result<Vec<Slot<V>>, String> {
        let mut remaining = units;
        let mut start = self.slots.len();
        while remaining > 0 {
            let size = start
                .checked_sub(1)
                .map(|i| usize::from(self.slots[i].units))
                .ok_or_else(|| {
                    format!(
                        "{:#x}: {:?} needs {units} units of a stack of depth {}",
                        inst.offset,
                        inst.opcode,
                        self.slots.len()
                    )
                })?;
            start -= 1;
            remaining = remaining.checked_sub(size).ok_or_else(|| {
                format!(
                    "{:#x}: {:?} of {units} units splits an operand of {size} units",
                    inst.offset, inst.opcode
                )
            })?;
        }
        Ok(self.slots.split_off(start))
    }

    /// `Dup` (`BlockSimulator.SimulateDuplicate`), sizes in units of the type.
    ///
    /// The low byte of the operand is the top size. Bits 11-14 are the bottom
    /// size: 0 duplicates `top size + 1`, any other value exchanges the top block
    /// with the block of the bottom size beneath it. `dup.e` is `dup.v` with the
    /// two sizes swapped.
    pub fn dup(&mut self, inst: &Instruction) -> Result<(), String> {
        let Operand::Dup(n) = inst.operand else {
            return Err(format!("{:#x}: Dup without a size operand", inst.offset));
        };
        let low = usize::from(n & 0xFF);
        let high = usize::from(((n >> 8) & 0x7F) >> 3);
        let (unit, top, bottom) = if inst.type1 == DataType::Int16 {
            (usize::from(gml_slot_units(DataType::Variable)), high, low)
        } else {
            (usize::from(gml_slot_units(inst.type1)), low, high)
        };
        if bottom == 0 {
            let block = self.take_units((top + 1) * unit, inst)?;
            self.slots.extend_from_slice(&block);
            self.slots.extend(block);
        } else {
            let top = self.take_units(top * unit, inst)?;
            let bottom = if top.is_empty() {
                Vec::new()
            } else {
                self.take_units(bottom * unit, inst)?
            };
            self.slots.extend(top);
            self.slots.extend(bottom);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use datawin::bytecode::opcode::Opcode;

    fn inst(opcode: Opcode, type1: DataType, operand: Operand) -> Instruction {
        Instruction {
            offset: 0,
            opcode,
            type1,
            type2: DataType::Variable,
            operand,
        }
    }

    fn reference(opcode: Opcode, type1: DataType, ref_type: u8, instance: i16) -> Instruction {
        let var_ref = VariableRef {
            variable_id: 0,
            ref_type,
        };
        inst(opcode, type1, Operand::Variable { var_ref, instance })
    }

    /// A stack of named slots; `-9` is the marker.
    fn stack(slots: &[(&'static str, u8)]) -> OperandStack<&'static str> {
        OperandStack::from_slots(
            slots
                .iter()
                .map(|&(value, units)| Slot {
                    value,
                    units,
                    stack_top_marker: value == "-9",
                })
                .collect(),
        )
    }

    fn names(s: &OperandStack<&'static str>) -> Vec<&'static str> {
        s.slots().iter().map(|s| s.value).collect()
    }

    #[test]
    fn marker_names_the_slot_beneath_as_the_instance() {
        let mut s = stack(&[("target", 4), ("-9", 1)]);
        let push = reference(Opcode::Push, DataType::Variable, 0x80, 0);
        assert_eq!(s.pop_reference(&push).unwrap().instance, Some("target"));
        assert!(s.slots().is_empty());

        let mut s = stack(&[("target", 4), ("-9", 1), ("index", 1)]);
        let push = reference(Opcode::Push, DataType::Variable, 0x00, 0);
        assert_eq!(
            s.pop_reference(&push).unwrap(),
            ReferenceOperands {
                index: Some("index"),
                instance: Some("target")
            }
        );
        assert!(s.slots().is_empty());
    }

    #[test]
    fn marker_is_the_constant_only_from_bytecode_17() {
        let push = inst(Opcode::PushI, DataType::Int16, Operand::Int16(-9));
        assert!(is_stack_top_marker(&push, BytecodeVersion(17)));
        assert!(!is_stack_top_marker(&push, BytecodeVersion(16)));
        let push = inst(Opcode::PushI, DataType::Int16, Operand::Int16(-1));
        assert!(!is_stack_top_marker(&push, BytecodeVersion(17)));
    }

    #[test]
    fn store_order_follows_the_first_type() {
        let mut s = stack(&[("value", 4), ("target", 4), ("-9", 1)]);
        let simple = reference(Opcode::Pop, DataType::Variable, 0x80, 0);
        let (r, value) = s.pop_store(&simple).unwrap();
        assert_eq!((r.instance, value), (Some("target"), "value"));

        let mut s = stack(&[("target", 4), ("-9", 1), ("value", 4)]);
        let compound = reference(Opcode::Pop, DataType::Int32, 0x80, 0);
        let (r, value) = s.pop_store(&compound).unwrap();
        assert_eq!((r.instance, value), (Some("target"), "value"));
    }

    /// `a.b += 1` in GameMaker 2.3+: `dup.i 4` copies the marker and the 16-byte
    /// Variable beneath it.
    #[test]
    fn dup_counts_units() {
        let mut s = stack(&[("target", 4), ("-9", 1)]);
        s.dup(&inst(Opcode::Dup, DataType::Int32, Operand::Dup(4)))
            .unwrap();
        assert_eq!(names(&s), ["target", "-9", "target", "-9"]);
    }

    /// `dup.i 4 5`: the value goes beneath the array and the index, where `popaf`
    /// takes them (`AccessorNode.GenerateCompoundAssignCode`).
    #[test]
    fn dup_with_a_bottom_size_exchanges_the_blocks() {
        let mut s = stack(&[("array", 4), ("index", 1), ("value", 4)]);
        s.dup(&inst(Opcode::Dup, DataType::Int32, Operand::Dup(0xA804)))
            .unwrap();
        assert_eq!(names(&s), ["value", "array", "index"]);
    }

    /// `dup.v n 1`: the function's instance goes above its `n` arguments
    /// (`FunctionCallNode`); with no argument nothing moves.
    #[test]
    fn dup_v_moves_the_instance_above_the_arguments() {
        let mut s = stack(&[("instance", 4), ("b", 4), ("a", 4)]);
        s.dup(&inst(Opcode::Dup, DataType::Variable, Operand::Dup(0x8802)))
            .unwrap();
        assert_eq!(names(&s), ["b", "a", "instance"]);
        s.dup(&inst(Opcode::Dup, DataType::Variable, Operand::Dup(0x8800)))
            .unwrap();
        assert_eq!(names(&s), ["b", "a", "instance"]);
    }

    #[test]
    fn dup_that_splits_an_operand_is_an_error() {
        let mut s = stack(&[("a", 4)]);
        let err = s
            .dup(&inst(Opcode::Dup, DataType::Int32, Operand::Dup(0)))
            .unwrap_err();
        assert!(err.contains("splits"), "{err}");
    }

    #[test]
    fn room_instance_reference_is_an_error() {
        let mut s = stack(&[]);
        let push = reference(Opcode::Push, DataType::Variable, 0xE0, 5);
        let err = s.pop_reference(&push).unwrap_err();
        assert!(err.contains("room instance"), "{err}");
    }
}
