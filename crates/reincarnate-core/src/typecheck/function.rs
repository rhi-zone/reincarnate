//! The typing rule of every operation, terminator and signature.

use std::collections::{HashMap, HashSet};

use crate::entity::EntityRef;
use crate::ir::func::MethodKind;
use crate::ir::inst::{CastKind, InstId};
use crate::ir::module::TypeDecl;
use crate::ir::structurize::build_cfg;
use crate::ir::ty::FunctionSig;
use crate::ir::{BlockId, Constant, Function, Module, Op, Terminator, Type, TypeId, ValueId};

use super::types::{
    accepts, alternatives, ancestry, capture_representable, constant_accepted, is_scalar, join,
    same_type, type_defect, undefined_coercion, value_type_defect, TypeDefect,
};
use super::{Checker, OffendingValue, Refusal, Rule};

/// Where a value comes from.
#[derive(Clone, Copy)]
enum Definition {
    BlockParam(BlockId, usize),
    Inst(BlockId, InstId),
}

struct FunctionChecker<'c, 'm> {
    checker: &'c mut Checker<'m>,
    module: &'m Module,
    func: &'m Function,
    defs: HashMap<ValueId, Definition>,
    /// The operation or terminator being checked, for refusals.
    site: String,
}

pub(super) fn check_function<'m>(checker: &mut Checker<'m>, func: &'m Function) {
    let mut fc = FunctionChecker {
        module: checker.module,
        checker,
        func,
        defs: HashMap::new(),
        site: "signature".to_string(),
    };
    fc.check_signature();
    if !fc.check_structure() {
        return;
    }
    fc.collect_definitions();
    fc.check_entry();
    let reachable = fc.reachable_blocks();
    for (block_id, block) in func.blocks.iter() {
        for &inst_id in &block.insts {
            fc.site = fc.describe_inst(block_id, inst_id);
            fc.check_inst(inst_id);
        }
        fc.site = format!(
            "{} in block{}",
            terminator_name(&block.terminator),
            block_id.index()
        );
        fc.check_terminator(&block.terminator, reachable.contains(&block_id));
    }
}

fn terminator_name(terminator: &Terminator) -> &'static str {
    match terminator {
        Terminator::Br { .. } => "Br",
        Terminator::BrIf { .. } => "BrIf",
        Terminator::Switch { .. } => "Switch",
        Terminator::Return(_) => "Return",
    }
}

