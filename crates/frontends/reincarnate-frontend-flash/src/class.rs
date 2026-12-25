//! AVM2 class/instance → IR StructDef + method functions.

use std::collections::{BTreeMap, HashMap};

use reincarnate_core::ir::{
    AbstractMember, ClassDef, Constant, EntryPoint, FieldDef, FuncId, Function, FunctionSig,
    MethodKind, Module, ModuleBuilder, StaticField, StructDef, Type, TypeVarAllocator, Visibility,
};
use swf::avm2::types::{AbcFile, ConstantPool, DefaultValue, Index, MethodFlags, Trait, TraitKind};

use crate::multiname::{
    pool_string, resolve_class_ref, resolve_multiname_structured, resolve_type, ClassTypes, NsKind,
    ProgramClasses,
};
use crate::primitives;
use crate::translate::{check_method_flags, translate_method_body, MethodContext};

/// Information about a translated class.
pub struct ClassInfo {
    pub name: String,
    pub namespace: Vec<String>,
    pub struct_def: StructDef,
    pub functions: Vec<Function>,
    pub super_class: Option<String>,
    pub static_fields: Vec<StaticField>,
    pub is_interface: bool,
    /// Abstract member declarations for interface classes: (name, return_ty, params, kind).
    pub abstract_members: Vec<AbstractMember>,
    /// AS3 `dynamic` class — not sealed, allows arbitrary property access.
    pub is_dynamic: bool,
}

