use std::collections::{HashMap, HashSet};

use crate::error::CoreError;
use crate::ir::block::BlockId;
use crate::ir::func::FuncId;
use crate::ir::inst::{CmpKind, Terminator};
use crate::ir::{Constant, Function, InstId, Module, Op, Type, ValueId};
use crate::pipeline::{Transform, TransformResult};

use super::util::branch_targets;

/// Constant folding transform — evaluates operations with all-constant operands
/// at compile time, replacing them with `Op::Const(result)`.
pub struct ConstantFolding;

/// Compute the set of blocks reachable from the function's entry block.
fn reachable_blocks(func: &Function) -> HashSet<BlockId> {
    let mut reachable = HashSet::new();
    let mut worklist = vec![func.entry];
    while let Some(block_id) = worklist.pop() {
        if !reachable.insert(block_id) {
            continue;
        }
        for target in branch_targets(&func.blocks[block_id].terminator) {
            worklist.push(target);
        }
    }
    reachable
}

/// Build a map from ValueId → Constant for all `Op::Const` instructions.
///
/// Also propagates constants through block parameters: if every *reachable*
/// predecessor that passes to a block param passes the same constant, the
/// param is effectively a constant.  Only reachable predecessors are counted
/// so that dead-branch edges (from previously folded `BrIf`s) don't prevent
/// propagation.
fn build_const_map(func: &Function) -> HashMap<ValueId, Constant> {
    let mut map = HashMap::new();
    for (_, inst) in func.insts.iter() {
        if let (Op::Const(c), Some(result)) = (&inst.op, inst.result) {
            map.insert(result, c.clone());
        }
    }
    // Propagate constants through block parameters.
    // Only edges from reachable blocks are counted — unreachable blocks
    // (e.g. dead branches from a previously folded BrIf) must not block
    // propagation through the surviving predecessor's constant.
    let reachable = reachable_blocks(func);
    let mut param_vals: HashMap<(BlockId, usize), Vec<ValueId>> = HashMap::new();
    for (block_id, block) in func.blocks.iter() {
        if !reachable.contains(&block_id) {
            continue;
        }
        match &block.terminator {
            Terminator::Br { target, args } => {
                for (i, &arg) in args.iter().enumerate() {
                    param_vals.entry((*target, i)).or_default().push(arg);
                }
            }
            Terminator::BrIf {
                then_target,
                then_args,
                else_target,
                else_args,
                ..
            } => {
                for (i, &arg) in then_args.iter().enumerate() {
                    param_vals.entry((*then_target, i)).or_default().push(arg);
                }
                for (i, &arg) in else_args.iter().enumerate() {
                    param_vals.entry((*else_target, i)).or_default().push(arg);
                }
            }
            Terminator::Switch { cases, default, .. } => {
                for (_, target, args) in cases {
                    for (i, &arg) in args.iter().enumerate() {
                        param_vals.entry((*target, i)).or_default().push(arg);
                    }
                }
                for (i, &arg) in default.1.iter().enumerate() {
                    param_vals.entry((default.0, i)).or_default().push(arg);
                }
            }
            Terminator::Return(_) => {}
        }
    }
    for (block_id, block) in func.blocks.iter() {
        for (i, param) in block.params.iter().enumerate() {
            let Some(vals) = param_vals.get(&(block_id, i)) else {
                continue;
            };
            if vals.is_empty() {
                continue;
            }
            // All reachable predecessor values must resolve to the same constant.
            let mut agreed: Option<Constant> = None;
            let all_const = vals.iter().all(|v| {
                if let Some(c) = map.get(v) {
                    match &agreed {
                        None => {
                            agreed = Some(c.clone());
                            true
                        }
                        Some(a) => constants_identical(a, c),
                    }
                } else {
                    false
                }
            });
            if all_const {
                if let Some(c) = agreed {
                    map.insert(param.value, c);
                }
            }
        }
    }
    map
}

/// Whether two constants are the same value. Floats compare by bit pattern:
/// `0.0` and `-0.0` are distinguishable (e.g. through `1 / x`).
fn constants_identical(a: &Constant, b: &Constant) -> bool {
    match (a, b) {
        (Constant::Float(x), Constant::Float(y)) => x.to_bits() == y.to_bits(),
        _ => a == b,
    }
}

/// Try to fold a binary `f64` arithmetic operation on two constants.
///
/// Only `Float` constants fold, and only for the `_f64` builtins: IEEE 754
/// double arithmetic is exactly Rust's `f64`. Integer-typed builtins are not
/// folded, since a fold here would have to reproduce their width-specific
/// wrapping.
fn fold_binary_arith(op_name: &str, a: &Constant, b: &Constant) -> Option<Constant> {
    match (op_name, a, b) {
        ("add", Constant::Float(x), Constant::Float(y)) => Some(Constant::Float(x + y)),
        ("sub", Constant::Float(x), Constant::Float(y)) => Some(Constant::Float(x - y)),
        ("mul", Constant::Float(x), Constant::Float(y)) => Some(Constant::Float(x * y)),
        ("div", Constant::Float(x), Constant::Float(y)) => Some(Constant::Float(x / y)),
        ("rem", Constant::Float(x), Constant::Float(y)) => Some(Constant::Float(x % y)),
        _ => None,
    }
}

/// Try to fold a bitwise binary operation on two constants.
fn fold_binary_bitwise(op_name: &str, a: &Constant, b: &Constant) -> Option<Constant> {
    match (op_name, a, b) {
        ("and", Constant::Int(x), Constant::Int(y)) => Some(Constant::Int(x & y)),
        ("and", Constant::Int64(x), Constant::Int64(y)) => Some(Constant::Int64(x & y)),
        ("and", Constant::UInt(x), Constant::UInt(y)) => Some(Constant::UInt(x & y)),

        ("or", Constant::Int(x), Constant::Int(y)) => Some(Constant::Int(x | y)),
        ("or", Constant::Int64(x), Constant::Int64(y)) => Some(Constant::Int64(x | y)),
        ("or", Constant::UInt(x), Constant::UInt(y)) => Some(Constant::UInt(x | y)),

        ("xor", Constant::Int(x), Constant::Int(y)) => Some(Constant::Int(x ^ y)),
        ("xor", Constant::Int64(x), Constant::Int64(y)) => Some(Constant::Int64(x ^ y)),
        ("xor", Constant::UInt(x), Constant::UInt(y)) => Some(Constant::UInt(x ^ y)),

        // The only core shift builtins are `shl_i32`/`shr_i32`: shift as a
        // 32-bit integer (count masked to 5 bits, result wrapped to i32).
        ("shl", Constant::Int(x), Constant::Int(y)) => {
            Some(Constant::Int(x.wrapping_shl(*y as u32)))
        }
        // `shl_i64`: the count is the low 6 bits of the right operand and the
        // result wraps to 64 bits.
        ("shl", Constant::Int64(x), Constant::Int64(y)) => {
            Some(Constant::Int64(x.wrapping_shl(*y as u32)))
        }
        ("shl", Constant::UInt(x), Constant::UInt(y)) => {
            Some(Constant::UInt(x.wrapping_shl(*y as u32)))
        }

        ("shr", Constant::Int(x), Constant::Int(y)) => {
            Some(Constant::Int(x.wrapping_shr(*y as u32)))
        }
        ("shr", Constant::UInt(x), Constant::UInt(y)) => {
            Some(Constant::UInt(x.wrapping_shr(*y as u32)))
        }

        // `lshr_i32`: both operands are int32 bit patterns, the count is the
        // low 5 bits of the right operand, the result is the unsigned 32-bit
        // value (`-1 >>> 0` is 4294967295, `1 >>> 32` is 1).
        ("lshr", Constant::Int(x), Constant::Int(y)) => {
            Some(Constant::UInt(u64::from((*x as u32) >> (*y as u32 & 31))))
        }

        _ => None,
    }
}

