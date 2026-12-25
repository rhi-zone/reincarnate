//! One ill-typed module per rule, each refused for that rule alone, and
//! well-typed modules that pass.

use super::*;
use crate::entity::EntityRef;
use crate::ir::builder::{FunctionBuilder, ModuleBuilder};
use crate::ir::coroutine::CoroutineInfo;
use crate::ir::func::{CaptureMode, InlineHint, MethodKind, Visibility};
use crate::ir::inst::{CastKind, CmpKind, Inst, Op, Terminator};
use crate::ir::module::{ClassDef, FieldDef, Global, StaticField, StructDef};
use crate::ir::ty::FunctionSig;
use crate::ir::{BlockId, Function, ValueId};

const F64: Type = Type::Float(64);
const I32: Type = Type::Int(32);
const I64: Type = Type::Int(64);
const U32: Type = Type::UInt(32);

fn option(ty: Type) -> Type {
    Type::Option(Box::new(ty))
}

fn array(ty: Type) -> Type {
    Type::Array(Box::new(ty))
}

fn sig(params: &[Type], return_ty: Type) -> FunctionSig {
    FunctionSig {
        params: params.to_vec(),
        return_ty,
        ..Default::default()
    }
}

/// The function `f` of the module `mb`, built by `build`.
fn function(
    mb: &ModuleBuilder,
    params: &[Type],
    return_ty: Type,
    build: impl FnOnce(&mut FunctionBuilder),
) -> Function {
    let mut fb = FunctionBuilder::new(
        "f",
        sig(params, return_ty),
        Visibility::Public,
        mb.type_vars(),
    );
    fb.set_registry(mb.runtime_registry().clone());
    build(&mut fb);
    fb.build()
}

fn add(
    mb: &mut ModuleBuilder,
    params: &[Type],
    return_ty: Type,
    build: impl FnOnce(&mut FunctionBuilder),
) {
    let f = function(mb, params, return_ty, build);
    mb.add_function(f).unwrap();
}

fn refusals(mb: ModuleBuilder) -> Vec<Refusal> {
    match check_module(mb.build()) {
        Ok(_) => panic!("the module was accepted"),
        Err(CoreError::IllTyped { refusals, .. }) => refusals,
        Err(e) => panic!("wrong error: {e}"),
    }
}

/// The module is refused in one place, by `rule`, and the message contains
/// each of `mentions`.
#[track_caller]
fn refused_module(mb: ModuleBuilder, rule: Rule, mentions: &[&str]) -> Refusal {
    let mut all = refusals(mb);
    assert_eq!(all.len(), 1, "expected one refusal: {all:#?}");
    let refusal = all.remove(0);
    let text = refusal.to_string();
    assert_eq!(refusal.rule, rule, "{text}");
    for m in mentions {
        assert!(text.contains(m), "`{m}` is not in: {text}");
    }
    refusal
}

/// As [`refused_module`], for a module of one function `f` that returns
/// nothing.
#[track_caller]
fn refused(
    params: &[Type],
    build: impl FnOnce(&mut FunctionBuilder),
    rule: Rule,
    mentions: &[&str],
) -> Refusal {
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, params, Type::Void, build);
    refused_module(mb, rule, mentions)
}

#[track_caller]
fn accepted_module(mb: ModuleBuilder) {
    if let Err(e) = check_module(mb.build()) {
        panic!("{e}");
    }
}

#[track_caller]
fn accepted(params: &[Type], return_ty: Type, build: impl FnOnce(&mut FunctionBuilder)) {
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, params, return_ty, build);
    accepted_module(mb);
}

/// `Point { x: Float, y: Float }`, its subclass `Point3 { z: Float }` and the
/// unrelated `Label { text: String }`.
fn classes(mb: &mut ModuleBuilder) -> (Type, Type, Type) {
    let mut declare = |name: &str, fields: &[(&str, Type)], super_class: Option<&str>| {
        let type_id = mb
            .add_struct(StructDef {
                name: name.into(),
                namespace: vec![],
                fields: fields
                    .iter()
                    .map(|(name, ty)| FieldDef {
                        name: name.to_string(),
                        ty: ty.clone(),
                        default: None,
                    })
                    .collect(),
                visibility: Visibility::Public,
            })
            .unwrap();
        mb.add_class(class(name, type_id, super_class)).unwrap();
        Type::Instance(type_id, vec![])
    };
    (
        declare("Point", &[("x", F64), ("y", F64)], None),
        declare("Point3", &[("z", F64)], Some("Point")),
        declare("Label", &[("text", Type::String)], None),
    )
}

fn class(name: &str, type_id: crate::ir::TypeId, super_class: Option<&str>) -> ClassDef {
    ClassDef {
        name: name.into(),
        namespace: vec![],
        type_id,
        methods: vec![],
        super_class: super_class.map(str::to_string),
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    }
}

// ---------------------------------------------------------------------------
// Refusal text
// ---------------------------------------------------------------------------

#[test]
fn a_refusal_names_the_function_the_op_the_value_its_type_and_its_producer() {
    let r = refused(
        &[],
        |fb| {
            let s = fb.const_string("a");
            fb.name_value(s, "greeting".into());
            let n = fb.const_float(1.0);
            fb.try_call_named("add_f64", &[n, s], F64).unwrap();
        },
        Rule::OperandType,
        &["argument 1 of `add_f64` must be Float(64)"],
    );
    assert_eq!(r.location, "function `f`");
    assert_eq!(r.site, "Call of `add_f64` in block0");
    let v = r.value.unwrap();
    assert_eq!(v.value, "v0 (`greeting`)");
    assert_eq!(v.ty, "String");
    assert_eq!(v.produced_by, "Const String(\"a\") in block0");
}