/// Translate a single AVM2 class (Instance + Class pair) into IR.
pub fn translate_class(
    abc: &AbcFile,
    class_idx: usize,
    program_classes: &ProgramClasses,
    type_vars: &TypeVarAllocator,
    registry: &HashMap<String, FuncId>,
) -> Result<ClassInfo, String> {
    let instance = &abc.instances[class_idx];
    let class = &abc.classes[class_idx];
    let pool = &abc.constant_pool;

    let class_qname = class_name(pool, &instance.name)?;
    let class_short_name = class_qname.name;
    let class_ns = class_qname.namespace;
    let class_types = program_classes
        .get(&resolve_class_ref(pool, &instance.name)?)
        .ok_or_else(|| format!("class `{class_short_name}` has no interned type"))?;

    // Resolve superclass name.
    let super_class = if instance.super_name.0 != 0 {
        Some(class_reference(
            pool,
            &instance.super_name,
            program_classes,
        )?)
    } else {
        None
    };

    // Interface metadata.
    let is_interface = instance.is_interface;
    // An implemented interface must be defined by the program.
    for idx in &instance.interfaces {
        class_reference(pool, idx, program_classes)?;
    }

    // Trait names are reduced to their bare name, so two traits that differ
    // only by namespace would collapse into one.
    check_trait_names(pool, &instance.traits, "instance")?;
    check_trait_names(pool, &class.traits, "static")?;

    // Build StructDef from instance Slot traits (mutable instance fields).
    let instance_fields =
        extract_instance_fields(pool, &instance.traits, program_classes, type_vars)?;
    let struct_def = StructDef {
        name: class_short_name.clone(),
        namespace: class_ns.clone(),
        fields: instance_fields,
        visibility: Visibility::Public,
    };

    let mut functions = Vec::new();

    // Constructor: Instance.init_method. A constructor must run its
    // superclass's constructor, which is only translated for `Object` (a no-op
    // the target omits); a constructor of any other class is refused.
    if let Some(sc) = super_class.as_deref().filter(|sc| *sc != "Object") {
        if !is_interface {
            return Err(format!(
                "{class_short_name}::new: the class extends `{sc}`; its superclass constructor call is not checked against that constructor's parameters or the target's `super()` ordering"
            ));
        }
    }
    let ctor = translate_class_method(
        abc,
        &instance.init_method,
        &format!("{class_short_name}::new"),
        MethodContext::ObjectConstructor,
        &class_types.instance,
        program_classes,
        type_vars,
        registry,
    )?;
    if let Some(mut func) = ctor {
        func.namespace = class_ns.clone();
        func.class = Some(class_short_name.clone());
        func.method_kind = MethodKind::Constructor;
        functions.push(func);
    } else if !is_interface {
        return Err(format!(
            "{class_short_name}::new: the constructor has no method body"
        ));
    }

    // Instance methods from traits
    let mut abstract_members: Vec<AbstractMember> = Vec::new();
    for trait_ in &instance.traits {
        if let Some((method_idx, method_kind, prefix)) = trait_method(&trait_.kind, false) {
            let bare_name = resolve_trait_bare_name(pool, trait_)?;
            let func_name = format!("{class_short_name}::{prefix}{bare_name}");
            let visibility = trait_visibility(pool, trait_)?;
            if let Some(mut func) = translate_class_method(
                abc,
                &method_idx,
                &func_name,
                MethodContext::Instance,
                &class_types.instance,
                program_classes,
                type_vars,
                registry,
            )? {
                func.namespace = class_ns.clone();
                func.class = Some(class_short_name.clone());
                func.method_kind = method_kind;
                func.visibility = visibility;
                functions.push(func);
            } else if is_interface {
                // Interface methods have no body: extract the signature from
                // the ABC method definition and record it as an abstract member.
                // `translate_class_method` already checked the index.
                let method = &abc.methods[method_idx.0 as usize];
                if method.flags.contains(MethodFlags::NEED_REST)
                    || method.params.iter().any(|p| p.default_value.is_some())
                {
                    return Err(format!(
                        "{func_name}: an abstract member cannot carry rest or optional parameters"
                    ));
                }
                let return_ty =
                    resolve_type(pool, &method.return_type, program_classes, type_vars)?;
                let params: Vec<Type> = method
                    .params
                    .iter()
                    .map(|p| resolve_type(pool, &p.kind, program_classes, type_vars))
                    .collect::<Result<_, _>>()?;
                abstract_members.push(AbstractMember {
                    name: bare_name,
                    return_ty,
                    params,
                    kind: method_kind,
                });
            } else {
                return Err(format!("{func_name}: the method has no body"));
            }
        }
    }

    // Static initializer: Class.init_method
    // cinit receives the class/scope object as `this` (AVM2 register 0),
    // so register 0 is initialized from param(0).
    let cinit = translate_class_method(
        abc,
        &class.init_method,
        &format!("{class_short_name}::cinit"),
        MethodContext::Static,
        &class_types.class,
        program_classes,
        type_vars,
        registry,
    )?;
    if let Some(mut func) = cinit {
        func.namespace = class_ns.clone();
        func.class = Some(class_short_name.clone());
        func.method_kind = MethodKind::StaticInit;
        func.visibility = Visibility::Private;
        functions.push(func);
    } else if !is_interface {
        return Err(format!(
            "{class_short_name}::cinit: the static initializer has no method body"
        ));
    }

    // Static fields: class-level slot/const traits.
    let static_fields = extract_fields(pool, &class.traits, program_classes, type_vars)?;

    // Static methods from class traits.
    // AVM2 register 0 is always reserved (global scope for statics), so
    // The implicit `this` slot keeps locals[] aligned with AVM2 register numbering.
    for trait_ in &class.traits {
        if let Some((method_idx, method_kind, prefix)) = trait_method(&trait_.kind, true) {
            let bare_name = resolve_trait_bare_name(pool, trait_)?;
            let func_name = format!("{class_short_name}::{prefix}{bare_name}");
            let visibility = trait_visibility(pool, trait_)?;
            let Some(mut func) = translate_class_method(
                abc,
                &method_idx,
                &func_name,
                MethodContext::Static,
                &class_types.class,
                program_classes,
                type_vars,
                registry,
            )?
            else {
                return Err(format!("{func_name}: the static method has no body"));
            };
            func.namespace = class_ns.clone();
            func.class = Some(class_short_name.clone());
            func.method_kind = method_kind;
            func.visibility = visibility;
            functions.push(func);
        }
    }

    Ok(ClassInfo {
        name: class_short_name,
        namespace: class_ns,
        struct_def,
        functions,
        super_class,
        static_fields,
        is_interface,
        abstract_members,
        // AS3: a class is "dynamic" when it is NOT sealed (allows arbitrary property access).
        // Interfaces are never dynamic.
        is_dynamic: !instance.is_sealed && !is_interface,
    })
}