/// Absorbing-element fold for bitwise ops where only one operand is a constant.
///
/// - `x & 0`     / `0 & x`     → `0`      (zero is absorbing for integer AND)
/// - `x | -1`    / `-1 | x`    → `-1`     (-1 / all-ones is absorbing for integer OR)
///
/// Note: Bool AND/OR absorbing cases are handled by `and_bool`/`or_bool` builtins in `try_fold`.
fn fold_bitwise_absorbing(op_name: &str, known: &Constant) -> Option<Constant> {
    match (op_name, known) {
        ("and", Constant::Int(0)) => Some(Constant::Int(0)),
        ("and", Constant::Int64(0)) => Some(Constant::Int64(0)),
        ("and", Constant::UInt(0)) => Some(Constant::UInt(0)),
        ("or", Constant::Int(-1)) => Some(Constant::Int(-1)),
        ("or", Constant::Int64(-1)) => Some(Constant::Int64(-1)),
        _ => None,
    }
}

/// Try to fold a comparison of two constants.
fn fold_cmp(kind: CmpKind, a: &Constant, b: &Constant) -> Option<Constant> {
    let result = match (a, b) {
        (Constant::Int64(x), Constant::Int64(y)) => match kind {
            CmpKind::Eq => x == y,
            CmpKind::Ne => x != y,
            CmpKind::Lt => x < y,
            CmpKind::Le => x <= y,
            CmpKind::Gt => x > y,
            CmpKind::Ge => x >= y,
        },
        (Constant::Int(x), Constant::Int(y)) => match kind {
            CmpKind::Eq => x == y,
            CmpKind::Ne => x != y,
            CmpKind::Lt => x < y,
            CmpKind::Le => x <= y,
            CmpKind::Gt => x > y,
            CmpKind::Ge => x >= y,
        },
        (Constant::UInt(x), Constant::UInt(y)) => match kind {
            CmpKind::Eq => x == y,
            CmpKind::Ne => x != y,
            CmpKind::Lt => x < y,
            CmpKind::Le => x <= y,
            CmpKind::Gt => x > y,
            CmpKind::Ge => x >= y,
        },
        (Constant::Float(x), Constant::Float(y)) => match kind {
            CmpKind::Eq => x == y,
            CmpKind::Ne => x != y,
            CmpKind::Lt => x < y,
            CmpKind::Le => x <= y,
            CmpKind::Gt => x > y,
            CmpKind::Ge => x >= y,
        },
        (Constant::String(x), Constant::String(y)) => match kind {
            CmpKind::Eq => x == y,
            CmpKind::Ne => x != y,
            CmpKind::Lt => x < y,
            CmpKind::Le => x <= y,
            CmpKind::Gt => x > y,
            CmpKind::Ge => x >= y,
        },
        _ => return None,
    };
    Some(Constant::Bool(result))
}

/// The integer constant of `Type::Int(bits)` that holds the low `bits` bits of
/// `x` as a two's-complement value (the wrap of a narrowing, the sign
/// extension of a widening).
///
/// `None` for a width that has no constant (only 8, 16, 32 and 64 do).
fn fold_int_cast(x: i64, bits: u8) -> Option<Constant> {
    match bits {
        64 => Some(Constant::Int64(x)),
        8 => Some(Constant::Int(i32::from(x as i8))),
        16 => Some(Constant::Int(i32::from(x as i16))),
        32 => Some(Constant::Int(x as i32)),
        _ => None,
    }
}

/// ECMAScript `ToInt32` of a double.
fn float_to_int32(x: f64) -> i32 {
    if !x.is_finite() {
        return 0;
    }
    // The truncated value modulo 2^32, exact in f64 arithmetic.
    let wrapped = x.trunc().rem_euclid(4_294_967_296.0);
    wrapped as u32 as i32
}

/// Try to fold a cast from a constant to a target type.
fn fold_cast(c: &Constant, ty: &Type) -> Option<Constant> {
    match (c, ty) {
        // Identity: same-type coercion is always a no-op.
        (Constant::Bool(_), Type::Bool) => Some(c.clone()),
        (Constant::String(_), Type::String) => Some(c.clone()),
        // Same-family: wrap to the target width, or widen.
        (Constant::Int(x), Type::Int(bits)) => fold_int_cast(i64::from(*x), *bits),
        (Constant::Int64(x), Type::Int(bits)) => fold_int_cast(*x, *bits),
        (Constant::UInt(x), Type::UInt(bits)) => {
            let bits = *bits as u32;
            if bits >= 64 {
                Some(Constant::UInt(*x))
            } else {
                Some(Constant::UInt(*x & ((1u64 << bits) - 1)))
            }
        }
        (Constant::Float(_), Type::Float(_)) => Some(c.clone()),
        // Cross-family conversions.
        (Constant::Int(x), Type::Float(_)) => Some(Constant::Float(f64::from(*x))),
        (Constant::Int64(x), Type::Float(_)) => Some(Constant::Float(*x as f64)),
        (Constant::Int(x), Type::UInt(_)) => Some(Constant::UInt(*x as u64)),
        (Constant::UInt(x), Type::Float(_)) => Some(Constant::Float(*x as f64)),
        (Constant::UInt(x), Type::Int(bits)) => fold_int_cast(*x as i64, *bits),
        // A Float narrows to a 32-bit integer by ToInt32 (NaN and the
        // infinities are 0, otherwise the truncated value modulo 2^32). Its
        // conversion to 64 bits is not defined by the IR.
        (Constant::Float(x), Type::Int(bits)) if *bits <= 32 => {
            fold_int_cast(float_to_int32(*x).into(), *bits)
        }
        (Constant::Float(x), Type::UInt(_)) => Some(Constant::UInt(*x as u64)),
        // Conversions to/from Bool: non-zero is truthy (matches GML semantics).
        (Constant::Int(x), Type::Bool) => Some(Constant::Bool(*x != 0)),
        (Constant::Int64(x), Type::Bool) => Some(Constant::Bool(*x != 0)),
        (Constant::UInt(x), Type::Bool) => Some(Constant::Bool(*x != 0)),
        (Constant::Float(x), Type::Bool) => Some(Constant::Bool(*x != 0.0 && !x.is_nan())),
        (Constant::Bool(b), Type::Int(bits)) => fold_int_cast(i64::from(*b), *bits),
        (Constant::Bool(b), Type::UInt(_)) => Some(Constant::UInt(*b as u64)),
        (Constant::Bool(b), Type::Float(_)) => Some(Constant::Float(*b as u8 as f64)),
        _ => None,
    }
}

