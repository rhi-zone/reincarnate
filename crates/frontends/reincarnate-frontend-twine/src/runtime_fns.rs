//! Declaring the runtime functions that translated passages call.
//!
//! Each story format lists its functions in a table of [`RuntimeFn`]s. One is
//! declared in the module when a passage first calls it.

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{
    Constant, ExternalImport, FuncId, FunctionBuilder, FunctionSig, ModuleBuilder, Type, ValueId,
};

/// A type in the signature of a runtime function.
#[derive(Debug, Clone, Copy)]
pub enum Ty {
    Void,
    Bool,
    Num,
    Str,
    /// `Array(String)`
    Strs,
    OneOf(&'static [Ty]),
    MapOf(&'static Ty, &'static Ty),
    /// A class of the runtime: its name and the module that exports it.
    Class(&'static str, &'static str),
    /// A value whose type depends on the call or is not known. It is declared
    /// as an unresolved type variable, so the type checker refuses the call.
    Unknown,
}

/// What a caller that leaves out a parameter passes.
#[derive(Debug, Clone, Copy)]
pub enum Default {
    Num(f64),
    Str(&'static str),
}

/// A function the runtime library or the host implements.
#[derive(Debug, Clone, Copy)]
pub struct RuntimeFn {
    name: &'static str,
    params: &'static [Ty],
    /// The defaults of the last parameters.
    defaults: &'static [Default],
    /// The type of the arguments after `params`, if it takes any number of them.
    rest: Option<Ty>,
    ret: Ty,
}

impl RuntimeFn {
    pub const fn new(name: &'static str, params: &'static [Ty], ret: Ty) -> Self {
        Self {
            name,
            params,
            defaults: &[],
            rest: None,
            ret,
        }
    }

    pub const fn rest(mut self, rest: Ty) -> Self {
        self.rest = Some(rest);
        self
    }

    pub const fn defaults(mut self, defaults: &'static [Default]) -> Self {
        self.defaults = defaults;
        self
    }

    fn signature(&self, mb: &mut ModuleBuilder) -> FunctionSig {
        let mut params: Vec<Type> = self.params.iter().map(|&ty| ir_type(mb, ty)).collect();
        let mut defaults = Vec::new();
        if !self.defaults.is_empty() {
            defaults = vec![None; self.params.len() - self.defaults.len()];
            defaults.extend(self.defaults.iter().map(|default| {
                Some(match default {
                    Default::Num(n) => Constant::Float(*n),
                    Default::Str(s) => Constant::String(s.to_string()),
                })
            }));
        }
        if let Some(rest) = self.rest {
            let rest = ir_type(mb, rest);
            params.push(Type::Array(Box::new(rest)));
            if !defaults.is_empty() {
                defaults.push(None);
            }
        }
        FunctionSig {
            params,
            return_ty: ir_type(mb, self.ret),
            defaults,
            has_rest_param: self.rest.is_some(),
        }
    }
}

/// The IR type of `ty`, declaring the runtime classes it names.
pub fn ir_type(mb: &mut ModuleBuilder, ty: Ty) -> Type {
    match ty {
        Ty::Void => Type::Void,
        Ty::Bool => Type::Bool,
        Ty::Num => Type::Float(64),
        Ty::Str => Type::String,
        Ty::Strs => Type::Array(Box::new(Type::String)),
        Ty::OneOf(types) => Type::Union(types.iter().map(|&ty| ir_type(mb, ty)).collect()),
        Ty::MapOf(key, value) => {
            let key = ir_type(mb, *key);
            Type::Map(Box::new(key), Box::new(ir_type(mb, *value)))
        }
        Ty::Class(name, module) => {
            mb.add_external_import(
                name.to_string(),
                ExternalImport {
                    short_name: name.to_string(),
                    module_path: module.to_string(),
                },
            );
            Type::Instance(mb.intern_type(name), vec![])
        }
        Ty::Unknown => mb.type_vars().fresh_var(),
    }
}

/// The id of the function `name` of `table`, declared in the module if it is not yet.
fn declare(
    mb: &mut ModuleBuilder,
    table: &[RuntimeFn],
    name: &str,
    caller: &str,
) -> Result<FuncId, CoreError> {
    if let Some(&id) = mb.runtime_registry().get(name) {
        return Ok(id);
    }
    let function = table
        .iter()
        .find(|function| function.name == name)
        .ok_or_else(|| CoreError::UnresolvedBuiltin {
            function: caller.to_string(),
            name: name.to_string(),
        })?;
    let sig = function.signature(mb);
    mb.register_runtime(name, sig)
}

/// Call the function `name` of `table`. `known` is the type of the result where the call
/// settles it and the declared signature does not.
pub fn call(
    mb: &mut ModuleBuilder,
    fb: &mut FunctionBuilder,
    table: &[RuntimeFn],
    name: &str,
    args: &[ValueId],
    known: Option<Type>,
) -> Result<ValueId, CoreError> {
    let id = declare(mb, table, name, fb.name())?;
    let ret = match (known, &mb.module_mut().functions[id].sig.return_ty) {
        (Some(known), _) => known,
        (None, Type::InferVar(_)) => fb.fresh_var(),
        (None, ret) => ret.clone(),
    };
    Ok(fb.call(id, args, ret))
}
