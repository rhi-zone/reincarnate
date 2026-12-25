//! Probe cases for values of a known kind held in a Variable, and for instances.
//!
//! GameMaker's compiler converts an operand to Variable only when the other operand or the
//! operation needs it, so most operations of a game mix a Variable with a typed operand
//! (`add.i.v`). `gm_probe::disputed_cases` runs the forms where both are typed or both are
//! Variable.

use super::gm_probe::{binary_result, cmp, conv, tname, Case, I, V};
use datawin::bytecode::opcode::Opcode as O;
use datawin::bytecode::types::{ComparisonKind, DataType as T};
use datawin::FormatVersion;

/// A case with the instructions `code`, which leave a value of type `result`.
fn case(id: String, what: String, code: Vec<I>, result: T) -> Case {
    // `conv` builds the rest of a case, so this module names no other field.
    Case {
        id,
        what,
        code,
        result,
        ..conv("", V::I(0), T::Double, false)
    }
}

/// `a op b` where each operand is converted to Variable or not.
fn mixed(tag: &str, op: O, (a, a_var): (&V, bool), (b, b_var): (&V, bool)) -> Case {
    let ty = |v: &V, variable: bool| if variable { T::Variable } else { v.ty() };
    let (ta, tb) = (ty(a, a_var), ty(b, b_var));
    let mut code = a.push(a_var);
    code.extend(b.push(b_var));
    code.push(I::Bin(op, tb, ta));
    let name = format!("{op:?}").to_lowercase();
    let id = format!(
        "{tag}.{name}.{}.{} {} {}",
        tname(tb),
        tname(ta),
        a.show(),
        b.show()
    );
    case(id.clone(), id, code, binary_result(op, ta, tb))
}

/// `a kind b` where exactly one operand is converted to Variable.
fn mixed_cmp(tag: &str, kind: ComparisonKind, a: &V, b: &V, a_var: bool) -> Case {
    let mut code = a.push(a_var);
    code.extend(b.push(!a_var));
    let (ta, tb) = if a_var {
        (T::Variable, b.ty())
    } else {
        (a.ty(), T::Variable)
    };
    code.push(I::Cmp(kind, tb, ta));
    let id = format!(
        "{tag}.cmp.{kind:?}.{}.{} {} {}",
        tname(tb),
        tname(ta),
        a.show(),
        b.show()
    );
    case(id.clone(), id, code, T::Bool)
}

