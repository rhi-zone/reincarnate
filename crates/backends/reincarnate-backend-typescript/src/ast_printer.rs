//! TypeScript AST printer.
//!
//! Prints `JsFunction` → TypeScript source. Handles all TS-specific formatting:
//! type annotations, identifier sanitization, precedence-based parenthesization.
//! Contains zero engine knowledge — all SystemCall resolution happened during
//! the `lower` pass.

use std::cell::{Cell, RefCell};
use std::fmt::Write;

use reincarnate_core::entity::PrimaryMap;
use reincarnate_core::error::CoreError;
use reincarnate_core::ir::module::TypeDecl;
use reincarnate_core::ir::{CastKind, CmpKind, Constant, MethodKind, Type, TypeId, Visibility};

use crate::js_ast::{BinOp, UnaryOp};

use crate::emit::sanitize_ident;
use crate::js_ast::{JsExpr, JsFunction, JsStmt};
use crate::types::{ts_type_id, ts_type_with_module};

/// Per-call printing context, created by `print_function` / `print_class_method`
/// and passed to every helper that prints a type or an identifier.
struct Printer<'a> {
    /// Resolves `Instance(id)` to its short name at print time.
    module_types: &'a PrimaryMap<TypeId, TypeDecl>,
    /// When set, bare `return;` is printed as `return undefined;` to satisfy
    /// `noImplicitReturns` in non-void functions (AS3 `returnvoid` in typed functions).
    bare_return_undefined: Cell<bool>,
    /// The first type-printing error of this call. The expression printers
    /// build `String`s and have no error channel; a type that cannot be printed
    /// records its error here, prints as nothing, and the entry point returns
    /// the error (the output is then discarded).
    error: RefCell<Option<CoreError>>,
}

impl<'a> Printer<'a> {
    fn new(module_types: &'a PrimaryMap<TypeId, TypeDecl>) -> Self {
        Self {
            module_types,
            bare_return_undefined: Cell::new(false),
            error: RefCell::new(None),
        }
    }

    /// The error recorded while printing, if any.
    fn finish(&self) -> Result<(), CoreError> {
        match self.error.borrow_mut().take() {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }
}

/// Sanitize a name into an identifier; an unsanitizable name records the error
/// (the first one wins) and prints nothing.
fn ident(cx: &Printer<'_>, name: &str) -> String {
    sanitize_ident(name).unwrap_or_else(|e| print_failed(cx, e))
}

/// Record a type-printing error (the first one wins) and print nothing.
fn print_failed(cx: &Printer<'_>, e: CoreError) -> String {
    let mut slot = cx.error.borrow_mut();
    if slot.is_none() {
        *slot = Some(e);
    }
    String::new()
}

/// Format an IR `Type` for TypeScript output, resolving `Instance(id)` via
/// the context's `module_types`.
fn print_type(cx: &Printer<'_>, ty: &Type) -> String {
    ts_type_with_module(ty, cx.module_types).unwrap_or_else(|e| print_failed(cx, e))
}

/// Format a `TypeId` to its short TypeScript name via the context's `module_types`.
fn print_type_id(cx: &Printer<'_>, id: TypeId) -> String {
    ts_type_id(id, cx.module_types).unwrap_or_else(|e| print_failed(cx, e))
}

/// Record an error if a runtime test names type arguments.
///
/// `instanceof` and `asType` test the class only: the arguments of a generic
/// class are erased at run time, so no emitted code can verify them. What the
/// IR means by a check against `Instance(id, args)` with `args` non-empty is
/// undecided (TODO.md), so this fails rather than testing the class and
/// dropping the arguments.
fn reject_erased_args(cx: &Printer<'_>, what: &str, id: TypeId, args: &[Type]) {
    if args.is_empty() {
        return;
    }
    print_failed(
        cx,
        CoreError::Project(format!(
            "{what} against Type::Instance({id:?}) with type arguments cannot be emitted: the arguments are erased at run time, so only the class could be tested"
        )),
    );
}

/// Unwrap nested `Cast(x, T, Coerce)` when the inner is also a Coerce to the
/// same type — collapses `String(String(x))` → `String(x)`, etc.
/// Also unwraps `Call(Var("String"), [x])` / `Call(Var("Number"), [x])` /
/// `Call(Var("Boolean"), [x])` inside the corresponding Coerce, since the
/// Call is semantically identical to the outer Coerce.
fn unwrap_coerce<'a>(expr: &'a JsExpr, target_ty: &Type) -> &'a JsExpr {
    match expr {
        JsExpr::Cast {
            expr: inner,
            ty,
            kind: CastKind::Coerce,
            ..
        } if ty == target_ty => unwrap_coerce(inner, target_ty),
        JsExpr::Call { callee, args } if args.len() == 1 => {
            let wrapper_name = match target_ty {
                Type::String => Some("String"),
                Type::Float(_) => Some("Number"),
                Type::Bool => Some("Boolean"),
                _ => None,
            };
            if let Some(name) = wrapper_name {
                if matches!(callee.as_ref(), JsExpr::Var(n) if n == name) {
                    return unwrap_coerce(&args[0], target_ty);
                }
            }
            expr
        }
        _ => expr,
    }
}

/// The operand of a `Coerce` to `target_ty` with nested `Coerce`s to the same
/// type collapsed, and the type that operand has.
///
/// The conversion that remains is from the operand's own type, not from the
/// type of an intermediate conversion that is dropped.
fn peel_coerce<'a>(inner: &'a JsExpr, from: &'a Type, target_ty: &Type) -> (&'a JsExpr, &'a Type) {
    match inner {
        JsExpr::Cast {
            expr,
            from,
            ty,
            kind: CastKind::Coerce,
        } if ty == target_ty => peel_coerce(expr, from, target_ty),
        _ => (inner, from),
    }
}

/// Whether the target represents a value of this type as a `bigint`.
fn is_bigint(ty: &Type) -> bool {
    matches!(ty, Type::Int(64))
}

/// Whether some value of this type is represented as a `bigint`.
fn may_be_bigint(ty: &Type) -> bool {
    match ty {
        Type::Union(members) => members.iter().any(may_be_bigint),
        Type::Option(inner) => may_be_bigint(inner),
        _ => is_bigint(ty),
    }
}