type StructFieldVec = Vec<FieldDef>;

/// The kinds of name a trait claims within its class side.
const CLAIM_GETTER: u8 = 1;
const CLAIM_SETTER: u8 = 2;
const CLAIM_OTHER: u8 = 4;

/// Reject traits whose bare names collide. IR member names drop the trait's
/// namespace, so a collision would silently merge two distinct members. Also
/// rejects trait kinds that have no place in a class.
fn check_trait_names(pool: &ConstantPool, traits: &[Trait], side: &str) -> Result<(), String> {
    let mut claimed: HashMap<String, u8> = HashMap::new();
    for trait_ in traits {
        if !trait_.metadata.is_empty() {
            return Err(format!(
                "{side} trait `{}`: metadata tags (such as `[Embed]`) have no IR representation",
                resolve_trait_bare_name(pool, trait_)?
            ));
        }
        let bit = match &trait_.kind {
            TraitKind::Getter { .. } => CLAIM_GETTER,
            TraitKind::Setter { .. } => CLAIM_SETTER,
            TraitKind::Slot { .. } | TraitKind::Const { .. } | TraitKind::Method { .. } => {
                CLAIM_OTHER
            }
            TraitKind::Function { .. } => {
                return Err(format!(
                    "{side} function trait: a function-valued slot is not a method and has no IR representation"
                ));
            }
            TraitKind::Class { .. } => {
                return Err(format!(
                    "{side} class trait: classes are only defined by script traits"
                ));
            }
        };
        let name = resolve_trait_bare_name(pool, trait_)?;
        let conflicts = if bit == CLAIM_OTHER {
            CLAIM_GETTER | CLAIM_SETTER | CLAIM_OTHER
        } else {
            bit | CLAIM_OTHER
        };
        let entry = claimed.entry(name.clone()).or_insert(0);
        if *entry & conflicts != 0 {
            return Err(format!(
                "{side} traits: more than one member is named `{name}` (they differ only by namespace)"
            ));
        }
        *entry |= bit;
    }
    Ok(())
}

/// Extract instance Slot traits as struct fields.
///
/// An instance `const` is a per-instance read-only slot, which the IR struct
/// field cannot express (and which is not a class-level static), so it is an
/// error.
fn extract_instance_fields(
    pool: &ConstantPool,
    traits: &[Trait],
    program_classes: &ProgramClasses,
    type_vars: &TypeVarAllocator,
) -> Result<StructFieldVec, String> {
    let mut slots = Vec::new();
    for trait_ in traits {
        match &trait_.kind {
            TraitKind::Slot {
                type_name, value, ..
            } => {
                let name = resolve_trait_bare_name(pool, trait_)?;
                let ty = resolve_type(pool, type_name, program_classes, type_vars)?;
                let default = explicit_default(pool, &name, value.as_ref())?;
                slots.push(FieldDef { name, ty, default });
            }
            TraitKind::Const { .. } => {
                let name = resolve_trait_bare_name(pool, trait_)?;
                return Err(format!(
                    "instance const `{name}`: a per-instance read-only slot has no IR representation"
                ));
            }
            TraitKind::Method { .. }
            | TraitKind::Getter { .. }
            | TraitKind::Setter { .. }
            | TraitKind::Function { .. }
            | TraitKind::Class { .. } => {}
        }
    }
    Ok(slots)
}

/// Extract class-level slot/const trait fields as static fields with optional default values.
fn extract_fields(
    pool: &ConstantPool,
    traits: &[Trait],
    program_classes: &ProgramClasses,
    type_vars: &TypeVarAllocator,
) -> Result<Vec<StaticField>, String> {
    let mut fields = Vec::new();
    for trait_ in traits {
        let (type_name, value, is_const) = match &trait_.kind {
            TraitKind::Slot {
                type_name, value, ..
            } => (type_name, value, false),
            TraitKind::Const {
                type_name, value, ..
            } => (type_name, value, true),
            TraitKind::Method { .. }
            | TraitKind::Getter { .. }
            | TraitKind::Setter { .. }
            | TraitKind::Function { .. }
            | TraitKind::Class { .. } => continue,
        };
        let name = resolve_trait_bare_name(pool, trait_)?;
        let ty = resolve_type(pool, type_name, program_classes, type_vars)?;
        let default = explicit_default(pool, &name, value.as_ref())?;
        fields.push(StaticField {
            name,
            ty,
            default,
            is_const,
        });
    }
    Ok(fields)
}