/// Operations with a Variable operand that holds a value of a known kind.
pub fn cases() -> Vec<Case> {
    let mut out = Vec::new();

    let in_variable = [
        V::I(2147483647),
        V::I(-7),
        V::D(0.1),
        V::B(true),
        V::B(false),
    ];
    let typed = [V::I(2), V::D(2.5), V::I(2147483647)];
    for op in [O::Add, O::Sub, O::Mul, O::Div, O::Rem, O::Mod] {
        for a in &in_variable {
            for b in &typed {
                out.push(mixed("mixed", op, (a, true), (b, false)));
                out.push(mixed("mixed", op, (a, true), (b, true)));
                // `false`, `0.1` and a Bool as a divisor are the zero divisor cases.
                out.push(mixed("mixed", op, (b, false), (a, true)));
            }
        }
    }

    // `Div`: typed forms, whole and zero divisors.
    for (a, b) in [
        (V::D(5.0), V::D(2.0)),
        (V::D(5.0), V::D(0.0)),
        (V::D(0.0), V::D(0.0)),
        (V::D(5.0), V::D(-0.0)),
        (V::D(5.0), V::D(1e-300)),
        (V::D(1e300), V::D(1e-300)),
        (V::D(5.0), V::I(2)),
        (V::D(5.0), V::I(0)),
        (V::I(5), V::D(2.0)),
        (V::I(5), V::D(0.0)),
        (V::I(5), V::I(2)),
        (V::I(5), V::I(0)),
    ] {
        for (a_var, b_var) in [(false, false), (true, false), (false, true), (true, true)] {
            out.push(mixed("div", O::Div, (&a, a_var), (&b, b_var)));
        }
    }

    // Strings: only the concatenation gives a value on every runner.
    for (a, b) in [(V::S("a"), V::S("b")), (V::S("5"), V::S("2"))] {
        out.push(mixed("mixed", O::Add, (&a, true), (&b, false)));
        out.push(mixed("mixed", O::Add, (&a, false), (&b, true)));
    }

    for kind in [
        ComparisonKind::Less,
        ComparisonKind::LessEqual,
        ComparisonKind::Equal,
        ComparisonKind::NotEqual,
        ComparisonKind::GreaterEqual,
        ComparisonKind::Greater,
    ] {
        for (a, b) in [
            (V::I(5), V::I(5)),
            (V::I(5), V::I(6)),
            (V::I(-1), V::I(0)),
            (V::I(2147483647), V::I(-2147483648)),
            (V::D(5.5), V::I(5)),
            (V::D(5.000001), V::I(5)),
            (V::D(5.0001), V::I(5)),
            (V::D(0.5), V::D(0.5)),
            (V::D(1.0), V::D(1.000001)),
            (V::D(1.0), V::D(1.0001)),
            (V::D(1e300), V::D(-1e300)),
            (V::D(3000000000.0), V::I(5)),
            (V::B(true), V::I(1)),
            (V::B(true), V::I(2)),
            (V::B(false), V::I(0)),
            (V::B(true), V::D(1.0)),
            (V::B(true), V::B(true)),
            (V::B(true), V::B(false)),
            (V::I(1), V::B(true)),
            (V::I(7), V::B(true)),
            (V::D(0.75), V::B(true)),
            (V::S("abc"), V::S("abc")),
            (V::S("abc"), V::S("abd")),
            (V::S("B"), V::S("a")),
            (V::S("5"), V::S("5.0")),
        ] {
            out.push(mixed_cmp("mixed", kind, &a, &b, true));
            out.push(mixed_cmp("mixed", kind, &b, &a, false));
            out.push(cmp("mixed", kind, a, b, true));
        }
    }

    for a in [
        V::I(5),
        V::I(-2147483648),
        V::D(2.5),
        V::D(0.0),
        V::B(true),
        V::B(false),
    ] {
        for variable in [false, true] {
            let ty = if variable { T::Variable } else { a.ty() };
            let mut code = a.push(variable);
            code.push(I::Bin(O::Neg, ty, T::Double));
            let id = format!("mixed.neg.{} {}", tname(ty), a.show());
            out.push(case(id.clone(), id, code, ty));
        }
    }

    // What a function that returns a handle or a count returns, and whether it is a number.
    let handles: [(&'static str, &[V]); 7] = [
        ("ds_list_create", &[]),
        ("ds_map_create", &[]),
        ("ds_grid_create", &[V::I(2), V::I(2)]),
        ("ds_stack_create", &[]),
        ("ds_queue_create", &[]),
        ("ds_priority_create", &[]),
        ("buffer_create", &[V::I(4), V::I(0), V::I(1)]),
    ];
    for (name, args) in handles {
        let mut call = Vec::new();
        for a in args.iter().rev() {
            call.extend(a.push(true));
        }
        call.push(I::Call(name, args.len() as u16));
        out.push(case(
            format!("handle.{name}"),
            "the value and its kind".to_owned(),
            call.clone(),
            T::Variable,
        ));
        let mut sum = call.clone();
        sum.extend([I::PushD(0.5), I::Bin(O::Add, T::Double, T::Variable)]);
        out.push(case(
            format!("handle.{name} add.d.v 0.5"),
            "the value plus 0.5".to_owned(),
            sum,
            T::Variable,
        ));
        let mut compared = call;
        compared.extend([
            I::PushI16(-1),
            I::Cmp(ComparisonKind::Greater, T::Int32, T::Variable),
        ]);
        out.push(case(
            format!("handle.{name} cmp.Greater.i.v -1"),
            "whether the value is above -1".to_owned(),
            compared,
            T::Bool,
        ));
    }
    out
}

/// `push.v stacktop.<name>`: the instance is on the stack.
fn read_field(name: &'static str) -> I {
    I::PushVar(name, 0x80, 0)
}

/// Instances: what the functions that create one return, `with` on a value, and a compound
/// assignment to a variable of an instance (`BlockSimulator.SimulatePopVariable`).
pub fn instance_cases(version: FormatVersion) -> Vec<Case> {
    let gms2 = version.is_gms2();
    // The instance operand of a variable access or of `pushenv` from the Variable on top of
    // the stack (`BytecodeContext.ConvertToInstanceId`).
    let as_instance = || {
        if gms2 {
            I::PushI16(-9)
        } else {
            I::Conv(T::Variable, T::Int32)
        }
    };
    let number = |n: i32| V::I(n).push(true);
    let object = || [I::PushObject, I::Conv(T::Int32, T::Variable)];
    // `instance_create(x, 0, obj)`, or `instance_create_depth(x, 0, 0, obj)`.
    let create = |x: i32| {
        let mut code = object().to_vec();
        if gms2 {
            code.extend(number(0));
        }
        code.extend(number(0));
        code.extend(number(x));
        code.push(if gms2 {
            I::Call("instance_create_depth", 4)
        } else {
            I::Call("instance_create", 3)
        });
        code
    };
    let mut out = Vec::new();
    let mut add = |id: &str, what: &str, code: Vec<I>, result: T| {
        out.push(case(id.to_owned(), what.to_owned(), code, result));
    };

    add(
        "instance.create",
        "what instance_create (bytecode 15, 16) or instance_create_depth (17) returns",
        create(0),
        T::Variable,
    );
    if gms2 {
        let mut code = object().to_vec();
        // The layer is created by the call that gives the function its layer argument.
        code.extend(V::S("probe layer").push(true));
        code.extend(number(0));
        code.push(I::Call("layer_create", 2));
        code.extend(number(0));
        code.extend(number(0));
        code.push(I::Call("instance_create_layer", 4));
        add(
            "instance.create_layer",
            "what instance_create_layer returns",
            code,
            T::Variable,
        );
    }

    // Two instances; the body prints `x` once for each instance the block iterates over.
    let mut code = create(99);
    code.push(I::Popz);
    code.extend(create(37));
    code.push(as_instance());
    code.extend([
        I::PushEnv(3),
        I::PushVar("x", 0xA0, -1),
        I::Call("show_debug_message", 1),
        I::Popz,
        I::PopEnv(3),
        I::PushI16(1),
    ]);
    add(
        "instance.with",
        "with (<the instance at x 37>) { print x }, then 1",
        code,
        T::Int32,
    );

    // `inst.x += 5`, then `inst.x`, for an instance at x 37.
    let mut code = create(37);
    code.push(I::Dup(T::Variable, 0));
    code.push(as_instance());
    code.push(I::Dup(T::Int32, if gms2 { 4 } else { 0 }));
    code.extend([
        read_field("x"),
        I::PushI16(5),
        I::Bin(O::Add, T::Int32, T::Variable),
        I::PopVar(T::Int32, "x", 0x80, 0),
        as_instance(),
        read_field("x"),
    ]);
    add(
        "instance.compound",
        "inst.x += 5 with the value on top (pop.i.v), then inst.x",
        code,
        T::Variable,
    );

    for name in [
        "x",
        "visible",
        "solid",
        "persistent",
        "depth",
        "sprite_index",
        "mask_index",
        "image_blend",
        "object_index",
        "id",
        "path_index",
        "path_endaction",
        "timeline_index",
        "timeline_running",
        "timeline_loop",
        "bbox_left",
        "image_alpha",
    ] {
        let mut code = create(37);
        code.extend([as_instance(), read_field(name)]);
        add(
            &format!("instance.field.{name}"),
            "the variable of a new instance",
            code,
            T::Variable,
        );
    }
    out
}