#[test]
fn every_refusal_is_reported() {
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, &[Type::String], Type::Void, |fb| {
        let s = fb.param(0);
        fb.try_call_named("neg_f64", &[s], F64).unwrap();
        fb.try_call_named("not_bool", &[s], Type::Bool).unwrap();
    });
    assert_eq!(refusals(mb).len(), 2);
}

// ---------------------------------------------------------------------------
// Unusable types, wherever they appear
// ---------------------------------------------------------------------------

#[test]
fn value_and_type_variables_are_refused_in_values() {
    for (ty, rule) in [
        (Type::Value, Rule::DynamicValue),
        (array(Type::Value), Rule::DynamicValue),
        (
            crate::ir::TypeVarAllocator::new().fresh_var(),
            Rule::UnresolvedType,
        ),
    ] {
        // The global gives the reference a usable type of its own.
        let mut mb = ModuleBuilder::new("m");
        mb.add_global(global("g", F64, None));
        add(&mut mb, &[], Type::Void, |fb| {
            fb.global_ref("g", ty.clone());
        });
        refused_module(mb, rule, &["GlobalRef of `g`", "the type of the result"]);
    }
}

#[test]
fn value_is_refused_in_a_signature() {
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, &[Type::Value], array(Type::Value), |fb| {
        let p = fb.param(0);
        fb.ret(Some(p));
    });
    let all = refusals(mb);
    assert!(all.iter().all(|r| r.rule == Rule::DynamicValue), "{all:#?}");
    let has = |what: &str| all.iter().any(|r| r.reason.contains(what));
    assert!(has("parameter 0") && has("return type"), "{all:#?}");
}

#[test]
fn value_is_refused_in_a_block_parameter() {
    refused(
        &[F64],
        |fb| {
            let p = fb.param(0);
            let (b, _) = fb.create_block_with_params(&[Type::Value]);
            fb.br(b, &[p]).unwrap();
        },
        Rule::DynamicValue,
        &["parameter 0 of block1"],
    );
}

#[test]
fn value_is_refused_as_the_target_of_a_cast_and_a_check() {
    // The cast's result is refused as well.
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, &[F64], Type::Void, |fb| {
        let p = fb.param(0);
        fb.coerce(p, Type::Value);
    });
    assert!(refusals(mb)
        .iter()
        .all(|r| r.rule == Rule::DynamicValue && r.site.starts_with("Cast")));
    refused(
        &[F64],
        |fb| {
            let p = fb.param(0);
            fb.type_check(p, Type::Value);
        },
        Rule::DynamicValue,
        &["the type checked for"],
    );
}

fn global(name: &str, ty: Type, init: Option<Constant>) -> Global {
    Global {
        name: name.into(),
        ty,
        visibility: Visibility::Public,
        mutable: true,
        init,
    }
}

#[test]
fn value_is_refused_in_declarations() {
    let mut mb = ModuleBuilder::new("m");
    mb.add_global(global("g", Type::Value, None));
    refused_module(mb, Rule::DynamicValue, &["global `g`"]);

    let mut mb = ModuleBuilder::new("m");
    mb.add_struct(StructDef {
        name: "S".into(),
        namespace: vec![],
        fields: vec![FieldDef {
            name: "a".into(),
            ty: Type::Value,
            default: None,
        }],
        visibility: Visibility::Public,
    })
    .unwrap();
    refused_module(mb, Rule::DynamicValue, &["type `S`", "field `a`"]);

    let mut mb = ModuleBuilder::new("m");
    let id = mb.intern_type("C");
    let mut def = class("C", id, None);
    def.static_fields.push(StaticField {
        name: "s".into(),
        ty: Type::Value,
        default: None,
        is_const: false,
    });
    mb.add_class(def).unwrap();
    refused_module(mb, Rule::DynamicValue, &["class `C`", "static field `s`"]);
}

#[test]
fn an_initial_value_must_be_of_the_declared_type() {
    let mut mb = ModuleBuilder::new("m");
    mb.add_global(global("g", F64, Some(Constant::String("a".into()))));
    refused_module(mb, Rule::OperandType, &["global `g`", "initial value"]);

    let mut mb = ModuleBuilder::new("m");
    mb.add_global(global("g", option(F64), Some(Constant::Null)));
    mb.add_global(global("h", option(F64), Some(Constant::Float(1.0))));
    accepted_module(mb);
}

#[test]
fn a_type_that_is_not_declared_is_refused() {
    refused(
        &[],
        |fb| {
            let n = fb.const_float(1.0);
            fb.type_check(n, Type::Instance(crate::ir::TypeId::new(99), vec![]));
        },
        Rule::Malformed,
        &["type id 99 is not declared"],
    );
}

#[test]
fn type_arguments_are_refused_as_unestablished() {
    let mut mb = ModuleBuilder::new("m");
    let id = mb.intern_type("Box");
    add(&mut mb, &[F64], Type::Void, |fb| {
        let p = fb.param(0);
        fb.type_check(p, Type::Instance(id, vec![F64]));
    });
    refused_module(mb, Rule::Unestablished, &["Box<Float(64)>", "arguments"]);
}

#[test]
fn a_number_of_an_undefined_width_is_refused() {
    refused(
        &[F64],
        |fb| {
            let p = fb.param(0);
            fb.type_check(p, Type::Float(16));
        },
        Rule::Unestablished,
        &["Float(16)", "width"],
    );
}

// ---------------------------------------------------------------------------
// Calls
// ---------------------------------------------------------------------------

