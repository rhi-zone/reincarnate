//! GameMaker-specific JsExpr → JsExpr rewrite pass.
//!
//! Resolves GameMaker SystemCall nodes into native JavaScript constructs.

use std::collections::{BTreeMap, HashMap};

use reincarnate_core::ir::value::Constant;
use reincarnate_core::ir::{ExternalImport, Type, ValueId};

use crate::emit::{ClassRegistry, RefSets};
use crate::js_ast::{JsExpr, JsFunction, JsStmt};
use crate::rewrites::take_arg;

/// Strip coerce wrappers from an instance-field target expression.
///
/// GML bytecode emits `Conv.v.i32` before cross-instance field operands,
/// which the backend lowers to `JsExpr::Cast { ty: Int(32), kind: Coerce }`.
/// GML also sometimes widens integer constants to `dyn` before passing them
/// to instance-field syscalls (`coerce i64_const, dyn`), which is a no-op at
/// the printed level but prevents `resolve_instance_target` from seeing the
/// underlying literal.
///
/// Strips `Int(32)` and `Value` coerce wrappers; both are printed as the
/// inner expression unchanged and both may hide a constant integer class index.
fn strip_int_coerce(expr: JsExpr) -> JsExpr {
    use reincarnate_core::ir::{CastKind, Type};
    if let JsExpr::Cast {
        expr: inner,
        ty,
        kind: CastKind::Coerce,
    } = expr
    {
        if matches!(ty, Type::Int(32) | Type::Value) {
            return *inner;
        }
        JsExpr::Cast {
            expr: inner,
            ty,
            kind: CastKind::Coerce,
        }
    } else {
        expr
    }
}

/// After stripping an `int()` coerce, resolve a constant integer class index
/// to the class constructor (`JsExpr::Var(obj_name)`). GMLObject instance
/// references and already-resolved names pass through unchanged.
fn resolve_instance_target(expr: JsExpr, object_names: &[String]) -> JsExpr {
    if let JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(idx)) = expr {
        if idx >= 0 {
            if let Some(obj_name) = object_names.get(idx as usize) {
                return JsExpr::Var(obj_name.clone());
            }
        }
    }
    expr
}

/// Try to build `ObjName.instances[0]!` for a constant object reference.
///
/// Returns `Some(instances_0_expr)` when `expr` is:
/// - A string literal naming an object class, OR
/// - A constant integer class index resolvable via `object_names`.
///
/// Returns `None` for dynamic references (variables, non-integer constants,
/// out-of-range indices) — these must fall back to `getInstanceField`.
fn get_instances_0(
    expr: &JsExpr,
    object_names: &[String],
    name_map: &HashMap<String, String>,
) -> Option<JsExpr> {
    match expr {
        JsExpr::Literal(Constant::String(s)) => {
            let ts_name = name_map
                .get(s.as_str())
                .cloned()
                .unwrap_or_else(|| s.clone());
            Some(instances_0(ts_name))
        }
        JsExpr::Literal(Constant::Int(idx)) if *idx >= 0 => object_names
            .get(*idx as usize)
            .map(|name| instances_0(name.clone())),
        _ => None,
    }
}

fn instances_0(obj_name: String) -> JsExpr {
    JsExpr::NonNull(Box::new(JsExpr::Index {
        collection: Box::new(JsExpr::Field {
            object: Box::new(JsExpr::Var(obj_name)),
            field: "instances".into(),
        }),
        index: Box::new(JsExpr::Literal(Constant::Int(0))),
    }))
}

/// Recognize the stateful-lowered GML runtime-call shape and split its dotted
/// FuncId name into `(system, method)`.
///
/// `lower::lower_call` lowers a call to a registered runtime function (whose IR
/// signature begins with the `_rt` handle) into
/// `Call { callee: Field { object: <rt>, field: "GameMaker.Instance.getField" }, args }`
/// — the runtime handle becomes the JS receiver and the dotted FuncId name
/// becomes a single field. Because the field is the full dotted name rather than
/// a `GameMaker.Instance.getField` Var-chain, `try_rewrite_system_call` (which
/// matches `JsExpr::SystemCall`) never reaches it, leaving the call as a
/// string-keyed property access (`_rt["GameMaker.Instance.getField"](...)`).
///
/// Returns `Some((system, method))` when `callee` is `Field { field: "A.b.c" }`
/// whose field is a dotted name (the receiver — `_rt` / `this._rt` — is
/// irrelevant; the native rewrite re-derives its own receiver). `(system,
/// method)` is the name split at the last `.`.
fn stateful_dotted_system_method(callee: &JsExpr) -> Option<(&str, &str)> {
    let JsExpr::Field { field, .. } = callee else {
        return None;
    };
    let dot = field.rfind('.')?;
    Some((&field[..dot], &field[dot + 1..]))
}

