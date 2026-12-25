use super::*;
use reincarnate_core::ir::builder::{FunctionBuilder, ModuleBuilder};
use reincarnate_core::ir::{
    CaptureMode, ClassDef, CmpKind, EnumDef, EnumVariant, FieldDef, FunctionSig, Global, Import,
    MethodKind, StructDef, Type, Visibility,
};
use reincarnate_core::pipeline::{DebugConfig, LoweringConfig};
use reincarnate_core::typecheck::{check_module, Rule};
use std::collections::HashSet;
use std::fs;

use super::imports::relative_import_path;
use reincarnate_core::ir::TypeVarAllocator;

/// Runtime config declaring no system modules, as `runtime/flash/ts/runtime.json`
/// does: the Flash frontend emits no system call that survives the rewrite.
fn flash_runtime_config() -> reincarnate_core::project::RuntimeConfig {
    serde_json::from_str(
        r#"{
            "system_modules": {},
            "function_modules": [{"path": "test", "names": ["use_val", "use_bool", "use_int64", "use_float", "use_string", "use_array", "use_point"]}],
            "scaffold": {}
        }"#,
    )
    .unwrap()
}

fn build_and_emit(build: impl FnOnce(&mut ModuleBuilder)) -> String {
    let mut mb = ModuleBuilder::new("test");
    build(&mut mb);
    emit(mb.build()).unwrap()
}

/// Check `module` and emit it as one file.
fn emit(module: Module) -> Result<String, CoreError> {
    emit_module_to_string(
        check_module(module)?,
        &LoweringConfig::default(),
        Some(&flash_runtime_config()),
        &DebugConfig::none(),
    )
}

/// Emit a module that the type checker refuses, for exactly `rules`.
///
/// For the lowering of operations that no checked module contains, because
/// their typing rule is not established or their operands are dynamic. A test
/// that uses this fails when the checker starts to accept its module, and then
/// has to go through [`emit`].
#[track_caller]
fn emit_refused(mut module: Module, rules: &[Rule]) -> Result<String, CoreError> {
    let refused: HashSet<Rule> = match check_module(module.clone()) {
        Err(CoreError::IllTyped { refusals, .. }) => refusals.iter().map(|r| r.rule).collect(),
        Err(e) => panic!("wrong refusal: {e}"),
        Ok(_) => HashSet::new(),
    };
    assert_eq!(refused, rules.iter().copied().collect::<HashSet<_>>());
    write_flat(
        &mut module,
        &LoweringConfig::default(),
        Some(&flash_runtime_config()),
        &DebugConfig::none(),
    )
}

#[track_caller]
fn build_and_emit_refused(rules: &[Rule], build: impl FnOnce(&mut ModuleBuilder)) -> String {
    let mut mb = ModuleBuilder::new("test");
    build(&mut mb);
    emit_refused(mb.build(), rules).unwrap()
}

/// Register the runtime function `name`, which takes `params` and returns
/// nothing. `flash_runtime_config` says where the `use_*` ones come from.
fn register_sink(mb: &mut ModuleBuilder, name: &'static str, params: Vec<Type>) {
    mb.register_runtime(
        name,
        FunctionSig {
            params,
            return_ty: Type::Void,
            ..Default::default()
        },
    )
    .unwrap();
}

#[test]
fn simple_add_function() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Float(64), Type::Float(64)],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("add", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let a = fb.param(0);
        let b = fb.param(1);
        let sum = fb.add(a, b).unwrap();
        fb.ret(Some(sum));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(out.contains("export function add(v0: number, v1: number): number {"));
    // Single-use sum is inlined into return.
    assert!(
        out.contains("return v0 + v1;"),
        "Should inline sum into return:\n{out}"
    );
    assert!(
        !out.contains("let v2"),
        "Single-use v2 should be inlined:\n{out}"
    );
    // Single block → no dispatch loop.
    assert!(!out.contains("$block"));
}

#[test]
fn branching_with_block_args() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Bool, Type::Int(64), Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("choose", sig, Visibility::Public, &TypeVarAllocator::new());

        let cond = fb.param(0);
        let x = fb.param(1);
        let y = fb.param(2);

        let (then_block, then_vals) = fb.create_block_with_params(&[Type::Int(64)]);
        let (else_block, else_vals) = fb.create_block_with_params(&[Type::Int(64)]);

        fb.br_if(cond, then_block, &[x], else_block, &[y]).unwrap();

        fb.switch_to_block(then_block);
        fb.ret(Some(then_vals[0]));

        fb.switch_to_block(else_block);
        fb.ret(Some(else_vals[0]));

        mb.add_function(fb.build()).unwrap();
    });

    // Structured output: if/else instead of dispatch loop.
    assert!(
        !out.contains("$block"),
        "Should not use dispatch loop:\n{out}"
    );
    assert!(out.contains("if (v0)"), "Should have if (v0):\n{out}");
    // Block-param vars folded away: return v1/v2 directly.
    assert!(
        out.contains("return v1;"),
        "Should return v1 directly:\n{out}"
    );
    assert!(
        out.contains("return v2;"),
        "Should return v2 directly:\n{out}"
    );
}

#[test]
fn struct_emission() {
    let out = build_and_emit(|mb| {
        mb.add_struct(StructDef {
            name: "Point".into(),
            namespace: Vec::new(),
            fields: vec![
                FieldDef {
                    name: "x".into(),
                    ty: Type::Float(64),
                    default: None,
                },
                FieldDef {
                    name: "y".into(),
                    ty: Type::Float(64),
                    default: None,
                },
            ],
            visibility: Visibility::Public,
        })
        .unwrap();
    });

    assert!(out.contains("export interface Point {"));
    assert!(out.contains("  x: number;"));
    assert!(out.contains("  y: number;"));
}

#[test]
fn enum_emission() {
    let out = build_and_emit(|mb| {
        mb.add_enum(EnumDef {
            name: "Shape".into(),
            variants: vec![
                EnumVariant {
                    name: "Circle".into(),
                    fields: vec![Type::Float(64)],
                },
                EnumVariant {
                    name: "Rect".into(),
                    fields: vec![Type::Float(64), Type::Float(64)],
                },
            ],
            visibility: Visibility::Public,
        });
    });

    assert!(out.contains("export type Shape ="));
    assert!(out.contains("tag: \"Circle\""));
    assert!(out.contains("tag: \"Rect\""));
}

#[test]
fn global_variables() {
    let out = build_and_emit(|mb| {
        mb.add_global(Global {
            name: "counter".into(),
            ty: Type::Int(64),
            visibility: Visibility::Public,
            mutable: true,
            init: None,
        });
        mb.add_global(Global {
            name: "MAX_SIZE".into(),
            ty: Type::Int(64),
            visibility: Visibility::Private,
            mutable: false,
            init: None,
        });
    });

    // A 64-bit integer is a bigint.
    assert!(out.contains("export let counter: bigint;"));
    // const without init demoted to let
    assert!(out.contains("let MAX_SIZE: bigint;"));
}

#[test]
fn imports() {
    let out = build_and_emit(|mb| {
        mb.add_import(Import {
            module: "utils".into(),
            name: "helper".into(),
            alias: None,
        });
        mb.add_import(Import {
            module: "math".into(),
            name: "add".into(),
            alias: Some("mathAdd".into()),
        });
    });

    assert!(out.contains("import { helper } from \"./utils\";"));
    assert!(out.contains("import { add as mathAdd } from \"./math\";"));
}

#[test]
fn no_runtime_import_without_system_calls() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("noop", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
    });

    assert!(!out.contains("import"));
}

#[test]
fn constants_all_types() {
    let out = build_and_emit(|mb| {
        register_sink(mb, "use_bool", vec![Type::Bool]);
        register_sink(mb, "use_int64", vec![Type::Int(64)]);
        register_sink(mb, "use_float", vec![Type::Float(64)]);
        register_sink(mb, "use_string", vec![Type::String]);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "constants",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        fb.set_registry(mb.runtime_registry().clone());
        // Each constant is passed to a call so it actually appears in output.
        let b = fb.const_bool(true);
        fb.try_call_named("use_bool", &[b], Type::Void).unwrap();
        let c = fb.const_bool(false);
        fb.try_call_named("use_bool", &[c], Type::Void).unwrap();
        let d = fb.const_int64(42);
        fb.try_call_named("use_int64", &[d], Type::Void).unwrap();
        let e = fb.const_float(3.125);
        fb.try_call_named("use_float", &[e], Type::Void).unwrap();
        let f = fb.const_string("hello \"world\"\nnewline");
        fb.try_call_named("use_string", &[f], Type::Void).unwrap();
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
    });

    assert!(out.contains("true"), "Should contain true:\n{out}");
    assert!(out.contains("false"), "Should contain false:\n{out}");
    assert!(out.contains("42"), "Should contain 42:\n{out}");
    assert!(out.contains("3.125"), "Should contain 3.125:\n{out}");
    // Multiline strings are emitted as template literals
    assert!(
        out.contains("`hello \"world\"\nnewline`"),
        "Should contain template literal string:\n{out}"
    );
}