/// Print `Coerce` of `inner` (of type `from`) to an integer type.
///
/// A 64-bit integer is a `bigint` and every other integer a `number`, and
/// the two do not mix in an arithmetic operator, so each conversion between
/// them is explicit. A conversion the IR does not define is an error, not a
/// guess:
/// - to `Int(64)` from anything but an integer of at most 32 bits or a `Bool`
///   (a `Float` has no defined rounding and overflow for 64 bits, a dynamic
///   value has no known representation);
/// - from `Int(64)` to an integer type other than `Int(32)` and `UInt(32)`;
/// - from a type that may or may not be `Int(64)`, since the conversion of a
///   `bigint` is not the conversion of a `number`.
fn print_int_coerce(cx: &Printer<'_>, inner: &JsExpr, from: &Type, ty: &Type) -> String {
    let (inner, from) = peel_coerce(inner, from, ty);
    let unsupported = || {
        print_failed(
            cx,
            CoreError::Project(format!(
                "conversion from {from:?} to {ty:?} has no defined emission (a 64-bit integer is a bigint, every other number a number)"
            )),
        )
    };
    match (from, ty) {
        (Type::Int(64), Type::Int(64)) => print_expr(cx, inner),
        (Type::Int(8 | 16 | 32) | Type::UInt(8 | 16 | 32) | Type::Bool, Type::Int(64)) => {
            format!("BigInt({})", print_expr(cx, inner))
        }
        (_, Type::Int(64)) => unsupported(),
        (Type::Int(64), Type::Int(32)) => {
            format!("Number(BigInt.asIntN(32, {}))", print_expr(cx, inner))
        }
        (Type::Int(64), Type::UInt(32)) => {
            format!("Number(BigInt.asUintN(32, {}))", print_expr(cx, inner))
        }
        (Type::Int(64), _) => unsupported(),
        (Type::Union(_) | Type::Option(_), _) if may_be_bigint(from) => unsupported(),
        (_, Type::Int(32)) => format!("({}) | 0", print_expr(cx, inner)),
        (_, Type::UInt(32)) => format!("({}) >>> 0", print_expr(cx, inner)),
        _ => print_expr(cx, inner),
    }
}

// ---------------------------------------------------------------------------
// Function / method printing
// ---------------------------------------------------------------------------

/// Returns `true` if the last statement in a block is a terminal statement
/// (return, throw, break, continue, or an if/else where both branches terminate).
/// Used to decide whether a `switch` case needs a trailing `break;`.
pub(crate) fn ends_with_terminal(stmts: &[JsStmt]) -> bool {
    match stmts.last() {
        Some(JsStmt::Return(_)) | Some(JsStmt::Throw(_)) => true,
        Some(JsStmt::Break) | Some(JsStmt::Continue) | Some(JsStmt::LabeledBreak { .. }) => true,
        Some(JsStmt::If {
            then_body,
            else_body,
            ..
        }) => {
            !else_body.is_empty() && ends_with_terminal(then_body) && ends_with_terminal(else_body)
        }
        // A switch is terminal if it has a default case and every case body (including
        // default) ends with a terminal.  Without a default, some input value could fall
        // through without hitting any case, so it is not terminal.
        //
        // Empty case bodies (fall-through cases like `case A: case B: return X;`) are
        // terminal by convention — they produce no code and their fall-through target
        // will be checked separately.  Only non-empty bodies need to end with a terminal.
        Some(JsStmt::Switch {
            cases,
            default_body,
            ..
        }) => {
            !default_body.is_empty()
                && ends_with_terminal(default_body)
                && cases
                    .iter()
                    .all(|(_, body)| body.is_empty() || ends_with_terminal(body))
        }
        // An infinite loop (`while (true)`) is terminal if its body contains no top-level
        // `break` — i.e. there is no way to fall through to the code below it.
        Some(JsStmt::Loop { body }) => !loop_body_has_break(body),
        _ => false,
    }
}

/// Returns `true` if `stmts` contain a `break` (or `continue` — but only `break` matters
/// for fall-through) at the top level of the current loop body.
/// Does NOT recurse into nested `Loop`/`While`/`For`/`ForOf` — their `break`s only exit
/// those inner loops.
fn loop_body_has_break(stmts: &[JsStmt]) -> bool {
    for stmt in stmts {
        match stmt {
            JsStmt::Break | JsStmt::LabeledBreak { .. } => return true,
            // Recurse into conditionals — a break inside an if exits the *loop*, not the if.
            JsStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if loop_body_has_break(then_body) || loop_body_has_break(else_body) {
                    return true;
                }
            }
            // Do NOT recurse into nested loops — their breaks are scoped to those loops.
            JsStmt::Loop { .. }
            | JsStmt::While { .. }
            | JsStmt::For { .. }
            | JsStmt::ForOf { .. } => {}
            _ => {}
        }
    }
    false
}

/// Returns `true` if the statement list contains a bare `return;` (no value).
/// Recurses into conditionals and switches but NOT into nested functions/closures.
fn has_bare_return(stmts: &[JsStmt]) -> bool {
    for stmt in stmts {
        match stmt {
            JsStmt::Return(None) => return true,
            JsStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if has_bare_return(then_body) || has_bare_return(else_body) {
                    return true;
                }
            }
            JsStmt::While { body, .. }
            | JsStmt::Loop { body }
            | JsStmt::For { body, .. }
            | JsStmt::ForOf { body, .. } => {
                if has_bare_return(body) {
                    return true;
                }
            }
            JsStmt::Switch {
                cases,
                default_body,
                ..
            } => {
                for (_, case_body) in cases {
                    if has_bare_return(case_body) {
                        return true;
                    }
                }
                if has_bare_return(default_body) {
                    return true;
                }
            }
            _ => {}
        }
    }
    false
}

/// Returns the effective TypeScript return type string for a function and whether
/// bare returns should be emitted as `return undefined;`.
/// If the function has a concrete non-void return type but also contains bare
/// `return;` statements, the type is widened to `T | undefined` to satisfy
/// `noImplicitReturns`. (AS3 functions can `returnvoid` from typed functions.)
fn effective_return_type(cx: &Printer<'_>, js: &JsFunction) -> (String, bool) {
    let ret_ty = print_type(cx, &js.return_ty);
    let needs_undefined =
        !matches!(js.return_ty, Type::Void | Type::Value) && has_bare_return(&js.body);
    if needs_undefined {
        (format!("{ret_ty} | undefined"), true)
    } else {
        (ret_ty, false)
    }
}

/// Print a standalone function.
///
/// `module_types` is used to resolve `Type::Instance(id)` to its short
/// TypeScript identifier in all type annotations emitted by this function.
pub fn print_function(
    js: &JsFunction,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
    out: &mut String,
) -> Result<(), CoreError> {
    let cx = &Printer::new(module_types);
    let vis = visibility_prefix(js.visibility);
    let star = if js.is_generator { "*" } else { "" };
    let sanitized_name = ident(cx, &js.name);

    let params = print_params(cx, &js.params, &js.param_defaults, js.has_rest_param, false);
    let (ret_ty, bare_undefined) = effective_return_type(cx, js);

    let _ = writeln!(
        out,
        "{vis}function{star} {sanitized_name}({params}): {ret_ty} {{",
    );

    cx.bare_return_undefined.set(bare_undefined);
    print_stmts(cx, &js.body, out, "  ");

    let _ = writeln!(out, "}}\n");
    cx.finish()
}