#[test]
fn a_call_with_the_wrong_number_of_arguments_is_refused() {
    refused(
        &[F64],
        |fb| {
            let p = fb.param(0);
            fb.try_call_named("add_f64", &[p], F64).unwrap();
        },
        Rule::ArgumentCount,
        &["`add_f64` takes 2 argument(s) but 1 are passed"],
    );
}

#[test]
fn a_call_result_of_another_type_is_refused() {
    refused(
        &[F64],
        |fb| {
            let p = fb.param(0);
            fb.try_call_named("add_f64", &[p, p], Type::String).unwrap();
        },
        Rule::ResultType,
        &["determine the result type Float(64)", "of type String"],
    );
}

#[test]
fn a_call_to_a_function_that_does_not_exist_is_refused() {
    refused(
        &[],
        |fb| {
            fb.call(FuncId::new(10_000), &[], Type::Void);
        },
        Rule::UnknownReference,
        &["function id 10000"],
    );
}

#[test]
fn a_call_whose_signature_takes_or_returns_value_is_refused() {
    let mut mb = ModuleBuilder::new("m");
    mb.register_runtime("takes", sig(&[Type::Value], Type::Void))
        .unwrap();
    add(&mut mb, &[F64], Type::Void, |fb| {
        let p = fb.param(0);
        fb.try_call_named("takes", &[p], Type::Void).unwrap();
    });
    refused_module(mb, Rule::DynamicValue, &["parameter 0 of `takes`"]);

    // The caller recorded a usable type for a result that has none.
    let mut mb = ModuleBuilder::new("m");
    mb.register_runtime("gives", sig(&[], Type::Value)).unwrap();
    add(&mut mb, &[], Type::Void, |fb| {
        fb.try_call_named("gives", &[], F64).unwrap();
    });
    refused_module(mb, Rule::DynamicValue, &["the return type of `gives`"]);
}

#[test]
fn an_uncalled_declaration_with_value_is_not_code() {
    let mut mb = ModuleBuilder::new("m");
    mb.register_runtime("dynamic", sig(&[Type::Value], Type::Value))
        .unwrap();
    accepted_module(mb);
}

#[test]
fn a_runtime_function_with_a_body_is_checked() {
    let mut mb = ModuleBuilder::new("m");
    let id = mb.register_runtime("body", sig(&[], F64)).unwrap();
    mb.module_mut().functions[id].inline_hint = InlineHint::Never;
    refused_module(mb, Rule::MissingReturn, &["function `body`"]);
}

/// `g(a: Float, b: Float = 1.0, ...rest: Float[])`, called with `args` floats.
fn call_with_optional_arguments(rest: bool, args: usize) -> ModuleBuilder {
    let mut mb = ModuleBuilder::new("m");
    let mut g = sig(&[F64, F64], Type::Void);
    g.defaults = vec![None, Some(Constant::Float(1.0))];
    if rest {
        g.params.push(array(F64));
        g.defaults.push(None);
        g.has_rest_param = true;
    }
    mb.register_runtime("g", g).unwrap();
    add(&mut mb, &[F64], Type::Void, |fb| {
        let p = fb.param(0);
        fb.try_call_named("g", &vec![p; args], Type::Void).unwrap();
    });
    mb
}

#[test]
fn defaults_and_rest_parameters_decide_the_argument_count() {
    for args in 1..=2 {
        accepted_module(call_with_optional_arguments(false, args));
    }
    for args in 1..=5 {
        accepted_module(call_with_optional_arguments(true, args));
    }
    refused_module(
        call_with_optional_arguments(false, 0),
        Rule::ArgumentCount,
        &["`g` takes 1 to 2"],
    );
    refused_module(
        call_with_optional_arguments(false, 3),
        Rule::ArgumentCount,
        &["`g` takes 1 to 2"],
    );
    refused_module(
        call_with_optional_arguments(true, 0),
        Rule::ArgumentCount,
        &["at least 1"],
    );
}

#[test]
fn a_rest_argument_must_be_of_the_element_type() {
    let mut mb = ModuleBuilder::new("m");
    let mut g = sig(&[array(F64)], Type::Void);
    g.has_rest_param = true;
    mb.register_runtime("g", g).unwrap();
    add(&mut mb, &[F64, Type::String], Type::Void, |fb| {
        let (n, s) = (fb.param(0), fb.param(1));
        fb.try_call_named("g", &[n, s], Type::Void).unwrap();
    });
    refused_module(mb, Rule::OperandType, &["must be Float(64)", "String"]);
}

#[test]
fn a_rest_parameter_that_is_not_an_array_is_refused() {
    let mut mb = ModuleBuilder::new("m");
    let mut g = sig(&[F64], Type::Void);
    g.has_rest_param = true;
    mb.register_runtime("g", g).unwrap();
    add(&mut mb, &[F64], Type::Void, |fb| {
        let p = fb.param(0);
        fb.try_call_named("g", &[p], Type::Void).unwrap();
    });
    refused_module(mb, Rule::Unestablished, &["rest parameter"]);
}

#[test]
fn a_default_must_be_of_the_parameter_type() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[F64], Type::Void, |_| {});
    f.sig.defaults = vec![Some(Constant::Bool(true))];
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::OperandType, &["the default Bool(true)"]);
}

#[test]
fn indirect_calls_are_checked_against_the_function_type() {
    let callee = Type::Function(Box::new(sig(&[F64], Type::String)));
    accepted(&[callee.clone(), F64], Type::String, |fb| {
        let (g, n) = (fb.param(0), fb.param(1));
        let r = fb.call_indirect(g, &[n], Type::String);
        fb.ret(Some(r));
    });
    refused(
        &[callee, Type::Bool],
        |fb| {
            let (g, b) = (fb.param(0), fb.param(1));
            fb.call_indirect(g, &[b], Type::String);
        },
        Rule::OperandType,
        &["argument 0 of the called value"],
    );
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            fb.call_indirect(n, &[], F64);
        },
        Rule::OperandType,
        &["must be a function"],
    );
}

