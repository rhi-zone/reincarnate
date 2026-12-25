//! Phase 1: linearize — Shape -> Vec<LinearStmt>
//!
//! Convert a structurized shape tree into sequences of LinearStmts: no
//! inlining decisions, no dead code elimination, no expression building.

use super::LinearStmt;
use crate::ir::block::BlockId;
use crate::ir::func::Function;
use crate::ir::inst::Terminator;
use crate::ir::structurize::Shape;

/// Convert a structurized shape tree into a flat sequence of LinearStmts.
///
/// Every non-terminator instruction becomes a `Def` or `Effect`, and every
/// other shape the LinearStmt it corresponds to.
pub(crate) fn linearize(func: &Function, shape: &Shape) -> Vec<LinearStmt> {
    let mut out = Vec::new();
    linearize_into(func, shape, &mut out);
    out
}

fn linearize_into(func: &Function, shape: &Shape, out: &mut Vec<LinearStmt>) {
    out.push(match shape {
        Shape::Block(block_id) => return emit_block_insts(func, *block_id, out),
        Shape::Seq(parts) => {
            for part in parts {
                linearize_into(func, part, out);
            }
            return;
        }
        Shape::Assign(assigns) => LinearStmt::Assign {
            copies: assigns.iter().map(|a| (a.dst, a.src)).collect(),
        },
        Shape::IfElse {
            cond,
            then_body,
            else_body,
        } => LinearStmt::If {
            cond: *cond,
            then_body: linearize(func, then_body),
            else_body: linearize(func, else_body),
        },
        Shape::WhileLoop {
            label,
            header,
            cond,
            cond_negated,
            body,
        } => {
            let mut header_stmts = Vec::new();
            emit_block_insts(func, *header, &mut header_stmts);
            LinearStmt::While {
                label: *label,
                header: header_stmts,
                cond: *cond,
                cond_negated: *cond_negated,
                body: linearize(func, body),
            }
        }
        Shape::Loop { label, body } => LinearStmt::Loop {
            label: *label,
            body: linearize(func, body),
        },
        Shape::Labeled { label, body } => LinearStmt::Labeled {
            label: *label,
            body: linearize(func, body),
        },
        Shape::Break(label) => LinearStmt::Break(*label),
        Shape::Continue(label) => LinearStmt::Continue(*label),
        Shape::Return(value) => LinearStmt::Return { value: *value },
        Shape::LogicalOr {
            cond,
            phi,
            rhs_body,
            rhs,
        } => LinearStmt::LogicalOr {
            cond: *cond,
            phi: *phi,
            rhs_body: linearize(func, rhs_body),
            rhs: *rhs,
        },
        Shape::LogicalAnd {
            cond,
            phi,
            rhs_body,
            rhs,
        } => LinearStmt::LogicalAnd {
            cond: *cond,
            phi: *phi,
            rhs_body: linearize(func, rhs_body),
            rhs: *rhs,
        },
        Shape::Switch {
            value,
            cases,
            default_body,
        } => LinearStmt::Switch {
            value: *value,
            cases: cases
                .iter()
                .map(|case| (case.values.clone(), linearize(func, &case.body)))
                .collect(),
            default_body: linearize(func, default_body),
        },
    });
}

/// Emit non-terminator instructions from a block as Def/Effect/Return.
fn emit_block_insts(func: &Function, block_id: BlockId, out: &mut Vec<LinearStmt>) {
    let block = &func.blocks[block_id];
    for &inst_id in &block.insts {
        let inst = &func.insts[inst_id];
        if let Some(result) = inst.result {
            out.push(LinearStmt::Def { result, inst_id });
        } else {
            out.push(LinearStmt::Effect { inst_id });
        }
    }
    // Emit Return from block terminator (branch terminators are absorbed by Shape).
    if let Terminator::Return(v) = &block.terminator {
        out.push(LinearStmt::Return { value: *v });
    }
}