/// Print a class method.
#[allow(clippy::too_many_arguments)]
pub fn print_class_method(
    js: &JsFunction,
    raw_name: &str,
    skip_count: usize,
    is_override: bool,
    module_types: &PrimaryMap<TypeId, TypeDecl>,
    out: &mut String,
) -> Result<(), CoreError> {
    let cx = &Printer::new(module_types);
    let skip = skip_count.min(js.params.len());
    let (params, param_defaults) = if skip > 0 {
        let defaults_offset = js
            .param_defaults
            .len()
            .saturating_sub(js.params.len() - skip);
        (&js.params[skip..], &js.param_defaults[defaults_offset..])
    } else {
        (&js.params[..], &js.param_defaults[..])
    };
    let params_str = print_params(cx, params, param_defaults, js.has_rest_param, false);
    let (ret_ty, bare_undefined) = effective_return_type(cx, js);
    let star = if js.is_generator { "*" } else { "" };

    // cinit → static initializer block
    if raw_name == "cinit" && matches!(js.method_kind, MethodKind::StaticInit) {
        let _ = writeln!(out, "  static {{");
        print_stmts(cx, &js.body, out, "    ");
        let _ = writeln!(out, "  }}\n");
        return cx.finish();
    }

    let ov = if is_override { "override " } else { "" };
    match js.method_kind {
        MethodKind::Constructor => {
            let _ = writeln!(out, "  constructor({params_str}) {{");
        }
        MethodKind::Getter => {
            let name = ident(cx, raw_name.strip_prefix("get_").unwrap_or(raw_name));
            let _ = writeln!(out, "  {ov}get {name}(): {ret_ty} {{");
        }
        MethodKind::Setter => {
            let name = ident(cx, raw_name.strip_prefix("set_").unwrap_or(raw_name));
            let _ = writeln!(out, "  {ov}set {name}({params_str}) {{");
        }
        MethodKind::Static => {
            let _ = writeln!(
                out,
                "  static {ov}{star}{}({params_str}): {ret_ty} {{",
                ident(cx, raw_name),
            );
        }
        _ => {
            let _ = writeln!(
                out,
                "  {ov}{star}{}({params_str}): {ret_ty} {{",
                ident(cx, raw_name),
            );
        }
    }

    let indent = if matches!(js.method_kind, MethodKind::Free) {
        "  "
    } else {
        "    "
    };
    cx.bare_return_undefined.set(bare_undefined);
    print_stmts(cx, &js.body, out, indent);

    let _ = writeln!(out, "  }}");
    cx.finish()
}