fn closure_module(mode: CaptureMode, captured: Type) -> ModuleBuilder {
    let mut mb = ModuleBuilder::new("m");
    let mut fb = FunctionBuilder::new(
        "body",
        sig(&[], F64),
        Visibility::Private,
        &crate::ir::TypeVarAllocator::new(),
    );
    fb.set_method_kind(MethodKind::Closure);
    let c = fb.add_capture_params(vec![("n".into(), F64, mode)]);
    fb.ret(Some(c[0]));
    mb.add_function(fb.build()).unwrap();
    add(&mut mb, &[captured], Type::Void, |fb| {
        let p = fb.param(0);
        fb.make_closure("body", &[p], Type::Function(Box::new(sig(&[], F64))));
    });
    mb
}

#[test]
fn closures_are_checked_against_their_captures() {
    accepted_module(closure_module(CaptureMode::ByValue, F64));
    refused_module(
        closure_module(CaptureMode::ByValue, Type::String),
        Rule::OperandType,
        &["the capture `n` must be Float(64)"],
    );
    refused_module(
        closure_module(CaptureMode::ByRef, F64),
        Rule::Unestablished,
        &["capture by reference"],
    );
    let r = Type::Function(Box::new(sig(&[], F64)));
    refused(
        &[],
        |fb| {
            fb.make_closure("missing", &[], r);
        },
        Rule::UnknownReference,
        &["no function `missing`"],
    );
}

// ---------------------------------------------------------------------------
// Core builtins that work on operands of any type
// ---------------------------------------------------------------------------

#[test]
fn select_gives_the_type_of_its_arms() {
    accepted(&[Type::Bool, F64], F64, |fb| {
        let (c, n) = (fb.param(0), fb.param(1));
        let r = fb.select(c, n, n, F64);
        fb.ret(Some(r));
    });
    accepted(&[Type::Bool, F64, Type::String], Type::Void, |fb| {
        let (c, n, s) = (fb.param(0), fb.param(1), fb.param(2));
        fb.select(c, n, s, Type::Union(vec![Type::String, F64]));
    });
    refused(
        &[Type::Bool, F64, Type::String],
        |fb| {
            let (c, n, s) = (fb.param(0), fb.param(1), fb.param(2));
            fb.select(c, n, s, F64);
        },
        Rule::ResultType,
        &["Union(Float(64) | String)"],
    );
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            fb.select(n, n, n, F64);
        },
        Rule::OperandType,
        &["the condition of `select` must be Bool"],
    );
}

#[test]
fn comparisons_take_two_values_of_one_scalar_type() {
    for ty in [Type::Bool, I32, I64, U32, F64, Type::String] {
        accepted(&[ty.clone(), ty], Type::Bool, |fb| {
            let (a, b) = (fb.param(0), fb.param(1));
            let r = fb.cmp(CmpKind::Lt, a, b);
            fb.ret(Some(r));
        });
    }
    let compare = |fb: &mut FunctionBuilder| {
        let (a, b) = (fb.param(0), fb.param(1));
        fb.cmp(CmpKind::Eq, a, b);
    };
    refused(
        &[I32, Type::String],
        compare,
        Rule::OperandType,
        &["Int(32) is compared with a value of another type"],
    );
    // One member of the union is fine, the other is not.
    refused(
        &[Type::Union(vec![F64, Type::String]), F64],
        compare,
        Rule::OperandType,
        &["another type"],
    );
    refused(
        &[option(F64), F64],
        compare,
        Rule::Unestablished,
        &["may be null"],
    );
    refused(
        &[array(F64), array(F64)],
        compare,
        Rule::Unestablished,
        &["not scalars"],
    );
}

#[test]
fn array_builtins_take_any_element_type() {
    accepted(&[array(F64), F64], Type::Void, |fb| {
        let (a, n) = (fb.param(0), fb.param(1));
        fb.try_call_named("array_length_arr", &[a], F64).unwrap();
        fb.try_call_named("array_contains_arr", &[a, n], Type::Bool)
            .unwrap();
    });
    refused(
        &[Type::String],
        |fb| {
            let s = fb.param(0);
            fb.try_call_named("array_length_arr", &[s], F64).unwrap();
        },
        Rule::OperandType,
        &["must be an array"],
    );
    refused(
        &[array(F64), Type::String],
        |fb| {
            let (a, s) = (fb.param(0), fb.param(1));
            fb.try_call_named("array_contains_arr", &[a, s], Type::Bool)
                .unwrap();
        },
        Rule::OperandType,
        &["the value searched for must be Float(64)"],
    );
    refused(
        &[array(array(F64)), array(F64)],
        |fb| {
            let (a, e) = (fb.param(0), fb.param(1));
            fb.try_call_named("array_contains_arr", &[a, e], Type::Bool)
                .unwrap();
        },
        Rule::Unestablished,
        &["are equal"],
    );
    refused(
        &[],
        |fb| {
            fb.try_call_named("cmp_eq", &[], Type::Bool).unwrap();
        },
        Rule::ArgumentCount,
        &["`cmp_eq` takes 2"],
    );
}

// ---------------------------------------------------------------------------
// Subsumption
// ---------------------------------------------------------------------------

/// A module whose function `f(p: from)` returns `p` as a `to`.
fn returns_as(from: &Type, to: &Type) -> ModuleBuilder {
    let mut mb = ModuleBuilder::new("m");
    classes(&mut mb);
    add(&mut mb, std::slice::from_ref(from), to.clone(), |fb| {
        let p = fb.param(0);
        fb.ret(Some(p));
    });
    mb
}