/// Rewrite a function's body, resolving GameMaker SystemCalls.
///
/// `event_name` is the method name of the enclosing event handler (e.g.
/// `"create"`, `"step"`, `"draw"`), used to rewrite `event_inherited()` to
/// `super.eventName()`.  Pass `None` for free functions.
pub fn rewrite_gamemaker_function(
    mut func: JsFunction,
    sprite_names: &[String],
    object_names: &[String],
    closure_bodies: &HashMap<String, JsFunction>,
    event_name: Option<&str>,
    name_map: &HashMap<String, String>,
) -> JsFunction {
    rewrite_stmts(
        &mut func.body,
        sprite_names,
        object_names,
        closure_bodies,
        event_name,
        name_map,
    );
    func
}

fn rewrite_stmts(
    stmts: &mut Vec<JsStmt>,
    sprite_names: &[String],
    object_names: &[String],
    closure_bodies: &HashMap<String, JsFunction>,
    event_name: Option<&str>,
    name_map: &HashMap<String, String>,
) {
    for stmt in stmts.iter_mut() {
        rewrite_stmt(
            stmt,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        );
    }
    // Remove no-op expression statements produced by GML internal function rewrites:
    //   @@Global@@() → global; (standalone call is a no-op)
    //   @@Other@@()  → other;  (standalone call is a no-op)
    stmts.retain(|s| !is_gml_noop_stmt(s));
}

/// Returns true for expression-statement no-ops introduced by rewriting GML
/// internal built-in calls (`@@Global@@`, `@@Other@@`).
///
/// Both rewrite to `_rt.global` / `_rt.other` (or `this._rt.global` /
/// `this._rt.other`), so we match on Field expressions with field `"global"` or
/// `"other"` whose object is `_rt` or `this._rt`.
fn is_gml_noop_stmt(stmt: &JsStmt) -> bool {
    let JsStmt::Expr(expr) = stmt else {
        return false;
    };
    let JsExpr::Field { object, field } = expr else {
        return false;
    };
    if field != "global" && field != "other" {
        return false;
    }
    // _rt.global / _rt.other
    if matches!(object.as_ref(), JsExpr::Var(v) if v == "_rt") {
        return true;
    }
    // this._rt.global / this._rt.other
    if let JsExpr::Field {
        object: inner_obj,
        field: inner_field,
    } = object.as_ref()
    {
        if inner_field == "_rt" && matches!(inner_obj.as_ref(), JsExpr::This) {
            return true;
        }
    }
    false
}