fn print_params(
    cx: &Printer<'_>,
    params: &[(String, Type)],
    defaults: &[Option<Constant>],
    has_rest_param: bool,
    infer_dynamic: bool,
) -> String {
    params
        .iter()
        .enumerate()
        .map(|(i, (name, ty))| {
            let prefix = if has_rest_param && i == params.len() - 1 {
                "..."
            } else {
                ""
            };
            let default_suffix = defaults
                .get(i)
                .and_then(|d| d.as_ref())
                .map(|c| format!(" = {}", emit_constant(c)))
                .unwrap_or_default();
            // When infer_dynamic is set and the type is Value, omit the annotation so
            // TypeScript can contextually infer the type from the call site.
            let is_rest = has_rest_param && i == params.len() - 1;
            if infer_dynamic && matches!(ty, Type::Value) {
                format!("{prefix}{}{default_suffix}", ident(cx, name))
            } else if is_rest {
                // Rest parameters must be array types: `...args: T[]`.
                // Wrap the effective type in `[]` unless it is already an array.
                // TS/JS forbid a default value on a rest parameter — suppress it.
                let rest_ty = match ty {
                    Type::Array(_) => print_type(cx, ty),
                    other => format!("{}[]", print_type(cx, other)),
                };
                format!("{prefix}{}: {}", ident(cx, name), rest_ty)
            } else {
                format!(
                    "{prefix}{}: {}{default_suffix}",
                    ident(cx, name),
                    print_type(cx, ty)
                )
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

// ---------------------------------------------------------------------------
// Statement printing
// ---------------------------------------------------------------------------

/// Return true if `stmts` contains a `break` (or labeled break) that exits the
/// current loop — i.e. a break at the top level of the body or directly inside
/// an `if`/`else`/`dispatch` block, but NOT inside a nested `while`/`for`/`switch`
/// (which would break the inner loop, not the outer one).
fn body_has_reachable_break(stmts: &[JsStmt]) -> bool {
    for stmt in stmts {
        match stmt {
            JsStmt::Break | JsStmt::LabeledBreak { .. } => return true,
            JsStmt::If {
                then_body,
                else_body,
                ..
            } => {
                if body_has_reachable_break(then_body) || body_has_reachable_break(else_body) {
                    return true;
                }
            }
            // Nested While/For/Switch introduce a new break scope — breaks inside
            // them exit the inner loop, not the current one. Don't recurse.
            _ => {}
        }
    }
    false
}

fn print_stmts(cx: &Printer<'_>, stmts: &[JsStmt], out: &mut String, indent: &str) {
    for stmt in stmts {
        print_stmt(cx, stmt, out, indent);
        // Stop after a terminal statement — anything that follows is unreachable
        // and would trigger TS7027. Throw and Return are always unconditional exits.
        // A `while(true)` with no reachable break is also an unconditional infinite
        // loop — TypeScript flags code after it as TS7027.
        let is_terminal = match stmt {
            JsStmt::Throw(_) | JsStmt::Return(_) => true,
            JsStmt::While {
                cond: JsExpr::Literal(Constant::Bool(true)),
                body,
            } => !body_has_reachable_break(body),
            // `Loop` nodes emit as `while (true) { ... }` — same rule applies.
            JsStmt::Loop { body } => !body_has_reachable_break(body),
            _ => false,
        };
        if is_terminal {
            break;
        }
    }
}

fn print_stmt(cx: &Printer<'_>, stmt: &JsStmt, out: &mut String, indent: &str) {
    match stmt {
        JsStmt::VarDecl {
            name,
            ty,
            init,
            mutable,
        } => {
            let kw = if *mutable { "let" } else { "const" };
            let name_str = ident(cx, name);
            match (ty, init) {
                (Some(ty), Some(init)) => {
                    let type_str = print_type(cx, ty);
                    // Cast to the same type: strip TS assertion forms and use type
                    // annotation. Keep function-call forms (asType, Number, int, etc.).
                    if let JsExpr::Cast {
                        expr,
                        ty: cast_ty,
                        kind,
                        ..
                    } = init
                    {
                        // Only strip NullableCoerce (scalar) casts: `expr as number`
                        // can safely be replaced by a type annotation when the LHS
                        // already declares the same type.
                        //
                        // Coerce (struct/enum TS assertions) must NOT be stripped:
                        // the source expression may return `unknown` (e.g. State.get),
                        // and TypeScript requires an explicit `as T` to assign
                        // `unknown → T`. A type annotation alone causes TS2322.
                        //
                        // SystemCall inits must also NOT be stripped: runtime functions
                        // like `State.get(name)` return `unknown` in TypeScript regardless
                        // of what type inference narrowed the IR value to.  Stripping
                        // `as any[]` or `as string` leaves `unknown` assigned to a typed
                        // variable → TS2322.
                        let is_syscall_init = matches!(expr.as_ref(), JsExpr::SystemCall { .. });
                        let is_ts_assertion = matches!(kind, CastKind::NullableCoerce)
                            && !matches!(ty, Type::Instance(..))
                            && !is_syscall_init;
                        if cast_ty == ty && is_ts_assertion {
                            let _ = writeln!(
                                out,
                                "{indent}{kw} {name_str}: {type_str} = {};",
                                print_expr(cx, expr),
                            );
                            return;
                        }
                    }
                    let _ = writeln!(
                        out,
                        "{indent}{kw} {name_str}: {type_str} = {};",
                        print_expr(cx, init),
                    );
                }
                (Some(ty), None) => {
                    let _ = writeln!(out, "{indent}{kw} {name_str}: {};", print_type(cx, ty));
                }
                (None, Some(init)) => {
                    // Cast → determine if the cast form is a TS assertion (strippable
                    // to type annotation) or a runtime call (must keep in expr).
                    if let JsExpr::Cast { expr, ty, kind, .. } = init {
                        // Only strip NullableCoerce (scalar) casts — see comment in
                        // the (Some(ty), Some(init)) branch above.  Coerce (struct/
                        // enum TS assertions) must keep the `as T` in the expression
                        // even when there is no existing type annotation.
                        // SystemCall inits must also NOT be stripped (see above comment).
                        let is_syscall_init = matches!(expr.as_ref(), JsExpr::SystemCall { .. });
                        let is_ts_assertion = matches!(kind, CastKind::NullableCoerce)
                            && !matches!(ty, Type::Instance(..))
                            && !is_syscall_init;
                        if is_ts_assertion {
                            // Strip TS assertion, use type annotation + inner expr.
                            let _ = writeln!(
                                out,
                                "{indent}{kw} {name_str}: {} = {};",
                                print_type(cx, ty),
                                print_expr(cx, expr),
                            );
                        } else {
                            // Keep the cast form (runtime call or Coerce assertion),
                            // add type annotation for clarity.
                            let _ = writeln!(
                                out,
                                "{indent}{kw} {name_str}: {} = {};",
                                print_type(cx, ty),
                                print_expr(cx, init),
                            );
                        }
                    } else {
                        let _ =
                            writeln!(out, "{indent}{kw} {name_str} = {};", print_expr(cx, init));
                    }
                }
                (None, None) => {
                    let _ = writeln!(out, "{indent}{kw} {name_str};");
                }
            }
        }

        JsStmt::Assign { target, value } => {
            let tgt = print_expr(cx, target);
            let val = print_expr(cx, value);
            if tgt.starts_with('{') {
                let _ = writeln!(out, "{indent}({tgt}) = {val};");
            } else {
                let _ = writeln!(out, "{indent}{tgt} = {val};");
            }
        }

        JsStmt::CompoundAssign { target, op, value } => {
            let tgt = print_expr(cx, target);
            let val = print_expr(cx, value);
            let op_str = binop_str(*op);
            if tgt.starts_with('{') {
                let _ = writeln!(out, "{indent}({tgt}) {op_str}= {val};");
            } else {
                let _ = writeln!(out, "{indent}{tgt} {op_str}= {val};");
            }
        }

        JsStmt::Expr(expr) => {
            let s = if let JsExpr::SystemCall {
                system,
                method,
                args,
            } = expr
            {
                let args_str: Vec<_> = args.iter().map(|e| print_expr(cx, e)).collect();
                let sys_ident = ident(cx, system);
                let safe_method = if is_valid_js_ident(method) {
                    format!(".{method}")
                } else {
                    format!("[\"{}\"]", escape_js_string(method))
                };
                format!("{sys_ident}{safe_method}({})", args_str.join(", "))
            } else {
                print_expr(cx, expr)
            };
            if s.starts_with('{') {
                let _ = writeln!(out, "{indent}({s});");
            } else {
                let _ = writeln!(out, "{indent}{s};");
            }
        }

        JsStmt::If {
            cond,
            then_body,
            else_body,
        } => {
            if then_body.is_empty() && else_body.is_empty() {
                return;
            }
            let inner = format!("{indent}  ");
            if else_body.is_empty() {
                let _ = writeln!(out, "{indent}if ({}) {{", print_expr(cx, cond));
                print_stmts(cx, then_body, out, &inner);
                let _ = writeln!(out, "{indent}}}");
            } else {
                let _ = writeln!(out, "{indent}if ({}) {{", print_expr(cx, cond));
                print_stmts(cx, then_body, out, &inner);
                let _ = writeln!(out, "{indent}}} else {{");
                print_stmts(cx, else_body, out, &inner);
                let _ = writeln!(out, "{indent}}}");
            }
        }

        JsStmt::While { cond, body } => {
            let _ = writeln!(out, "{indent}while ({}) {{", print_expr(cx, cond));
            let inner = format!("{indent}  ");
            print_stmts(cx, body, out, &inner);
            let _ = writeln!(out, "{indent}}}");
        }

        JsStmt::For {
            init,
            cond,
            update,
            body,
        } => {
            let inner = format!("{indent}  ");
            // Try to emit as proper `for (init; cond; update)` syntax when
            // init is a single VarDecl and update is a single statement.
            if init.len() == 1 && update.len() == 1 {
                if let (Some(init_str), Some(update_str)) = (
                    print_for_init(cx, &init[0]),
                    print_for_update(cx, &update[0]),
                ) {
                    let _ = writeln!(
                        out,
                        "{indent}for ({init_str}; {}; {update_str}) {{",
                        print_expr(cx, cond),
                    );
                    print_stmts(cx, body, out, &inner);
                    let _ = writeln!(out, "{indent}}}");
                    return;
                }
            }
            // Fallback: emit as `init; while (cond) { body; update; }`.
            print_stmts(cx, init, out, indent);
            let _ = writeln!(out, "{indent}while ({}) {{", print_expr(cx, cond));
            print_stmts(cx, body, out, &inner);
            print_stmts(cx, update, out, &inner);
            let _ = writeln!(out, "{indent}}}");
        }

        JsStmt::Loop { body } => {
            let _ = writeln!(out, "{indent}while (true) {{");
            let inner = format!("{indent}  ");
            print_stmts(cx, body, out, &inner);
            let _ = writeln!(out, "{indent}}}");
        }

        JsStmt::ForOf {
            binding,
            declare,
            iterable,
            body,
            ..
        } => {
            let inner = format!("{indent}  ");
            let decl = if *declare { "const " } else { "" };
            let iterable_str = print_expr(cx, iterable);
            let _ = writeln!(
                out,
                "{indent}for ({decl}{} of {iterable_str}) {{",
                ident(cx, binding),
            );
            print_stmts(cx, body, out, &inner);
            let _ = writeln!(out, "{indent}}}");
        }

        JsStmt::Return(expr) => {
            if let Some(e) = expr {
                let _ = writeln!(out, "{indent}return {};", print_expr(cx, e));
            } else if cx.bare_return_undefined.get() {
                let _ = writeln!(out, "{indent}return undefined;");
            } else {
                let _ = writeln!(out, "{indent}return;");
            }
        }

        JsStmt::Break => {
            let _ = writeln!(out, "{indent}break;");
        }

        JsStmt::Continue => {
            let _ = writeln!(out, "{indent}continue;");
        }

        JsStmt::LabeledBreak { depth } => {
            let _ = writeln!(out, "{indent}break L{depth};");
        }

        JsStmt::Switch {
            value,
            cases,
            default_body,
        } => {
            let _ = writeln!(out, "{indent}switch ({}) {{", print_expr(cx, value));
            let case_indent = format!("{indent}  ");
            for (case_expr, case_stmts) in cases {
                let _ = writeln!(out, "{indent}  case {}:", print_expr(cx, case_expr));
                if case_stmts.is_empty() {
                    // Fall-through: no body, no break.
                } else {
                    print_stmts(cx, case_stmts, out, &case_indent);
                    if !ends_with_terminal(case_stmts) {
                        let _ = writeln!(out, "{indent}    break;");
                    }
                }
            }
            if !default_body.is_empty() {
                let _ = writeln!(out, "{indent}  default:");
                print_stmts(cx, default_body, out, &case_indent);
            }
            let _ = writeln!(out, "{indent}}}");
        }

        // --- JS-specific statements ---
        JsStmt::Throw(expr) => {
            let _ = writeln!(out, "{indent}throw {};", print_expr(cx, expr));
        }
    }
}

// ---------------------------------------------------------------------------
// For-loop header helpers
// ---------------------------------------------------------------------------

/// Print a single init statement for a `for` header (no trailing semicolon).
fn print_for_init(cx: &Printer<'_>, stmt: &JsStmt) -> Option<String> {
    match stmt {
        JsStmt::VarDecl {
            name,
            ty,
            init: Some(init),
            mutable,
        } => {
            let kw = if *mutable { "let" } else { "const" };
            let name_str = ident(cx, name);
            match ty {
                Some(ty) => Some(format!(
                    "{kw} {name_str}: {} = {}",
                    print_type(cx, ty),
                    print_expr(cx, init)
                )),
                None => Some(format!("{kw} {name_str} = {}", print_expr(cx, init))),
            }
        }
        JsStmt::Assign { target, value } => Some(format!(
            "{} = {}",
            print_expr(cx, target),
            print_expr(cx, value)
        )),
        _ => None,
    }
}

/// Print a single update statement for a `for` header (no trailing semicolon).
fn print_for_update(cx: &Printer<'_>, stmt: &JsStmt) -> Option<String> {
    match stmt {
        JsStmt::CompoundAssign { target, op, value } => Some(format!(
            "{} {}= {}",
            print_expr(cx, target),
            binop_str(*op),
            print_expr(cx, value),
        )),
        JsStmt::Assign { target, value } => Some(format!(
            "{} = {}",
            print_expr(cx, target),
            print_expr(cx, value)
        )),
        JsStmt::Expr(expr) => Some(print_expr(cx, expr)),
        _ => None,
    }
}

// ---------------------------------------------------------------------------
// Expression printing
// ---------------------------------------------------------------------------

fn print_expr(cx: &Printer<'_>, expr: &JsExpr) -> String {
    match expr {
        JsExpr::Literal(c) => emit_constant(c),

        JsExpr::Var(name) => ident(cx, name),

        JsExpr::This => "this".into(),

        JsExpr::Binary { op, lhs, rhs } => {
            format!(
                "{} {} {}",
                print_expr_operand(cx, lhs),
                binop_str(*op),
                print_expr_operand(cx, rhs),
            )
        }

        JsExpr::Unary { op, expr: inner } => {
            let op_str = match op {
                UnaryOp::Neg => "-",
                UnaryOp::BitNot => "~",
            };
            format!("{op_str}{}", print_expr_operand(cx, inner))
        }

        JsExpr::Cmp { kind, lhs, rhs } => {
            let has_null = is_null_literal(lhs) || is_null_literal(rhs);
            let op_str = if has_null {
                match kind {
                    CmpKind::Eq => "==",
                    CmpKind::Ne => "!=",
                    _ => cmp_str(*kind),
                }
            } else {
                cmp_str(*kind)
            };
            format!(
                "{} {op_str} {}",
                print_expr_operand(cx, lhs),
                print_expr_operand(cx, rhs),
            )
        }

        JsExpr::LooseEq { lhs, rhs } => {
            format!(
                "{} == {}",
                print_expr_operand(cx, lhs),
                print_expr_operand(cx, rhs),
            )
        }
        JsExpr::LooseNe { lhs, rhs } => {
            format!(
                "{} != {}",
                print_expr_operand(cx, lhs),
                print_expr_operand(cx, rhs),
            )
        }
        JsExpr::StrictEq { lhs, rhs } => {
            format!(
                "{} === {}",
                print_expr_operand(cx, lhs),
                print_expr_operand(cx, rhs),
            )
        }
        JsExpr::StrictNe { lhs, rhs } => {
            format!(
                "{} !== {}",
                print_expr_operand(cx, lhs),
                print_expr_operand(cx, rhs),
            )
        }

        JsExpr::Field { object, field } => {
            let obj_str = print_expr_operand(cx, object);
            if is_valid_js_ident(field) {
                format!("{obj_str}.{field}")
            } else {
                format!("{obj_str}[\"{}\"]", escape_js_string(field))
            }
        }

        JsExpr::Index { collection, index } => {
            format!(
                "{}[{}]",
                print_expr_operand(cx, collection),
                print_expr(cx, index)
            )
        }

        JsExpr::Call { callee, args } => {
            let args_str: Vec<_> = args.iter().map(|e| print_expr(cx, e)).collect();
            format!(
                "{}({})",
                print_expr_operand(cx, callee),
                args_str.join(", "),
            )
        }

        JsExpr::Ternary {
            cond,
            then_val,
            else_val,
        } => {
            format!(
                "{} ? {} : {}",
                print_expr_operand(cx, cond),
                print_expr_operand(cx, then_val),
                print_expr_operand(cx, else_val),
            )
        }

        JsExpr::LogicalOr { lhs, rhs } => {
            format!(
                "{} || {}",
                print_expr_operand(cx, lhs),
                print_expr_operand(cx, rhs),
            )
        }

        JsExpr::LogicalAnd { lhs, rhs } => {
            format!(
                "{} && {}",
                print_expr_operand(cx, lhs),
                print_expr_operand(cx, rhs),
            )
        }

        JsExpr::Cast {
            expr: inner,
            from,
            ty,
            kind,
        } => {
            match (kind, ty) {
                // NullableCoerce + Instance → asType(x, Foo)!
                // (runtime null-on-failure).  The `!` preserves AS3 semantics: accessing
                // null is a runtime crash in AS3, just as `!` causes a runtime TypeError
                // in TypeScript. Under strictNullChecks the result type is `T`
                // (non-nullable) so it is usable in all value contexts.
                (CastKind::NullableCoerce, Type::Instance(id, args)) => {
                    reject_erased_args(cx, "a checked cast", *id, args);
                    let ts_name = print_type_id(cx, *id);
                    format!("asType({}, {})!", print_expr(cx, inner), ts_name)
                }
                // Coerce + Instance → TS assertion (compiler-guaranteed).
                (CastKind::Coerce, Type::Instance(..)) => {
                    let ts_name = print_type(cx, ty);
                    format!("{} as {ts_name}", print_expr_operand(cx, inner))
                }
                // Coerce + Float → Number(x).
                (CastKind::Coerce, Type::Float(_)) => {
                    format!("Number({})", print_expr(cx, unwrap_coerce(inner, ty)))
                }
                // Coerce + Int(64) → BigInt(x): a 64-bit integer is a bigint.
                // Coerce + Int(32) → (x) | 0, or from a bigint
                // Number(BigInt.asIntN(32, x)); likewise UInt(32).
                (CastKind::Coerce, Type::Int(64) | Type::Int(32) | Type::UInt(32)) => {
                    print_int_coerce(cx, inner, from, ty)
                }
                // A bigint converted to another integer type has no
                // conversion defined for it.
                (CastKind::Coerce, Type::Int(_) | Type::UInt(_)) if is_bigint(from) => {
                    print_int_coerce(cx, inner, from, ty)
                }
                // Coerce + String → String(x).
                (CastKind::Coerce, Type::String) => {
                    format!("String({})", print_expr(cx, unwrap_coerce(inner, ty)))
                }
                // Coerce + Bool → Boolean(x).
                (CastKind::Coerce, Type::Bool) => {
                    format!("Boolean({})", print_expr(cx, unwrap_coerce(inner, ty)))
                }
                // Coerce + other → passthrough (no-op).
                (CastKind::Coerce, _) => print_expr(cx, inner),
                // NullableCoerce + other → TS type assertion.
                (CastKind::NullableCoerce, _) => {
                    format!(
                        "{} as {}",
                        print_expr_operand(cx, inner),
                        print_type(cx, ty)
                    )
                }
            }
        }

        JsExpr::TypeCheck {
            expr: inner,
            ty,
            use_instanceof,
        } => print_type_check(cx, inner, ty, *use_instanceof),

        JsExpr::ArrayInit(elems) => {
            let elems_str: Vec<_> = elems.iter().map(|e| print_expr(cx, e)).collect();
            format!("[{}]", elems_str.join(", "))
        }

        JsExpr::ObjectInit(pairs) => {
            if pairs.is_empty() {
                return "{}".to_string();
            }
            let field_strs: Vec<_> = pairs
                .iter()
                .map(|(name, val)| {
                    if is_valid_js_ident(name) {
                        format!("{name}: {}", print_expr(cx, val))
                    } else {
                        format!("\"{}\": {}", escape_js_string(name), print_expr(cx, val))
                    }
                })
                .collect();
            format!("{{ {} }}", field_strs.join(", "))
        }

        JsExpr::TupleInit(elems) => {
            let elems_str: Vec<_> = elems.iter().map(|e| print_expr(cx, e)).collect();
            format!("[{}]", elems_str.join(", "))
        }

        JsExpr::Not(inner) => {
            format!("!{}", print_expr_operand(cx, inner))
        }

        JsExpr::PostIncrement(inner) => {
            format!("{}++", print_expr_operand(cx, inner))
        }

        JsExpr::Spread(inner) => {
            format!("...{}", print_expr_operand(cx, inner))
        }

        JsExpr::GeneratorCreate { func: fname, args } => {
            let args_str: Vec<_> = args.iter().map(|e| print_expr(cx, e)).collect();
            format!("{}({})", ident(cx, fname), args_str.join(", "))
        }

        JsExpr::GeneratorResume(inner) => {
            format!("{}.next()", print_expr(cx, inner))
        }

        JsExpr::Yield(v) => {
            if let Some(inner) = v {
                format!("yield {}", print_expr(cx, inner))
            } else {
                "yield".into()
            }
        }

        // --- JS-specific constructs ---
        JsExpr::New { callee, args } => {
            let args_str: Vec<_> = args.iter().map(|e| print_expr(cx, e)).collect();
            // Parenthesize call-expression and cast callees to avoid parse
            // ambiguity:
            //   `new (f(a,b))()` not `new f(a,b)()`
            //   `new (x as T)()` not `new x as T()`
            let callee_str = match callee.as_ref() {
                JsExpr::Call { .. } | JsExpr::SystemCall { .. } | JsExpr::Cast { .. } => {
                    format!("({})", print_expr(cx, callee))
                }
                _ => print_expr(cx, callee),
            };
            format!("new {}({})", callee_str, args_str.join(", "))
        }

        JsExpr::TypeOf(inner) => {
            format!("typeof {}", print_expr_operand(cx, inner))
        }

        JsExpr::In { key, object } => {
            format!(
                "{} in {}",
                print_expr_operand(cx, key),
                print_expr_operand(cx, object),
            )
        }

        JsExpr::Delete { object, key } => {
            format!(
                "delete {}[{}]",
                print_expr_operand(cx, object),
                print_expr(cx, key)
            )
        }

        JsExpr::SuperCall { args } => {
            let args_str: Vec<_> = args.iter().map(|e| print_expr(cx, e)).collect();
            format!("super({})", args_str.join(", "))
        }

        JsExpr::SuperMethodCall { method, args } => {
            let args_str: Vec<_> = args.iter().map(|e| print_expr(cx, e)).collect();
            format!("super.{}({})", ident(cx, method), args_str.join(", "))
        }

        JsExpr::Assign { lhs, rhs } => {
            format!("({} = {})", print_expr(cx, lhs), print_expr(cx, rhs))
        }

        JsExpr::NonNull(inner) => format!("{}!", print_expr(cx, inner)),

        // GML array auto-init: `(this.field ??= [])`.
        // Parenthesized so it can appear as the collection of an index expr.
        JsExpr::NullCoalesceAssign { target, value } => {
            format!("({} ??= {})", print_expr(cx, target), print_expr(cx, value))
        }

        JsExpr::ArrowFunction {
            params,
            return_ty,
            body,
            has_rest_param,
            infer_param_types,
        } => {
            let params_str = print_params(cx, params, &[], *has_rest_param, *infer_param_types);
            let ret_ty = print_type(cx, return_ty);
            let mut out = format!("({params_str}): {ret_ty} => {{\n");
            print_stmts(cx, body, &mut out, "  ");
            out.push('}');
            out
        }

        // --- Fallback: unmapped system call ---
        JsExpr::SystemCall {
            system,
            method,
            args,
        } => {
            let args_str: Vec<_> = args.iter().map(|e| print_expr(cx, e)).collect();
            let sys_ident = ident(cx, system);
            let safe_method = if is_valid_js_ident(method) {
                format!(".{method}")
            } else {
                format!("[\"{}\"]", escape_js_string(method))
            };
            format!("{sys_ident}{safe_method}({})", args_str.join(", "))
        }
    }
}

/// Print an expression as an operand (may need parenthesization).
fn print_expr_operand(cx: &Printer<'_>, expr: &JsExpr) -> String {
    if needs_parens(expr) {
        format!("({})", print_expr(cx, expr))
    } else {
        print_expr(cx, expr)
    }
}

/// Whether an expression needs parentheses when used as an operand.
fn needs_parens(expr: &JsExpr) -> bool {
    match expr {
        // Cast expressions: function-call forms (asType, Number, etc.) don't need
        // parens; `x as T` assertion forms and inline binary operators do.
        JsExpr::Cast { from, ty, kind, .. } => match (kind, ty) {
            // NullableCoerce + Instance → function call form (asType(x, Foo)!) — no parens needed.
            (CastKind::NullableCoerce, Type::Instance(..)) => false,
            // Coerce + Instance → `x as Foo` assertion — needs parens as operand.
            (CastKind::Coerce, Type::Instance(..)) => true,
            // Coerce + Int(32)/UInt(32) → binary expression `(x) | 0` / `(x) >>> 0`.
            // These need parens when used as an operand (binary expr has lower precedence).
            (CastKind::Coerce, Type::Int(32) | Type::UInt(32)) if !is_bigint(from) => true,
            (
                CastKind::Coerce,
                Type::Int(32)
                | Type::UInt(32)
                | Type::Float(_)
                | Type::Int(64)
                | Type::String
                | Type::Bool,
            ) => false,
            (CastKind::Coerce, _) => false,        // passthrough
            (CastKind::NullableCoerce, _) => true, // `x as T`
        },
        // Negative numeric literals need parens to allow member access:
        //   (-4).length  not  -4.length  (TS1351: identifier after numeric literal)
        JsExpr::Literal(Constant::Int(n)) if *n < 0 => true,
        JsExpr::Literal(Constant::Int64(n)) if *n < 0 => true,
        JsExpr::Literal(Constant::Float(f)) if *f < 0.0 => true,
        // `x instanceof T` is a binary expression — needs parens in unary context,
        // e.g. `!(x instanceof T)` not `!x instanceof T` (wrong precedence).
        JsExpr::TypeCheck {
            use_instanceof: true,
            ..
        } => true,
        JsExpr::Binary { .. }
        | JsExpr::Cmp { .. }
        | JsExpr::LooseEq { .. }
        | JsExpr::LooseNe { .. }
        | JsExpr::StrictEq { .. }
        | JsExpr::StrictNe { .. }
        | JsExpr::Ternary { .. }
        | JsExpr::LogicalOr { .. }
        | JsExpr::LogicalAnd { .. }
        | JsExpr::Unary { .. }
        | JsExpr::Not(_)
        | JsExpr::In { .. }
        | JsExpr::Assign { .. }
        | JsExpr::ArrowFunction { .. } => true,
        _ => false,
    }
}

// ---------------------------------------------------------------------------
// Type check printing
// ---------------------------------------------------------------------------

fn print_type_check(cx: &Printer<'_>, expr: &JsExpr, ty: &Type, use_instanceof: bool) -> String {
    let operand = print_expr_operand(cx, expr);
    match ty {
        Type::Void => format!("typeof {operand} === \"undefined\""),
        Type::Bool => format!("typeof {operand} === \"boolean\""),
        Type::Int(64) => format!("typeof {operand} === \"bigint\""),
        Type::Int(_) | Type::UInt(_) | Type::Float(_) => {
            format!("typeof {operand} === \"number\"")
        }
        Type::String => format!("typeof {operand} === \"string\""),
        Type::Function(_) => format!("typeof {operand} === \"function\""),
        // Array type check: Array.isArray(x).
        // TypeScript/JavaScript has no `typeof` value for arrays (they report
        // "object"); the only correct check is Array.isArray.
        Type::Array(_) => format!("Array.isArray({operand})"),
        Type::Instance(id, args) => {
            reject_erased_args(cx, "a type check", *id, args);
            let ts_name = print_type_id(cx, *id);
            if use_instanceof {
                format!("{operand} instanceof {ts_name}")
            } else {
                format!("isType({}, {})", print_expr(cx, expr), ts_name)
            }
        }
        Type::Union(types) => {
            let checks: Vec<_> = types
                .iter()
                .map(|t| print_type_check(cx, expr, t, use_instanceof))
                .collect();
            format!("({})", checks.join(" || "))
        }
        _ => format!("typeof {operand} === \"object\""),
    }
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

fn is_null_literal(expr: &JsExpr) -> bool {
    matches!(expr, JsExpr::Literal(Constant::Null))
}

fn binop_str(op: BinOp) -> &'static str {
    match op {
        BinOp::Add => "+",
        BinOp::Sub => "-",
        BinOp::Mul => "*",
        BinOp::Div => "/",
        BinOp::Rem => "%",
        BinOp::BitAnd => "&",
        BinOp::BitOr => "|",
        BinOp::BitXor => "^",
        BinOp::Shl => "<<",
        BinOp::Shr => ">>",
        BinOp::Ushr => ">>>",
        BinOp::Instanceof => "instanceof",
    }
}

fn cmp_str(kind: CmpKind) -> &'static str {
    match kind {
        CmpKind::Eq => "===",
        CmpKind::Ne => "!==",
        CmpKind::Lt => "<",
        CmpKind::Le => "<=",
        CmpKind::Gt => ">",
        CmpKind::Ge => ">=",
    }
}

pub fn is_valid_js_ident(name: &str) -> bool {
    let mut chars = name.chars();
    match chars.next() {
        None => false,
        Some(first) => {
            (unicode_ident::is_xid_start(first) || first == '_' || first == '$')
                && chars.all(|c| unicode_ident::is_xid_continue(c) || c == '$')
        }
    }
}

pub(crate) fn emit_constant(c: &Constant) -> String {
    match c {
        Constant::Null => "null".into(),
        Constant::Bool(b) => b.to_string(),
        Constant::Int(n) => n.to_string(),
        // A 64-bit integer is a bigint.
        Constant::Int64(n) => format!("{n}n"),
        Constant::UInt(n) => n.to_string(),
        Constant::Float(f) => format_float(*f),
        Constant::String(s) => {
            if s.contains('\n') {
                format!("`{}`", escape_js_template(s))
            } else {
                format!("\"{}\"", escape_js_string(s))
            }
        }
    }
}

fn format_float(f: f64) -> String {
    if f.is_nan() {
        "NaN".to_string()
    } else if f.is_infinite() {
        if f > 0.0 { "Infinity" } else { "-Infinity" }.to_string()
    } else if f.fract() == 0.0 {
        format!("{f:.1}")
    } else {
        format!("{f}")
    }
}

pub fn escape_js_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            _ => out.push(ch),
        }
    }
    out
}