#[test]
fn a_value_may_stand_where_a_wider_type_is_wanted() {
    let (point, point3, label) = classes(&mut ModuleBuilder::new("m"));
    let union = |types: &[Type]| Type::Union(types.to_vec());
    let func =
        |p: &Type, r: &Type| Type::Function(Box::new(sig(std::slice::from_ref(p), r.clone())));
    for (from, to) in [
        (F64, option(F64)),
        (option(point3.clone()), option(point.clone())),
        (F64, union(&[Type::String, F64])),
        (union(&[F64, Type::String]), union(&[Type::String, F64])),
        (option(F64), union(&[option(F64), Type::String])),
        (point3.clone(), point.clone()),
        (union(&[point.clone(), point3.clone()]), point.clone()),
        (func(&point, &point3), func(&point3, &point)),
    ] {
        accepted_module(returns_as(&from, &to));
    }
    for (from, to) in [
        (I32, F64),
        (option(F64), F64),
        // One member is accepted, the other is not.
        (union(&[F64, Type::String]), F64),
        (point.clone(), point3.clone()),
        (label, point.clone()),
        (array(point3.clone()), array(point.clone())),
        (func(&point3, &point), func(&point, &point3)),
    ] {
        refused_module(
            returns_as(&from, &to),
            Rule::OperandType,
            &["the returned value must be"],
        );
    }
}

// ---------------------------------------------------------------------------
// Constants, fields, globals, aggregates
// ---------------------------------------------------------------------------

fn with_const(c: Constant, ty: Type) -> ModuleBuilder {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[], Type::Void, |fb| {
        fb.const_bool(true);
    });
    let id = f.insts.keys().next().unwrap();
    let v = f.insts[id].result.unwrap();
    f.insts[id].op = Op::Const(c);
    f.value_types[v] = ty;
    mb.add_function(f).unwrap();
    mb
}

#[test]
fn a_constant_is_of_a_type_that_holds_it() {
    for (c, ty) in [
        (Constant::Int(-128), Type::Int(8)),
        (Constant::UInt(4_294_967_295), U32),
        (Constant::Int64(1), I64),
        (Constant::Float(0.5), Type::Float(32)),
    ] {
        accepted_module(with_const(c, ty));
    }
    for (c, ty) in [
        (Constant::Int(128), Type::Int(8)),
        (Constant::Int(1), I64),
        (Constant::Int(1), F64),
        (Constant::UInt(4_294_967_296), U32),
        (Constant::Float(0.1), Type::Float(32)),
        (Constant::String("1".into()), F64),
    ] {
        refused_module(with_const(c, ty), Rule::ResultType, &["the constant"]);
    }
}

#[test]
fn null_has_no_type_of_its_own() {
    refused(
        &[],
        |fb| {
            fb.const_null();
        },
        Rule::DynamicValue,
        &["Const Null", "Option(Value)"],
    );
    refused_module(
        with_const(Constant::Null, option(F64)),
        Rule::Unestablished,
        &["no type for null alone"],
    );
}

fn with_point(return_ty: Type, build: impl FnOnce(&mut FunctionBuilder)) -> ModuleBuilder {
    let mut mb = ModuleBuilder::new("m");
    let (_, point3, label) = classes(&mut mb);
    add(&mut mb, &[point3, label], return_ty, build);
    mb
}

#[test]
fn fields_have_their_declared_type() {
    accepted_module(with_point(F64, |fb| {
        let p = fb.param(0);
        // `x` is inherited.
        let x = fb.get_field(p, "x", F64);
        fb.set_field(p, "z", x);
        fb.ret(Some(x));
    }));
    refused_module(
        with_point(Type::Void, |fb| {
            let p = fb.param(0);
            fb.get_field(p, "x", Type::String);
        }),
        Rule::ResultType,
        &["GetField of `x`", "Float(64)"],
    );
    refused_module(
        with_point(Type::Void, |fb| {
            let p = fb.param(0);
            fb.get_field(p, "w", F64);
        }),
        Rule::UnknownReference,
        &["`Point3` declares no field `w`"],
    );
    refused_module(
        with_point(Type::Void, |fb| {
            let (p, l) = (fb.param(0), fb.param(1));
            fb.set_field(p, "x", l);
        }),
        Rule::OperandType,
        &["the value of field `x` must be Float(64)", "Label"],
    );
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            fb.get_field(n, "x", F64);
        },
        Rule::OperandType,
        &["Float(64) has no fields"],
    );
}

#[test]
fn a_field_of_a_union_must_exist_in_every_member() {
    let mut mb = ModuleBuilder::new("m");
    let (point, _, label) = classes(&mut mb);
    let either = Type::Union(vec![point.clone(), label]);
    add(&mut mb, &[either], Type::Void, |fb| {
        let p = fb.param(0);
        fb.get_field(p, "x", F64);
    });
    refused_module(mb, Rule::UnknownReference, &["`Label` declares no field"]);

    let mut mb = ModuleBuilder::new("m");
    let (point, ..) = classes(&mut mb);
    add(&mut mb, &[option(point)], Type::Void, |fb| {
        let p = fb.param(0);
        fb.get_field(p, "x", F64);
    });
    refused_module(mb, Rule::OperandType, &["null has no fields"]);
}

#[test]
fn a_global_has_its_declared_type() {
    let module = |name: &str, ty: Type| {
        let mut mb = ModuleBuilder::new("m");
        mb.add_global(global("g", F64, None));
        add(&mut mb, &[], Type::Void, |fb| {
            fb.global_ref(name, ty);
        });
        mb
    };
    accepted_module(module("g", F64));
    refused_module(module("g", Type::String), Rule::ResultType, &["Float(64)"]);
    refused_module(module("h", F64), Rule::UnknownReference, &["no global `h`"]);
}

