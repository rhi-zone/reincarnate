//! The IR type checker: the gate between the passes and every backend.
//!
//! [`check_module`] refuses a module in which some operation is applied to an
//! operand it does not accept, or records a result type its operands do not
//! determine. The [`CheckedModule`] it returns is the only thing a backend
//! emits, and nothing else makes one.
//!
//! The checker only refuses. It inserts no conversion and changes no type, so a
//! module that passes is the module that was given.
//!
//! An operation whose typing rule the code base does not establish is refused
//! with [`Rule::Unestablished`] rather than given a rule here.
//!
//! A runtime function without a body (registered in
//! [`Module::runtime_registry`], [`InlineHint::has_body`] false) is a
//! declaration: it has no code to check, and its signature is checked where it
//! is called.
//!
//! Not checked: that a definition dominates its uses (TODO.md).
//!
//! [`InlineHint::has_body`]: crate::ir::func::InlineHint::has_body

mod function;
#[cfg(test)]
mod tests;
mod types;

use std::collections::{HashMap, HashSet};
use std::fmt;

use crate::error::CoreError;
use crate::ir::func::FuncId;
use crate::ir::module::TypeDecl;
use crate::ir::{Constant, Module, Type};

use types::{constant_accepted, type_defect, value_type_defect, TypeDefect, TypeName};

/// A module [`check_module`] accepted.
///
/// There is no other way to make one (it is deliberately not deserializable),
/// and no way to change the module inside.
#[derive(Debug, Clone)]
pub struct CheckedModule(Module);

impl CheckedModule {
    pub fn module(&self) -> &Module {
        &self.0
    }

    /// Give up the guarantee and take the module back.
    ///
    /// For a backend that rewrites names while it emits. It must not change an
    /// operation or a type: nothing checks the module again.
    pub fn into_module(self) -> Module {
        self.0
    }
}

/// The rule a refused location breaks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Rule {
    /// A type that contains `Type::InferVar`.
    UnresolvedType,
    /// A type that contains `Type::Value`.
    DynamicValue,
    /// A value where the use does not accept every value of its type.
    OperandType,
    /// A call, branch or closure with the wrong number of arguments.
    ArgumentCount,
    /// A recorded result type other than the one the operands determine.
    ResultType,
    /// A path to the end of a function that returns no value although the
    /// signature promises one.
    MissingReturn,
    /// A reference to a function, field, type, global, block or value that does
    /// not exist.
    UnknownReference,
    /// IR whose parts contradict each other.
    Malformed,
    /// An operation, or a use of it, whose typing rule nothing in the code base
    /// establishes.
    Unestablished,
}

/// The value a refusal is about.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OffendingValue {
    /// `v12`, with the source name if it has one.
    pub value: String,
    pub ty: String,
    /// The parameter or operation that produced the value.
    pub produced_by: String,
}

/// One place where a module is ill-typed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refusal {
    pub rule: Rule,
    /// The function, or the global or type declaration.
    pub location: String,
    /// The operation or terminator with its block, or the part of the
    /// declaration.
    pub site: String,
    pub value: Option<OffendingValue>,
    pub reason: String,
}

impl fmt::Display for Refusal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}: {}", self.location, self.site, self.reason)?;
        if let Some(v) = &self.value {
            write!(
                f,
                " [{} of type {}, produced by {}]",
                v.value, v.ty, v.produced_by
            )?;
        }
        Ok(())
    }
}

/// Check `module`, and return it as a [`CheckedModule`] if it is well-typed.
///
/// Run it after the last pass that changes the IR.
///
/// # Errors
/// [`CoreError::IllTyped`] with every refusal found.
pub fn check_module(module: Module) -> Result<CheckedModule, CoreError> {
    let refusals = Checker::new(&module).run();
    if refusals.is_empty() {
        Ok(CheckedModule(module))
    } else {
        Err(CoreError::IllTyped {
            module: module.name,
            refusals,
        })
    }
}