/// Escape a string for use inside a JS template literal (backtick-quoted).
/// Newlines are preserved literally; backticks and `${` are escaped.
fn escape_js_template(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '`' => out.push_str("\\`"),
            '$' if chars.peek() == Some(&'{') => {
                chars.next();
                out.push_str("\\${");
            }
            // A carriage return written as itself is read as a line feed.
            '\r' => out.push_str("\\r"),
            _ => out.push(ch),
        }
    }
    out
}

fn visibility_prefix(vis: Visibility) -> &'static str {
    match vis {
        Visibility::Public => "export ",
        Visibility::Private | Visibility::Protected => "",
    }
}

#[cfg(test)]
mod tests {
    /// A float constant that is not finite is the JavaScript global, not Rust's
    /// `inf`.
    #[test]
    fn non_finite_float_constants_are_javascript_globals() {
        assert_eq!(emit_constant(&Constant::Float(f64::INFINITY)), "Infinity");
        assert_eq!(
            emit_constant(&Constant::Float(f64::NEG_INFINITY)),
            "-Infinity"
        );
        assert_eq!(emit_constant(&Constant::Float(f64::NAN)), "NaN");
        assert_eq!(emit_constant(&Constant::Float(-0.0)), "-0.0");
        assert_eq!(emit_constant(&Constant::Float(1.5)), "1.5");
        assert_eq!(emit_constant(&Constant::Float(2.0)), "2.0");
    }