/// `StructInit` of `Point` with `fields`, each a float or a string. The builder
/// leaves the result untyped, so its type is written here.
fn point_literal(fields: &[(&str, Type)]) -> ModuleBuilder {
    let mut mb = ModuleBuilder::new("m");
    let (point, ..) = classes(&mut mb);
    let types: Vec<Type> = fields.iter().map(|(_, ty)| ty.clone()).collect();
    let mut result = None;
    let mut f = function(&mb, &types, Type::Void, |fb| {
        let given = fields
            .iter()
            .enumerate()
            .map(|(i, (name, _))| (name.to_string(), fb.param(i)))
            .collect();
        result = Some(fb.struct_init("Point", given));
    });
    f.value_types[result.unwrap()] = point;
    mb.add_function(f).unwrap();
    mb
}

#[test]
fn a_struct_literal_gives_each_field_once() {
    accepted_module(point_literal(&[("x", F64), ("y", F64)]));
    refused_module(
        point_literal(&[("x", F64), ("y", Type::String)]),
        Rule::OperandType,
        &["the value of field `y`"],
    );
    refused_module(
        point_literal(&[("x", F64)]),
        Rule::ArgumentCount,
        &["field `y` of `Point` is not given"],
    );
    refused_module(
        point_literal(&[("x", F64), ("y", F64), ("w", F64)]),
        Rule::UnknownReference,
        &["declares no field `w`"],
    );
    refused_module(
        point_literal(&[("x", F64), ("y", F64), ("x", F64)]),
        Rule::Malformed,
        &["given twice"],
    );
}

#[test]
fn array_and_tuple_literals_have_the_type_of_their_elements() {
    accepted(&[F64, Type::String], Type::Void, |fb| {
        let (n, s) = (fb.param(0), fb.param(1));
        fb.array_init(&[n, n], F64);
        fb.tuple_init(&[n, s], vec![F64, Type::String]);
    });
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            fb.array_init(&[n], Type::String);
        },
        Rule::ResultType,
        &["Array(Float(64))"],
    );
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            fb.tuple_init(&[n], vec![Type::String]);
        },
        Rule::ResultType,
        &["Tuple(Float(64))"],
    );
    refused(
        &[F64, Type::String],
        |fb| {
            let (n, s) = (fb.param(0), fb.param(1));
            fb.array_init(&[n, s], F64);
        },
        Rule::Unestablished,
        &["elements have different types"],
    );
    refused(
        &[],
        |fb| {
            fb.array_init(&[], F64);
        },
        Rule::Unestablished,
        &["no elements"],
    );
}

// ---------------------------------------------------------------------------
// Conversions
// ---------------------------------------------------------------------------

#[test]
fn only_defined_conversions_are_accepted() {
    for (from, to) in [
        (F64, I32),
        (I32, F64),
        (I32, I64),
        (I64, I32),
        (I64, U32),
        (I64, Type::String),
        (Type::Bool, F64),
        (F64, Type::Bool),
        // Every member converts.
        (Type::Union(vec![I32, Type::Bool]), F64),
        // No conversion is needed.
        (F64, option(F64)),
    ] {
        accepted(std::slice::from_ref(&from), to.clone(), |fb| {
            let p = fb.param(0);
            let r = fb.coerce(p, to);
            fb.ret(Some(r));
        });
    }
    for (from, to) in [
        (F64, I64),
        (F64, U32),
        (I32, U32),
        (F64, Type::Int(8)),
        (F64, Type::Float(32)),
        (F64, Type::String),
        (Type::Bool, Type::String),
        (Type::String, F64),
        (Type::String, Type::Bool),
        (array(F64), Type::String),
        (option(F64), I32),
        (Type::Union(vec![I32, Type::String]), F64),
    ] {
        refused(
            &[from],
            |fb| {
                let p = fb.param(0);
                fb.coerce(p, to);
            },
            Rule::Unestablished,
            &["converting"],
        );
    }
}

#[test]
fn a_cast_result_is_of_the_target_type() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[I32], Type::Void, |fb| {
        let p = fb.param(0);
        fb.coerce(p, F64);
    });
    f.value_types[ValueId::new(1)] = Type::String;
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::ResultType, &["Cast", "Float(64)"]);
}

#[test]
fn a_checked_cast_that_can_fail_is_refused_as_unestablished() {
    let cast = |from: usize, to: usize| {
        let mut mb = ModuleBuilder::new("m");
        let (point, point3, _) = classes(&mut mb);
        let types = [point, point3];
        add(&mut mb, &[types[from].clone()], Type::Void, |fb| {
            let p = fb.param(0);
            fb.cast(p, types[to].clone());
        });
        mb
    };
    accepted_module(cast(1, 0));
    refused_module(cast(0, 1), Rule::Unestablished, &["can fail"]);
}

#[test]
fn a_type_check_must_be_decidable() {
    let either = Type::Union(vec![F64, Type::String, array(F64)]);
    accepted(std::slice::from_ref(&either), Type::Void, |fb| {
        let p = fb.param(0);
        fb.type_check(p, Type::String);
        fb.type_check(p, F64);
        fb.type_check(p, array(F64));
    });
    for (ty, reason) in [
        (I32, "one numeric type from another"),
        (array(Type::String), "arrays apart"),
        (option(F64), "null"),
        (Type::Tuple(vec![F64]), "a type of this kind"),
    ] {
        refused(
            std::slice::from_ref(&either),
            |fb| {
                let p = fb.param(0);
                fb.type_check(p, ty);
            },
            Rule::Unestablished,
            &[reason],
        );
    }
}