/// What the function checks need to know about the module, and the refusals so
/// far.
struct Checker<'m> {
    module: &'m Module,
    functions_by_name: HashMap<&'m str, FuncId>,
    refusals: Vec<Refusal>,
}

impl<'m> Checker<'m> {
    fn new(module: &'m Module) -> Self {
        Self {
            module,
            functions_by_name: module
                .functions
                .iter()
                .map(|(id, f)| (f.name.as_str(), id))
                .collect(),
            refusals: Vec::new(),
        }
    }

    fn run(mut self) -> Vec<Refusal> {
        self.check_declarations();
        let class_methods: HashSet<FuncId> = self
            .module
            .classes
            .iter()
            .flat_map(|c| c.methods.iter().copied())
            .collect();
        let declarations: HashSet<FuncId> = self
            .module
            .runtime_registry
            .values()
            .copied()
            .filter(|&id| {
                !class_methods.contains(&id)
                    && self
                        .module
                        .functions
                        .get(id)
                        .is_some_and(|f| !f.inline_hint.has_body())
            })
            .collect();
        for (id, func) in self.module.functions.iter() {
            if !declarations.contains(&id) {
                function::check_function(&mut self, func);
            }
        }
        self.refusals
    }

    fn type_name(&self, ty: &Type) -> String {
        TypeName(self.module, ty).to_string()
    }

    /// Check the type of a declared location and its initial value, if any.
    fn check_declared(
        &mut self,
        location: &str,
        site: String,
        ty: &Type,
        initial: Option<&Constant>,
    ) {
        if let Some(TypeDefect { rule, reason }) = value_type_defect(self.module, ty) {
            self.refusals.push(Refusal {
                rule,
                location: location.to_string(),
                site,
                value: None,
                reason: format!("its type is {}: {reason}", self.type_name(ty)),
            });
            return;
        }
        if let Some(c) = initial.filter(|c| !constant_accepted(ty, c)) {
            self.refusals.push(Refusal {
                rule: Rule::OperandType,
                location: location.to_string(),
                site,
                value: None,
                reason: format!(
                    "its initial value {c:?} is not a value of its type {}",
                    self.type_name(ty)
                ),
            });
        }
    }

    fn check_declarations(&mut self) {
        let module = self.module;
        for global in &module.globals {
            let location = format!("global `{}`", global.name);
            self.check_declared(
                &location,
                "declaration".into(),
                &global.ty,
                global.init.as_ref(),
            );
        }
        for decl in module.types.values() {
            let location = format!("type `{}`", decl.name().unwrap_or("<anonymous>"));
            match decl {
                TypeDecl::Object { fields, .. } => {
                    for field in fields {
                        let site = format!("field `{}`", field.name);
                        self.check_declared(&location, site, &field.ty, field.default.as_ref());
                    }
                }
                TypeDecl::Enum { variants, .. } => {
                    self.check_variants(&location, variants);
                }
            }
        }
        for decl in &module.enums {
            self.check_variants(&format!("enum `{}`", decl.name), &decl.variants);
        }
        for class in &module.classes {
            let location = format!("class `{}`", class.name);
            for field in &class.static_fields {
                let site = format!("static field `{}`", field.name);
                self.check_declared(&location, site, &field.ty, field.default.as_ref());
            }
            for member in &class.abstract_members {
                let site = format!("abstract member `{}`", member.name);
                for ty in &member.params {
                    self.check_declared(&location, site.clone(), ty, None);
                }
                if let Some(TypeDefect { rule, reason }) = type_defect(module, &member.return_ty) {
                    let reason = format!(
                        "its return type is {}: {reason}",
                        self.type_name(&member.return_ty)
                    );
                    self.refusals.push(Refusal {
                        rule,
                        location: location.clone(),
                        site,
                        value: None,
                        reason,
                    });
                }
            }
        }
    }

    fn check_variants(&mut self, location: &str, variants: &[crate::ir::EnumVariant]) {
        for variant in variants {
            for ty in &variant.fields {
                self.check_declared(location, format!("variant `{}`", variant.name), ty, None);
            }
        }
    }
}