    use reincarnate_core::ir::builder::ModuleBuilder;

    use super::*;

    #[test]
    fn type_check_instance_is_type() {
        let mut mb = ModuleBuilder::new("test");
        let monster_id = mb.intern_type("Monster");
        let module = mb.build();
        let cx = &Printer::new(&module.types);
        let expr = JsExpr::Var("v0".into());
        let result = print_type_check(cx, &expr, &Type::Instance(monster_id, vec![]), false);
        assert_eq!(
            result, "isType(v0, Monster)",
            "Flash TypeCheck should use isType()"
        );
    }

    #[test]
    fn type_check_instance_instanceof() {
        let mut mb = ModuleBuilder::new("test");
        let enemy_id = mb.intern_type("OEnemy");
        let module = mb.build();
        let cx = &Printer::new(&module.types);
        let expr = JsExpr::Var("v0".into());
        let result = print_type_check(cx, &expr, &Type::Instance(enemy_id, vec![]), true);
        assert_eq!(
            result, "v0 instanceof OEnemy",
            "use_instanceof TypeCheck should use instanceof"
        );
    }

    #[test]
    fn type_check_instanceof_needs_parens_when_negated() {
        let mut mb = ModuleBuilder::new("test");
        let enemy_id = mb.intern_type("OEnemy");
        let module = mb.build();
        let cx = &Printer::new(&module.types);
        // `!x instanceof T` is wrong — TypeScript parses as `(!x) instanceof T`.
        // `needs_parens` must return true for TypeCheck { use_instanceof: true }.
        let tc = JsExpr::TypeCheck {
            expr: Box::new(JsExpr::Var("v0".into())),
            ty: Type::Instance(enemy_id, vec![]),
            use_instanceof: true,
        };
        assert!(
            needs_parens(&tc),
            "instanceof TypeCheck needs parens as operand"
        );
        let not_tc = JsExpr::Not(Box::new(tc));
        let result = print_expr(cx, &not_tc);
        assert_eq!(
            result, "!(v0 instanceof OEnemy)",
            "Not(TypeCheck) must add parens"
        );
    }