// ---------------------------------------------------------------------------
// Operations with no established rule
// ---------------------------------------------------------------------------

#[test]
fn indexing_is_refused_after_its_operands_are_checked() {
    refused(
        &[array(F64), I32],
        |fb| {
            let (a, i) = (fb.param(0), fb.param(1));
            fb.get_index(a, i, F64);
        },
        Rule::Unestablished,
        &["outside the array"],
    );
    refused(
        &[
            Type::Map(Box::new(Type::String), Box::new(F64)),
            Type::String,
        ],
        |fb| {
            let (m, k) = (fb.param(0), fb.param(1));
            fb.get_index(m, k, F64);
        },
        Rule::Unestablished,
        &["not in the map"],
    );
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            fb.get_index(n, n, F64);
        },
        Rule::OperandType,
        &["only an array or a map can be indexed"],
    );
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, &[array(F64), Type::String], Type::Void, |fb| {
        let (a, s) = (fb.param(0), fb.param(1));
        fb.set_index(a, s, s);
    });
    let all = refusals(mb);
    let has = |rule, what: &str| {
        all.iter()
            .any(|r| r.rule == rule && r.reason.contains(what))
    };
    assert!(has(Rule::OperandType, "the stored element"), "{all:#?}");
    assert!(has(Rule::OperandType, "the index of an array"), "{all:#?}");
}

#[test]
fn calls_that_name_their_target_by_string_are_refused() {
    refused(
        &[],
        |fb| {
            fb.system_call("Sys", "go", &[], Type::Void);
        },
        Rule::Unestablished,
        &["SystemCall of `Sys`/`go`"],
    );
    refused_module(
        with_point(Type::Void, |fb| {
            let p = fb.param(0);
            fb.call_method(p, "go", &[], Type::Void);
        }),
        Rule::Unestablished,
        &["MethodCall of `go`"],
    );
}

#[test]
fn spread_is_refused() {
    refused(
        &[array(F64)],
        |fb| {
            let a = fb.param(0);
            fb.spread(a);
        },
        Rule::Unestablished,
        &["Spread"],
    );
}

/// The builder leaves the type of a cell unresolved, which is refused too.
#[test]
fn local_cells_are_refused() {
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, &[F64], Type::Void, |fb| {
        let p = fb.param(0);
        let cell = fb.alloc(F64);
        fb.store(cell, p);
        fb.load(cell, F64);
    });
    let all = refusals(mb);
    for op in ["Alloc", "Store", "Load"] {
        assert!(
            all.iter()
                .any(|r| r.rule == Rule::Unestablished && r.site.starts_with(op)),
            "{op}: {all:#?}"
        );
    }
    assert!(all.iter().any(|r| r.rule == Rule::UnresolvedType));
}

#[test]
fn coroutines_are_refused() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[], Type::Void, |_| {});
    f.coroutine = Some(CoroutineInfo {
        yield_ty: F64,
        return_ty: Type::Void,
    });
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::Unestablished, &["a coroutine function"]);

    refused(
        &[F64],
        |fb| {
            let p = fb.param(0);
            fb.yield_(Some(p), Type::Void);
        },
        Rule::Unestablished,
        &["Yield"],
    );
    let co = Type::Coroutine {
        yield_ty: Box::new(F64),
        return_ty: Box::new(Type::Void),
    };
    refused(
        &[co],
        |fb| {
            let c = fb.param(0);
            fb.coroutine_resume(c, F64);
        },
        Rule::Unestablished,
        &["CoroutineResume"],
    );
    refused(
        &[],
        |fb| {
            fb.coroutine_create("f", &[], F64, Type::Void);
        },
        Rule::Unestablished,
        &["CoroutineCreate"],
    );
}

// ---------------------------------------------------------------------------
// Control flow
// ---------------------------------------------------------------------------

#[test]
fn a_branch_argument_must_be_of_the_parameter_type() {
    refused(
        &[Type::String],
        |fb| {
            let s = fb.param(0);
            let (b, _) = fb.create_block_with_params(&[F64]);
            fb.br(b, &[s]).unwrap();
        },
        Rule::OperandType,
        &["Br in block0", "argument 0 of the branch to block1"],
    );
}

#[test]
fn a_branch_must_pass_every_argument() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[], Type::Void, |fb| {
        fb.create_block_with_params(&[F64]);
    });
    f.blocks[f.entry].terminator = Terminator::Br {
        target: BlockId::new(1),
        args: vec![],
    };
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::ArgumentCount, &["0 argument(s) for 1"]);
}

#[test]
fn a_condition_must_be_a_bool() {
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            let (a, b) = (fb.create_block(), fb.create_block());
            fb.br_if(n, a, &[], b, &[]).unwrap();
        },
        Rule::OperandType,
        &["BrIf in block0", "the condition must be Bool"],
    );
}

#[test]
fn a_switch_case_must_be_of_the_switched_type() {
    let switch = |c: Constant| {
        move |fb: &mut FunctionBuilder| {
            let n = fb.param(0);
            let (a, b) = (fb.create_block(), fb.create_block());
            fb.switch(n, vec![(c, a, vec![])], (b, vec![])).unwrap();
        }
    };
    accepted(&[I32], Type::Void, switch(Constant::Int(1)));
    refused(
        &[I32],
        switch(Constant::String("a".into())),
        Rule::OperandType,
        &["the case String(\"a\")"],
    );
    refused(
        &[option(I32)],
        switch(Constant::Int(1)),
        Rule::Unestablished,
        &["not a scalar"],
    );
}