impl<'m> FunctionChecker<'_, 'm> {
    // -----------------------------------------------------------------------
    // Refusals
    // -----------------------------------------------------------------------

    fn refuse(&mut self, rule: Rule, value: Option<ValueId>, reason: impl Into<String>) {
        let value = value.map(|v| self.offending(v));
        self.checker.refusals.push(Refusal {
            rule,
            location: format!("function `{}`", self.func.name),
            site: self.site.clone(),
            value,
            reason: reason.into(),
        });
    }

    fn refuse_defect(&mut self, what: &str, ty: &Type, value: Option<ValueId>, d: TypeDefect) {
        let ty = self.name(ty);
        self.refuse(d.rule, value, format!("{what} is {ty}: {}", d.reason));
    }

    fn unestablished(&mut self, value: Option<ValueId>, reason: impl std::fmt::Display) {
        self.refuse(
            Rule::Unestablished,
            value,
            format!("no typing rule is established for this: {reason}"),
        );
    }

    fn name(&self, ty: &Type) -> String {
        self.checker.type_name(ty)
    }

    fn offending(&self, v: ValueId) -> OffendingValue {
        let mut value = format!("v{}", v.index());
        if let Some(name) = self.func.value_names.get(&v) {
            value.push_str(&format!(" (`{name}`)"));
        }
        let produced_by = match self.defs.get(&v) {
            None => "nothing".to_string(),
            Some(&Definition::BlockParam(block, i)) if block == self.func.entry => {
                format!("parameter {i} of the function")
            }
            Some(&Definition::BlockParam(block, i)) => {
                format!("parameter {i} of block{}", block.index())
            }
            Some(&Definition::Inst(block, inst)) => self.describe_inst(block, inst),
        };
        OffendingValue {
            value,
            ty: match self.func.value_types.get(v) {
                Some(ty) => self.name(ty),
                None => "<none recorded>".to_string(),
            },
            produced_by,
        }
    }

    fn describe_inst(&self, block: BlockId, inst: InstId) -> String {
        let inst = &self.func.insts[inst];
        let target = match &inst.op {
            Op::Call { func, .. } => match self.module.functions.get(*func) {
                Some(f) => format!(" of `{}`", f.name),
                None => format!(" of function id {}", func.index()),
            },
            Op::MakeClosure { func, .. } | Op::CoroutineCreate { func, .. } => {
                format!(" of `{func}`")
            }
            Op::SystemCall { system, method, .. } => format!(" of `{system}`/`{method}`"),
            Op::MethodCall { method, .. } => format!(" of `{method}`"),
            Op::GetField { field, .. } | Op::SetField { field, .. } => format!(" of `{field}`"),
            Op::StructInit { name, .. } | Op::GlobalRef(name) => format!(" of `{name}`"),
            Op::Cast(_, ty, kind) => format!(" ({kind:?}) to {}", self.name(ty)),
            Op::TypeCheck(_, ty) => format!(" against {}", self.name(ty)),
            Op::Const(c) => format!(" {c:?}"),
            _ => String::new(),
        };
        let span = match &inst.span {
            Some(s) => format!(" at {}:{}:{}", s.file, s.line, s.col),
            None => String::new(),
        };
        format!(
            "{}{target} in block{}{span}",
            inst.op.variant_name(),
            block.index()
        )
    }

    // -----------------------------------------------------------------------
    // Function shape
    // -----------------------------------------------------------------------

    fn check_signature(&mut self) {
        let sig = &self.func.sig;
        for (i, ty) in sig.params.iter().enumerate() {
            if let Some(d) = value_type_defect(self.module, ty) {
                self.refuse_defect(&format!("the type of parameter {i}"), ty, None, d);
            }
        }
        if let Some(d) = type_defect(self.module, &sig.return_ty) {
            self.refuse_defect("the return type", &sig.return_ty, None, d);
        }
        self.check_signature_shape(sig, "the signature");
        for (i, default) in sig.defaults.iter().enumerate() {
            let (Some(c), Some(ty)) = (default, sig.params.get(i)) else {
                continue;
            };
            // A type refused above has no values to compare the default with.
            if value_type_defect(self.module, ty).is_none() && !constant_accepted(ty, c) {
                let ty = self.name(ty);
                self.refuse(
                    Rule::OperandType,
                    None,
                    format!("the default {c:?} of parameter {i} is not a value of its type {ty}"),
                );
            }
        }
        if self.func.coroutine.is_some() {
            self.unestablished(
                None,
                "a coroutine function: what its signature's return type stands for, and what resuming it with a value means, are not defined",
            );
        }
    }

    /// Refuse a signature that says contradictory things about how many
    /// arguments it takes. Returns whether calls to it can be checked.
    fn check_signature_shape(&mut self, sig: &FunctionSig, what: &str) -> bool {
        if sig.defaults.len() > sig.params.len() {
            self.refuse(
                Rule::Malformed,
                None,
                format!(
                    "{what} has {} default(s) for {} parameter(s)",
                    sig.defaults.len(),
                    sig.params.len()
                ),
            );
            return false;
        }
        if !sig.has_rest_param {
            return true;
        }
        match sig.params.last() {
            Some(Type::Array(_)) => true,
            Some(ty) => {
                let ty = self.name(ty);
                self.unestablished(
                    None,
                    format!("{what} has a rest parameter of type {ty}; only an `Array` says both what the function receives and what each argument must be"),
                );
                false
            }
            None => {
                self.refuse(
                    Rule::Malformed,
                    None,
                    format!("{what} has a rest parameter but no parameters"),
                );
                false
            }
        }
    }

    /// Check that every block and instruction id refers to something, so that
    /// the other checks can follow them. Returns whether they all do.
    fn check_structure(&mut self) -> bool {
        let func = self.func;
        let mut ok = true;
        if func.blocks.get(func.entry).is_none() {
            self.refuse(
                Rule::UnknownReference,
                None,
                "the entry block does not exist",
            );
            return false;
        }
        for (block_id, block) in func.blocks.iter() {
            self.site = format!("block{}", block_id.index());
            for &inst in &block.insts {
                if func.insts.get(inst).is_none() {
                    let reason = format!("instruction {} does not exist", inst.index());
                    self.refuse(Rule::UnknownReference, None, reason);
                    ok = false;
                }
            }
            let targets: Vec<BlockId> = match &block.terminator {
                Terminator::Br { target, .. } => vec![*target],
                Terminator::BrIf {
                    then_target,
                    else_target,
                    ..
                } => vec![*then_target, *else_target],
                Terminator::Switch { cases, default, .. } => cases
                    .iter()
                    .map(|(_, target, _)| *target)
                    .chain([default.0])
                    .collect(),
                Terminator::Return(_) => vec![],
            };
            for target in targets {
                if func.blocks.get(target).is_none() {
                    let reason = format!("branch target block{} does not exist", target.index());
                    self.refuse(Rule::UnknownReference, None, reason);
                    ok = false;
                }
            }
        }
        ok
    }

    /// Record where each value is defined, and check the types recorded for
    /// block parameters.
    fn collect_definitions(&mut self) {
        let func = self.func;
        for (block_id, block) in func.blocks.iter() {
            for (i, param) in block.params.iter().enumerate() {
                self.site = format!("block{}", block_id.index());
                self.define(param.value, Definition::BlockParam(block_id, i));
                let Some(ty) = func.value_types.get(param.value) else {
                    continue;
                };
                if let Some(d) = value_type_defect(self.module, ty) {
                    self.refuse_defect("the type of a block parameter", ty, Some(param.value), d);
                }
                if param.ty != *ty {
                    let declared = self.name(&param.ty);
                    self.refuse(
                        Rule::Malformed,
                        Some(param.value),
                        format!("the block declares this parameter as {declared}, not as the type recorded for its value"),
                    );
                }
            }
            for &inst_id in &block.insts {
                if let Some(result) = func.insts[inst_id].result {
                    self.site = self.describe_inst(block_id, inst_id);
                    self.define(result, Definition::Inst(block_id, inst_id));
                    // The types of results are checked with their operations.
                }
            }
        }
    }

    fn define(&mut self, value: ValueId, definition: Definition) {
        if self.defs.insert(value, definition).is_some() {
            self.refuse(
                Rule::Malformed,
                Some(value),
                "this value is defined more than once",
            );
        }
        if self.func.value_types.get(value).is_none() {
            self.refuse(
                Rule::UnresolvedType,
                Some(value),
                "no type is recorded for this value",
            );
        }
    }

    /// The entry block's parameters are the signature's, then the captures.
    fn check_entry(&mut self) {
        let func = self.func;
        self.site = "signature".to_string();
        let declared: Vec<&Type> = func
            .sig
            .params
            .iter()
            .chain(func.capture_params.iter().map(|c| &c.ty))
            .collect();
        let params = &func.blocks[func.entry].params;
        if declared.len() != params.len() {
            self.refuse(
                Rule::ArgumentCount,
                None,
                format!(
                    "the signature and captures declare {} parameter(s) but the entry block has {}",
                    declared.len(),
                    params.len()
                ),
            );
            return;
        }
        for (i, (declared, param)) in declared.into_iter().zip(params).enumerate() {
            if func.value_types.get(param.value) != Some(declared) {
                let declared = self.name(declared);
                self.refuse(
                    Rule::Malformed,
                    Some(param.value),
                    format!(
                        "parameter {i} is declared as {declared}, not as the type of its value"
                    ),
                );
            }
        }
    }

    fn reachable_blocks(&self) -> HashSet<BlockId> {
        let cfg = build_cfg(self.func);
        let mut seen = HashSet::new();
        let mut stack = vec![self.func.entry];
        while let Some(block) = stack.pop() {
            if seen.insert(block) {
                stack.extend(cfg.succs.get(&block).into_iter().flatten().copied());
            }
        }
        seen
    }

    // -----------------------------------------------------------------------
    // Operands and results
    // -----------------------------------------------------------------------

    /// The type of an operand, or `None` if it has none that can be compared:
    /// it is undefined or `Void` (refused here), or its type was refused where
    /// it is defined.
    fn operand(&mut self, v: ValueId) -> Option<&'m Type> {
        if !self.defs.contains_key(&v) {
            self.refuse(
                Rule::UnknownReference,
                Some(v),
                "this operand is not defined by any parameter or operation of the function",
            );
            return None;
        }
        let ty = self.func.value_types.get(v)?;
        if *ty == Type::Void {
            self.refuse(
                Rule::OperandType,
                Some(v),
                "an operation that produces no value is used as one",
            );
            return None;
        }
        type_defect(self.module, ty).is_none().then_some(ty)
    }

    /// Refuse `v` unless it may stand where `expected` is wanted. `expected`
    /// must be free of defects.
    fn expect(&mut self, v: ValueId, expected: &Type, what: &str) {
        let Some(ty) = self.operand(v) else { return };
        if !accepts(self.module, expected, ty) {
            let expected = self.name(expected);
            self.refuse(
                Rule::OperandType,
                Some(v),
                format!("{what} must be {expected}"),
            );
        }
    }

    /// Refuse the type an operation names if it is unusable. Returns whether it
    /// is usable.
    fn check_named_type(&mut self, ty: &Type, what: &str) -> bool {
        match value_type_defect(self.module, ty) {
            Some(d) => {
                self.refuse_defect(what, ty, None, d);
                false
            }
            None => true,
        }
    }

    /// Refuse the result unless its recorded type is `determined`.
    fn expect_result(&mut self, result: Option<ValueId>, determined: &Type) {
        let Some(v) = result else { return };
        let Some(recorded) = self.func.value_types.get(v) else {
            return;
        };
        // Refused by `check_inst` already.
        if type_defect(self.module, recorded).is_some() {
            return;
        }
        if !same_type(self.module, recorded, determined) {
            let determined = self.name(determined);
            self.refuse(
                Rule::ResultType,
                Some(v),
                format!("the operands determine the result type {determined}"),
            );
        }
    }

    /// Check `args` against `sig`, and return the type of the call's result if
    /// the signature has a usable one.
    fn check_call(
        &mut self,
        sig: &'m FunctionSig,
        args: &[ValueId],
        callee: &str,
    ) -> Option<&'m Type> {
        let result = match type_defect(self.module, &sig.return_ty) {
            Some(d) => {
                self.refuse_defect(
                    &format!("the return type of {callee}"),
                    &sig.return_ty,
                    None,
                    d,
                );
                None
            }
            None => Some(&sig.return_ty),
        };
        if !self.check_signature_shape(sig, callee) {
            return result;
        }
        let fixed = sig.params.len() - usize::from(sig.has_rest_param);
        let required = (0..fixed)
            .rev()
            .find(|&i| !matches!(sig.defaults.get(i), Some(Some(_))))
            .map_or(0, |i| i + 1);
        if args.len() < required || (args.len() > fixed && !sig.has_rest_param) {
            let takes = match (required == fixed, sig.has_rest_param) {
                (true, false) => format!("{fixed}"),
                (false, false) => format!("{required} to {fixed}"),
                (_, true) => format!("at least {required}"),
            };
            self.refuse(
                Rule::ArgumentCount,
                None,
                format!(
                    "{callee} takes {takes} argument(s) but {} are passed",
                    args.len()
                ),
            );
            return result;
        }
        for (i, param) in sig.params.iter().enumerate() {
            let element = match param {
                Type::Array(element) if i >= fixed => element,
                _ => param,
            };
            let passed = if i >= fixed {
                &args[fixed.min(args.len())..]
            } else {
                args.get(i..=i).unwrap_or_default()
            };
            if let Some(d) = value_type_defect(self.module, param) {
                self.refuse_defect(
                    &format!("the type of parameter {i} of {callee}"),
                    param,
                    passed.first().copied(),
                    d,
                );
                continue;
            }
            for &arg in passed {
                self.expect(arg, element, &format!("argument {i} of {callee}"));
            }
        }
        result
    }

    // -----------------------------------------------------------------------
    // Operations
    // -----------------------------------------------------------------------

    fn check_inst(&mut self, inst_id: InstId) {
        let inst = &self.func.insts[inst_id];
        let result = inst.result;
        if let Some(v) = result {
            if let Some(ty) = self.func.value_types.get(v) {
                if let Some(d) = type_defect(self.module, ty) {
                    self.refuse_defect("the type of the result", ty, Some(v), d);
                }
            }
        }
        match &inst.op {
            Op::Const(c) => self.check_const(c, result),

            Op::Alloc(ty) => {
                self.check_named_type(ty, "the type of the cell");
                self.unestablished(result, "the IR has no type for a reference to a local cell");
            }
            Op::Load(ptr) => {
                self.operand(*ptr);
                self.unestablished(
                    Some(*ptr),
                    "the IR has no type for a reference to a local cell",
                );
            }
            Op::Store { ptr, value } => {
                self.operand(*ptr);
                self.operand(*value);
                self.unestablished(
                    Some(*ptr),
                    "the IR has no type for a reference to a local cell",
                );
                self.expect_no_result(result);
            }

            Op::GetField { object, field } => {
                if let Some(types) = self.field_types(*object, field) {
                    let read = types[1..]
                        .iter()
                        .fold(types[0].clone(), |a, b| join(self.module, &a, b));
                    self.expect_result(result, &read);
                }
            }
            Op::SetField {
                object,
                field,
                value,
            } => {
                match self.field_types(*object, field) {
                    Some(types) => {
                        for ty in types {
                            self.expect(*value, ty, &format!("the value of field `{field}`"));
                        }
                    }
                    None => {
                        self.operand(*value);
                    }
                }
                self.expect_no_result(result);
            }

            Op::GetIndex { collection, index } => self.check_index(*collection, *index, None),
            Op::SetIndex {
                collection,
                index,
                value,
            } => {
                self.check_index(*collection, *index, Some(*value));
                self.expect_no_result(result);
            }

            Op::Call { func, args } => {
                let Some(callee) = self.module.functions.get(*func) else {
                    self.refuse(
                        Rule::UnknownReference,
                        None,
                        "the called function does not exist",
                    );
                    return;
                };
                if self.module.core_builtin_fids.contains(func)
                    && self.check_generic_builtin(&callee.name, args, result)
                {
                    return;
                }
                if !callee.capture_params.is_empty() {
                    self.refuse(
                        Rule::Malformed,
                        None,
                        format!(
                            "`{}` has captures, which a direct call does not supply",
                            callee.name
                        ),
                    );
                }
                let name = format!("`{}`", callee.name);
                if let Some(ty) = self.check_call(&callee.sig, args, &name) {
                    self.expect_result(result, ty);
                }
            }
            Op::CallIndirect { callee, args } => match self.operand(*callee) {
                Some(Type::Function(sig)) => {
                    if let Some(ty) = self.check_call(sig, args, "the called value") {
                        self.expect_result(result, ty);
                    }
                }
                Some(_) => {
                    self.refuse(
                        Rule::OperandType,
                        Some(*callee),
                        "the called value must be a function",
                    );
                }
                None => {}
            },
            Op::MakeClosure { func, captures } => self.check_closure(func, captures, result),
            Op::SystemCall { args, .. } => {
                self.operands(args);
                self.unestablished(
                    None,
                    "a system call names its target by strings, and no signature is attached to them",
                );
            }
            Op::MethodCall { receiver, args, .. } => {
                self.operand(*receiver);
                self.operands(args);
                self.unestablished(
                    Some(*receiver),
                    "a method call names its target by a string, and the IR does not say which function of the receiver's class that is",
                );
            }

            Op::Cast(v, ty, kind) => self.check_cast(*v, ty, *kind, result),
            Op::TypeCheck(v, ty) => {
                self.check_type_check(*v, ty);
                self.expect_result(result, &Type::Bool);
            }

            Op::StructInit { name, fields } => self.check_struct_init(name, fields, result),
            Op::ArrayInit(elems) => self.check_array_init(elems, result),
            Op::TupleInit(elems) => {
                let types: Option<Vec<Type>> = elems
                    .iter()
                    .map(|&e| self.operand(e).cloned())
                    .collect::<Vec<_>>()
                    .into_iter()
                    .collect();
                if let Some(types) = types {
                    self.expect_result(result, &Type::Tuple(types));
                }
            }

            Op::Yield(v) => {
                if let Some(v) = v {
                    self.operand(*v);
                }
                self.unestablished(
                    *v,
                    "the IR does not say what a coroutine receives when it is resumed",
                );
            }
            Op::CoroutineCreate { args, .. } => {
                self.operands(args);
                self.unestablished(
                    None,
                    "coroutine functions have no defined signature (see the function itself)",
                );
            }
            Op::CoroutineResume(v) => {
                self.operand(*v);
                self.unestablished(
                    Some(*v),
                    "the IR does not say what resuming gives when the coroutine returns instead of yielding",
                );
            }

            Op::GlobalRef(name) => match self.module.globals.iter().find(|g| g.name == *name) {
                // A defect in the global's type is refused at its declaration.
                Some(global) if value_type_defect(self.module, &global.ty).is_some() => {}
                Some(global) => self.expect_result(result, &global.ty),
                None => self.refuse(
                    Rule::UnknownReference,
                    None,
                    format!("the module declares no global `{name}`"),
                ),
            },
            Op::Spread(v) => {
                self.operand(*v);
                self.unestablished(
                    Some(*v),
                    "a spread stands for any number of values, and its result has one type",
                );
            }
        }
    }

    /// Refuse the operands that cannot be operands of anything.
    fn operands(&mut self, values: &[ValueId]) {
        for &v in values {
            self.operand(v);
        }
    }

    fn expect_no_result(&mut self, result: Option<ValueId>) {
        if result.is_some() {
            self.refuse(
                Rule::ResultType,
                result,
                "this operation produces no value but has a result",
            );
        }
    }

    fn check_const(&mut self, c: &Constant, result: Option<ValueId>) {
        let Some(v) = result else { return };
        let Some(recorded) = self.func.value_types.get(v) else {
            return;
        };
        if type_defect(self.module, recorded).is_some() {
            return;
        }
        if *c == Constant::Null {
            self.unestablished(
                result,
                "the IR has no type for null alone, and nothing here says what it is an absence of",
            );
        } else if !c.has_type(recorded) {
            let own = self.name(&c.ty());
            self.refuse(
                Rule::ResultType,
                result,
                format!("the constant {c:?} is a value of type {own}"),
            );
        }
    }

    /// The declared type of `field` in every class `object` may be an instance
    /// of. `None` if some of them has no usable one (refused).
    fn field_types(&mut self, object: ValueId, field: &str) -> Option<Vec<&'m Type>> {
        let ty = self.operand(object)?;
        let mut types = Vec::new();
        for alternative in alternatives(ty) {
            let id = match alternative {
                Some(Type::Instance(id, _) | Type::ClassRef(id)) => *id,
                Some(other) => {
                    let other = self.name(other);
                    self.refuse(
                        Rule::OperandType,
                        Some(object),
                        format!("{other} has no fields"),
                    );
                    return None;
                }
                None => {
                    self.refuse(Rule::OperandType, Some(object), "null has no fields");
                    return None;
                }
            };
            let Some(ty) = self.declared_field(id, field) else {
                let class = self.name(&Type::Instance(id, vec![]));
                self.refuse(
                    Rule::UnknownReference,
                    Some(object),
                    format!("`{class}` declares no field `{field}`"),
                );
                return None;
            };
            // Refused at the declaration.
            if value_type_defect(self.module, ty).is_some() {
                return None;
            }
            types.push(ty);
        }
        (!types.is_empty()).then_some(types)
    }

    fn declared_field(&self, id: TypeId, field: &str) -> Option<&'m Type> {
        ancestry(self.module, id)
            .into_iter()
            .find_map(|id| {
                let decl = self.module.types.get(id)?;
                decl.fields().iter().find(|f| f.name == field)
            })
            .map(|f| &f.ty)
    }

    fn check_index(&mut self, collection: ValueId, index: ValueId, stored: Option<ValueId>) {
        let index_ty = self.operand(index);
        let Some(ty) = self.operand(collection) else {
            if let Some(v) = stored {
                self.operand(v);
            }
            return;
        };
        match ty {
            Type::Array(element) => {
                if let Some(v) = stored {
                    self.expect(v, element, "the stored element");
                }
                if index_ty
                    .is_some_and(|t| !matches!(t, Type::Int(_) | Type::UInt(_) | Type::Float(_)))
                {
                    self.refuse(
                        Rule::OperandType,
                        Some(index),
                        "the index of an array must be a number",
                    );
                }
                self.unestablished(
                    Some(collection),
                    "the IR does not say what an index outside the array gives or does",
                );
            }
            Type::Map(key, element) => {
                self.expect(index, key, "the key");
                if let Some(v) = stored {
                    self.expect(v, element, "the stored element");
                }
                self.unestablished(
                    Some(collection),
                    "the IR does not say what a key that is not in the map gives",
                );
            }
            _ => self.refuse(
                Rule::OperandType,
                Some(collection),
                "only an array or a map can be indexed",
            ),
        }
    }

    /// Check a call to a core builtin that works on operands of any type,
    /// which its signature can only spell `Value` because `FunctionSig` has no
    /// type parameters. Returns false for every other builtin.
    fn check_generic_builtin(
        &mut self,
        name: &str,
        args: &[ValueId],
        result: Option<ValueId>,
    ) -> bool {
        let arity = match name {
            "select" => 3,
            "cmp_eq" | "cmp_ne" | "cmp_lt" | "cmp_le" | "cmp_ge" | "cmp_gt"
            | "array_contains_arr" => 2,
            "array_length_arr" => 1,
            _ => return false,
        };
        if args.len() != arity {
            self.refuse(
                Rule::ArgumentCount,
                None,
                format!(
                    "`{name}` takes {arity} argument(s) but {} are passed",
                    args.len()
                ),
            );
            return true;
        }
        match name {
            // `cond ? on_true : on_false`
            "select" => {
                self.expect(args[0], &Type::Bool, "the condition of `select`");
                let on_true = self.operand(args[1]);
                let on_false = self.operand(args[2]);
                if let (Some(a), Some(b)) = (on_true, on_false) {
                    self.expect_result(result, &join(self.module, a, b));
                }
            }
            "array_length_arr" => {
                self.array_element(args[0], name);
                self.expect_result(result, &Type::Float(64));
            }
            "array_contains_arr" => {
                if let Some(element) = self.array_element(args[0], name) {
                    self.expect(args[1], element, "the value searched for");
                    if !is_scalar(element) {
                        self.unestablished(
                            Some(args[0]),
                            "when two values that are not scalars are equal",
                        );
                    }
                } else {
                    self.operand(args[1]);
                }
                self.expect_result(result, &Type::Bool);
            }
            _ => {
                self.check_comparison(args[0], args[1]);
                self.expect_result(result, &Type::Bool);
            }
        }
        true
    }

    fn array_element(&mut self, array: ValueId, callee: &str) -> Option<&'m Type> {
        match self.operand(array)? {
            Type::Array(element) => Some(element),
            _ => {
                self.refuse(
                    Rule::OperandType,
                    Some(array),
                    format!("argument 0 of `{callee}` must be an array"),
                );
                None
            }
        }
    }

    /// Two values are compared by the rule of their one scalar type
    /// (`const_fold.rs`, `fold_cmp`, and `CmpKind::inverse_is_exact` for
    /// `Bool`). Nothing says how values of different types compare.
    fn check_comparison(&mut self, a: ValueId, b: ValueId) {
        let (Some(left), Some(right)) = (self.operand(a), self.operand(b)) else {
            return;
        };
        for (v, ty) in [(a, left), (b, right)] {
            if alternatives(ty).iter().any(|t| !t.is_some_and(is_scalar)) {
                self.unestablished(
                    Some(v),
                    "comparing values that are not scalars, or that may be null",
                );
                return;
            }
        }
        let all_same = alternatives(left)
            .iter()
            .all(|l| alternatives(right).iter().all(|r| l == r));
        if !all_same {
            let left = self.name(left);
            self.refuse(
                Rule::OperandType,
                Some(b),
                format!("a value of type {left} is compared with a value of another type"),
            );
        }
    }

    fn check_closure(&mut self, name: &str, captures: &[ValueId], result: Option<ValueId>) {
        let Some(&id) = self.checker.functions_by_name.get(name) else {
            self.operands(captures);
            self.refuse(
                Rule::UnknownReference,
                None,
                format!("the module has no function `{name}`"),
            );
            return;
        };
        let target = &self.module.functions[id];
        if target.method_kind != MethodKind::Closure {
            self.refuse(
                Rule::OperandType,
                None,
                format!("`{name}` is not a closure function"),
            );
        }
        if captures.len() != target.capture_params.len() {
            self.operands(captures);
            self.refuse(
                Rule::ArgumentCount,
                None,
                format!(
                    "`{name}` captures {} value(s) but {} are given",
                    target.capture_params.len(),
                    captures.len()
                ),
            );
        } else {
            for (param, &v) in target.capture_params.iter().zip(captures) {
                if !capture_representable(param.mode) {
                    self.operand(v);
                    self.unestablished(
                        Some(v),
                        "a capture by reference, since the IR has no type for a reference to a local cell",
                    );
                // Refused at the closure function otherwise.
                } else if value_type_defect(self.module, &param.ty).is_none() {
                    self.expect(v, &param.ty, &format!("the capture `{}`", param.name));
                }
            }
        }
        let ty = Type::Function(Box::new(target.sig.clone()));
        // A defect in the signature is refused at the closure function.
        if type_defect(self.module, &ty).is_none() {
            self.expect_result(result, &ty);
        }
    }

    fn check_cast(&mut self, v: ValueId, to: &'m Type, kind: CastKind, result: Option<ValueId>) {
        let from = self.operand(v);
        if !self.check_named_type(to, "the target type") {
            return;
        }
        self.expect_result(result, to);
        let Some(from) = from else { return };
        match kind {
            CastKind::Coerce => {
                if let Some(undefined) = undefined_coercion(self.module, from, to) {
                    let from = undefined.map_or("null".to_string(), |t| self.name(t));
                    let to = self.name(to);
                    self.unestablished(
                        Some(v),
                        format!("converting {from} to {to}: the code base has no one definition of the result"),
                    );
                }
            }
            // The contract (`CastKind::NullableCoerce`) gives null for a value
            // that is not of the target type; the result recorded for it
            // (`FunctionBuilder::cast`) does not admit null.
            CastKind::NullableCoerce => {
                if !accepts(self.module, to, from) {
                    self.unestablished(
                        Some(v),
                        "a checked cast that can fail: its contract is to give null, which the result type recorded for it does not admit",
                    );
                }
            }
        }
    }

    fn check_type_check(&mut self, v: ValueId, against: &Type) {
        let ty = self.operand(v);
        if !self.check_named_type(against, "the type checked for") {
            return;
        }
        let Some(ty) = ty else { return };
        let is_number = |t: &Type| matches!(t, Type::Int(_) | Type::UInt(_) | Type::Float(_));
        for target in alternatives(against) {
            let undecided = match target {
                None => Some("checking for null"),
                Some(t) if is_number(t) => alternatives(ty)
                    .iter()
                    .any(|a| a.is_some_and(|a| is_number(a) && a != t))
                    .then_some("telling one numeric type from another at run time"),
                Some(Type::Array(element)) => alternatives(ty)
                    .iter()
                    .any(|a| matches!(a, Some(Type::Array(e)) if e != element))
                    .then_some("telling arrays apart by their element type at run time"),
                Some(Type::Bool | Type::String) => None,
                Some(Type::Instance(id, _)) => match self.module.types.get(*id) {
                    Some(TypeDecl::Object { .. }) => None,
                    Some(TypeDecl::Enum { .. }) | None => Some("checking for an enum at run time"),
                },
                Some(_) => Some("checking for a type of this kind at run time"),
            };
            if let Some(undecided) = undecided {
                self.unestablished(Some(v), undecided);
                return;
            }
        }
    }

    fn check_struct_init(
        &mut self,
        name: &str,
        fields: &[(String, ValueId)],
        result: Option<ValueId>,
    ) {
        let Some(id) = self.module.find_type(name) else {
            for (_, v) in fields {
                self.operand(*v);
            }
            self.refuse(
                Rule::UnknownReference,
                None,
                format!("the module declares no type `{name}`"),
            );
            return;
        };
        let mut given: HashSet<&str> = HashSet::new();
        for (field, v) in fields {
            if !given.insert(field) {
                self.refuse(
                    Rule::Malformed,
                    Some(*v),
                    format!("field `{field}` is given twice"),
                );
            }
            match self.declared_field(id, field) {
                // A defect in the field's type is refused at its declaration.
                Some(ty) if value_type_defect(self.module, ty).is_none() => {
                    self.expect(*v, ty, &format!("the value of field `{field}`"));
                }
                Some(_) => {
                    self.operand(*v);
                }
                None => {
                    self.operand(*v);
                    self.refuse(
                        Rule::UnknownReference,
                        Some(*v),
                        format!("`{name}` declares no field `{field}`"),
                    );
                }
            }
        }
        for id in ancestry(self.module, id) {
            let Some(decl) = self.module.types.get(id) else {
                continue;
            };
            for field in decl.fields() {
                if given.insert(&field.name) {
                    self.refuse(
                        Rule::ArgumentCount,
                        None,
                        format!("field `{}` of `{name}` is not given a value", field.name),
                    );
                }
            }
        }
        self.expect_result(result, &Type::Instance(id, vec![]));
    }

    fn check_array_init(&mut self, elems: &[ValueId], result: Option<ValueId>) {
        let types: Vec<Option<&Type>> = elems.iter().map(|&e| self.operand(e)).collect();
        let Some(types) = types.into_iter().collect::<Option<Vec<&Type>>>() else {
            return;
        };
        let Some(first) = types.first() else {
            self.unestablished(result, "the element type of an array with no elements");
            return;
        };
        if let Some(i) = types.iter().position(|t| !same_type(self.module, first, t)) {
            let first = self.name(first);
            self.unestablished(
                Some(elems[i]),
                format!("the element type of an array whose elements have different types (the first is {first})"),
            );
            return;
        }
        self.expect_result(result, &Type::Array(Box::new((*first).clone())));
    }

    // -----------------------------------------------------------------------
    // Terminators
    // -----------------------------------------------------------------------

    fn check_edge(&mut self, edge: &str, target: BlockId, args: &[ValueId]) {
        let params = &self.func.blocks[target].params;
        let target = format!("block{}", target.index());
        if params.len() != args.len() {
            self.refuse(
                Rule::ArgumentCount,
                None,
                format!(
                    "{edge} to {target} passes {} argument(s) for {} parameter(s)",
                    args.len(),
                    params.len()
                ),
            );
            return;
        }
        for (i, (param, &arg)) in params.iter().zip(args).enumerate() {
            match self.func.value_types.get(param.value) {
                // Otherwise refused with the block parameter.
                Some(ty) if value_type_defect(self.module, ty).is_none() => {
                    self.expect(arg, ty, &format!("argument {i} of {edge} to {target}"));
                }
                _ => {
                    self.operand(arg);
                }
            }
        }
    }

    fn check_terminator(&mut self, terminator: &Terminator, reachable: bool) {
        match terminator {
            Terminator::Br { target, args } => self.check_edge("the branch", *target, args),
            Terminator::BrIf {
                cond,
                then_target,
                then_args,
                else_target,
                else_args,
            } => {
                self.expect(*cond, &Type::Bool, "the condition");
                self.check_edge("the then-branch", *then_target, then_args);
                self.check_edge("the else-branch", *else_target, else_args);
            }
            Terminator::Switch {
                value,
                cases,
                default,
            } => {
                if let Some(ty) = self.operand(*value) {
                    if is_scalar(ty) {
                        for (c, _, _) in cases {
                            if !c.has_type(ty) {
                                self.refuse(
                                    Rule::OperandType,
                                    Some(*value),
                                    format!("the case {c:?} is not a value of the switched type"),
                                );
                            }
                        }
                    } else {
                        self.unestablished(
                            Some(*value),
                            "switching on a value that is not a scalar of one type",
                        );
                    }
                }
                for (c, target, args) in cases {
                    self.check_edge(&format!("the case {c:?}"), *target, args);
                }
                self.check_edge("the default case", default.0, &default.1);
            }
            Terminator::Return(value) => self.check_return(*value, reachable),
        }
    }

    fn check_return(&mut self, value: Option<ValueId>, reachable: bool) {
        let promised = &self.func.sig.return_ty;
        // Otherwise refused with the signature.
        let usable = type_defect(self.module, promised).is_none();
        match value {
            None if *promised != Type::Void && reachable => {
                let promised = self.name(promised);
                self.refuse(
                    Rule::MissingReturn,
                    None,
                    format!("the function reaches its end without returning the {promised} its signature promises"),
                );
            }
            None => {}
            Some(v) if *promised == Type::Void => {
                if self.operand(v).is_some() {
                    self.refuse(
                        Rule::OperandType,
                        Some(v),
                        "the signature promises no value but one is returned",
                    );
                }
            }
            Some(v) if usable => self.expect(v, promised, "the returned value"),
            Some(v) => {
                self.operand(v);
            }
        }
    }
}