    #[test]
    fn coerce_to_generic_instance_asserts_the_full_type() {
        let mut mb = ModuleBuilder::new("test");
        let boxed = mb.intern_type("Box");
        let module = mb.build();
        let cx = &Printer::new(&module.types);
        let cast = JsExpr::Cast {
            expr: Box::new(JsExpr::Var("v0".into())),
            from: Type::Value,
            ty: Type::Instance(boxed, vec![Type::Bool]),
            kind: CastKind::Coerce,
        };
        assert_eq!(print_expr(cx, &cast), "v0 as Box<boolean>");
        assert!(cx.finish().is_ok());
    }

    /// The arguments of a generic class are erased at run time, so a test or a
    /// checked cast cannot verify them. Printing only the class would drop them
    /// silently; it is an error instead.
    #[test]
    fn runtime_checks_against_generic_instances_are_errors() {
        let mut mb = ModuleBuilder::new("test");
        let boxed = mb.intern_type("Box");
        let module = mb.build();
        let generic = Type::Instance(boxed, vec![Type::Bool]);
        for use_instanceof in [false, true] {
            let cx = &Printer::new(&module.types);
            print_type_check(cx, &JsExpr::Var("v0".into()), &generic, use_instanceof);
            let err = cx.finish().unwrap_err().to_string();
            assert!(err.contains("erased"), "unexpected error: {err}");
        }
        let cx = &Printer::new(&module.types);
        let cast = JsExpr::Cast {
            expr: Box::new(JsExpr::Var("v0".into())),
            from: Type::Value,
            ty: generic,
            kind: CastKind::NullableCoerce,
        };
        print_expr(cx, &cast);
        let err = cx.finish().unwrap_err().to_string();
        assert!(err.contains("erased"), "unexpected error: {err}");
    }

    #[test]
    fn a_template_literal_keeps_carriage_returns() {
        assert_eq!(escape_js_template("a\r\nb\rc\n"), "a\\r\nb\\rc\n");
    }
}