#[test]
fn a_returned_value_must_be_of_the_promised_type() {
    refused_module(
        returns_as(&Type::String, &F64),
        Rule::OperandType,
        &["Return in block0", "must be Float(64)", "parameter 0"],
    );
    refused(
        &[F64],
        |fb| {
            let n = fb.param(0);
            fb.ret(Some(n));
        },
        Rule::OperandType,
        &["promises no value"],
    );
}

#[test]
fn a_function_must_not_reach_its_end_without_the_promised_value() {
    // Only one of the two branches returns.
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, &[Type::Bool, F64], F64, |fb| {
        let (c, n) = (fb.param(0), fb.param(1));
        let (a, b) = (fb.create_block(), fb.create_block());
        fb.br_if(c, a, &[], b, &[]).unwrap();
        fb.switch_to_block(a);
        fb.ret(Some(n));
    });
    refused_module(mb, Rule::MissingReturn, &["block2", "Float(64)"]);

    // An end that cannot be reached promises nothing.
    accepted(&[F64], F64, |fb| {
        let n = fb.param(0);
        fb.create_block();
        fb.ret(Some(n));
    });
}

#[test]
fn a_function_that_never_ends_need_not_return() {
    accepted(&[], F64, |fb| {
        let b = fb.create_block();
        fb.br(b, &[]).unwrap();
        fb.switch_to_block(b);
        fb.br(b, &[]).unwrap();
    });
}

// ---------------------------------------------------------------------------
// IR whose parts contradict each other
// ---------------------------------------------------------------------------

#[test]
fn a_void_result_is_not_an_operand() {
    let mut mb = ModuleBuilder::new("m");
    mb.register_runtime("nothing", sig(&[], Type::Void))
        .unwrap();
    add(&mut mb, &[], Type::Void, |fb| {
        let v = fb.try_call_named("nothing", &[], Type::Void).unwrap();
        fb.try_call_named("neg_f64", &[v], F64).unwrap();
    });
    refused_module(
        mb,
        Rule::OperandType,
        &["produces no value", "Call of `nothing`"],
    );
}

#[test]
fn an_undefined_operand_is_refused() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[F64], F64, |fb| {
        let p = fb.param(0);
        fb.ret(Some(p));
    });
    let ghost = f.value_types.push(F64);
    f.blocks[f.entry].terminator = Terminator::Return(Some(ghost));
    mb.add_function(f).unwrap();
    refused_module(
        mb,
        Rule::UnknownReference,
        &["not defined", "produced by nothing"],
    );
}

#[test]
fn a_value_defined_twice_is_refused() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[], Type::Void, |fb| {
        fb.const_bool(true);
    });
    let id = f.insts.push(Inst {
        op: Op::Const(Constant::Bool(false)),
        result: Some(ValueId::new(0)),
        span: None,
    });
    f.blocks[f.entry].insts.push(id);
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::Malformed, &["more than once"]);
}

#[test]
fn a_block_or_instruction_that_does_not_exist_is_refused() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[], Type::Void, |_| {});
    f.blocks[f.entry].terminator = Terminator::Br {
        target: BlockId::new(7),
        args: vec![],
    };
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::UnknownReference, &["block7 does not exist"]);

    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[], Type::Void, |_| {});
    f.blocks[f.entry].insts.push(crate::ir::InstId::new(3));
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::UnknownReference, &["instruction 3"]);
}

#[test]
fn the_entry_block_must_match_the_signature() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[F64], Type::Void, |_| {});
    f.sig.params = vec![Type::String];
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::Malformed, &["parameter 0 is declared as String"]);

    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[F64], Type::Void, |_| {});
    f.sig.params.push(F64);
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::ArgumentCount, &["the entry block has 1"]);
}

#[test]
fn a_block_parameter_has_one_type() {
    let mut mb = ModuleBuilder::new("m");
    let mut f = function(&mb, &[F64], Type::Void, |fb| {
        let p = fb.param(0);
        let (b, _) = fb.create_block_with_params(&[F64]);
        fb.br(b, &[p]).unwrap();
    });
    f.blocks[BlockId::new(1)].params[0].ty = Type::String;
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::Malformed, &["declares this parameter as String"]);
}

#[test]
fn a_store_has_no_result() {
    let mut mb = ModuleBuilder::new("m");
    let (point, ..) = classes(&mut mb);
    let mut f = function(&mb, &[point, F64], Type::Void, |fb| {
        let (p, n) = (fb.param(0), fb.param(1));
        fb.set_field(p, "x", n);
    });
    let result = f.value_types.push(F64);
    let id = f.insts.keys().next().unwrap();
    f.insts[id].result = Some(result);
    mb.add_function(f).unwrap();
    refused_module(mb, Rule::ResultType, &["produces no value"]);
}

#[test]
fn casts_name_their_kind() {
    let r = refused(
        &[Type::String],
        |fb| {
            let p = fb.param(0);
            fb.coerce(p, F64);
        },
        Rule::Unestablished,
        &[],
    );
    assert_eq!(
        r.site,
        format!("Cast ({:?}) to Float(64) in block0", CastKind::Coerce)
    );
}

/// The checked module is the module that was given.
#[test]
fn checking_changes_nothing() {
    let mut mb = ModuleBuilder::new("m");
    add(&mut mb, &[F64], F64, |fb| {
        let p = fb.param(0);
        let r = fb.add(p, p).unwrap();
        fb.ret(Some(r));
    });
    let module = mb.build();
    let before = module.to_string();
    let checked = check_module(module).unwrap();
    assert_eq!(checked.module().to_string(), before);
    assert_eq!(checked.into_module().to_string(), before);
}