/// Name of a core builtin. Every core builtin is a function of the module, so
/// a missing id means the module is internally inconsistent.
fn core_builtin_name(func_names: &HashMap<FuncId, String>, fid: FuncId) -> Result<&str, CoreError> {
    func_names.get(&fid).map(String::as_str).ok_or_else(|| {
        CoreError::Project(format!(
            "constant-folding: core builtin {fid:?} has no name in the module's function table"
        ))
    })
}

/// Try to fold a single instruction given the current constant map.
/// Returns the folded constant if successful.
fn try_fold(
    op: &Op,
    consts: &HashMap<ValueId, Constant>,
    func_names: &HashMap<super::super::ir::func::FuncId, String>,
    core_builtins: &HashSet<FuncId>,
) -> Result<Option<Constant>, CoreError> {
    match op {
        // Cast
        Op::Cast(a, ty, _) => Ok(consts.get(a).and_then(|c| fold_cast(c, ty))),

        // Core builtin arithmetic/logic calls. Only callees registered by
        // `register_core_builtins` are folded: any other function (a frontend
        // runtime function or a game script) may have a name that happens to
        // match a builtin's shape and has its own semantics and side effects.
        Op::Call { func: fid, args } => {
            if !core_builtins.contains(fid) {
                return Ok(None);
            }
            let fname = core_builtin_name(func_names, *fid)?;
            Ok(fold_core_call(fname, args, consts))
        }

        _ => Ok(None),
    }
}

/// Whether `s` is a decimal number in the grammar of the `parse_f64_str` core
/// builtin: digits, optionally a `.` and digits (at least one digit in all),
/// optionally `e` or `E`, an optional sign and digits.
fn is_decimal_number(s: &str) -> bool {
    let bytes = s.as_bytes();
    let digits = |from: usize| {
        bytes[from..]
            .iter()
            .take_while(|b| b.is_ascii_digit())
            .count()
    };
    let int = digits(0);
    let mut end = int;
    let mut fraction = 0;
    if bytes.get(end) == Some(&b'.') {
        fraction = digits(end + 1);
        end += 1 + fraction;
    }
    if int + fraction == 0 {
        return false;
    }
    if matches!(bytes.get(end), Some(b'e' | b'E')) {
        end += 1;
        if matches!(bytes.get(end), Some(b'+' | b'-')) {
            end += 1;
        }
        let exponent = digits(end);
        if exponent == 0 {
            return false;
        }
        end += exponent;
    }
    end == bytes.len()
}

/// Fold a call to the core builtin named `fname`.
fn fold_core_call(
    fname: &str,
    args: &[ValueId],
    consts: &HashMap<ValueId, Constant>,
) -> Option<Constant> {
    {
        {
            // Derive the base operation name (strip type suffix, e.g. "add_f64" → "add").
            let base = fname.rsplit_once('_').map(|(b, _)| b).unwrap_or(fname);
            let is_f64 = fname.ends_with("_f64");

            // Comparison builtins — match on full name (no type suffix).
            match (fname, args) {
                ("cmp_eq", [a, b]) => return fold_cmp(CmpKind::Eq, consts.get(a)?, consts.get(b)?),
                ("cmp_ne", [a, b]) => return fold_cmp(CmpKind::Ne, consts.get(a)?, consts.get(b)?),
                ("cmp_lt", [a, b]) => return fold_cmp(CmpKind::Lt, consts.get(a)?, consts.get(b)?),
                ("cmp_le", [a, b]) => return fold_cmp(CmpKind::Le, consts.get(a)?, consts.get(b)?),
                ("cmp_ge", [a, b]) => return fold_cmp(CmpKind::Ge, consts.get(a)?, consts.get(b)?),
                ("cmp_gt", [a, b]) => return fold_cmp(CmpKind::Gt, consts.get(a)?, consts.get(b)?),
                _ => {}
            }

            match (base, args) {
                // Binary arithmetic builtins
                ("add", [a, b]) if is_f64 => {
                    fold_binary_arith("add", consts.get(a)?, consts.get(b)?)
                }
                ("sub", [a, b]) if is_f64 => {
                    fold_binary_arith("sub", consts.get(a)?, consts.get(b)?)
                }
                ("mul", [a, b]) if is_f64 => {
                    fold_binary_arith("mul", consts.get(a)?, consts.get(b)?)
                }
                ("div", [a, b]) if is_f64 => {
                    fold_binary_arith("div", consts.get(a)?, consts.get(b)?)
                }
                ("rem", [a, b]) if is_f64 => {
                    fold_binary_arith("rem", consts.get(a)?, consts.get(b)?)
                }

                // Unary negation
                ("neg", [a]) if is_f64 => match consts.get(a)? {
                    Constant::Float(x) => Some(Constant::Float(-x)),
                    _ => None,
                },

                // Binary bitwise builtins
                ("bitand", [a, b]) => {
                    if let (Some(ca), Some(cb)) = (consts.get(a), consts.get(b)) {
                        fold_binary_bitwise("and", ca, cb)
                            .or_else(|| fold_bitwise_absorbing("and", ca))
                            .or_else(|| fold_bitwise_absorbing("and", cb))
                    } else if let Some(ca) = consts.get(a) {
                        fold_bitwise_absorbing("and", ca)
                    } else if let Some(cb) = consts.get(b) {
                        fold_bitwise_absorbing("and", cb)
                    } else {
                        None
                    }
                }
                ("bitor", [a, b]) => {
                    if let (Some(ca), Some(cb)) = (consts.get(a), consts.get(b)) {
                        fold_binary_bitwise("or", ca, cb)
                            .or_else(|| fold_bitwise_absorbing("or", ca))
                            .or_else(|| fold_bitwise_absorbing("or", cb))
                    } else if let Some(ca) = consts.get(a) {
                        fold_bitwise_absorbing("or", ca)
                    } else if let Some(cb) = consts.get(b) {
                        fold_bitwise_absorbing("or", cb)
                    } else {
                        None
                    }
                }
                ("bitxor", [a, b]) => fold_binary_bitwise("xor", consts.get(a)?, consts.get(b)?),
                ("shl", [a, b]) => fold_binary_bitwise("shl", consts.get(a)?, consts.get(b)?),
                ("shr", [a, b]) => fold_binary_bitwise("shr", consts.get(a)?, consts.get(b)?),
                ("lshr", [a, b]) => fold_binary_bitwise("lshr", consts.get(a)?, consts.get(b)?),

                // Unary bitwise not
                ("bitnot", [a]) => {
                    let c = consts.get(a)?;
                    match c {
                        Constant::Int(x) => Some(Constant::Int(!x)),
                        Constant::Int64(x) => Some(Constant::Int64(!x)),
                        Constant::UInt(x) => Some(Constant::UInt(!x)),
                        _ => None,
                    }
                }

                // Logical not — folds Bool, Int, UInt, Float, and String using JS truthiness.
                ("not", [a]) => match consts.get(a)? {
                    Constant::Bool(v) => Some(Constant::Bool(!v)),
                    Constant::Int(v) => Some(Constant::Bool(*v == 0)),
                    Constant::Int64(v) => Some(Constant::Bool(*v == 0)),
                    Constant::UInt(v) => Some(Constant::Bool(*v == 0)),
                    Constant::Float(v) => Some(Constant::Bool(*v == 0.0)),
                    Constant::String(s) => Some(Constant::Bool(s.is_empty())),
                    Constant::Null => Some(Constant::Bool(true)),
                },

                // String primitives on a constant of ASCII characters only (what a
                // unit is in any other string is the backend's). A position
                // outside the primitive's domain is not folded.
                ("string_length", [s]) => match consts.get(s)? {
                    Constant::String(s) if s.is_ascii() => {
                        i32::try_from(s.len()).ok().map(Constant::Int)
                    }
                    _ => None,
                },
                ("string_code_unit_at", [s, i]) => match (consts.get(s)?, consts.get(i)?) {
                    (Constant::String(s), Constant::Int(i)) if s.is_ascii() => {
                        let i = usize::try_from(*i).ok()?;
                        s.as_bytes().get(i).map(|b| Constant::Int(i32::from(*b)))
                    }
                    _ => None,
                },
                ("string_slice", [s, start, end]) => {
                    match (consts.get(s)?, consts.get(start)?, consts.get(end)?) {
                        (Constant::String(s), Constant::Int(start), Constant::Int(end))
                            if s.is_ascii() =>
                        {
                            let start = usize::try_from(*start).ok()?;
                            let end = usize::try_from(*end).ok()?;
                            s.get(start..end).map(|t| Constant::String(t.to_string()))
                        }
                        _ => None,
                    }
                }
                // The decimal number of `parse_f64_str`'s grammar, read by Rust's
                // `str::parse`, which rounds to the nearest `f64` (ties to even).
                ("parse_f64", [s]) => match consts.get(s)? {
                    Constant::String(s) if is_decimal_number(s) => {
                        s.parse::<f64>().ok().map(Constant::Float)
                    }
                    _ => None,
                },

                // Boolean AND/OR: short-circuit absorbing elements, then full fold.
                ("and", [a, b]) => match (consts.get(a), consts.get(b)) {
                    (Some(Constant::Bool(false)), _) | (_, Some(Constant::Bool(false))) => {
                        Some(Constant::Bool(false))
                    }
                    (Some(Constant::Bool(x)), Some(Constant::Bool(y))) => {
                        Some(Constant::Bool(*x && *y))
                    }
                    (Some(Constant::Bool(true)), _) | (_, Some(Constant::Bool(true))) => None,
                    _ => None,
                },
                ("or", [a, b]) => match (consts.get(a), consts.get(b)) {
                    (Some(Constant::Bool(true)), _) | (_, Some(Constant::Bool(true))) => {
                        Some(Constant::Bool(true))
                    }
                    (Some(Constant::Bool(x)), Some(Constant::Bool(y))) => {
                        Some(Constant::Bool(*x || *y))
                    }
                    (Some(Constant::Bool(false)), _) | (_, Some(Constant::Bool(false))) => None,
                    _ => None,
                },

                _ => None,
            }
        }
    }
}