/// The type of a null constant is `Option(Value)`, so no checked module
/// contains one.
#[test]
fn null_constant() {
    let out = build_and_emit_refused(&[Rule::DynamicValue], |mb| {
        register_sink(
            mb,
            "use_float",
            vec![Type::Option(Box::new(Type::Float(64)))],
        );
        let mut fb = FunctionBuilder::new(
            "f",
            FunctionSig::default(),
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        fb.set_registry(mb.runtime_registry().clone());
        let a = fb.const_null();
        fb.try_call_named("use_float", &[a], Type::Void).unwrap();
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
    });
    assert!(out.contains("use_float(null)"), "{out}");
}

#[test]
fn array_and_struct_init() {
    let out = build_and_emit(|mb| {
        let field = |name: &str| FieldDef {
            name: name.into(),
            ty: Type::Float(64),
            default: None,
        };
        let point = mb
            .add_struct(StructDef {
                name: "Point".into(),
                namespace: Vec::new(),
                fields: vec![field("x"), field("y")],
                visibility: Visibility::Public,
            })
            .unwrap();
        let point = Type::Instance(point, vec![]);
        register_sink(mb, "use_array", vec![Type::Array(Box::new(Type::Int(64)))]);
        register_sink(mb, "use_point", vec![point.clone()]);
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("init", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());

        let a = fb.const_int64(1);
        let b = fb.const_int64(2);
        let arr = fb.array_init(&[a, b], Type::Int(64));
        fb.try_call_named("use_array", &[arr], Type::Void).unwrap();

        let x = fb.const_float(10.0);
        let y = fb.const_float(20.0);
        let obj = fb.struct_init("Point", vec![("x".into(), x), ("y".into(), y)]);
        fb.try_call_named("use_point", &[obj], Type::Void).unwrap();

        fb.ret(None);
        let mut func = fb.build();
        // The builder leaves the type to inference.
        func.value_types[obj] = point;
        mb.add_function(func).unwrap();
    });

    // Constants are inlined into the aggregate expressions.
    assert!(
        out.contains("[1n, 2n]"),
        "Should inline consts into array:\n{out}"
    );
    assert!(
        out.contains("{ x: 10.0, y: 20.0 }"),
        "Should inline consts into struct:\n{out}"
    );
}

#[test]
fn mem2reg_plus_emit_eliminates_alloc_store_load() {
    use reincarnate_core::pipeline::Transform;
    use reincarnate_core::transforms::Mem2Reg;

    let sig = FunctionSig {
        params: vec![Type::Int(64)],
        return_ty: Type::Int(64),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "identity",
        sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    let param = fb.param(0);
    // Alloc → Store → Load chain (typical local variable pattern).
    let ptr = fb.alloc(Type::Int(64));
    fb.store(ptr, param);
    let loaded = fb.load(ptr, Type::Int(64));
    fb.ret(Some(loaded));

    let mut mb = ModuleBuilder::new("test");
    mb.add_function(fb.build()).unwrap();
    let module = mb.build();

    // Run mem2reg IR pass, then emit.
    let result = Mem2Reg.apply(module, None).unwrap();
    let out = emit(result.module).unwrap();

    // The alloc/store/load should be eliminated; return refers to the
    // original parameter directly.
    assert!(out.contains("return v0;"));
    assert!(!out.contains("undefined"));
}

#[test]
fn sanitize_ident_handles_avm2_names() {
    assert_eq!(sanitize_ident("Flash.Object").unwrap(), "Flash_Object");
    assert_eq!(
        sanitize_ident("flash.display::Loader").unwrap(),
        "flash_display__Loader"
    );
    assert_eq!(
        sanitize_ident("4l9JT7u2nN1ZFk+5").unwrap(),
        "_4l9JT7u2nN1ZFk_5"
    );
    assert_eq!(
        sanitize_ident("l/YEs377IakicDh/").unwrap(),
        "l_YEs377IakicDh_"
    );
    assert_eq!(sanitize_ident("normal_name").unwrap(), "normal_name");
}

#[test]
fn sanitize_ident_escapes_reserved_words() {
    assert_eq!(sanitize_ident("function").unwrap(), "_function");
    assert_eq!(sanitize_ident("class").unwrap(), "_class");
    assert_eq!(sanitize_ident("this").unwrap(), "_this");
    assert_eq!(sanitize_ident("let").unwrap(), "_let");
    // Non-reserved words pass through unchanged.
    assert_eq!(sanitize_ident("foo").unwrap(), "foo");
}

/// Declare the class `Content` with the field `name` of type `Int(32)`.
fn class_with_field(mb: &mut ModuleBuilder, name: &str) -> Type {
    let type_id = mb
        .add_struct(StructDef {
            name: "Content".into(),
            namespace: Vec::new(),
            fields: vec![FieldDef {
                name: name.into(),
                ty: Type::Int(32),
                default: None,
            }],
            visibility: Visibility::Public,
        })
        .unwrap();
    Type::Instance(type_id, vec![])
}

#[test]
fn bracket_notation_for_non_ident_fields() {
    let out = build_and_emit_refused(&[Rule::UnknownReference], |mb| {
        let content = class_with_field(mb, "Loader");
        let sig = FunctionSig {
            params: vec![content],
            return_ty: Type::Int(32),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "get_prop",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let obj = fb.param(0);
        // Qualified field → short name extraction.
        let result = fb.get_field(obj, "flash.display::Loader", Type::Int(32));
        fb.ret(Some(result));
        mb.add_function(fb.build()).unwrap();
    });

    // Qualified field should extract short name and use dot notation.
    assert!(out.contains(".Loader"), "Should use short name:\n{out}");
    assert!(
        !out.contains("flash.display::Loader"),
        "Should not have full qualified name:\n{out}"
    );
}

#[test]
fn emit_structured_if_else() {
    //   entry: br_if cond, then, else
    //   then:  br merge
    //   else:  br merge
    //   merge: return
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("diamond", sig, Visibility::Public, &TypeVarAllocator::new());
        let cond = fb.param(0);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge_block = fb.create_block();

        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        fb.switch_to_block(then_block);
        fb.br(merge_block, &[]).unwrap();

        fb.switch_to_block(else_block);
        fb.br(merge_block, &[]).unwrap();

        fb.switch_to_block(merge_block);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    // Both branches are empty — entire if should be omitted.
    assert!(
        !out.contains("$block"),
        "Should not use dispatch loop:\n{out}"
    );
    assert!(
        !out.contains("if ("),
        "Empty diamond should omit entire if:\n{out}"
    );
    // Trailing void return should be stripped.
    assert!(
        !out.contains("return;"),
        "Should not have trailing return:\n{out}"
    );
}

#[test]
fn emit_while_loop() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "while_loop",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        let cond = fb.param(0);

        let header = fb.create_block();
        let body = fb.create_block();
        let exit = fb.create_block();

        fb.br(header, &[]).unwrap();

        fb.switch_to_block(header);
        fb.br_if(cond, body, &[], exit, &[]).unwrap();

        fb.switch_to_block(body);
        fb.br(header, &[]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        !out.contains("$block"),
        "Should not use dispatch loop:\n{out}"
    );
    assert!(out.contains("while ("), "Should have while loop:\n{out}");
}

#[test]
fn emit_for_loop() {
    use reincarnate_core::ir::CmpKind;

    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new(
            "for_loop",
            sig,
            Visibility::Public,
            &TypeVarAllocator::new(),
        );
        fb.set_registry(mb.runtime_registry().clone());

        let (header, header_vals) = fb.create_block_with_params(&[Type::Float(64)]);
        let body = fb.create_block();
        let exit = fb.create_block();

        let v_init = fb.const_float(0.0);
        fb.br(header, &[v_init]).unwrap();

        fb.switch_to_block(header);
        let v_i = header_vals[0];
        let v_n = fb.const_float(10.0);
        let v_cond = fb.cmp(CmpKind::Lt, v_i, v_n);
        fb.br_if(v_cond, body, &[], exit, &[]).unwrap();

        fb.switch_to_block(body);
        let v_one = fb.const_float(1.0);
        let v_next = fb.add(v_i, v_one).unwrap();
        fb.br(header, &[v_next]).unwrap();

        fb.switch_to_block(exit);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        !out.contains("$block"),
        "Should not use dispatch loop:\n{out}"
    );
    // For-loop emits as while(cond) with init assigns before and
    // update assigns inside.
    assert!(out.contains("while ("), "Should have loop:\n{out}");
    // Init assigns header param v0 from inlined const 0 (merged into decl).
    assert!(
        out.contains("let v0: number = 0.0;"),
        "Should have init assign:\n{out}"
    );
    // Update assigns header param v0 from inlined v0 + 1.
    assert!(
        out.contains("v0 = v0 + 1.0;"),
        "Should have update assign:\n{out}"
    );
}

#[test]
fn emit_class_with_methods() {
    let mut mb = ModuleBuilder::new("test");

    // Struct for class fields.
    let type_id_fighter = mb
        .add_struct(StructDef {
            name: "Fighter".into(),
            namespace: vec!["classes".into(), "Scenes".into()],
            fields: vec![FieldDef {
                name: "hp".into(),
                ty: Type::Int(32),
                default: None,
            }],
            visibility: Visibility::Public,
        })
        .unwrap();

    // Constructor: (this: Fighter) -> void
    let ctor_sig = FunctionSig {
        params: vec![Type::Instance(type_id_fighter, vec![])],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Fighter::new",
        ctor_sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(
        vec!["classes".into(), "Scenes".into()],
        "Fighter".into(),
        MethodKind::Constructor,
    );
    fb.ret(None);
    let ctor_id = mb.add_function(fb.build()).unwrap();

    // Instance method: (this: Fighter, amount: i32) -> void
    let method_sig = FunctionSig {
        params: vec![Type::Instance(type_id_fighter, vec![]), Type::Int(32)],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Fighter::attack",
        method_sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(
        vec!["classes".into(), "Scenes".into()],
        "Fighter".into(),
        MethodKind::Instance,
    );
    let _this = fb.param(0);
    let _amount = fb.param(1);
    fb.ret(None);
    let method_id = mb.add_function(fb.build()).unwrap();

    // Static method: (self: Fighter, amount: i32) -> i32
    // AVM2 register 0 is always reserved, so static methods include
    // a self/scope param that the emitter skips.
    let static_sig = FunctionSig {
        params: vec![Type::Instance(type_id_fighter, vec![]), Type::Int(32)],
        return_ty: Type::Int(32),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Fighter::create",
        static_sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(
        vec!["classes".into(), "Scenes".into()],
        "Fighter".into(),
        MethodKind::Static,
    );
    let _self = fb.param(0);
    let p = fb.param(1);
    fb.ret(Some(p));
    let static_id = mb.add_function(fb.build()).unwrap();

    // Getter: (this: Fighter) -> i32
    let getter_sig = FunctionSig {
        params: vec![Type::Instance(type_id_fighter, vec![])],
        return_ty: Type::Int(32),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Fighter::get_health",
        getter_sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(
        vec!["classes".into(), "Scenes".into()],
        "Fighter".into(),
        MethodKind::Getter,
    );
    let this = fb.param(0);
    let hp = fb.get_field(this, "hp", Type::Int(32));
    fb.ret(Some(hp));
    let getter_id = mb.add_function(fb.build()).unwrap();

    mb.intern_type("Object");
    mb.add_class(ClassDef {
        name: "Fighter".into(),
        namespace: vec!["classes".into(), "Scenes".into()],
        type_id: type_id_fighter,
        methods: vec![ctor_id, method_id, static_id, getter_id],
        super_class: Some("Object".into()),
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();

    let out = emit(mb.build()).unwrap();

    // Class declaration — `extends Object` is suppressed (redundant in JS).
    assert!(
        out.contains("export class Fighter {"),
        "Should have class decl without extends Object:\n{out}"
    );
    // Field.
    assert!(out.contains("  hp: number;"), "Should have field:\n{out}");
    // Constructor — no `this` param and no injected parameter.
    assert!(
        out.contains("  constructor() {"),
        "Should have a parameterless constructor:\n{out}"
    );
    // Instance method — skips `this`.
    assert!(
        out.contains("  attack(v1: number): void {"),
        "Should have instance method:\n{out}"
    );
    // Static method — skips self param (AVM2 register 0).
    assert!(
        out.contains("  static create(v1: number): number {"),
        "Should have static method:\n{out}"
    );
    // Getter — strips `get_` prefix, body uses `this`.
    assert!(
        out.contains("  get health(): number {"),
        "Should have getter:\n{out}"
    );
    assert!(
        out.contains("this.hp"),
        "Getter body should use `this.hp`:\n{out}"
    );
}

#[test]
fn emit_class_and_free_functions() {
    let mut mb = ModuleBuilder::new("test");

    let type_id_foo = mb
        .add_struct(StructDef {
            name: "Foo".into(),
            namespace: Vec::new(),
            fields: vec![],
            visibility: Visibility::Public,
        })
        .unwrap();

    let sig = FunctionSig {
        params: vec![Type::Instance(type_id_foo, vec![])],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Foo::new",
        sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(Vec::new(), "Foo".into(), MethodKind::Constructor);
    fb.ret(None);
    let ctor_id = mb.add_function(fb.build()).unwrap();

    mb.add_class(ClassDef {
        name: "Foo".into(),
        namespace: Vec::new(),
        type_id: type_id_foo,
        methods: vec![ctor_id],
        super_class: None,
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();

    // Free function.
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("init", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.ret(None);
    mb.add_function(fb.build()).unwrap();

    let out = emit(mb.build()).unwrap();

    assert!(
        out.contains("export class Foo {"),
        "Should have class:\n{out}"
    );
    assert!(
        out.contains("export function init(): void {"),
        "Should have free function:\n{out}"
    );
}

#[test]
fn relative_import_path_same_dir() {
    let from = vec![
        "classes".into(),
        "Scenes".into(),
        "Swamp".into(),
        "Swamp".into(),
    ];
    let to = vec![
        "classes".into(),
        "Scenes".into(),
        "Swamp".into(),
        "CorruptedDriderScene".into(),
    ];
    assert_eq!(relative_import_path(&from, &to), "./CorruptedDriderScene");
}

#[test]
fn relative_import_path_different_dir() {
    let from = vec![
        "classes".into(),
        "Scenes".into(),
        "Swamp".into(),
        "Swamp".into(),
    ];
    let to = vec!["classes".into(), "CoC".into()];
    assert_eq!(relative_import_path(&from, &to), "../../CoC");
}

#[test]
fn relative_import_path_no_common() {
    let from = vec!["a".into(), "b".into()];
    let to = vec!["c".into(), "d".into()];
    assert_eq!(relative_import_path(&from, &to), "../c/d");
}

#[test]
fn emit_nested_class_directory() {
    let dir = tempfile::tempdir().unwrap();
    let mut mb = ModuleBuilder::new("frame1");

    // Class with namespace → nested directory.
    let type_id_swamp = mb
        .add_struct(StructDef {
            name: "Swamp".into(),
            namespace: vec!["classes".into(), "Scenes".into()],
            fields: vec![FieldDef {
                name: "hp".into(),
                ty: Type::Int(32),
                default: None,
            }],
            visibility: Visibility::Public,
        })
        .unwrap();

    let sig = FunctionSig {
        params: vec![Type::Instance(type_id_swamp, vec![])],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Swamp::new",
        sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(
        vec!["classes".into(), "Scenes".into()],
        "Swamp".into(),
        MethodKind::Constructor,
    );
    fb.ret(None);
    let ctor_id = mb.add_function(fb.build()).unwrap();

    mb.add_class(ClassDef {
        name: "Swamp".into(),
        namespace: vec!["classes".into(), "Scenes".into()],
        type_id: type_id_swamp,
        methods: vec![ctor_id],
        super_class: None,
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();

    emit_module(
        check_module(mb.build()).unwrap(),
        dir.path(),
        &LoweringConfig::default(),
        Some(&flash_runtime_config()),
        &DebugConfig::none(),
    )
    .unwrap();

    // Check nested file exists.
    let class_file = dir.path().join("frame1/classes/Scenes/Swamp.ts");
    assert!(class_file.exists(), "Nested class file should exist");

    // Barrel file should have nested re-export.
    let barrel = fs::read_to_string(dir.path().join("frame1/index.ts")).unwrap();
    assert!(
        barrel.contains("export * from \"./classes/Scenes/Swamp\";"),
        "Barrel should have nested export path:\n{barrel}"
    );
}

/// A one-class module whose class extends `super_class`, emitted to a directory.
fn emit_class_extending(
    super_class: &str,
    runtime_config: &reincarnate_core::project::RuntimeConfig,
) -> Result<(tempfile::TempDir, String), reincarnate_core::error::CoreError> {
    let dir = tempfile::tempdir().unwrap();
    let mut mb = ModuleBuilder::new("game");
    let type_id = mb
        .add_struct(StructDef {
            name: "Child".into(),
            namespace: Vec::new(),
            fields: vec![],
            visibility: Visibility::Public,
        })
        .unwrap();
    let sig = FunctionSig {
        params: vec![Type::Instance(type_id, vec![])],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Child::new",
        sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(Vec::new(), "Child".into(), MethodKind::Constructor);
    fb.ret(None);
    let ctor_id = mb.add_function(fb.build()).unwrap();
    mb.intern_type(super_class);
    mb.add_class(ClassDef {
        name: "Child".into(),
        namespace: Vec::new(),
        type_id,
        methods: vec![ctor_id],
        super_class: Some(super_class.into()),
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();
    emit_module(
        check_module(mb.build()).unwrap(),
        dir.path(),
        &LoweringConfig::default(),
        Some(runtime_config),
        &DebugConfig::none(),
    )?;
    let out = fs::read_to_string(dir.path().join("game/Child.ts")).unwrap();
    Ok((dir, out))
}

#[test]
fn superclass_provided_by_the_class_preamble_needs_no_import() {
    let config: reincarnate_core::project::RuntimeConfig = serde_json::from_str(
        r#"{
            "system_modules": {},
            "scaffold": {},
            "class_preamble": { "path": "gamemaker/object", "names": ["GMLObject"] },
            "type_definitions": { "GMLObject": { "methods": {}, "fields": {} } }
        }"#,
    )
    .unwrap();
    let (_dir, out) = emit_class_extending("GMLObject", &config).unwrap();
    assert!(out.contains("class Child extends GMLObject"), "{out}");
}

#[test]
fn undeclared_superclass_is_an_error() {
    let err = emit_class_extending("Missing", &flash_runtime_config()).unwrap_err();
    assert!(
        err.to_string().contains("Missing"),
        "unexpected error: {err}"
    );
}

#[test]
fn emit_intra_module_imports() {
    let dir = tempfile::tempdir().unwrap();
    let mut mb = ModuleBuilder::new("frame1");

    // Two classes: Monster (root) and Swamp (nested), where Swamp extends Monster.
    let type_id_monster = mb
        .add_struct(StructDef {
            name: "Monster".into(),
            namespace: vec!["classes".into()],
            fields: vec![],
            visibility: Visibility::Public,
        })
        .unwrap();
    let type_id_swamp = mb
        .add_struct(StructDef {
            name: "Swamp".into(),
            namespace: vec!["classes".into(), "Scenes".into()],
            fields: vec![],
            visibility: Visibility::Public,
        })
        .unwrap();

    let sig = |this| FunctionSig {
        params: vec![Type::Instance(this, vec![])],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Monster::new",
        sig(type_id_monster),
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(
        vec!["classes".into()],
        "Monster".into(),
        MethodKind::Constructor,
    );
    fb.ret(None);
    let monster_ctor = mb.add_function(fb.build()).unwrap();

    let mut fb = FunctionBuilder::new(
        "Swamp::new",
        sig(type_id_swamp),
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(
        vec!["classes".into(), "Scenes".into()],
        "Swamp".into(),
        MethodKind::Constructor,
    );
    fb.ret(None);
    let swamp_ctor = mb.add_function(fb.build()).unwrap();

    mb.add_class(ClassDef {
        name: "Monster".into(),
        namespace: vec!["classes".into()],
        type_id: type_id_monster,
        methods: vec![monster_ctor],
        super_class: None,
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();
    mb.intern_type("classes::Monster");
    mb.add_class(ClassDef {
        name: "Swamp".into(),
        namespace: vec!["classes".into(), "Scenes".into()],
        type_id: type_id_swamp,
        methods: vec![swamp_ctor],
        super_class: Some("classes::Monster".into()),
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();

    emit_module(
        check_module(mb.build()).unwrap(),
        dir.path(),
        &LoweringConfig::default(),
        Some(&flash_runtime_config()),
        &DebugConfig::none(),
    )
    .unwrap();

    let swamp_file = dir.path().join("frame1/classes/Scenes/Swamp.ts");
    let content = fs::read_to_string(&swamp_file).unwrap();

    // Swamp extends Monster → should have import for Monster.
    assert!(
        content.contains("import { Monster } from \"../Monster\";"),
        "Should import Monster from parent dir:\n{content}"
    );
}

#[test]
fn qualified_call_emits_method_dispatch() {
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let sig = FunctionSig {
            params: vec![Type::String],
            return_ty: Type::String,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let receiver = fb.param(0);
        let arg1 = fb.const_string("text");
        let arg2 = fb.const_bool(true);
        // Method call: receiver.outputText("text", true)
        let result = fb.call_method(receiver, "outputText", &[arg1, arg2], Type::String);
        fb.ret(Some(result));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains(".outputText("),
        "Should emit method dispatch:\n{out}"
    );
    assert!(
        !out.contains("classes_BaseContent__outputText"),
        "Should not emit sanitized function call:\n{out}"
    );
}

#[test]
fn qualified_get_field_emits_short_name() {
    let out = build_and_emit_refused(&[Rule::UnknownReference], |mb| {
        let content = class_with_field(mb, "flags");
        let sig = FunctionSig {
            params: vec![content],
            return_ty: Type::Int(32),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let obj = fb.param(0);
        let result = fb.get_field(obj, "classes:BaseContent::flags", Type::Int(32));
        fb.ret(Some(result));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains(".flags"),
        "Should use short field name:\n{out}"
    );
    assert!(
        !out.contains("BaseContent"),
        "Should not have qualified name:\n{out}"
    );
}

#[test]
fn qualified_set_field_emits_short_name() {
    let out = build_and_emit_refused(&[Rule::UnknownReference], |mb| {
        let content = class_with_field(mb, "flags");
        let sig = FunctionSig {
            params: vec![content, Type::Int(32)],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let obj = fb.param(0);
        let val = fb.param(1);
        fb.set_field(obj, "classes:BaseContent::flags", val);
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains(".flags = "),
        "Should use short field name for set:\n{out}"
    );
    assert!(
        !out.contains("BaseContent"),
        "Should not have qualified name:\n{out}"
    );
}

#[test]
fn call_method_emits_receiver_dot_method() {
    // MethodCall with explicit receiver → receiver.method(args).
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let sig = FunctionSig {
            params: vec![Type::Int(64), Type::Int(64)],
            return_ty: Type::Int(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let a = fb.param(0);
        let b = fb.param(1);
        let result = fb.call_method(a, "add", &[b], Type::Int(64));
        fb.ret(Some(result));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("v0.add(v1)"),
        "Should emit receiver.method(args) for MethodCall:\n{out}"
    );
}

#[test]
fn unqualified_callproperty_emits_receiver_dot_method() {
    // MethodCall pattern: call_method(player, "isNaga", []) → player.isNaga()
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let sig = FunctionSig {
            params: vec![Type::String],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let player = fb.param(0);
        let result = fb.call_method(player, "isNaga", &[], Type::Bool);
        fb.ret(Some(result));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("v0.isNaga()"),
        "Should emit receiver.method() for MethodCall:\n{out}"
    );
}

#[test]
fn cast_elided_when_source_type_matches() {
    // Cast(v, Bool) where v is already Bool → no "as boolean".
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let casted = fb.cast(x, Type::Bool);
        fb.ret(Some(casted));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        !out.contains("as boolean"),
        "Redundant cast should be elided:\n{out}"
    );
}

#[test]
fn cast_inlined_uses_as_t() {
    // Single-use cast (inlined into return) → needs "as T" wrapper.
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let sig = FunctionSig {
            params: vec![Type::Union(vec![Type::Bool, Type::String])],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let casted = fb.cast(x, Type::Bool);
        fb.ret(Some(casted));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("return v0 as boolean"),
        "Inlined cast should use 'as T':\n{out}"
    );
}

#[test]
fn cast_binding_uses_type_annotation() {
    // Multi-use cast (assigned to variable) → type annotation instead of "as T".
    // Both uses must survive DCE to prevent single-use const folding.
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        register_sink(mb, "use_bool", vec![Type::Bool]);
        let sig = FunctionSig {
            params: vec![Type::Union(vec![Type::Bool, Type::String])],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let x = fb.param(0);
        let casted = fb.cast(x, Type::Bool);
        // Use the cast result in a non-dead side-effecting call to keep both uses alive.
        fb.try_call_named("use_bool", &[casted], Type::Void)
            .unwrap();
        fb.ret(Some(casted));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains(": boolean = v0"),
        "Multi-use cast should use type annotation:\n{out}"
    );
    assert!(
        !out.contains("as boolean"),
        "Multi-use cast should not use 'as T':\n{out}"
    );
}

#[test]
fn if_else_empty_else_suppressed() {
    // if (cond) { body } else {} → if (cond) { body }
    let out = build_and_emit(|mb| {
        register_sink(mb, "use_val", vec![]);
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let cond = fb.param(0);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge = fb.create_block();

        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        // then: has a call
        fb.switch_to_block(then_block);
        fb.try_call_named("use_val", &[], Type::Void).unwrap();
        fb.br(merge, &[]).unwrap();

        // else: empty — just branches to merge
        fb.switch_to_block(else_block);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    assert!(out.contains("if (v0) {"), "Should have if block:\n{out}");
    assert!(
        !out.contains("} else {"),
        "Empty else should be suppressed:\n{out}"
    );
}

#[test]
fn if_else_empty_then_flips_condition() {
    // if (cond) {} else { body } → if (!cond) { body }
    let out = build_and_emit(|mb| {
        register_sink(mb, "use_val", vec![]);
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let cond = fb.param(0);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge = fb.create_block();

        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        // then: empty
        fb.switch_to_block(then_block);
        fb.br(merge, &[]).unwrap();

        // else: has a call
        fb.switch_to_block(else_block);
        fb.try_call_named("use_val", &[], Type::Void).unwrap();
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("if (!v0) {"),
        "Should flip condition when then is empty:\n{out}"
    );
    assert!(
        !out.contains("} else {"),
        "Should not have else branch:\n{out}"
    );
}

#[test]
fn if_else_both_empty_omits_entire_if() {
    // if (cond) {} else {} → nothing
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let cond = fb.param(0);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge = fb.create_block();

        fb.br_if(cond, then_block, &[], else_block, &[]).unwrap();

        // both empty
        fb.switch_to_block(then_block);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(else_block);
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        !out.contains("if ("),
        "Both branches empty — entire if should be omitted:\n{out}"
    );
}

#[test]
fn if_else_flip_unwraps_not_instead_of_double_negating() {
    // BrIf on Not(cond) with empty then → should emit if (cond), not if (!(!cond))
    let out = build_and_emit(|mb| {
        register_sink(mb, "use_val", vec![]);
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let cond = fb.param(0);
        let not_cond = fb.not(cond);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge = fb.create_block();

        fb.br_if(not_cond, then_block, &[], else_block, &[])
            .unwrap();

        // then: empty
        fb.switch_to_block(then_block);
        fb.br(merge, &[]).unwrap();

        // else: has a call
        fb.switch_to_block(else_block);
        fb.try_call_named("use_val", &[], Type::Void).unwrap();
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("if (v0) {"),
        "Should unwrap Not and use original condition:\n{out}"
    );
    assert!(!out.contains("!(!"), "Should not double-negate:\n{out}");
}

#[test]
fn if_else_empty_then_flips_cmp_operator() {
    // BrIf(Cmp(Ge, a, b), then=empty, else=body) → if (a < b) { body }
    let out = build_and_emit(|mb| {
        register_sink(mb, "use_val", vec![]);
        let sig = FunctionSig {
            params: vec![Type::Int(64), Type::Int(64)],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let a = fb.param(0);
        let b = fb.param(1);
        let cmp = fb.cmp(CmpKind::Ge, a, b);

        let then_block = fb.create_block();
        let else_block = fb.create_block();
        let merge = fb.create_block();

        fb.br_if(cmp, then_block, &[], else_block, &[]).unwrap();

        // then: empty
        fb.switch_to_block(then_block);
        fb.br(merge, &[]).unwrap();

        // else: has a call
        fb.switch_to_block(else_block);
        fb.try_call_named("use_val", &[], Type::Void).unwrap();
        fb.br(merge, &[]).unwrap();

        fb.switch_to_block(merge);
        fb.ret(None);

        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("if (v0 < v1) {"),
        "Should flip Cmp(Ge) to < when then is empty:\n{out}"
    );
    assert!(!out.contains("!("), "Should not wrap with !():\n{out}");
}

#[test]
fn emit_interface_class() {
    let mut mb = ModuleBuilder::new("test");

    let type_id_ieventlistener = mb
        .add_struct(StructDef {
            name: "IEventListener".into(),
            namespace: Vec::new(),
            fields: vec![],
            visibility: Visibility::Public,
        })
        .unwrap();

    // Interface constructor (will be skipped).
    let sig = FunctionSig {
        params: vec![Type::Instance(type_id_ieventlistener, vec![])],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "IEventListener::new",
        sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(Vec::new(), "IEventListener".into(), MethodKind::Constructor);
    fb.ret(None);
    let ctor_id = mb.add_function(fb.build()).unwrap();

    mb.add_class(ClassDef {
        name: "IEventListener".into(),
        namespace: Vec::new(),
        type_id: type_id_ieventlistener,
        methods: vec![ctor_id],
        super_class: None,
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: true,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();

    let out = emit(mb.build()).unwrap();

    assert!(
        out.contains("export abstract class IEventListener {"),
        "Interface should emit abstract class:\n{out}"
    );
    assert!(
        !out.contains("constructor("),
        "Interface should not have constructor:\n{out}"
    );
}

#[test]
fn type_check_struct_uses_is_type() {
    let out = build_and_emit(|mb| {
        let monster_id = mb.intern_type("Monster");
        let sig = FunctionSig {
            params: vec![Type::Union(vec![
                Type::Instance(monster_id, vec![]),
                Type::String,
            ])],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let check = fb.type_check(x, Type::Instance(monster_id, vec![]));
        fb.ret(Some(check));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("isType(v0, Monster)"),
        "TypeCheck with Struct should use isType():\n{out}"
    );
    assert!(
        !out.contains("instanceof"),
        "Should not use instanceof:\n{out}"
    );
}

#[test]
fn cast_struct_uses_as_type() {
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let monster_id = mb.intern_type("Monster");
        let sig = FunctionSig {
            params: vec![Type::Union(vec![
                Type::Instance(monster_id, vec![]),
                Type::String,
            ])],
            return_ty: Type::Instance(monster_id, vec![]),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let casted = fb.cast(x, Type::Instance(monster_id, vec![]));
        fb.ret(Some(casted));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("asType(v0, Monster)"),
        "Cast with Struct should use asType():\n{out}"
    );
    assert!(
        !out.contains("as Monster"),
        "Should not use 'as Monster':\n{out}"
    );
}

#[test]
fn coerce_int_emits_inline_bitor() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Int(32),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let coerced = fb.coerce(x, Type::Int(32));
        fb.ret(Some(coerced));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("(v0) | 0"),
        "Coerce+Int(32) should emit inline `(x) | 0`:\n{out}"
    );
}

#[test]
fn coerce_float_emits_number_call() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Bool],
            return_ty: Type::Float(64),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let coerced = fb.coerce(x, Type::Float(64));
        fb.ret(Some(coerced));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("Number(v0)"),
        "Coerce+Float(64) should emit Number():\n{out}"
    );
}

#[test]
fn coerce_uint_emits_inline_ushr() {
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::UInt(32),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let coerced = fb.coerce(x, Type::UInt(32));
        fb.ret(Some(coerced));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("(v0) >>> 0"),
        "Coerce+UInt(32) should emit inline `(x) >>> 0`:\n{out}"
    );
}

#[test]
fn coerce_string_emits_string_call() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Int(32)],
            return_ty: Type::String,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let coerced = fb.coerce(x, Type::String);
        fb.ret(Some(coerced));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("String(v0)"),
        "Coerce+String should emit String():\n{out}"
    );
}

#[test]
fn coerce_bool_emits_boolean_call() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Float(64)],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let coerced = fb.coerce(x, Type::Bool);
        fb.ret(Some(coerced));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("Boolean(v0)"),
        "Coerce+Bool should emit Boolean():\n{out}"
    );
}

#[test]
fn coerce_struct_emits_ts_assertion() {
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let monster_id = mb.intern_type("Monster");
        let sig = FunctionSig {
            params: vec![Type::Union(vec![
                Type::Instance(monster_id, vec![]),
                Type::String,
            ])],
            return_ty: Type::Instance(monster_id, vec![]),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        let coerced = fb.coerce(x, Type::Instance(monster_id, vec![]));
        fb.ret(Some(coerced));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        out.contains("as Monster"),
        "Coerce+Struct should emit TS assertion:\n{out}"
    );
    assert!(
        !out.contains("asType"),
        "Coerce+Struct should NOT use asType():\n{out}"
    );
}

#[test]
fn redundant_astype_eliminated() {
    // When value is already typed as the target, Cast should be eliminated.
    let out = build_and_emit(|mb| {
        let monster_id = mb.intern_type("Monster");
        let sig = FunctionSig {
            params: vec![Type::Instance(monster_id, vec![])],
            return_ty: Type::Instance(monster_id, vec![]),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("test_fn", sig, Visibility::Public, &TypeVarAllocator::new());
        let x = fb.param(0);
        // Cast to same type — should be eliminated by linear lowering.
        let casted = fb.cast(x, Type::Instance(monster_id, vec![]));
        fb.ret(Some(casted));
        mb.add_function(fb.build()).unwrap();
    });

    assert!(
        !out.contains("asType"),
        "Redundant asType should be eliminated:\n{out}"
    );
}

/// A module with one class whose constructor calls `constructSuper(this)`.
fn construct_super_module(super_class: Option<&str>) -> Module {
    let mut mb = ModuleBuilder::new("test");
    let type_id = mb
        .add_struct(StructDef {
            name: "Child".into(),
            namespace: Vec::new(),
            fields: vec![],
            visibility: Visibility::Public,
        })
        .unwrap();
    if super_class == Some("Object") {
        mb.intern_type("Object");
    }
    // A named superclass other than `Object` must itself be a declared class.
    if let Some(parent) = super_class.filter(|sc| *sc != "Object") {
        let parent_type_id = mb
            .add_struct(StructDef {
                name: parent.into(),
                namespace: Vec::new(),
                fields: vec![],
                visibility: Visibility::Public,
            })
            .unwrap();
        mb.add_class(ClassDef {
            name: parent.into(),
            namespace: Vec::new(),
            type_id: parent_type_id,
            methods: vec![],
            super_class: None,
            visibility: Visibility::Public,
            static_fields: vec![],
            is_interface: false,
            abstract_members: vec![],
            is_dynamic: false,
            zero_initialized: false,
        })
        .unwrap();
    }
    let sig = FunctionSig {
        params: vec![Type::Instance(type_id, vec![])],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new(
        "Child::new",
        sig,
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_class(Vec::new(), "Child".into(), MethodKind::Constructor);
    let this = fb.param(0);
    fb.system_call("Flash.Class", "constructSuper", &[this], Type::Void);
    fb.ret(None);
    let ctor_id = mb.add_function(fb.build()).unwrap();
    mb.add_class(ClassDef {
        name: "Child".into(),
        namespace: Vec::new(),
        type_id,
        methods: vec![ctor_id],
        super_class: super_class.map(Into::into),
        visibility: Visibility::Public,
        static_fields: vec![],
        is_interface: false,
        abstract_members: vec![],
        is_dynamic: false,
        zero_initialized: false,
    })
    .unwrap();
    mb.build()
}

#[test]
fn construct_super_of_object_is_dropped() {
    for super_class in [None, Some("Object")] {
        let module = construct_super_module(super_class);
        let out = emit_refused(module, &[Rule::Unestablished]).unwrap();
        assert!(
            !out.contains("constructSuper") && !out.contains("super("),
            "constructSuper of Object should leave no call:\n{out}"
        );
    }
}

#[test]
fn construct_super_with_a_superclass_is_an_error() {
    let module = construct_super_module(Some("Parent"));
    let err = emit_refused(module, &[Rule::Unestablished]).unwrap_err();
    assert!(
        err.to_string().contains("constructSuper"),
        "unexpected error: {err}"
    );
}

/// A one-function module whose only parameter has type `ty`.
fn module_with_param(mut mb: ModuleBuilder, ty: Type) -> Module {
    let sig = FunctionSig {
        params: vec![ty],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.ret(None);
    mb.add_function(fb.build()).unwrap();
    mb.build()
}

#[test]
fn unprintable_types_are_errors() {
    let module = module_with_param(
        ModuleBuilder::new("test"),
        TypeVarAllocator::new().fresh_var(),
    );
    let err = emit_refused(module, &[Rule::UnresolvedType]).unwrap_err();
    assert!(
        err.to_string().contains("InferVar"),
        "unexpected error: {err}"
    );

    let mut mb = ModuleBuilder::new("test");
    let class = mb.intern_type("C");
    let err = emit(module_with_param(mb, Type::ClassRef(class))).unwrap_err();
    assert!(
        err.to_string().contains("ClassRef"),
        "unexpected error: {err}"
    );
}

#[test]
fn unresolved_flash_system_calls_are_errors() {
    let mut mb = ModuleBuilder::new("test");
    let sig = FunctionSig {
        params: vec![],
        return_ty: Type::Void,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.system_call("renderer", "clear", &[], Type::Void);
    fb.ret(None);
    mb.add_function(fb.build()).unwrap();
    let err = emit_refused(mb.build(), &[Rule::Unestablished]).unwrap_err();
    assert!(
        err.to_string().contains("unresolved Flash system call"),
        "unexpected error: {err}"
    );
}

/// Emit a one-function module whose function runs `build`, with `use_val`
/// registered as a runtime function the runtime config does not list.
fn emit_calling(callee: &str) -> Result<String, CoreError> {
    let mut mb = ModuleBuilder::new("test");
    mb.register_runtime(
        callee,
        FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        },
    )
    .unwrap();
    let mut fb = FunctionBuilder::new(
        "caller",
        FunctionSig::default(),
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_registry(mb.runtime_registry().clone());
    fb.try_call_named(callee, &[], Type::Void).unwrap();
    fb.ret(None);
    mb.add_function(fb.build()).unwrap();
    emit(mb.build())
}

#[test]
fn call_resolvable_by_no_means_is_an_error() {
    let err = emit_calling("nowhere_defined").unwrap_err().to_string();
    assert!(err.contains("nowhere_defined"), "unexpected error: {err}");
    assert!(err.contains("caller"), "unexpected error: {err}");
}

#[test]
fn call_listed_in_function_modules_is_resolved() {
    let out = emit_calling("use_val").unwrap();
    assert!(out.contains("use_val();"), "{out}");
}

#[test]
fn natively_lowered_builtins_are_exactly_the_lowering_arms() {
    assert!(crate::lower::is_native_builtin("add_f64"));
    assert!(crate::lower::is_native_builtin("min_f64"));
    assert!(crate::lower::is_native_builtin("array_insert_arr"));
    assert!(!crate::lower::is_native_builtin("use_val"));
    assert!(!crate::lower::is_native_builtin(
        "variable_struct_exists_rt"
    ));
    assert!(!crate::lower::is_native_builtin("string_digits_rt"));
}

/// `outer` returns the closure `inner`, which the module declares only if
/// `declared`.
fn closure_module(declared: bool) -> Module {
    let mut mb = ModuleBuilder::new("test");
    if declared {
        let mut fb = FunctionBuilder::new(
            "inner",
            FunctionSig::default(),
            Visibility::Private,
            &TypeVarAllocator::new(),
        );
        fb.set_method_kind(MethodKind::Closure);
        fb.add_capture_params(vec![("n".into(), Type::Int(64), CaptureMode::ByValue)]);
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
    }
    let inner = Type::Function(Box::default());
    let sig = FunctionSig {
        return_ty: inner.clone(),
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("outer", sig, Visibility::Public, &TypeVarAllocator::new());
    let c = fb.const_int64(1);
    let f = fb.make_closure("inner", &[c], inner);
    fb.ret(Some(f));
    mb.add_function(fb.build()).unwrap();
    mb.build()
}

#[test]
fn closure_function_is_refused() {
    let err = emit(closure_module(true)).unwrap_err().to_string();
    assert!(
        err.contains("1 closure function(s) (inner)"),
        "unexpected error: {err}"
    );
}

#[test]
fn closure_reference_is_refused() {
    let err = emit_refused(closure_module(false), &[Rule::UnknownReference])
        .unwrap_err()
        .to_string();
    assert!(err.contains("closure `inner`"), "unexpected error: {err}");
}

#[test]
fn empty_name_has_no_identifier() {
    assert!(sanitize_ident("").is_err());
}

fn global(name: &str) -> Global {
    Global {
        name: name.into(),
        ty: Type::Int(64),
        visibility: Visibility::Public,
        mutable: true,
        init: None,
    }
}

fn emit_with_globals(names: &[&str]) -> Result<String, CoreError> {
    let mut mb = ModuleBuilder::new("test");
    for n in names {
        mb.add_global(global(n));
    }
    emit(mb.build())
}

#[test]
fn globals_with_an_empty_name_are_refused() {
    let err = emit_with_globals(&[""]).unwrap_err().to_string();
    assert!(err.contains("empty name"), "unexpected error: {err}");
}

#[test]
fn distinct_globals_with_one_identifier_are_refused() {
    let err = emit_with_globals(&["a-b", "a_b"]).unwrap_err().to_string();
    assert!(
        err.contains("`a-b`") && err.contains("`a_b`"),
        "unexpected error: {err}"
    );
    // The same name declared twice is one name, not a collision.
    assert!(emit_with_globals(&["a_b", "a_b"]).is_ok());
}

#[test]
fn reserved_word_collision_is_refused() {
    let err = emit_with_globals(&["class", "_class"])
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("`class`") && err.contains("`_class`"),
        "unexpected error: {err}"
    );
}

#[test]
fn distinct_struct_fields_with_one_identifier_are_refused() {
    let mut mb = ModuleBuilder::new("test");
    mb.add_struct(StructDef {
        name: "Point".into(),
        namespace: Vec::new(),
        fields: vec![
            FieldDef {
                name: "x-y".into(),
                ty: Type::Int(32),
                default: None,
            },
            FieldDef {
                name: "x_y".into(),
                ty: Type::Int(32),
                default: None,
            },
        ],
        visibility: Visibility::Public,
    })
    .unwrap();
    let err = emit(mb.build()).unwrap_err().to_string();
    assert!(
        err.contains("`x-y`") && err.contains("`x_y`") && err.contains("Point"),
        "unexpected error: {err}"
    );
}

#[test]
fn flat_output_refuses_a_generated_runtime_function_naming_the_cause() {
    let mut mb = ModuleBuilder::new("test");
    mb.register_runtime(
        "gen_fn",
        FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            ..Default::default()
        },
    )
    .unwrap();
    let mut fb = FunctionBuilder::new(
        "caller",
        FunctionSig::default(),
        Visibility::Public,
        &TypeVarAllocator::new(),
    );
    fb.set_registry(mb.runtime_registry().clone());
    fb.try_call_named("gen_fn", &[], Type::Void).unwrap();
    fb.ret(None);
    mb.add_function(fb.build()).unwrap();
    let mut module = mb.build();
    module
        .attach_runtime_body("gen_fn", &[], Type::Void, |b| {
            b.ret(None);
            Ok(())
        })
        .unwrap();
    let out = emit(module).unwrap();
    assert!(
        out.contains("function gen_fn(") && out.contains("gen_fn();"),
        "flat output defines the generated runtime function it calls: {out}"
    );
}

#[test]
fn getter_and_setter_names_are_sanitized() {
    let mut out = String::new();
    for (kind, raw) in [
        (MethodKind::Getter, "get_class"),
        (MethodKind::Setter, "set_a-b"),
    ] {
        let js = crate::js_ast::JsFunction {
            name: raw.into(),
            params: vec![("v".into(), Type::Value)],
            param_defaults: vec![None],
            return_ty: Type::Void,
            body: vec![],
            is_generator: false,
            visibility: Visibility::Public,
            method_kind: kind,
            has_rest_param: false,
            num_capture_params: 0,
            capture_modes: vec![],
        };
        crate::ast_printer::print_class_method(
            &js,
            raw,
            0,
            false,
            &reincarnate_core::entity::PrimaryMap::new(),
            &mut out,
        )
        .unwrap();
    }
    assert!(out.contains("get _class()"), "{out}");
    assert!(out.contains("set a_b("), "{out}");
}

#[test]
fn call_left_after_rewrites_is_refused() {
    use crate::js_ast::{JsExpr, JsFunction, JsStmt};
    let call = JsExpr::Call {
        callee: Box::new(JsExpr::Field {
            object: Box::new(JsExpr::Var("Engine".into())),
            field: "doThing".into(),
        }),
        args: vec![],
    };
    let func = |body| JsFunction {
        name: "f".into(),
        params: vec![],
        param_defaults: vec![],
        return_ty: Type::Void,
        body,
        is_generator: false,
        visibility: Visibility::Public,
        method_kind: MethodKind::Free,
        has_rest_param: false,
        num_capture_params: 0,
        capture_modes: vec![],
    };
    let dotted: std::collections::BTreeSet<String> = ["Engine.doThing".to_string()].into();
    let nested = func(vec![JsStmt::Return(Some(JsExpr::Not(Box::new(
        call.clone(),
    ))))]);
    let err = crate::ast_passes::check_no_unrewritten_calls(&nested, "outer", &dotted)
        .unwrap_err()
        .to_string();
    assert!(
        err.contains("Engine.doThing") && err.contains("outer"),
        "unexpected error: {err}"
    );
    // A dotted call that is not a registered intrinsic (a native global) is fine.
    let native = func(vec![JsStmt::Expr(call)]);
    assert!(crate::ast_passes::check_no_unrewritten_calls(
        &native,
        "outer",
        &std::collections::BTreeSet::new()
    )
    .is_ok());
}

/// `ushr` of two `Int(32)` parameters emits the native `>>>` and a `UInt(32)` result.
#[test]
fn ushr_emits_native_unsigned_shift() {
    let out = build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Int(32), Type::Int(32)],
            return_ty: Type::UInt(32),
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("shift", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let a = fb.param(0);
        let b = fb.param(1);
        let r = fb.ushr(a, b);
        fb.ret(Some(r));
        mb.add_function(fb.build()).unwrap();
    });
    assert!(
        out.contains("return v0 >>> v1;"),
        "expected a native `>>>`:\n{out}"
    );
}

/// A call to the registered `instanceof_val` primitive emits the native `instanceof`.
#[test]
fn instanceof_val_emits_native_instanceof() {
    let out = build_and_emit_refused(&[Rule::DynamicValue], |mb| {
        mb.register_runtime(
            "instanceof_val",
            FunctionSig {
                params: vec![Type::Value, Type::Value],
                return_ty: Type::Bool,
                ..Default::default()
            },
        )
        .unwrap();
        let sig = FunctionSig {
            params: vec![Type::Value, Type::Value],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("check", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let a = fb.param(0);
        let b = fb.param(1);
        let r = fb
            .try_call_named("instanceof_val", &[a, b], Type::Bool)
            .unwrap();
        fb.ret(Some(r));
        mb.add_function(fb.build()).unwrap();
    });
    assert!(
        out.contains("return v0 instanceof v1;"),
        "expected a native `instanceof`:\n{out}"
    );
}

/// Emit one function of two `Int(32)` parameters that calls the core builtin `name`.
fn emit_int32_builtin(name: &'static str) -> String {
    build_and_emit(|mb| {
        let sig = FunctionSig {
            params: vec![Type::Int(32), Type::Int(32)],
            return_ty: Type::Int(32),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("op", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let a = fb.param(0);
        let b = fb.param(1);
        let r = fb.try_call_named(name, &[a, b], Type::Int(32)).unwrap();
        fb.ret(Some(r));
        mb.add_function(fb.build()).unwrap();
    })
}

/// `sub_i32` is the double difference wrapped by ToInt32, like `add_i32`.
#[test]
fn sub_i32_emits_a_wrapped_difference() {
    let out = emit_int32_builtin("sub_i32");
    assert!(
        out.contains("return (v0 - v1) | 0;"),
        "expected a wrapped difference:\n{out}"
    );
}

/// `mul_i32` is `Math.imul`: a double product of two int32 values is not exact.
#[test]
fn mul_i32_emits_math_imul() {
    let out = emit_int32_builtin("mul_i32");
    assert!(
        out.contains("return Math.imul(v0, v1);"),
        "expected Math.imul:\n{out}"
    );
}

/// The dynamic-value primitives emit the native operators.
#[test]
fn dynamic_value_primitives_emit_native_operators() {
    let cases = [
        ("add_val", Type::Value, "return v0 + v1;"),
        ("loose_eq_val", Type::Bool, "return v0 == v1;"),
        ("loose_ne_val", Type::Bool, "return v0 != v1;"),
        ("strict_eq_val", Type::Bool, "return v0 === v1;"),
        ("strict_ne_val", Type::Bool, "return v0 !== v1;"),
        ("lt_val", Type::Bool, "return v0 < v1;"),
        ("le_val", Type::Bool, "return v0 <= v1;"),
        ("gt_val", Type::Bool, "return v0 > v1;"),
        ("ge_val", Type::Bool, "return v0 >= v1;"),
    ];
    for (name, ret, expected) in cases {
        let out = build_and_emit_refused(&[Rule::DynamicValue], |mb| {
            mb.register_runtime(
                name,
                FunctionSig {
                    params: vec![Type::Value, Type::Value],
                    return_ty: ret.clone(),
                    ..Default::default()
                },
            )
            .unwrap();
            let sig = FunctionSig {
                params: vec![Type::Value, Type::Value],
                return_ty: ret.clone(),
                ..Default::default()
            };
            let mut fb =
                FunctionBuilder::new("op", sig, Visibility::Public, &TypeVarAllocator::new());
            fb.set_registry(mb.runtime_registry().clone());
            let a = fb.param(0);
            let b = fb.param(1);
            let r = fb.try_call_named(name, &[a, b], ret.clone()).unwrap();
            fb.ret(Some(r));
            mb.add_function(fb.build()).unwrap();
        });
        assert!(
            out.contains(expected),
            "{name}: expected `{expected}`:\n{out}"
        );
    }
}

/// Strict equality against `null` stays `===`: `undefined === null` is false,
/// unlike the `== null` the core `cmp_eq` prints for a null operand.
#[test]
fn strict_equality_with_null_stays_strict() {
    let out = build_and_emit_refused(&[Rule::DynamicValue], |mb| {
        mb.register_runtime(
            "strict_eq_val",
            FunctionSig {
                params: vec![Type::Value, Type::Value],
                return_ty: Type::Bool,
                ..Default::default()
            },
        )
        .unwrap();
        let sig = FunctionSig {
            params: vec![Type::Value],
            return_ty: Type::Bool,
            ..Default::default()
        };
        let mut fb =
            FunctionBuilder::new("is_null", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.set_registry(mb.runtime_registry().clone());
        let a = fb.param(0);
        let n = fb.const_null();
        let r = fb
            .try_call_named("strict_eq_val", &[a, n], Type::Bool)
            .unwrap();
        fb.ret(Some(r));
        mb.add_function(fb.build()).unwrap();
    });
    assert!(
        out.contains("return v0 === null;"),
        "expected `=== null`:\n{out}"
    );
}

#[test]
fn generic_instances_print_their_arguments() {
    let out = build_and_emit_refused(&[Rule::Unestablished], |mb| {
        let boxed = mb.intern_type("Box");
        let pair = mb.intern_type("Pair");
        let sig = FunctionSig {
            params: vec![
                Type::Instance(boxed, vec![Type::Float(64)]),
                Type::Instance(
                    pair,
                    vec![Type::String, Type::Instance(boxed, vec![Type::Bool])],
                ),
            ],
            return_ty: Type::Instance(boxed, vec![Type::Float(64)]),
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
        let p = fb.param(0);
        fb.ret(Some(p));
        mb.add_function(fb.build()).unwrap();
    });
    assert!(
        out.contains("f(v0: Box<number>, v1: Pair<string, Box<boolean>>): Box<number>"),
        "type arguments must be printed:\n{out}"
    );
}

#[test]
fn global_type_imports_include_type_arguments() {
    use reincarnate_core::ir::module::TypeDecl;
    let mut mb = ModuleBuilder::new("test");
    let boxed = mb.intern_type("Box");
    let item = mb.intern_type("Item");
    let module = mb.build();
    let ty = Type::Instance(
        boxed,
        vec![Type::Array(Box::new(Type::Instance(item, vec![])))],
    );
    let mut names = std::collections::BTreeSet::new();
    super::imports::collect_all_struct_names(&ty, &module.types, &mut names);
    assert_eq!(
        names.into_iter().collect::<Vec<_>>(),
        ["Box".to_string(), "Item".to_string()]
    );
    // Both are named object types.
    assert!(matches!(module.types[item], TypeDecl::Object { .. }));
}

/// A module of one function over `params` whose body is built by `body`.
fn function_module(
    params: Vec<Type>,
    return_ty: Type,
    body: impl FnOnce(&mut FunctionBuilder),
) -> Module {
    let mut mb = ModuleBuilder::new("test");
    let sig = FunctionSig {
        params,
        return_ty,
        ..Default::default()
    };
    let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
    fb.set_registry(mb.runtime_registry().clone());
    body(&mut fb);
    mb.add_function(fb.build()).unwrap();
    mb.build()
}

fn emit_function(
    params: Vec<Type>,
    return_ty: Type,
    body: impl FnOnce(&mut FunctionBuilder),
) -> Result<String, CoreError> {
    emit(function_module(params, return_ty, body))
}

/// A 64-bit integer is a `bigint`: its type, its literals and its bitwise
/// operators (which keep every bit, unlike the 32-bit `number` operators).
#[test]
fn int64_is_a_bigint_with_64_bit_bitwise_operators() {
    let out = emit_function(vec![Type::Int(64), Type::Int(64)], Type::Int(64), |fb| {
        let a = fb.param(0);
        let b = fb.param(1);
        let and = fb
            .try_call_named("bitand_i64", &[a, b], Type::Int(64))
            .unwrap();
        let big = fb.const_int64(0x1_0000_0000);
        let or = fb
            .try_call_named("bitor_i64", &[and, big], Type::Int(64))
            .unwrap();
        let xor = fb
            .try_call_named("bitxor_i64", &[or, b], Type::Int(64))
            .unwrap();
        let not = fb
            .try_call_named("bitnot_i64", &[xor], Type::Int(64))
            .unwrap();
        fb.ret(Some(not));
    })
    .unwrap();
    assert!(
        out.contains("export function f(v0: bigint, v1: bigint): bigint {"),
        "{out}"
    );
    assert!(
        out.contains("return ~(((v0 & v1) | 4294967296n) ^ v1);"),
        "{out}"
    );
}

/// `shl_i64` masks the count to 6 bits and wraps the result to 64 bits.
#[test]
fn int64_shl_wraps_to_64_bits() {
    let out = emit_function(vec![Type::Int(64), Type::Int(64)], Type::Int(64), |fb| {
        let a = fb.param(0);
        let b = fb.param(1);
        let shl = fb
            .try_call_named("shl_i64", &[a, b], Type::Int(64))
            .unwrap();
        fb.ret(Some(shl));
    })
    .unwrap();
    assert!(
        out.contains("return BigInt.asIntN(64, v0 << (v1 & 63n));"),
        "{out}"
    );
}

/// `add_i64`, `sub_i64`, `mul_i64` and `div_i64` wrap the exact bigint result to 64 bits,
/// `shr_i64` is an arithmetic shift by the low 6 bits of the count, and
/// `trunc_f64_i64` converts the truncation of a number to a bigint.
#[test]
fn int64_wrapping_arithmetic_shift_and_truncation() {
    for (builtin, expected) in [
        ("add_i64", "return BigInt.asIntN(64, v0 + v1);"),
        ("sub_i64", "return BigInt.asIntN(64, v0 - v1);"),
        ("mul_i64", "return BigInt.asIntN(64, v0 * v1);"),
        ("div_i64", "return BigInt.asIntN(64, v0 / v1);"),
        ("shr_i64", "return v0 >> (v1 & 63n);"),
    ] {
        let out = emit_function(vec![Type::Int(64), Type::Int(64)], Type::Int(64), |fb| {
            let a = fb.param(0);
            let b = fb.param(1);
            let r = fb.try_call_named(builtin, &[a, b], Type::Int(64)).unwrap();
            fb.ret(Some(r));
        })
        .unwrap();
        assert!(out.contains(expected), "{builtin}: {out}");
    }
    let out = emit_function(vec![Type::Float(64)], Type::Int(64), |fb| {
        let x = fb.param(0);
        let r = fb
            .try_call_named("trunc_f64_i64", &[x], Type::Int(64))
            .unwrap();
        fb.ret(Some(r));
    })
    .unwrap();
    assert!(out.contains("return BigInt(Math.trunc(v0));"), "{out}");
}

/// The string primitives are the members of a JavaScript string, the number
/// conversions `toExponential` and `Number`.
#[test]
fn string_primitives_and_digit_conversions_lower_to_native_constructs() {
    let out = emit_function(vec![Type::String, Type::Int(32)], Type::String, |fb| {
        let s = fb.param(0);
        let i = fb.param(1);
        let length = fb
            .try_call_named("string_length_str", &[s], Type::Int(32))
            .unwrap();
        let unit = fb
            .try_call_named("string_code_unit_at_str", &[s, i], Type::Int(32))
            .unwrap();
        let slice = fb
            .try_call_named("string_slice_str", &[s, i, length], Type::String)
            .unwrap();
        let x = fb.coerce(unit, Type::Float(64));
        let digits = fb
            .try_call_named("format_e_f64", &[x, i], Type::String)
            .unwrap();
        let parsed = fb
            .try_call_named("parse_f64_str", &[digits], Type::Float(64))
            .unwrap();
        let text = fb
            .try_call_named("format_e_f64", &[parsed, i], Type::String)
            .unwrap();
        let joined = fb
            .try_call_named("concat_str", &[slice, text], Type::String)
            .unwrap();
        fb.ret(Some(joined));
    })
    .unwrap();
    assert!(out.contains("v0.slice(v1, v0.length)"), "{out}");
    assert!(out.contains("v0.charCodeAt(v1)"), "{out}");
    assert!(out.contains(".toExponential(v1)"), "{out}");
    assert!(out.contains("Number("), "{out}");
}

/// The character primitives are the constructs of JavaScript that read a string by
/// code point.
#[test]
fn character_primitives_lower_to_native_constructs() {
    let out = emit_function(vec![Type::String, Type::Int(32)], Type::String, |fb| {
        let s = fb.param(0);
        let i = fb.param(1);
        let count = fb
            .try_call_named("string_character_count_str", &[s], Type::Int(32))
            .unwrap();
        let tail = fb
            .try_call_named("string_character_slice_str", &[s, i, count], Type::String)
            .unwrap();
        let separator = fb.const_string("-");
        let at = fb
            .try_call_named("string_index_of_str", &[tail, separator, i], Type::Int(32))
            .unwrap();
        let point = fb
            .try_call_named("string_code_point_at_str", &[s, at], Type::Int(32))
            .unwrap();
        let character = fb
            .try_call_named("string_from_code_point_i32", &[point], Type::String)
            .unwrap();
        fb.ret(Some(character));
    })
    .unwrap();
    assert!(
        out.contains("Array.from(v0).slice(v1, Array.from(v0).length).join(\"\")"),
        "{out}"
    );
    assert!(out.contains(".indexOf(\"-\", v1)"), "{out}");
    assert!(
        out.contains("String.fromCodePoint(v0.codePointAt("),
        "{out}"
    );
    assert!(out.contains(")!)"), "{out}");
}

/// Digits with no exponent are `toFixed`.
#[test]
fn fixed_digits_lower_to_to_fixed() {
    let params = vec![Type::Float(64), Type::Int(32)];
    let out = emit_function(params, Type::String, |fb| {
        let (x, digits) = (fb.param(0), fb.param(1));
        let text = fb
            .try_call_named("format_f_f64", &[x, digits], Type::String)
            .unwrap();
        fb.ret(Some(text));
    })
    .unwrap();
    assert!(out.contains("v0.toFixed(v1)"), "{out}");
}

/// Rounding to a single is `Math.fround`.
#[test]
fn rounding_to_a_single_lowers_to_fround() {
    let float = Type::Float(64);
    let out = emit_function(vec![float.clone()], float.clone(), |fb| {
        let x = fb.param(0);
        let rounded = fb.try_call_named("round_f64_f32", &[x], float).unwrap();
        fb.ret(Some(rounded));
    })
    .unwrap();
    assert!(out.contains("Math.fround(v0)"), "{out}");
}

/// Conversions between a bigint and a number are explicit, and the one that
/// narrows is exact in the low bits (`asIntN`) rather than going through a
/// double.
#[test]
fn int64_conversions_are_explicit() {
    // Int(32) -> Int(64) -> Int(32) and Int(64) -> Float(64).
    let out = emit_function(vec![Type::Int(32)], Type::Float(64), |fb| {
        let x = fb.param(0);
        let wide = fb.coerce(x, Type::Int(64));
        let narrow = fb.coerce(wide, Type::Int(32));
        let sum = fb.coerce(wide, Type::Float(64));
        let both = fb.coerce(narrow, Type::Float(64));
        let r = fb.add(sum, both).unwrap();
        fb.ret(Some(r));
    })
    .unwrap();
    assert!(out.contains("BigInt(v0)"), "{out}");
    assert!(out.contains("Number(BigInt.asIntN(32, "), "{out}");
    assert!(out.contains("Number("), "{out}");
    assert!(!out.contains(") | 0"), "no ToInt32 of a bigint:\n{out}");

    // Int(64) -> UInt(32).
    let out = emit_function(vec![Type::Int(64)], Type::UInt(32), |fb| {
        let x = fb.param(0);
        let r = fb.coerce(x, Type::UInt(32));
        fb.ret(Some(r));
    })
    .unwrap();
    assert!(
        out.contains("return Number(BigInt.asUintN(32, v0));"),
        "{out}"
    );
}

/// A conversion between a 64-bit integer and another type that the IR does not
/// define is an error in the printer too, not a guess: `BigInt` throws on a
/// fractional number, and `x | 0` on a bigint.
#[test]
fn undefined_int64_conversions_are_errors() {
    for (from, to) in [
        (Type::Float(64), Type::Int(64)),
        (Type::Int(64), Type::Int(16)),
    ] {
        let module = function_module(vec![from], to.clone(), |fb| {
            let x = fb.param(0);
            let r = fb.coerce(x, to);
            fb.ret(Some(r));
        });
        let err = emit_refused(module, &[Rule::Unestablished])
            .unwrap_err()
            .to_string();
        assert!(err.contains("has no defined emission"), "{err}");
    }

    // Each member converts, but not by one JavaScript operator.
    let either = Type::Union(vec![Type::Int(64), Type::Bool]);
    let err = emit_function(vec![either], Type::Int(32), |fb| {
        let x = fb.param(0);
        let r = fb.coerce(x, Type::Int(32));
        fb.ret(Some(r));
    })
    .unwrap_err()
    .to_string();
    assert!(err.contains("has no defined emission"), "{err}");
}

/// A run-time type test for a 64-bit integer tests for `bigint`.
#[test]
fn int64_type_check_is_bigint() {
    let either = Type::Union(vec![Type::Int(64), Type::String]);
    let out = emit_function(vec![either], Type::Bool, |fb| {
        let x = fb.param(0);
        let r = fb.type_check(x, Type::Int(64));
        fb.ret(Some(r));
    })
    .unwrap();
    assert!(out.contains("typeof v0 === \"bigint\""), "{out}");
}

/// Flat output imports a type of the runtime that a signature names.
#[test]
fn flat_output_imports_external_types() {
    use reincarnate_core::ir::ExternalImport;
    let emit = |exports: &str| {
        let mut mb = ModuleBuilder::new("test");
        mb.add_external_import(
            "Pen".into(),
            ExternalImport {
                short_name: "Pen".into(),
                module_path: "lib/pen".into(),
            },
        );
        let sig = FunctionSig {
            params: vec![Type::Instance(mb.intern_type("Pen"), vec![])],
            return_ty: Type::Void,
            ..Default::default()
        };
        let mut fb = FunctionBuilder::new("f", sig, Visibility::Public, &TypeVarAllocator::new());
        fb.ret(None);
        mb.add_function(fb.build()).unwrap();
        let mut config = flash_runtime_config();
        config
            .module_exports
            .insert("lib/pen".into(), vec![exports.into()]);
        emit_module_to_string(
            check_module(mb.build())?,
            &LoweringConfig::default(),
            Some(&config),
            &DebugConfig::none(),
        )
    };
    let out = emit("Pen").unwrap();
    assert!(
        out.contains("import type { Pen } from \"./runtime/lib/pen\";"),
        "{out}"
    );
    assert!(emit("Ink").is_err());
}