/// The initial value of a slot, which must be explicit.
///
/// An AVM2 slot without an initial value holds the default of its type (NaN
/// for `Number`, `null` for `String` and objects, `undefined` for `*`, 0 for
/// `int` and `uint`, false for `Boolean`). That default would have to be
/// computed from the type and stored, which is not represented.
fn explicit_default(
    pool: &ConstantPool,
    name: &str,
    value: Option<&DefaultValue>,
) -> Result<Option<Constant>, String> {
    match value {
        Some(dv) => Ok(Some(convert_default_value(pool, dv)?)),
        None => Err(format!(
            "slot `{name}` has no initial value; the default of its type is not represented"
        )),
    }
}

/// A superclass or interface reference. The program must define the class: a
/// class outside the program has no target-neutral IR reference.
fn class_reference(
    pool: &ConstantPool,
    index: &Index<swf::avm2::types::Multiname>,
    program_classes: &ProgramClasses,
) -> Result<String, String> {
    let name = resolve_class_ref(pool, index)?;
    if name == "Object" || program_classes.contains_key(&name) {
        Ok(name)
    } else {
        Err(format!(
            "class reference `{name}` names a class defined outside the program; an external class reference has no IR representation"
        ))
    }
}

/// The method of a method-like trait, with its IR kind and name prefix.
/// Slots, consts and classes are not methods.
fn trait_method(
    kind: &TraitKind,
    is_static: bool,
) -> Option<(Index<swf::avm2::types::Method>, MethodKind, &'static str)> {
    match kind {
        TraitKind::Getter { method, .. } => Some((*method, MethodKind::Getter, "get_")),
        TraitKind::Setter { method, .. } => Some((*method, MethodKind::Setter, "set_")),
        TraitKind::Method { method, .. } => Some((
            *method,
            if is_static {
                MethodKind::Static
            } else {
                MethodKind::Instance
            },
            "",
        )),
        TraitKind::Slot { .. }
        | TraitKind::Const { .. }
        | TraitKind::Class { .. }
        | TraitKind::Function { .. } => None,
    }
}

/// Resolve the bare name of a trait (its local name, without namespace).
fn resolve_trait_bare_name(pool: &ConstantPool, trait_: &Trait) -> Result<String, String> {
    Ok(resolve_multiname_structured(pool, &trait_.name)?.name)
}

/// Determine visibility from a trait's namespace kind.
fn trait_visibility(pool: &ConstantPool, trait_: &Trait) -> Result<Visibility, String> {
    let qn = resolve_multiname_structured(pool, &trait_.name)?;
    Ok(match qn.ns_kind {
        NsKind::Package => Visibility::Public,
        NsKind::Protected | NsKind::StaticProtected => Visibility::Protected,
        NsKind::Private => Visibility::Private,
        NsKind::PackageInternal | NsKind::Namespace | NsKind::Explicit => {
            return Err(format!(
                "member `{}` is in a {:?} namespace, which has no IR visibility",
                qn.name, qn.ns_kind
            ));
        }
    })
}