/// Peephole: rewrite `not_bool(cmp_*(a, b))` → `cmp_inv(a, b)`, when the
/// inversion is exact for the operand types ([`CmpKind::inverse_is_exact`]).
///
/// This turns `!(x >= 1)` into `x < 1` at the IR level, so the emitter
/// doesn't need to handle comparison flipping as a syntax transformation.
fn fold_not_cmp(
    func: &mut Function,
    func_names: &HashMap<super::super::ir::func::FuncId, String>,
    core_builtins: &HashSet<FuncId>,
) -> Result<bool, CoreError> {
    // Build name→FuncId map for the inverse cmp builtins.
    let mut name_to_fid: HashMap<&str, FuncId> = HashMap::new();
    for (fid, name) in func_names
        .iter()
        .filter(|(f, _)| core_builtins.contains(f))
        .map(|(&f, n)| (f, n.as_str()))
    {
        if matches!(
            name,
            "cmp_eq" | "cmp_ne" | "cmp_lt" | "cmp_le" | "cmp_ge" | "cmp_gt"
        ) {
            name_to_fid.insert(name, fid);
        }
    }

    // Map from ValueId → (inverse_name, lhs, rhs) for all cmp_* calls.
    let mut cmp_defs: HashMap<ValueId, (&'static str, ValueId, ValueId)> = HashMap::new();
    for (_, inst) in func.insts.iter() {
        if let (Op::Call { func: fid, args }, Some(result)) = (&inst.op, inst.result) {
            if !core_builtins.contains(fid) {
                continue;
            }
            let fname = core_builtin_name(func_names, *fid)?;
            let inv = match fname {
                "cmp_eq" => "cmp_ne",
                "cmp_ne" => "cmp_eq",
                "cmp_lt" => "cmp_ge",
                "cmp_ge" => "cmp_lt",
                "cmp_gt" => "cmp_le",
                "cmp_le" => "cmp_gt",
                _ => continue,
            };
            // Flipping an ordered comparison is only equivalent to negation
            // for totally ordered operands (not NaN/undefined).
            let exact = CmpKind::from_builtin_name(fname).is_some_and(|k| {
                args.len() == 2
                    && k.inverse_is_exact(&func.value_types[args[0]], &func.value_types[args[1]])
            });
            if exact {
                cmp_defs.insert(result, (inv, args[0], args[1]));
            }
        }
    }

    let mut updates: Vec<(InstId, FuncId, ValueId, ValueId)> = Vec::new();
    for inst_id in func.insts.keys() {
        let inst = &func.insts[inst_id];
        // Match not_bool(inner) — the canonical not-of-cmp pattern.
        if let Op::Call { func: fid, args } = &inst.op {
            if !core_builtins.contains(fid) {
                continue;
            }
            if core_builtin_name(func_names, *fid)? == "not_bool" && args.len() == 1 {
                if let Some(&(inv_name, a, b)) = cmp_defs.get(&args[0]) {
                    if let Some(&inv_fid) = name_to_fid.get(inv_name) {
                        updates.push((inst_id, inv_fid, a, b));
                    }
                }
            }
        }
    }

    let changed = !updates.is_empty();
    for (inst_id, inv_fid, a, b) in updates {
        func.insts[inst_id].op = Op::Call {
            func: inv_fid,
            args: vec![a, b],
        };
    }
    Ok(changed)
}

/// Run constant folding on a single function. Returns true if any changes were made.
fn fold_function(
    func: &mut Function,
    func_names: &HashMap<super::super::ir::func::FuncId, String>,
    core_builtins: &HashSet<FuncId>,
) -> Result<bool, CoreError> {
    let mut any_changed = false;

    loop {
        let consts = build_const_map(func);
        let mut changed = false;

        // Collect updates: (InstId, result ValueId, folded Constant, its type)
        let mut updates: Vec<(InstId, ValueId, Constant, Type)> = Vec::new();
        for inst_id in func.insts.keys() {
            let inst = &func.insts[inst_id];
            let Some(result) = inst.result else { continue };
            // Skip instructions that are already constants.
            if matches!(&inst.op, Op::Const(_)) {
                continue;
            }
            let Some(folded) = try_fold(&inst.op, &consts, func_names, core_builtins)? else {
                continue;
            };
            // Folding must not change the type its uses were built for: a
            // `UInt(32)` result stays one although `Constant::ty` says 64
            // bits. A constant that is not of the recorded type is not the
            // operation's result, so the operation is left as it is.
            let recorded = &func.value_types[result];
            let ty = if folded.has_type(recorded) {
                recorded.clone()
            } else if matches!(recorded, Type::InferVar(_) | Type::Value) {
                folded.ty()
            } else {
                continue;
            };
            updates.push((inst_id, result, folded, ty));
        }

        for (inst_id, result, constant, ty) in updates {
            func.insts[inst_id].op = Op::Const(constant);
            func.value_types[result] = ty;
            changed = true;
        }

        if !changed {
            break;
        }
        any_changed = true;
    }

    // Peephole: Not(Cmp) → Cmp(inverse). Runs after constant folding
    // since it doesn't create new folding opportunities.
    any_changed |= fold_not_cmp(func, func_names, core_builtins)?;

    // Fold BrIf with a constant condition → unconditional Br.
    any_changed |= fold_brif_constants(func);

    Ok(any_changed)
}

/// JavaScript-style truthiness for IR constants.
///
/// Returns `Some(true)` if the constant is always truthy, `Some(false)` if
/// always falsy, or `None` if undetermined.
fn is_constant_truthy(c: &Constant) -> Option<bool> {
    match c {
        Constant::Bool(b) => Some(*b),
        Constant::Int(x) => Some(*x != 0),
        Constant::Int64(x) => Some(*x != 0),
        Constant::UInt(x) => Some(*x != 0),
        Constant::Float(x) => Some(*x != 0.0 && !x.is_nan()),
        Constant::String(s) => Some(!s.is_empty()),
        Constant::Null => Some(false),
    }
}

/// Fold `BrIf(const_cond, then, else)` → `Br(then)` or `Br(else)`.
///
/// Runs iteratively: each iteration rebuilds the const map (with reachability
/// filtering) so that blocks made unreachable by a previous fold don't prevent
/// subsequent block-param propagation.  The resulting dead branches are pruned
/// by DCE.
fn fold_brif_constants(func: &mut Function) -> bool {
    let mut any_changed = false;
    loop {
        let consts = build_const_map(func);

        let updates: Vec<(BlockId, Terminator)> = func
            .blocks
            .keys()
            .filter_map(|block_id| {
                if let Terminator::BrIf {
                    cond,
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                } = &func.blocks[block_id].terminator
                {
                    let c = consts.get(cond)?;
                    let truthy = is_constant_truthy(c)?;
                    let new_term = if truthy {
                        Terminator::Br {
                            target: *then_target,
                            args: then_args.clone(),
                        }
                    } else {
                        Terminator::Br {
                            target: *else_target,
                            args: else_args.clone(),
                        }
                    };
                    Some((block_id, new_term))
                } else {
                    None
                }
            })
            .collect();

        if updates.is_empty() {
            break;
        }
        for (block_id, new_term) in updates {
            func.blocks[block_id].terminator = new_term;
        }
        any_changed = true;
    }
    any_changed
}

impl Transform for ConstantFolding {
    fn name(&self) -> &str {
        "constant-folding"
    }

    fn apply(
        &self,
        mut module: Module,
        dirty: Option<&HashSet<FuncId>>,
    ) -> Result<TransformResult, CoreError> {
        // Build FuncId → name map for const_fold's name-based dispatch.
        let func_names: HashMap<FuncId, String> = module
            .functions
            .keys()
            .map(|fid| (fid, module.func_name(fid).to_string()))
            .collect();

        let mut changed_funcs: HashSet<FuncId> = HashSet::new();
        for func_id in module.functions.keys().collect::<Vec<_>>() {
            if dirty.is_some_and(|d| !d.contains(&func_id)) {
                continue;
            }
            if fold_function(
                &mut module.functions[func_id],
                &func_names,
                &module.core_builtin_fids,
            )? {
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
    use crate::ir::ty::FunctionSig;
    use crate::ir::TypeVarAllocator;
    use crate::ir::Visibility;

    fn apply_fold(func: crate::ir::Function) -> (crate::ir::Function, crate::ir::Module) {
        let mut mb = ModuleBuilder::new("test");
        let fid = mb.add_function(func).unwrap();
        let module = mb.build();
        let result = ConstantFolding.apply(module, None).unwrap();
        let func = result.module.functions[fid].clone();
        (func, result.module)
    }

    /// Create a `FunctionBuilder` with the core builtin registry pre-installed,
    /// so arithmetic helpers (`add`, `sub`, `not`, etc.) can resolve their callees.
    fn fb_with_registry(name: &str, sig: FunctionSig) -> FunctionBuilder {
        let mb = ModuleBuilder::new("test");
        let registry = mb.runtime_registry().clone();
        let mut fb = FunctionBuilder::new(name, sig, Visibility::Private, &TypeVarAllocator::new());
        fb.set_registry(registry);
        fb
    }

    /// Find the instruction that produces a given value.
    fn find_inst_for(func: &crate::ir::Function, value: ValueId) -> &crate::ir::Inst {
        func.insts
            .iter()
            .find(|(_, inst)| inst.result == Some(value))
            .map(|(_, inst)| inst)
            .expect("no instruction produces this value")
    }

    /// when their names look like builtin names (`add_x`, `string_upper`).
    #[test]
    fn non_core_builtin_lookalikes_not_folded() {
        let mut mb = ModuleBuilder::new("test");
        let add_x = mb
            .add_function(
                FunctionBuilder::new(
                    "add_x",
                    FunctionSig {
                        params: vec![Type::Int(64), Type::Int(64)],
                        return_ty: Type::Int(64),
                        ..Default::default()
                    },
                    Visibility::Public,
                    &TypeVarAllocator::new(),
                )
                .build(),
            )
            .unwrap();
        let string_upper = mb
            .add_function(
                FunctionBuilder::new(
                    "string_upper",
                    FunctionSig {
                        params: vec![Type::String],
                        return_ty: Type::String,
                        ..Default::default()
                    },
                    Visibility::Public,
                    &TypeVarAllocator::new(),
                )
                .build(),
            )
            .unwrap();
        let mut fb = FunctionBuilder::new(
            "caller",
            FunctionSig {
                params: vec![],
                return_ty: Type::String,
                ..Default::default()
            },
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let a = fb.const_int64(2);
        let b = fb.const_int64(3);
        let sum = fb.call(add_x, &[a, b], Type::Int(64));
        let s = fb.const_string("abc");
        let up = fb.call(string_upper, &[s], Type::String);
        fb.ret(Some(up));
        let caller = mb.add_function(fb.build()).unwrap();
        let module = ConstantFolding.apply(mb.build(), None).unwrap().module;
        let func = &module.functions[caller];
        assert!(matches!(find_inst_for(func, sum).op, Op::Call { .. }));
        assert!(matches!(find_inst_for(func, up).op, Op::Call { .. }));
    }

    /// `1.5 * 2.0` folds to `Float(3.0)`.
    #[test]
    fn float_arithmetic() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_float(1.5);
        let b = fb.const_float(2.0);
        let product = fb.mul(a, b).unwrap();
        fb.ret(Some(product));

        let (func, _module) = apply_fold(fb.build());
        assert!(
            matches!(&find_inst_for(&func, product).op, Op::Const(Constant::Float(f)) if *f == 3.0)
        );
    }

    /// `5 < 10` folds to `Bool(true)`.
    #[test]
    fn comparison() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_int64(5);
        let b = fb.const_int64(10);
        let cmp = fb.cmp(CmpKind::Lt, a, b);
        fb.ret(Some(cmp));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, cmp).op,
            Op::Const(Constant::Bool(true))
        ));
    }

    /// `not(true)` folds to `Bool(false)`.
    #[test]
    fn logical_not() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_bool(true);
        let result = fb.not(a);
        fb.ret(Some(result));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, result).op,
            Op::Const(Constant::Bool(false))
        ));
    }

    /// `param + 3` stays unfolded (non-constant operand).
    #[test]
    fn non_constant_operand() {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let param = fb.param(0);
        let b = fb.const_float(3.0);
        let sum = fb.add(param, b).unwrap();
        fb.ret(Some(sum));

        let (func, module) = apply_fold(fb.build());
        let inst = find_inst_for(&func, sum);
        assert!(
            matches!(&inst.op, Op::Call { func: fid, .. } if module.func_name(*fid).starts_with("add_")),
            "expected add builtin call, got {:?}",
            &inst.op
        );
    }

    /// `neg(42.0)` folds to `Float(-42.0)`.
    #[test]
    fn negation() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_float(42.0);
        let result = fb.neg(a).unwrap();
        fb.ret(Some(result));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, result).op,
            Op::Const(Constant::Float(-42.0))
        ));
    }

    /// `not_bool(cmp_ge(param, 1))` folds to `cmp_lt(param, 1)`.
    #[test]
    fn not_cmp_folds_to_inverse() {
        let sig = FunctionSig {
            params: vec![Type::Int(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let param = fb.param(0);
        let one = fb.const_int64(1);
        let cmp = fb.cmp(CmpKind::Ge, param, one);
        let result = fb.not(cmp);
        fb.ret(Some(result));

        let (func, module) = apply_fold(fb.build());
        let inst = find_inst_for(&func, result);
        assert!(
            matches!(&inst.op, Op::Call { func: fid, args }
                if module.func_name(*fid) == "cmp_lt"
                    && args.len() == 2
                    && args[0] == param
                    && args[1] == one),
            "expected cmp_lt(param, 1), got {:?}",
            inst.op
        );
    }

    /// `not_bool(cmp_ge(x, 1.0))` with a float `x` is not rewritten to
    /// `cmp_lt(x, 1.0)`: for NaN the negation is true but `cmp_lt` is false.
    /// `cmp_eq`/`cmp_ne` are still inverted.
    #[test]
    fn not_cmp_float_ordered_not_inverted() {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let param = fb.param(0);
        let one = fb.const_float(1.0);
        let ge = fb.cmp(CmpKind::Ge, param, one);
        let not_ge = fb.not(ge);
        let eq = fb.cmp(CmpKind::Eq, param, one);
        let not_eq = fb.not(eq);
        let both = fb.bool_and(not_ge, not_eq);
        fb.ret(Some(both));

        let (func, module) = apply_fold(fb.build());
        let name_of = |v| match &find_inst_for(&func, v).op {
            Op::Call { func: fid, .. } => module.func_name(*fid).to_string(),
            other => panic!("expected a call, got {other:?}"),
        };
        assert_eq!(name_of(not_ge), "not_bool");
        assert_eq!(name_of(not_eq), "cmp_ne");
    }

    /// `shl_i32` folds as a 32-bit shift: the count is masked to 5 bits and
    /// the result wraps (`1 << 31` is `-2^31`, `1 << 32` is `1`).
    #[test]
    fn shl_i32_folds_with_32_bit_semantics() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(32),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let one = fb.const_int(1);
        let c31 = fb.const_int(31);
        let c32 = fb.const_int(32);
        let a = fb.shl(one, c31);
        let b = fb.shl(one, c32);
        let sum = fb.bit_or(a, b);
        fb.ret(Some(sum));
        let (func, _) = apply_fold(fb.build());
        assert!(matches!(
            find_inst_for(&func, a).op,
            Op::Const(Constant::Int(-2147483648))
        ));
        assert!(matches!(
            find_inst_for(&func, b).op,
            Op::Const(Constant::Int(1))
        ));
    }

    /// `lshr_i32` folds as an unsigned 32-bit shift: operands are int32 bit
    /// patterns, the count is masked to 5 bits and the result is unsigned
    /// (`-1 >>> 0` is 4294967295, `1 >>> 32` is 1, `-8 >>> 28` is 15).
    #[test]
    fn lshr_i32_folds_with_unsigned_32_bit_semantics() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::UInt(32),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let m1 = fb.const_int(-1);
        let m8 = fb.const_int(-8);
        let one = fb.const_int(1);
        let c0 = fb.const_int(0);
        let c28 = fb.const_int(28);
        let c32 = fb.const_int(32);
        let a = fb.ushr(m1, c0);
        let b = fb.ushr(one, c32);
        let c = fb.ushr(m8, c28);
        fb.ret(Some(a));
        let (func, _) = apply_fold(fb.build());
        assert!(matches!(
            find_inst_for(&func, a).op,
            Op::Const(Constant::UInt(4294967295))
        ));
        assert!(matches!(
            find_inst_for(&func, b).op,
            Op::Const(Constant::UInt(1))
        ));
        assert!(matches!(
            find_inst_for(&func, c).op,
            Op::Const(Constant::UInt(15))
        ));
    }

    #[test]
    fn folding_keeps_the_recorded_type() {
        let sig = FunctionSig {
            return_ty: Type::UInt(32),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let one = fb.const_int(1);
        let shifted = fb.ushr(one, one);
        fb.ret(Some(shifted));
        let (func, _) = apply_fold(fb.build());
        assert!(matches!(
            find_inst_for(&func, shifted).op,
            Op::Const(Constant::UInt(0))
        ));
        assert_eq!(func.value_types[shifted], Type::UInt(32));
    }

    /// Folding would replace the ill-typed call by a well-typed constant, and
    /// the type checker would not see it.
    #[test]
    fn a_result_of_another_type_is_not_folded() {
        let mut fb = fb_with_registry("test", FunctionSig::default());
        let one = fb.const_float(1.0);
        let sum = fb
            .try_call_named("add_f64", &[one, one], Type::String)
            .unwrap();
        fb.ret(None);
        let (func, _) = apply_fold(fb.build());
        assert!(matches!(find_inst_for(&func, sum).op, Op::Call { .. }));
        assert_eq!(func.value_types[sum], Type::String);
    }

    /// A block param receiving `0.0` on one edge and `-0.0` on the other is
    /// not a constant.
    #[test]
    fn signed_zero_block_param_not_constant() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let cond = fb.param(0);
        let then_b = fb.create_block();
        let else_b = fb.create_block();
        let (merge, merge_params) = fb.create_block_with_params(&[Type::Float(64)]);
        fb.br_if(cond, then_b, &[], else_b, &[]).unwrap();
        fb.switch_to_block(then_b);
        let pos = fb.const_float(0.0);
        fb.br(merge, &[pos]).unwrap();
        fb.switch_to_block(else_b);
        let neg = fb.const_float(-0.0);
        fb.br(merge, &[neg]).unwrap();
        fb.switch_to_block(merge);
        let one = fb.const_float(1.0);
        let q = fb.div(one, merge_params[0]).unwrap();
        fb.ret(Some(q));
        let (func, _) = apply_fold(fb.build());
        assert!(matches!(find_inst_for(&func, q).op, Op::Call { .. }));
    }

    // ---- Identity & idempotency tests ----

    /// No constants in arithmetic → nothing to fold, changed == false.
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
        let result = ConstantFolding.apply(module, None).unwrap();
        assert!(!result.changed);
    }

    /// Folding is idempotent: second apply reports no change.
    #[test]
    fn idempotent_after_transform() {
        use crate::transforms::util::test_helpers::assert_idempotent;
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_float(2.0);
        let b = fb.const_float(3.0);
        let sum = fb.add(a, b).unwrap();
        fb.ret(Some(sum));
        assert_idempotent(&ConstantFolding, fb.build());
    }

    /// `0xFF & 0x0F` folds to `Int(15)`.
    #[test]
    fn bitwise_and() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Int(32),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_int(0xFF);
        let b = fb.const_int(0x0F);
        let result = fb.bit_and(a, b);
        fb.ret(Some(result));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, result).op,
            Op::Const(Constant::Int(15))
        ));
    }

    /// `param && false` folds to `Bool(false)` (absorbing element).
    /// This covers GML `&&` patterns like `condition && isstaticok()` where
    /// `isstaticok()` always produces `Bool(false)`.
    #[test]
    fn bool_and_absorbing_false() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let param = fb.param(0);
        let b = fb.const_bool(false);
        let result = fb.bool_and(param, b);
        fb.ret(Some(result));

        let (func, _module) = apply_fold(fb.build());
        assert!(
            matches!(
                &find_inst_for(&func, result).op,
                Op::Const(Constant::Bool(false))
            ),
            "expected BoolAnd(param, false) to fold to Bool(false)"
        );
    }

    /// `false && param` folds to `Bool(false)` (absorbing element, commutative).
    #[test]
    fn bool_and_absorbing_false_lhs() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let param = fb.param(0);
        let a = fb.const_bool(false);
        let result = fb.bool_and(a, param);
        fb.ret(Some(result));

        let (func, _module) = apply_fold(fb.build());
        assert!(
            matches!(
                &find_inst_for(&func, result).op,
                Op::Const(Constant::Bool(false))
            ),
            "expected BoolAnd(false, param) to fold to Bool(false)"
        );
    }

    /// `param || true` folds to `Bool(true)` (absorbing element for OR).
    #[test]
    fn bool_or_absorbing_true() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let param = fb.param(0);
        let b = fb.const_bool(true);
        let result = fb.bool_or(param, b);
        fb.ret(Some(result));

        let (func, _module) = apply_fold(fb.build());
        assert!(
            matches!(
                &find_inst_for(&func, result).op,
                Op::Const(Constant::Bool(true))
            ),
            "expected BoolOr(param, true) to fold to Bool(true)"
        );
    }

    // ---- Edge case tests ----

    /// Void function with no arithmetic — nothing to fold.
    #[test]
    fn void_function_no_fold() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        fb.ret(None);

        let mut mb = ModuleBuilder::new("test");
        mb.add_function(fb.build()).unwrap();
        let module = mb.build();
        let result = ConstantFolding.apply(module, None).unwrap();
        assert!(!result.changed);
    }

    /// Constants in different blocks all fold.
    #[test]
    fn fold_in_multi_block() {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let cond = fb.param(0);
        let then_block = fb.create_block();
        let else_block = fb.create_block();
        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        fb.switch_to_block(then_block);
        let a = fb.const_float(2.0);
        let b = fb.const_float(3.0);
        let sum = fb.add(a, b).unwrap();
        fb.ret(Some(sum));

        fb.switch_to_block(else_block);
        let c = fb.const_float(10.0);
        let d = fb.const_float(20.0);
        let product = fb.mul(c, d).unwrap();
        fb.ret(Some(product));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, sum).op,
            Op::Const(Constant::Float(5.0))
        ));
        assert!(matches!(
            &find_inst_for(&func, product).op,
            Op::Const(Constant::Float(200.0))
        ));
    }

    /// Chained fold: `(1+2) * 3` folds to `9.0` in one pass via fixpoint.
    #[test]
    fn chained_fold() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let a = fb.const_float(1.0);
        let b = fb.const_float(2.0);
        let sum = fb.add(a, b).unwrap();
        let c = fb.const_float(3.0);
        let product = fb.mul(sum, c).unwrap();
        fb.ret(Some(product));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, product).op,
            Op::Const(Constant::Float(9.0))
        ));
    }

    // ---- Adversarial tests ----

    /// Same constant used in foldable and non-foldable contexts.
    #[test]
    fn shared_constant_folded_and_used() {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let param = fb.param(0);
        let c = fb.const_float(5.0);
        let fold_me = fb.add(c, c).unwrap(); // foldable: 5+5=10
        let keep_me = fb.add(param, c).unwrap(); // not foldable: param+5
        let result = fb.add(fold_me, keep_me).unwrap();
        fb.ret(Some(result));

        let (func, module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, fold_me).op,
            Op::Const(Constant::Float(10.0))
        ));
        let keep_inst = find_inst_for(&func, keep_me);
        assert!(
            matches!(&keep_inst.op, Op::Call { func: fid, .. } if module.func_name(*fid).starts_with("add_")),
            "expected add builtin call, got {:?}",
            &keep_inst.op
        );
    }

    #[test]
    fn float_nan_propagation() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let nan = fb.const_float(f64::NAN);
        let one = fb.const_float(1.0);
        let sum = fb.add(nan, one).unwrap();
        fb.ret(Some(sum));

        let (func, _module) = apply_fold(fb.build());
        if let Op::Const(Constant::Float(v)) = &find_inst_for(&func, sum).op {
            assert!(v.is_nan(), "NaN + 1.0 should be NaN");
        } else {
            panic!("expected float constant");
        }
    }

    /// Deeply chained folds: 10-deep chain folds completely.
    #[test]
    fn deeply_chained_folds() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let mut acc = fb.const_float(0.0);
        for i in 1..=10 {
            let c = fb.const_float(i as f64);
            acc = fb.add(acc, c).unwrap();
        }
        fb.ret(Some(acc));

        let (func, _module) = apply_fold(fb.build());
        // 0+1+2+...+10 = 55
        assert!(matches!(
            &find_inst_for(&func, acc).op,
            Op::Const(Constant::Float(55.0))
        ));
    }

    /// `Not(Int(16777215))` folds to `Bool(false)` (truthiness: non-zero → truthy → !truthy = false).
    #[test]
    fn not_int_folds_to_bool() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let c = fb.const_int64(16777215);
        let n = fb.not(c);
        fb.ret(Some(n));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, n).op,
            Op::Const(Constant::Bool(false))
        ));
    }

    /// `Not(Int(0))` folds to `Bool(true)` (0 is falsy).
    #[test]
    fn not_zero_folds_to_true() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let c = fb.const_int64(0);
        let n = fb.not(c);
        fb.ret(Some(n));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, n).op,
            Op::Const(Constant::Bool(true))
        ));
    }

    /// `Not(Not(Int(42)))` folds to `Bool(true)` (double negation of truthy).
    #[test]
    fn double_not_int_folds_to_bool() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let c = fb.const_int64(42);
        let n1 = fb.not(c);
        let n2 = fb.not(n1);
        fb.ret(Some(n2));

        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, n2).op,
            Op::Const(Constant::Bool(true))
        ));
    }

    /// Fold one instruction built by `build` over `args` and return the constant.
    fn folded(ret: Type, build: impl FnOnce(&mut FunctionBuilder) -> ValueId) -> Constant {
        let sig = FunctionSig {
            params: vec![],
            return_ty: ret,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let result = build(&mut fb);
        fb.ret(Some(result));
        let (func, _module) = apply_fold(fb.build());
        match &find_inst_for(&func, result).op {
            Op::Const(c) => c.clone(),
            other => panic!("not folded: {other:?}"),
        }
    }

    fn call64(fb: &mut FunctionBuilder, name: &str, args: &[ValueId]) -> ValueId {
        fb.try_call_named(name, args, Type::Int(64)).unwrap()
    }

    /// The 64-bit builtins fold in all 64 bits, with the result an `Int64`.
    #[test]
    fn int64_bitwise_folds_in_64_bits() {
        let x = 0x1234_5678_9ABC_DEF0_i64;
        let y = 0x00FF_00FF_00FF_00FF_i64;
        for (name, expected) in [
            ("bitand_i64", x & y),
            ("bitor_i64", x | y),
            ("bitxor_i64", x ^ y),
        ] {
            let c = folded(Type::Int(64), |fb| {
                let a = fb.const_int64(x);
                let b = fb.const_int64(y);
                call64(fb, name, &[a, b])
            });
            assert_eq!(c, Constant::Int64(expected), "{name}");
        }
        let c = folded(Type::Int(64), |fb| {
            let a = fb.const_int64(x);
            call64(fb, "bitnot_i64", &[a])
        });
        assert_eq!(c, Constant::Int64(!x));
        // Absorbing elements keep the 64-bit type.
        let c = folded(Type::Int(64), |fb| {
            let zero = fb.const_int64(0);
            let a = fb.const_int64(x);
            call64(fb, "bitand_i64", &[a, zero])
        });
        assert_eq!(c, Constant::Int64(0));
    }

    /// `shl_i64` masks the count to 6 bits (a negative count too) and wraps.
    #[test]
    fn int64_shl_masks_the_count_and_wraps() {
        for (value, count, expected) in [
            (1_i64, 63_i64, i64::MIN),
            (1, 64, 1),
            (1, -1, i64::MIN),
            (3, 62, 3_i64.wrapping_shl(62)),
            (1, 40, 1 << 40),
        ] {
            let c = folded(Type::Int(64), |fb| {
                let a = fb.const_int64(value);
                let b = fb.const_int64(count);
                call64(fb, "shl_i64", &[a, b])
            });
            assert_eq!(c, Constant::Int64(expected), "{value} << {count}");
        }
    }

    /// Conversions between the integer widths wrap to the target width.
    #[test]
    fn integer_casts_wrap_to_the_target_width() {
        let cast = |c: Constant, ty: Type| fold_cast(&c, &ty);
        assert_eq!(
            cast(Constant::Int(-1), Type::Int(64)),
            Some(Constant::Int64(-1))
        );
        assert_eq!(
            cast(Constant::Int64(0x1_8000_0000), Type::Int(32)),
            Some(Constant::Int(i32::MIN))
        );
        assert_eq!(
            cast(Constant::Int64(0x1_0000_0001), Type::Int(32)),
            Some(Constant::Int(1))
        );
        assert_eq!(
            cast(Constant::Int(0x1_8000_i32), Type::Int(16)),
            Some(Constant::Int(i32::from(0x1_8000_i32 as i16)))
        );
        assert_eq!(
            cast(Constant::Int64(i64::MAX), Type::Float(64)),
            Some(Constant::Float(i64::MAX as f64))
        );
        assert_eq!(
            cast(Constant::Int64(0), Type::Bool),
            Some(Constant::Bool(false))
        );
        // A Float narrows by ToInt32; its conversion to 64 bits is undefined.
        assert_eq!(
            cast(Constant::Float(3_000_000_000.0), Type::Int(32)),
            Some(Constant::Int(-1_294_967_296))
        );
        assert_eq!(
            cast(Constant::Float(f64::NAN), Type::Int(32)),
            Some(Constant::Int(0))
        );
        assert_eq!(
            cast(Constant::Float(-1.9), Type::Int(32)),
            Some(Constant::Int(-1))
        );
        assert_eq!(cast(Constant::Float(1.0), Type::Int(64)), None);
    }

    /// `Constant::Int` is a 32-bit and `Constant::Int64` a 64-bit integer.
    #[test]
    fn integer_constants_have_their_width_as_type() {
        assert_eq!(Constant::Int(1).ty(), Type::Int(32));
        assert_eq!(Constant::Int64(1).ty(), Type::Int(64));
    }

    /// The string primitives fold on a constant of ASCII characters; a position
    /// outside their domain, or a string with another character, stays a call.
    #[test]
    fn string_primitives_fold_on_ascii_constants() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::String,
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let s = fb.const_string("0123456789");
        let two = fb.const_int(2);
        let five = fb.const_int(5);
        let eleven = fb.const_int(11);
        let length = fb
            .try_call_named("string_length_str", &[s], Type::Int(32))
            .unwrap();
        let unit = fb
            .try_call_named("string_code_unit_at_str", &[s, two], Type::Int(32))
            .unwrap();
        let slice = fb
            .try_call_named("string_slice_str", &[s, two, five], Type::String)
            .unwrap();
        let outside = fb
            .try_call_named("string_slice_str", &[s, two, eleven], Type::String)
            .unwrap();
        let wide = fb.const_string("é");
        let wide_length = fb
            .try_call_named("string_length_str", &[wide], Type::Int(32))
            .unwrap();
        fb.ret(Some(slice));
        let (func, _module) = apply_fold(fb.build());
        assert!(matches!(
            &find_inst_for(&func, length).op,
            Op::Const(Constant::Int(10))
        ));
        assert!(matches!(
            &find_inst_for(&func, unit).op,
            Op::Const(Constant::Int(50))
        ));
        assert!(
            matches!(&find_inst_for(&func, slice).op, Op::Const(Constant::String(t)) if t == "234")
        );
        assert!(matches!(&find_inst_for(&func, outside).op, Op::Call { .. }));
        assert!(matches!(
            &find_inst_for(&func, wide_length).op,
            Op::Call { .. }
        ));
    }

    /// `parse_f64_str` folds on a decimal number of its grammar, and only on one.
    #[test]
    fn parse_f64_folds_on_the_decimal_grammar() {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = fb_with_registry("test", sig);
        let mut parsed = |text: &str| {
            let s = fb.const_string(text);
            fb.try_call_named("parse_f64_str", &[s], Type::Float(64))
                .unwrap()
        };
        let cases = [
            ("1.5e3", Some(1500.0)),
            (".5", Some(0.5)),
            ("5.", Some(5.0)),
            ("1E-2", Some(0.01)),
            (".", None),
            ("e3", None),
            ("1e", None),
            ("1e+", None),
            ("0x10", None),
            ("inf", None),
            ("-1", None),
            (" 1", None),
        ];
        let values: Vec<_> = cases.iter().map(|(text, _)| parsed(text)).collect();
        fb.ret(Some(values[0]));
        let (func, _module) = apply_fold(fb.build());
        for ((text, expected), value) in cases.iter().zip(values) {
            match (expected, &find_inst_for(&func, value).op) {
                (Some(x), Op::Const(Constant::Float(f))) => assert_eq!(f, x, "{text}"),
                (None, Op::Call { .. }) => {}
                (_, op) => panic!("`{text}` gave {op:?}"),
            }
        }
    }
}