fn rewrite_stmt(
    stmt: &mut JsStmt,
    sprite_names: &[String],
    object_names: &[String],
    closure_bodies: &HashMap<String, JsFunction>,
    event_name: Option<&str>,
    name_map: &HashMap<String, String>,
) {
    match stmt {
        JsStmt::VarDecl { init, .. } => {
            if let Some(expr) = init {
                rewrite_expr(
                    expr,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsStmt::Assign { target, value } => {
            rewrite_expr(
                target,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                value,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            try_resolve_sprite_assign(target, value, sprite_names);
            // GML auto-creates arrays on first indexed write; TypeScript requires
            // explicit initialization.  When the target is `this.field[i]`, wrap
            // the collection as `(this.field ??= [])` so the field is initialized
            // to an empty array if it is undefined at the time of the write.
            try_null_coalesce_self_array_collection(target);
        }
        JsStmt::CompoundAssign { target, value, .. } => {
            rewrite_expr(
                target,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                value,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            try_resolve_sprite_assign(target, value, sprite_names);
            try_null_coalesce_self_array_collection(target);
        }
        JsStmt::Expr(e) => {
            rewrite_expr(
                e,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsStmt::Return(Some(e)) => rewrite_expr(
            e,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsStmt::Return(None) => {}
        JsStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            rewrite_expr(
                cond,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_stmts(
                then_body,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_stmts(
                else_body,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsStmt::While { cond, body } => {
            rewrite_expr(
                cond,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_stmts(
                body,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsStmt::For {
            init,
            cond,
            update,
            body,
        } => {
            rewrite_stmts(
                init,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                cond,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_stmts(
                update,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_stmts(
                body,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsStmt::Loop { body } => {
            rewrite_stmts(
                body,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsStmt::ForOf { iterable, body, .. } => {
            rewrite_expr(
                iterable,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_stmts(
                body,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsStmt::Throw(e) => rewrite_expr(
            e,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsStmt::Dispatch { blocks, .. } => {
            for (_, stmts) in blocks {
                rewrite_stmts(
                    stmts,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsStmt::Switch {
            value,
            cases,
            default_body,
        } => {
            rewrite_expr(
                value,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            for (_, stmts) in cases {
                rewrite_stmts(
                    stmts,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
            rewrite_stmts(
                default_body,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsStmt::Break | JsStmt::Continue | JsStmt::LabeledBreak { .. } => {}
    }
}

/// If `target` is a `Field { field: "sprite_index", .. }` and `value` is a
/// `Literal(Int(idx))` within range, replace the value with `Sprites.Name`.
fn try_resolve_sprite_assign(target: &JsExpr, value: &mut JsExpr, sprite_names: &[String]) {
    if sprite_names.is_empty() {
        return;
    }
    let is_sprite_field = matches!(target, JsExpr::Field { field, .. } if field == "sprite_index");
    if !is_sprite_field {
        return;
    }
    if let JsExpr::Literal(Constant::Int(idx)) = value {
        let idx = *idx as usize;
        if let Some(name) = sprite_names.get(idx) {
            let sprites = Box::new(JsExpr::Var("Sprites".into()));
            *value = if crate::ast_printer::is_valid_js_ident(name) {
                JsExpr::Field {
                    object: sprites,
                    field: name.clone(),
                }
            } else {
                JsExpr::Index {
                    collection: sprites,
                    index: Box::new(JsExpr::Literal(Constant::String(name.clone()))),
                }
            };
        }
    }
}

/// If `target` is `this.field[i]`, wrap `collection` as `(this.field ??= [])`.
///
/// GML auto-creates arrays on first indexed write: `self.arr[0] = v` works
/// even when `arr` is undefined.  TypeScript requires the field to already be
/// an array; reading `undefined[0]` throws at runtime.  We rewrite the index
/// target so that the field is lazily initialized to `[]` on the first write.
///
/// The rewrite turns `this.field[i] = v` into `(this.field ??= [])[i] = v`,
/// matching GML semantics without requiring a separate initializer statement.
///
/// Only applies when:
/// - The target is an `Index` expression.
/// - The collection of that index is a `Field` on `This` (not an arbitrary expr).
/// - The collection has not already been wrapped (idempotent guard).
fn try_null_coalesce_self_array_collection(target: &mut JsExpr) {
    let JsExpr::Index { collection, .. } = target else {
        return;
    };
    // Already wrapped — idempotent.
    if matches!(collection.as_ref(), JsExpr::NullCoalesceAssign { .. }) {
        return;
    }
    // Only rewrite direct `this.field` access, not arbitrary sub-expressions.
    if !matches!(collection.as_ref(), JsExpr::Field { object, .. } if matches!(object.as_ref(), JsExpr::This))
    {
        return;
    }
    let field_expr = std::mem::replace(
        collection,
        Box::new(JsExpr::Literal(reincarnate_core::ir::value::Constant::Int(
            0,
        ))),
    );
    *collection = Box::new(JsExpr::NullCoalesceAssign {
        target: field_expr,
        value: Box::new(JsExpr::ArrayInit(vec![])),
    });
}

/// Build `_rt.field` (free-function context) or `this._rt.field` (class-method context).
fn rt_field(field: &str, in_class: bool) -> JsExpr {
    let rt = if in_class {
        JsExpr::Field {
            object: Box::new(JsExpr::This),
            field: "_rt".into(),
        }
    } else {
        JsExpr::Var("_rt".into())
    };
    JsExpr::Field {
        object: Box::new(rt),
        field: field.into(),
    }
}

/// Build a call to a `GameRuntime` instance method: `_rt.method(args)` in
/// free-function context (`_init.ts` scripts receive `_rt` as a parameter) or
/// `this._rt.method(args)` in class-method context (event handlers).
///
/// These runtime methods are stateful closures on the runtime instance (Law 5),
/// not free functions — emitting a bare `method(args)` identifier produces an
/// unresolved name (TS2304). `in_class` is `event_name.is_some()`, matching the
/// receiver-selection used by `rt_field`.
fn rt_call(method: &str, args: Vec<JsExpr>, in_class: bool) -> JsExpr {
    JsExpr::Call {
        callee: Box::new(rt_field(method, in_class)),
        args,
    }
}

fn rewrite_expr(
    expr: &mut JsExpr,
    sprite_names: &[String],
    object_names: &[String],
    closure_bodies: &HashMap<String, JsFunction>,
    event_name: Option<&str>,
    name_map: &HashMap<String, String>,
) {
    // Rename raw GML object names to their disambiguated TypeScript identifiers.
    if let JsExpr::Var(name) = expr {
        if let Some(ts_name) = name_map.get(name.as_str()) {
            if ts_name != name {
                *name = ts_name.clone();
                return;
            }
        }
    }

    // Early-exit: rewrite GML internal built-in calls before child recursion.
    // These replace the whole expression so we handle arg recursion manually.
    //
    // Note: JsExpr::Var stores the original GML name with `@@` delimiters.
    // `sanitize_ident` is only applied at print time (ast_printer.rs), so we
    // match against the raw form here.
    if let JsExpr::Call { callee, args } = expr {
        if let JsExpr::Var(name) = callee.as_ref() {
            match name.as_str() {
                // @@NewGMLArray@@(v0, v1, ...) → [v0, v1, ...]
                "@@NewGMLArray@@" => {
                    for arg in args.iter_mut() {
                        rewrite_expr(
                            arg,
                            sprite_names,
                            object_names,
                            closure_bodies,
                            event_name,
                            name_map,
                        );
                    }
                    *expr = JsExpr::ArrayInit(std::mem::take(args));
                    return;
                }
                // @@NewGMLObject@@(ctor_ref, args...) → new <Ctor>(args...)
                //
                // The GML frontend resolves the GMS2.3+ constructor reference
                // (see ops.rs's `@@NewGMLObject@@` handling) for named-constructor
                // call sites only, threading it through as a leading
                // `MakeClosure(ctor_name, [])` operand — lowered here (per
                // lower.rs) to a `SugarCube.Engine.closure(ctor_name)` syscall
                // with no capture args. When present, emit a direct `new
                // <Ctor>(args...)` using the resolved name. Any other site is
                // a hard error (see below).
                "@@NewGMLObject@@" => {
                    if let [JsExpr::SystemCall {
                        system,
                        method,
                        args: closure_args,
                    }, ctor_args @ ..] = args.as_mut_slice()
                    {
                        if system == "SugarCube.Engine" && method == "closure" {
                            if let Some(JsExpr::Literal(Constant::String(ctor_name))) =
                                closure_args.first()
                            {
                                let class_name = name_map
                                    .get(ctor_name.as_str())
                                    .cloned()
                                    .unwrap_or_else(|| ctor_name.clone());
                                let mut new_args = ctor_args.to_vec();
                                for arg in new_args.iter_mut() {
                                    rewrite_expr(
                                        arg,
                                        sprite_names,
                                        object_names,
                                        closure_bodies,
                                        event_name,
                                        name_map,
                                    );
                                }
                                *expr = JsExpr::New {
                                    callee: Box::new(JsExpr::Var(class_name)),
                                    args: new_args,
                                };
                                return;
                            }
                        }
                    }
                    // An unresolved constructor reference is not lowered: the
                    // frontend does not yet resolve anonymous GMS2.3+ struct
                    // literals (TODO.md item 8), and substituting
                    // `new GMLObject()` would drop the constructor and its
                    // arguments.
                    panic!(
                        "@@NewGMLObject@@ with no resolved constructor reference \
                         (anonymous GMS2.3+ struct literal): the frontend must \
                         thread the constructor FuncId through (TODO.md item 8)"
                    );
                }
                // @@Global@@() → _rt.global  (or this._rt.global in class context)
                "@@Global@@" if args.is_empty() => {
                    *expr = rt_field("global", event_name.is_some());
                    return;
                }
                // @@Other@@() → _rt.other  (or this._rt.other in class context)
                "@@Other@@" if args.is_empty() => {
                    *expr = rt_field("other", event_name.is_some());
                    return;
                }
                // event_inherited() → super.eventName(args...)
                // Collision events have an `other` param that must be forwarded.
                "event_inherited" => {
                    if let Some(method) = event_name {
                        let super_args = if method.starts_with("collision") {
                            vec![JsExpr::Var("other".into())]
                        } else {
                            vec![]
                        };
                        *expr = JsExpr::SuperMethodCall {
                            method: method.to_string(),
                            args: super_args,
                        };
                        return;
                    }
                }
                // array_length(arr) → arr.length
                "array_length" if args.len() == 1 => {
                    let mut arr = args.remove(0);
                    rewrite_expr(
                        &mut arr,
                        sprite_names,
                        object_names,
                        closure_bodies,
                        event_name,
                        name_map,
                    );
                    *expr = JsExpr::Field {
                        object: Box::new(arr),
                        field: "length".into(),
                    };
                    return;
                }
                // array_push(arr, v0, v1, ...) → arr.push(v0, v1, ...)
                "array_push" if !args.is_empty() => {
                    for arg in args.iter_mut() {
                        rewrite_expr(
                            arg,
                            sprite_names,
                            object_names,
                            closure_bodies,
                            event_name,
                            name_map,
                        );
                    }
                    let mut args = std::mem::take(args);
                    let arr = args.remove(0);
                    *expr = JsExpr::Call {
                        callee: Box::new(JsExpr::Field {
                            object: Box::new(arr),
                            field: "push".into(),
                        }),
                        args,
                    };
                    return;
                }
                // show_debug_message(msg) → console.log(msg)
                "show_debug_message" => {
                    for arg in args.iter_mut() {
                        rewrite_expr(
                            arg,
                            sprite_names,
                            object_names,
                            closure_bodies,
                            event_name,
                            name_map,
                        );
                    }
                    *expr = JsExpr::Call {
                        callee: Box::new(JsExpr::Field {
                            object: Box::new(JsExpr::Var("console".into())),
                            field: "log".into(),
                        }),
                        args: std::mem::take(args),
                    };
                    return;
                }
                _ => {}
            }
        }
    }
    // Rewrite bare variable references for GML built-ins used as values
    // (not in function-call position, e.g. `this.altDestinationObject = @@Global@@`).
    if let JsExpr::Var(name) = expr {
        match name.as_str() {
            "@@Global@@" => {
                *expr = rt_field("global", event_name.is_some());
                return;
            }
            "@@Other@@" => {
                *expr = rt_field("other", event_name.is_some());
                return;
            }
            _ => {}
        }
    }

    // Normal path: recurse into children first, then attempt SystemCall resolution.
    rewrite_expr_children(
        expr,
        sprite_names,
        object_names,
        closure_bodies,
        event_name,
        name_map,
    );

    // Then, attempt to resolve SystemCall patterns (Flash/Twine) or GML plain-Call
    // patterns (Phase 2+: GML intrinsics are plain Op::Call with dotted names).
    let replacement = match expr {
        JsExpr::SystemCall {
            system,
            method,
            args,
        } => try_rewrite_system_call(
            system,
            method,
            args,
            object_names,
            closure_bodies,
            name_map,
            event_name,
        ),
        // Stateful-lowered GML runtime call:
        //   Call { callee: Field { object: _rt, field: "GameMaker.Instance.getField" }, args }
        // Split the dotted FuncId name and dispatch to the same native rewrite as
        // the SystemCall path. The `_rt` receiver is discarded — the native forms
        // (`global.name`, `ObjName.instances[0]!.field`, `getInstanceField(...)`,
        // etc.) re-derive their own receiver. This removes the string-keyed
        // `_rt["GameMaker.Instance.getField"](...)` dispatch (TS7053) and emits the
        // direct method/field access a hand port would write.
        JsExpr::Call { callee, args } => match stateful_dotted_system_method(callee) {
            Some((system, method)) => {
                let (system, method) = (system.to_string(), method.to_string());
                try_rewrite_system_call(
                    &system,
                    &method,
                    args,
                    object_names,
                    closure_bodies,
                    name_map,
                    event_name,
                )
            }
            None => None,
        },
        _ => None,
    };

    if let Some(new_expr) = replacement {
        *expr = new_expr;
        // Re-recurse into the replacement's children so that SystemCalls
        // inside an inlined closure body (ArrowFunction) are also rewritten.
        rewrite_expr_children(
            expr,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        );
    }
}

fn rewrite_expr_children(
    expr: &mut JsExpr,
    sprite_names: &[String],
    object_names: &[String],
    closure_bodies: &HashMap<String, JsFunction>,
    event_name: Option<&str>,
    name_map: &HashMap<String, String>,
) {
    match expr {
        JsExpr::Binary { lhs, rhs, .. }
        | JsExpr::Cmp { lhs, rhs, .. }
        | JsExpr::LooseEq { lhs, rhs }
        | JsExpr::LooseNe { lhs, rhs } => {
            rewrite_expr(
                lhs,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                rhs,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::LogicalOr { lhs, rhs } | JsExpr::LogicalAnd { lhs, rhs } => {
            rewrite_expr(
                lhs,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                rhs,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::Unary { expr: inner, .. } => rewrite_expr(
            inner,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsExpr::Not(inner) | JsExpr::PostIncrement(inner) | JsExpr::Spread(inner) => rewrite_expr(
            inner,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsExpr::Field { object, .. } => {
            rewrite_expr(
                object,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::Index { collection, index } => {
            rewrite_expr(
                collection,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                index,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::Call { callee, args } => {
            rewrite_expr(
                callee,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            for arg in args {
                rewrite_expr(
                    arg,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsExpr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            rewrite_expr(
                cond,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                then_val,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                else_val,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::ArrayInit(items) | JsExpr::TupleInit(items) => {
            for item in items {
                rewrite_expr(
                    item,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsExpr::ObjectInit(fields) => {
            for (_, val) in fields {
                rewrite_expr(
                    val,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsExpr::New { callee, args } => {
            rewrite_expr(
                callee,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            for arg in args {
                rewrite_expr(
                    arg,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsExpr::TypeOf(inner) => rewrite_expr(
            inner,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsExpr::In { key, object } => {
            rewrite_expr(
                key,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                object,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::Delete { object, key } => {
            rewrite_expr(
                object,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                key,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::Cast { expr: inner, .. } => rewrite_expr(
            inner,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsExpr::TypeCheck {
            expr: inner,
            ty,
            use_instanceof,
        } => {
            // GML: all objects are class instances — use `instanceof` for Instance checks.
            if matches!(ty, reincarnate_core::ir::ty::Type::Instance(_)) {
                *use_instanceof = true;
            }
            rewrite_expr(
                inner,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            )
        }
        // Arrow functions are closures: `event_inherited` inside a closure is
        // not meaningful (closures don't have a "current event"), so pass None.
        JsExpr::ArrowFunction { body, .. } => rewrite_stmts(
            body,
            sprite_names,
            object_names,
            closure_bodies,
            None,
            name_map,
        ),
        JsExpr::SuperCall(args) | JsExpr::SuperMethodCall { args, .. } => {
            for arg in args {
                rewrite_expr(
                    arg,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsExpr::SuperGet(_) => {}
        JsExpr::SuperSet { value, .. } => rewrite_expr(
            value,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsExpr::GeneratorCreate { args, .. } => {
            for arg in args {
                rewrite_expr(
                    arg,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsExpr::GeneratorResume(inner) => rewrite_expr(
            inner,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsExpr::Yield(inner) => {
            if let Some(e) = inner {
                rewrite_expr(
                    e,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        JsExpr::NonNull(inner) => rewrite_expr(
            inner,
            sprite_names,
            object_names,
            closure_bodies,
            event_name,
            name_map,
        ),
        JsExpr::NullCoalesceAssign { target, value } => {
            rewrite_expr(
                target,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                value,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::Assign { lhs, rhs } => {
            rewrite_expr(
                lhs,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
            rewrite_expr(
                rhs,
                sprite_names,
                object_names,
                closure_bodies,
                event_name,
                name_map,
            );
        }
        JsExpr::Activation => {}
        JsExpr::SystemCall { args, .. } => {
            for arg in args {
                rewrite_expr(
                    arg,
                    sprite_names,
                    object_names,
                    closure_bodies,
                    event_name,
                    name_map,
                );
            }
        }
        // Leaf nodes — nothing to recurse into.
        JsExpr::Literal(_) | JsExpr::Var(_) | JsExpr::Regex(_) | JsExpr::This => {}
    }
}

/// Try to rewrite a GameMaker SystemCall into a native JS expression.
fn try_rewrite_system_call(
    system: &str,
    method: &str,
    args: &mut Vec<JsExpr>,
    object_names: &[String],
    closure_bodies: &HashMap<String, JsFunction>,
    name_map: &HashMap<String, String>,
    event_name: Option<&str>,
) -> Option<JsExpr> {
    match (system, method) {
        // SugarCube.Engine.closure(name[, cap0, cap1, ...]) → arrow function or IIFE
        //
        // This is the IR encoding emitted by lower.rs for Op::MakeClosure.
        // For GML with-bodies: no-capture case produces a plain arrow function;
        // the capture case produces ((cap0, ...) => (_self) => body)(cap_val0, ...).
        ("SugarCube.Engine", "closure") if !args.is_empty() => {
            let JsExpr::Literal(Constant::String(ref name)) = args[0] else {
                return None;
            };
            let short_name = name.rsplit("::").next().unwrap_or(name.as_str());
            let closure_func = closure_bodies.get(short_name).cloned()?;
            let n_cap = closure_func.num_capture_params;
            let n_total = closure_func.params.len();
            let n_reg = n_total.saturating_sub(n_cap);
            if n_cap == 0 || args.len() == 1 {
                // No captures: plain arrow function.
                return Some(JsExpr::ArrowFunction {
                    params: closure_func.params,
                    return_ty: closure_func.return_ty,
                    body: closure_func.body,
                    has_rest_param: closure_func.has_rest_param,
                    cast_as: None,
                    infer_param_types: false,
                });
            }

            // Check if all captures are ByRef (future: GML ByRef capture
            // support).  Currently all GML with-body captures are ByValue,
            // so this branch is not taken.
            let modes = &closure_func.capture_modes;
            let all_byref = n_cap > 0
                && modes.len() == n_cap
                && modes
                    .iter()
                    .all(|m| *m == reincarnate_core::ir::CaptureMode::ByRef);

            if all_byref {
                // All captures are ByRef: plain arrow function.
                // The capture params are stripped — the closure body references
                // outer `let` variables directly via JS closure semantics, so
                // mutations inside the closure propagate back to the outer scope.
                let mut all_params = closure_func.params;
                all_params.truncate(n_reg);
                args.drain(1..);
                return Some(JsExpr::ArrowFunction {
                    params: all_params,
                    return_ty: closure_func.return_ty,
                    body: closure_func.body,
                    has_rest_param: closure_func.has_rest_param,
                    cast_as: None,
                    infer_param_types: false,
                });
            }

            // IIFE for ByValue captures: ((cap0, ...) => (_self) => body)(cap_val0, ...)
            let mut all_params = closure_func.params;
            // Preserve the capture param types — they are set by the frontend
            // (e.g., `_other: GMLObject`) and stripping them to `unknown` would
            // cause TS18046 errors in the closure body.
            let cap_params: Vec<(String, Type)> = all_params.split_off(n_reg);
            let reg_params = all_params;
            let cap_vals: Vec<JsExpr> = args.drain(1..).collect();
            // The outer IIFE returns the inner closure. Compute the correct return
            // type so TypeScript knows the IIFE produces the right callback type
            // (e.g. `(p0: GMLObject) => void` for withInstances callbacks).
            let iife_return_ty = Type::Function(Box::new(reincarnate_core::ir::ty::FunctionSig {
                params: reg_params.iter().map(|(_, t)| t.clone()).collect(),
                return_ty: closure_func.return_ty.clone(),
                defaults: Vec::new(),
                has_rest_param: closure_func.has_rest_param,
            }));
            Some(JsExpr::Call {
                callee: Box::new(JsExpr::ArrowFunction {
                    params: cap_params,
                    return_ty: iife_return_ty,
                    body: vec![crate::js_ast::JsStmt::Return(Some(JsExpr::ArrowFunction {
                        params: reg_params,
                        return_ty: closure_func.return_ty,
                        body: closure_func.body,
                        has_rest_param: closure_func.has_rest_param,
                        cast_as: None,
                        infer_param_types: false,
                    }))],
                    has_rest_param: false,
                    cast_as: None,
                    infer_param_types: false,
                }),
                args: cap_vals,
            })
        }
        // GameMaker.Instance.getInstances() → _rt.getInstances()
        ("GameMaker.Instance", "getInstances") if args.is_empty() => {
            Some(rt_call("getInstances", vec![], event_name.is_some()))
        }
        // GameMaker.Instance.withInstances(target, closure) → _rt.withInstances(target, closure)
        //
        // At this point the closure arg has already been rewritten (children-first)
        // from SugarCube.Engine.closure(...) → ArrowFunction.
        ("GameMaker.Instance", "withInstances") if args.len() == 2 => {
            let callback = take_arg(args, "GameMaker.Instance.withInstances");
            let target = take_arg(args, "GameMaker.Instance.withInstances");
            Some(rt_call(
                "withInstances",
                vec![target, callback],
                event_name.is_some(),
            ))
        }
        // GameMaker.Global.set(name, val) → _rt.variable_global_set(name, val)
        // Constant-key sets are intercepted at statement level (→ global.name = val).
        // This handles the expression-position fallback and dynamic keys.
        ("GameMaker.Global", "set") if args.len() == 2 => {
            let val = take_arg(args, "GameMaker.Global.set");
            let name = take_arg(args, "GameMaker.Global.set");
            Some(rt_call(
                "variable_global_set",
                vec![name, val],
                event_name.is_some(),
            ))
        }
        // GameMaker.Global.get(name) → global.name (constant key)
        // or variable_global_get(name) (dynamic key fallback)
        ("GameMaker.Global", "get") if args.len() == 1 => {
            let name = take_arg(args, "GameMaker.Global.get");
            if let JsExpr::Literal(Constant::String(field_name)) = name {
                Some(JsExpr::Field {
                    object: Box::new(rt_field("global", event_name.is_some())),
                    field: field_name,
                })
            } else {
                Some(rt_call(
                    "variable_global_get",
                    vec![name],
                    event_name.is_some(),
                ))
            }
        }
        // GameMaker.Instance.getOn(objName, field) → ObjName.instances[0]!.field
        // GameMaker.Instance.getOn(objIdx,  field) → ObjName.instances[0]!.field  (resolved)
        // GameMaker.Instance.getOn(objId,   field) → getInstanceField(objId, field)
        ("GameMaker.Instance", "getOn") if args.len() == 2 => {
            let field = take_arg(args, "GameMaker.Instance.getOn");
            let obj_id = strip_int_coerce(take_arg(args, "GameMaker.Instance.getOn"));
            // Resolve the object: string literal name or constant integer class index.
            let instances0 = get_instances_0(&obj_id, object_names, name_map);
            if let Some(base) = instances0 {
                if let JsExpr::Literal(Constant::String(ref field_name)) = field {
                    Some(JsExpr::Field {
                        object: Box::new(base),
                        field: field_name.clone(),
                    })
                } else {
                    Some(JsExpr::Index {
                        collection: Box::new(base),
                        index: Box::new(field),
                    })
                }
            } else {
                let obj_id = resolve_instance_target(obj_id, object_names);
                Some(rt_call(
                    "getInstanceField",
                    vec![obj_id, field],
                    event_name.is_some(),
                ))
            }
        }
        // GameMaker.Instance.getOn(objName, field, index) → ObjName.instances[0]!.field[index]
        // GameMaker.Instance.getOn(objIdx,  field, index) → ObjName.instances[0]!.field[index] (resolved)
        // GameMaker.Instance.getOn(objId,   field, index) → getInstanceField(objId, field)[index]
        ("GameMaker.Instance", "getOn") if args.len() == 3 => {
            let index = take_arg(args, "GameMaker.Instance.getOn");
            let field = take_arg(args, "GameMaker.Instance.getOn");
            let obj_id = strip_int_coerce(take_arg(args, "GameMaker.Instance.getOn"));
            let instances0 = get_instances_0(&obj_id, object_names, name_map);
            let base = if let Some(base) = instances0 {
                if let JsExpr::Literal(Constant::String(ref field_name)) = field {
                    JsExpr::Field {
                        object: Box::new(base),
                        field: field_name.clone(),
                    }
                } else {
                    JsExpr::Index {
                        collection: Box::new(base),
                        index: Box::new(field),
                    }
                }
            } else {
                let obj_id = resolve_instance_target(obj_id, object_names);
                rt_call(
                    "getInstanceField",
                    vec![obj_id, field],
                    event_name.is_some(),
                )
            };
            Some(JsExpr::Index {
                collection: Box::new(base),
                index: Box::new(index),
            })
        }
        // GameMaker.Instance.setOn(objId, field, val) → setInstanceField(objId, field, val)
        // Named object+field case is handled at statement level (→ assignment).
        ("GameMaker.Instance", "setOn") if args.len() == 3 => {
            let val = take_arg(args, "GameMaker.Instance.setOn");
            let field = take_arg(args, "GameMaker.Instance.setOn");
            let obj_id = resolve_instance_target(
                strip_int_coerce(take_arg(args, "GameMaker.Instance.setOn")),
                object_names,
            );
            Some(rt_call(
                "setInstanceField",
                vec![obj_id, field, val],
                event_name.is_some(),
            ))
        }
        // GameMaker.Instance.setOn(objId, field, index, val) → setInstanceFieldIndex(objId, field, index, val)
        // Named object+field case is handled at statement level (→ indexed assignment).
        ("GameMaker.Instance", "setOn") if args.len() == 4 => {
            let val = take_arg(args, "GameMaker.Instance.setOn");
            let index = take_arg(args, "GameMaker.Instance.setOn");
            let field = take_arg(args, "GameMaker.Instance.setOn");
            let obj_id = resolve_instance_target(
                strip_int_coerce(take_arg(args, "GameMaker.Instance.setOn")),
                object_names,
            );
            Some(rt_call(
                "setInstanceFieldIndex",
                vec![obj_id, field, index, val],
                event_name.is_some(),
            ))
        }
        // GameMaker.Instance.getOther(field) → _rt.other[field]
        //
        // `other` is a stateful field on the runtime (set by withInstances), not
        // a local param — it must be reached through the runtime handle.
        ("GameMaker.Instance", "getOther") if args.len() == 1 => {
            let field = take_arg(args, "GameMaker.Instance.getOther");
            Some(JsExpr::Index {
                collection: Box::new(rt_field("other", event_name.is_some())),
                index: Box::new(field),
            })
        }
        // GameMaker.Instance.setOther(field, val) → _rt.setOtherField(_rt.other, field, val)
        ("GameMaker.Instance", "setOther") if args.len() == 2 => {
            let val = take_arg(args, "GameMaker.Instance.setOther");
            let field = take_arg(args, "GameMaker.Instance.setOther");
            Some(rt_call(
                "setOtherField",
                vec![rt_field("other", event_name.is_some()), field, val],
                event_name.is_some(),
            ))
        }
        // GameMaker.Instance.getAll(field) → _rt.getAllField(field)
        ("GameMaker.Instance", "getAll") if args.len() == 1 => {
            let field = take_arg(args, "GameMaker.Instance.getAll");
            Some(rt_call("getAllField", vec![field], event_name.is_some()))
        }
        // GameMaker.Instance.setAll(field, val) → _rt.setAllField(field, val)
        ("GameMaker.Instance", "setAll") if args.len() == 2 => {
            let val = take_arg(args, "GameMaker.Instance.setAll");
            let field = take_arg(args, "GameMaker.Instance.setAll");
            Some(rt_call(
                "setAllField",
                vec![field, val],
                event_name.is_some(),
            ))
        }
        // GameMaker.Instance.getField(target, field)
        //   If target is a const int (object index), resolve to ObjName.instances[0]!.field
        //   Otherwise → target[field]
        ("GameMaker.Instance", "getField") if args.len() == 2 => {
            let field = take_arg(args, "GameMaker.Instance.getField");
            let target = strip_int_coerce(take_arg(args, "GameMaker.Instance.getField"));
            if let JsExpr::Literal(Constant::Int(idx)) = &target {
                let idx = *idx;
                if idx >= 0 {
                    if let Some(obj_name) = object_names.get(idx as usize) {
                        let base = instances_0(obj_name.clone());
                        if let JsExpr::Literal(Constant::String(ref field_name)) = field {
                            Some(JsExpr::Field {
                                object: Box::new(base),
                                field: field_name.clone(),
                            })
                        } else {
                            Some(JsExpr::Index {
                                collection: Box::new(base),
                                index: Box::new(field),
                            })
                        }
                    } else {
                        Some(rt_call(
                            "getInstanceField",
                            vec![target, field],
                            event_name.is_some(),
                        ))
                    }
                } else {
                    // Negative object index (e.g. -4 for noone) — game author bug
                    // but faithfully translate via runtime lookup.
                    Some(rt_call(
                        "getInstanceField",
                        vec![target, field],
                        event_name.is_some(),
                    ))
                }
            } else {
                // Non-constant target (dynamic instance reference) — use runtime lookup.
                Some(rt_call(
                    "getInstanceField",
                    vec![target, field],
                    event_name.is_some(),
                ))
            }
        }
        // GameMaker.Instance.setField(target, field, val) → _rt.setInstanceField(target, field, val)
        ("GameMaker.Instance", "setField") if args.len() == 3 => {
            let val = take_arg(args, "GameMaker.Instance.setField");
            let field = take_arg(args, "GameMaker.Instance.setField");
            let target = resolve_instance_target(
                strip_int_coerce(take_arg(args, "GameMaker.Instance.setField")),
                object_names,
            );
            Some(rt_call(
                "setInstanceField",
                vec![target, field, val],
                event_name.is_some(),
            ))
        }
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Import extraction for GameMaker instance SystemCalls
// ---------------------------------------------------------------------------

/// Collect import references from GameMaker.Instance getOn/setOn calls.
///
/// When the first argument is a const string naming an object class, the rewrite
/// pass produces `ObjName.instances[0].field` — so the object class needs a
/// value import.
pub(crate) fn collect_gamemaker_instance_refs(
    args: &[ValueId],
    const_strings: &HashMap<ValueId, &str>,
    self_name: &str,
    self_ts_name: &str,
    registry: &ClassRegistry,
    external_imports: &BTreeMap<String, ExternalImport>,
    refs: &mut RefSets,
) {
    if let Some(&obj_name) = args.first().and_then(|v| const_strings.get(v)) {
        if let Some(entry) = registry.lookup(obj_name) {
            if entry.short_name != self_ts_name {
                refs.value_refs.insert(entry.short_name.clone());
            }
        } else if obj_name != self_name && external_imports.contains_key(obj_name) {
            refs.ext_value_refs.insert(obj_name.to_string());
        }
    }
}