/// Translate a method (by its index) into an IR function.
///
/// Register 0 is always the implicit `this`, of type `this_type`: an instance of
/// the owning class, or in a static method and the static initializer the class
/// object. It is never null (avmplus `MethodInfo::_buildMethodSignature` takes the
/// receiver's type from the traits that declare the method, and
/// `Verifier::checkParams` marks it not null).
#[allow(clippy::too_many_arguments)]
fn translate_class_method(
    abc: &AbcFile,
    method_idx: &Index<swf::avm2::types::Method>,
    func_name: &str,
    context: MethodContext,
    this_type: &Type,
    program_classes: &ProgramClasses,
    type_vars: &TypeVarAllocator,
    registry: &HashMap<String, FuncId>,
) -> Result<Option<Function>, String> {
    let idx = method_idx.0 as usize;
    if idx >= abc.methods.len() {
        return Err(format!(
            "{func_name}: method index {idx} is out of range ({} methods)",
            abc.methods.len()
        ));
    }
    let method = &abc.methods[idx];
    let pool = &abc.constant_pool;
    check_method_flags(method.flags, func_name)?;

    // Find the method body
    let body = abc
        .method_bodies
        .iter()
        .find(|b| b.method.0 == method_idx.0);
    let Some(body) = body else {
        return Ok(None); // No body: native or abstract; the caller decides.
    };

    // Build parameter types and extract parameter names.
    let mut param_types = Vec::new();
    let mut param_names: Vec<Option<String>> = Vec::new();
    param_types.push(this_type.clone());
    param_names.push(None); // `this` — backend handles via self_value
                            // We intentionally ignore HAS_PARAM_NAMES from the ABC method_info.
                            // In this SWF the param_name string indices resolve to unrelated strings
                            // (e.g. "game", "DUNGEON_WITCH_CUM_WITCH_BEDROOM") instead of the real
                            // parameter names.  Op::Debug opcodes embedded in the method body provide
                            // the correct variable names — including for parameter registers.
    let mut defaults: Vec<Option<Constant>> = Vec::new();
    defaults.push(None); // `this` has no default
    for param in &method.params {
        param_types.push(resolve_type(pool, &param.kind, program_classes, type_vars)?);
        param_names.push(None);
        defaults.push(
            param
                .default_value
                .as_ref()
                .map(|dv| convert_default_value(pool, dv))
                .transpose()?,
        );
    }

    // Trim trailing None values to keep defaults vec minimal.
    while defaults.last() == Some(&None) {
        defaults.pop();
    }

    let return_type = resolve_type(pool, &method.return_type, program_classes, type_vars)?;

    let sig = FunctionSig {
        params: param_types,
        return_ty: return_type,
        defaults,
        has_rest_param: false,
    };

    let func = translate_method_body(
        abc,
        body,
        func_name,
        sig,
        &param_names,
        true,
        context,
        program_classes,
        type_vars,
        registry,
    )?;
    Ok(Some(func))
}

/// Convert an AVM2 `DefaultValue` to an IR `Constant`.
///
/// Fails on a constant-pool index that is out of range, on `undefined` (the IR
/// has no undefined constant) and on namespace defaults (no IR constant).
fn convert_default_value(pool: &ConstantPool, dv: &DefaultValue) -> Result<Constant, String> {
    match dv {
        DefaultValue::True => Ok(Constant::Bool(true)),
        DefaultValue::False => Ok(Constant::Bool(false)),
        DefaultValue::Null => Ok(Constant::Null),
        DefaultValue::Undefined => Err("default value `undefined` has no IR constant".to_string()),
        DefaultValue::Int(idx) => {
            let i = idx.0 as usize;
            match i.checked_sub(1).and_then(|i| pool.ints.get(i)) {
                Some(v) => Ok(Constant::Int(*v)),
                None => Err(format!("default value: int pool index {i} is out of range")),
            }
        }
        DefaultValue::Uint(idx) => {
            let i = idx.0 as usize;
            match i.checked_sub(1).and_then(|i| pool.uints.get(i)) {
                Some(v) => Ok(Constant::UInt(*v as u64)),
                None => Err(format!(
                    "default value: uint pool index {i} is out of range"
                )),
            }
        }
        DefaultValue::Double(idx) => {
            let i = idx.0 as usize;
            match i.checked_sub(1).and_then(|i| pool.doubles.get(i)) {
                Some(v) => Ok(Constant::Float(*v)),
                None => Err(format!(
                    "default value: double pool index {i} is out of range"
                )),
            }
        }
        DefaultValue::String(idx) => Ok(Constant::String(pool_string(pool, idx)?)),
        DefaultValue::Namespace(_)
        | DefaultValue::Package(_)
        | DefaultValue::PackageInternal(_)
        | DefaultValue::Protected(_)
        | DefaultValue::Explicit(_)
        | DefaultValue::StaticProtected(_)
        | DefaultValue::Private(_) => {
            Err("namespace default values have no IR constant".to_string())
        }
    }
}

/// The dotted qualified name of a class, as `SymbolClass` spells it.
fn dotted_name(namespace: &[String], name: &str) -> String {
    if namespace.is_empty() {
        name.to_string()
    } else {
        format!("{}.{name}", namespace.join("."))
    }
}

/// The qualified name of a defined class. Only a package namespace names a
/// class; another namespace kind would be flattened into the bare name.
fn class_name(
    pool: &ConstantPool,
    index: &Index<swf::avm2::types::Multiname>,
) -> Result<crate::multiname::QualifiedName, String> {
    let qn = resolve_multiname_structured(pool, index)?;
    if qn.ns_kind != NsKind::Package {
        return Err(format!(
            "class `{}` is in a {:?} namespace; only a package namespace names a class, and the namespace kind would be flattened into the name",
            qn.name, qn.ns_kind
        ));
    }
    Ok(qn)
}

/// A class an ABC file defines.
pub struct DefinedClass {
    /// The name as `resolve_class_ref` spells it (`pkg.sub::Name`).
    pub qualified: String,
    /// The bare name, by which the IR interns types.
    pub short: String,
}

/// The classes an ABC file defines, in definition order (duplicates included,
/// for the caller to reject).
pub fn defined_classes(abc: &AbcFile) -> Result<Vec<DefinedClass>, String> {
    abc.instances
        .iter()
        .map(|instance| {
            let qn = class_name(&abc.constant_pool, &instance.name)?;
            Ok(DefinedClass {
                qualified: if qn.namespace.is_empty() {
                    qn.name.clone()
                } else {
                    format!("{}::{}", qn.namespace.join("."), qn.name)
                },
                short: qn.name,
            })
        })
        .collect()
}

/// Translate all classes and scripts in an ABC file into an IR module.
///
/// `defined` maps the qualified name of each class that any ABC file of the SWF
/// defines to its bare name; a reference to any other class is an error.
pub fn translate_abc_to_module(
    abc: &AbcFile,
    module_name: &str,
    document_class: Option<&str>,
    defined: &BTreeMap<String, String>,
) -> Result<Module, String> {
    let mut mb = ModuleBuilder::new(module_name);
    primitives::register_primitives(&mut mb).map_err(|e| e.to_string())?;
    let registry = mb.runtime_registry().clone();

    // Types are interned by bare name, which the caller keeps unique across the
    // SWF. A class of another ABC file is declared by name only.
    let program_classes: ProgramClasses = defined
        .iter()
        .map(|(qualified, short)| {
            let types = ClassTypes {
                instance: Type::Instance(mb.intern_type(short), vec![]),
                class: mb.intern_type_classref(short),
            };
            (qualified.clone(), types)
        })
        .collect();
    // `Object` is the root every AS3 class names as its superclass
    // (`class_reference` admits only `Object` or a program class). It is not
    // a class of the program, so it is declared here; `add_class` refuses a
    // superclass that was never declared.
    if abc.instances.iter().any(|i| i.super_name.0 != 0) {
        mb.intern_type("Object");
    }

    // Translate classes
    let mut entry_class_found = false;
    for i in 0..abc.instances.len() {
        let info = translate_class(abc, i, &program_classes, mb.type_vars(), &registry)
            .map_err(|e| format!("class #{i}: {e}"))?;
        if document_class == Some(dotted_name(&info.namespace, &info.name).as_str()) {
            entry_class_found = true;
        }
        let type_id = mb
            .add_struct(info.struct_def)
            .map_err(|e| format!("class #{i}: {e}"))?;

        let mut method_ids = Vec::new();
        for func in info.functions {
            let fid = mb
                .add_function(func)
                .map_err(|e| format!("class #{i}: {e}"))?;
            method_ids.push(fid);
        }

        mb.add_class(ClassDef {
            name: info.name,
            namespace: info.namespace,
            type_id,
            methods: method_ids,
            super_class: info.super_class,
            visibility: Visibility::Public,
            static_fields: info.static_fields,
            is_interface: info.is_interface,
            abstract_members: info.abstract_members,
            is_dynamic: info.is_dynamic,
            // An AVM2 slot defaults to its type's default (NaN, null, undefined),
            // not to zero; every slot's initial value is explicit instead.
            zero_initialized: false,
        })
        .map_err(|e| format!("class #{i}: {e}"))?;
    }

    // A script initializer runs class setup and package-level variable
    // initializers. Neither has an IR form, and the script's package-level
    // slots/consts and functions are only reachable through it, so a script
    // cannot be dropped silently.
    if let Some(script) = abc.scripts.first() {
        return Err(format!(
            "script #0: the script initializer (method {}) and its {} package-level traits are not translated; class setup and package-level initializers have no IR form",
            script.init_method.0,
            script.traits.len()
        ));
    }

    if let Some(name) = document_class {
        if entry_class_found {
            mb.set_entry_point(EntryPoint::ConstructClass(name.to_string()));
        }
    }

    Ok(mb.build())
}

#[cfg(test)]
mod tests {
    use super::*;
    use swf::avm2::types::{Class, Instance, Method, MethodBody, Multiname, Namespace};

    /// An ABC defining class `C` whose constructor, static initializer, static
    /// method and instance method each consist of `returnvoid`.
    fn abc_with_class() -> AbcFile {
        let mut multinames = Vec::new();
        for name in 2..=5 {
            multinames.push(Multiname::QName {
                namespace: Index::new(1),
                name: Index::new(name),
            });
        }
        let method_trait = |name, method| Trait {
            name: Index::new(name),
            kind: TraitKind::Method {
                disp_id: 0,
                method: Index::new(method),
            },
            metadata: vec![],
            is_final: false,
            is_override: false,
        };
        AbcFile {
            major_version: 46,
            minor_version: 16,
            constant_pool: ConstantPool {
                ints: vec![],
                uints: vec![],
                doubles: vec![],
                strings: ["", "C", "Object", "stat", "inst"]
                    .map(|s| s.as_bytes().to_vec())
                    .to_vec(),
                namespaces: vec![Namespace::Package(Index::new(1))],
                namespace_sets: vec![],
                multinames,
            },
            methods: (0..4)
                .map(|_| Method {
                    name: Index::new(0),
                    params: vec![],
                    return_type: Index::new(0),
                    flags: MethodFlags::empty(),
                    body: None,
                })
                .collect(),
            metadata: vec![],
            instances: vec![Instance {
                name: Index::new(1),
                super_name: Index::new(2),
                is_sealed: true,
                is_final: false,
                is_interface: false,
                protected_namespace: None,
                interfaces: vec![],
                init_method: Index::new(0),
                traits: vec![method_trait(4, 3)],
            }],
            classes: vec![Class {
                init_method: Index::new(1),
                traits: vec![method_trait(3, 2)],
            }],
            scripts: vec![],
            method_bodies: (0..4)
                .map(|method| MethodBody {
                    method: Index::new(method),
                    max_stack: 1,
                    num_locals: 1,
                    init_scope_depth: 0,
                    max_scope_depth: 1,
                    code: vec![0x47],
                    exceptions: vec![],
                    traits: vec![],
                })
                .collect(),
        }
    }

    #[test]
    fn this_is_an_instance_or_in_a_static_context_the_class() {
        let abc = abc_with_class();
        let defined = [("C".to_string(), "C".to_string())].into();
        let module = translate_abc_to_module(&abc, "test", None, &defined).unwrap();
        let instance = Type::Instance(module.find_type("C").unwrap(), vec![]);
        let mut seen = Vec::new();
        for (id, func) in module.functions.iter().filter(|(_, f)| f.class.is_some()) {
            let this = &func.sig.params[0];
            match func.method_kind {
                MethodKind::Static | MethodKind::StaticInit => {
                    let Type::ClassRef(class) = this else {
                        panic!("{this:?}");
                    };
                    assert_eq!(module.type_name_opt(*class), Some("C"));
                }
                _ => assert_eq!(*this, instance),
            }
            seen.push(module.func_name(id).to_string());
        }
        assert_eq!(seen, ["C::new", "C::inst", "C::cinit", "C::stat"]);
    }
}
