//! SugarCube AST → reincarnate-core IR translation.
//!
//! Translates parsed SugarCube passage ASTs into IR `Function`s. Each passage
//! becomes a free function (`passage_<name>()`), and widget definitions become
//! separate callable functions.
//!
//! The translation uses SystemCalls for all runtime interactions:
//! - `SugarCube.State` — story variable get/set (`$var`)
//! - `SugarCube.Output` — text/print/html/link/break rendering
//! - `SugarCube.Navigation` — goto/back/return
//! - `SugarCube.Audio` — audio macros
//! - `SugarCube.DOM` — DOM manipulation macros
//! - `SugarCube.Widget` — unknown macro invocation (widget call)
//! - `SugarCube.Engine` — engine operations (eval, clone, etc.)

use std::collections::{HashMap, HashSet};

use oxc_allocator::Allocator;
use oxc_ast::ast as js;
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{
    BlockId, CmpKind, Constant, FuncId, Function, FunctionBuilder, FunctionSig, Type,
    TypeVarAllocator, ValueId, Visibility,
};

use super::ast::*;
use super::preprocess::{self, Preprocessed};
use super::types;

/// Globals the runtime's `Engine.resolve` declares typed overloads for
/// (`runtime/twine/ts/sugarcube/engine.ts`).
const RUNTIME_GLOBALS: &[&str] = &[
    "Math",
    "Number",
    "String",
    "Array",
    "Object",
    "JSON",
    "Date",
    "RegExp",
    "isNaN",
    "isFinite",
    "parseInt",
    "parseFloat",
    "visited",
];

/// Translation context for a single passage/widget function.
pub struct TranslateCtx {
    /// The IR function builder.
    pub fb: FunctionBuilder,
    /// Names of `<<widget>>`s defined anywhere in the story.
    known_widgets: HashSet<String>,
    /// Map from parameter name → ValueId (for arrow function parameters).
    local_params: HashMap<String, ValueId>,
    /// Whether we're inside a `<<nobr>>` / `<<silently>>` block.
    suppress_output: bool,
    /// Whether line breaks are suppressed (inside `<<nobr>>`).
    suppress_line_breaks: bool,
    /// Extracted widget definitions (name, body nodes, source) accumulated during translation.
    pub widgets: Vec<(String, Vec<Node>, String)>,
    /// The passage/widget function name (for diagnostic messages).
    func_name: String,
    /// The full passage source text (for slicing Expr byte ranges).
    source: String,
    /// Constructs this translator does not implement, one message each. Any entry
    /// makes translation of the enclosing function fail.
    errors: Vec<String>,
    /// The first builder error (a builtin missing from the registry). `check` returns it
    /// as is, ahead of `errors`.
    core_error: Option<CoreError>,
}

/// What an assignment assigns to, with the values its evaluation gave.
enum Place {
    /// `$name`
    StoryVar(String),
    /// `setup.name`
    Setup(String),
    Field(ValueId, String),
    Index(ValueId, ValueId),
}

/// What evaluating an expression does besides giving its value.
#[derive(Default)]
struct Effects {
    /// It may have side effects: it calls, constructs, assigns or deletes.
    any: bool,
    /// It may print as statements: it assigns, or evaluates a part conditionally.
    statements: bool,
}

impl Effects {
    fn of_arguments(arguments: &[js::Argument<'_>]) -> Self {
        let mut effects = Self::default();
        for argument in arguments {
            match argument {
                js::Argument::SpreadElement(spread) => {
                    // Iterating calls the iterator.
                    effects.any = true;
                    effects.add(&spread.argument);
                }
                _ => effects.add(argument.to_expression()),
            }
        }
        effects
    }

    fn add(&mut self, expr: &js::Expression<'_>) {
        match expr {
            js::Expression::BooleanLiteral(_)
            | js::Expression::NullLiteral(_)
            | js::Expression::NumericLiteral(_)
            | js::Expression::StringLiteral(_)
            | js::Expression::RegExpLiteral(_)
            | js::Expression::Identifier(_) => {}
            js::Expression::ParenthesizedExpression(e) => self.add(&e.expression),
            js::Expression::StaticMemberExpression(e) => self.add(&e.object),
            js::Expression::ComputedMemberExpression(e) => {
                self.add(&e.object);
                self.add(&e.expression);
            }
            js::Expression::UnaryExpression(e) => {
                self.any |= e.operator == js::UnaryOperator::Delete;
                self.add(&e.argument);
            }
            js::Expression::BinaryExpression(e) => {
                self.add(&e.left);
                self.add(&e.right);
            }
            js::Expression::LogicalExpression(e) => {
                self.statements = true;
                self.add(&e.left);
                self.add(&e.right);
            }
            js::Expression::ConditionalExpression(e) => {
                self.statements = true;
                self.add(&e.test);
                self.add(&e.consequent);
                self.add(&e.alternate);
            }
            js::Expression::TemplateLiteral(e) => {
                e.expressions.iter().for_each(|e| self.add(e));
            }
            js::Expression::CallExpression(e) => {
                self.any = true;
                self.add(&e.callee);
                self.add_arguments(&e.arguments);
            }
            js::Expression::NewExpression(e) => {
                self.any = true;
                self.add(&e.callee);
                self.add_arguments(&e.arguments);
            }
            js::Expression::ArrayExpression(e) => {
                for element in &e.elements {
                    match element {
                        js::ArrayExpressionElement::SpreadElement(spread) => {
                            self.any = true;
                            self.add(&spread.argument);
                        }
                        js::ArrayExpressionElement::Elision(_) => {}
                        _ => self.add(element.to_expression()),
                    }
                }
            }
            _ => {
                self.any = true;
                self.statements = true;
            }
        }
    }

    fn add_arguments(&mut self, arguments: &[js::Argument<'_>]) {
        let of = Self::of_arguments(arguments);
        self.any |= of.any;
        self.statements |= of.statements;
    }
}

impl TranslateCtx {
    pub fn new(
        name: &str,
        source: &str,
        registry: &HashMap<String, FuncId>,
        type_vars: &TypeVarAllocator,
    ) -> Self {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            defaults: vec![],
            has_rest_param: false,
        };
        let mut fb = FunctionBuilder::new(name, sig, Visibility::Public, type_vars);
        fb.set_registry(registry.clone());
        Self {
            fb,
            known_widgets: HashSet::new(),
            local_params: HashMap::new(),
            suppress_output: false,
            suppress_line_breaks: false,
            widgets: Vec::new(),
            func_name: name.to_string(),
            source: source.to_string(),
            errors: Vec::new(),
            core_error: None,
        }
    }

    /// Record a construct that has no faithful lowering. The returned value is a
    /// placeholder for the caller's data flow; it is never emitted, because a
    /// recorded error makes the enclosing translation fail.
    fn unhandled(&mut self, what: impl std::fmt::Display) -> ValueId {
        self.errors.push(what.to_string());
        self.fb.const_null()
    }

    /// Fail with every recorded error, or succeed.
    fn check(&mut self) -> Result<(), CoreError> {
        if let Some(e) = self.core_error.take() {
            return Err(e);
        }
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(crate::translation_error(&self.func_name, &self.errors))
        }
    }

    /// Record an IR-builder refusal (e.g. a branch whose argument count does not
    /// match its target block) as the translation's error.
    fn record_core_error(&mut self, e: CoreError) {
        self.core_error.get_or_insert(e);
    }

    /// Call a registered builtin by name. A name missing from the registry is recorded as
    /// the translation's error; the returned value is a placeholder that is never emitted
    /// because `check` fails.
    fn call_builtin(&mut self, name: &str, args: &[ValueId], ret_ty: Type) -> ValueId {
        match self.fb.try_call_named(name, args, ret_ty) {
            Ok(v) => v,
            Err(e) => {
                self.core_error.get_or_insert(e);
                self.fb.const_null()
            }
        }
    }

    // ── Output helpers ─────────────────────────────────────────────────

    fn emit_text(&mut self, text: &str) {
        if self.suppress_output {
            return;
        }
        let s = self.fb.const_string(text);
        self.fb
            .system_call("SugarCube.Output", "text", &[s], Type::Void);
    }

    fn emit_print(&mut self, value: ValueId) {
        if self.suppress_output {
            return;
        }
        self.fb
            .system_call("SugarCube.Output", "print", &[value], Type::Void);
    }

    fn emit_structured_open(
        &mut self,
        tag: &str,
        attrs: &[(String, String)],
        dynamic_attrs: &[(String, String)],
    ) {
        if self.suppress_output {
            return;
        }
        let tag_val = self.fb.const_string(tag);
        let mut args = vec![tag_val];
        for (k, v) in attrs {
            args.push(self.fb.const_string(k));
            args.push(self.fb.const_string(v));
        }
        self.fb
            .system_call("SugarCube.Output", "open_element", &args, Type::Void);

        // Apply dynamic @attr="expr" attributes
        self.emit_dynamic_attrs(dynamic_attrs);
    }

    fn emit_structured_close(&mut self) {
        if self.suppress_output {
            return;
        }
        self.fb
            .system_call("SugarCube.Output", "close_element", &[], Type::Void);
    }

    fn emit_structured_void(
        &mut self,
        tag: &str,
        attrs: &[(String, String)],
        dynamic_attrs: &[(String, String)],
    ) {
        if self.suppress_output {
            return;
        }
        let tag_val = self.fb.const_string(tag);
        let mut args = vec![tag_val];
        for (k, v) in attrs {
            args.push(self.fb.const_string(k));
            args.push(self.fb.const_string(v));
        }
        self.fb
            .system_call("SugarCube.Output", "void_element", &args, Type::Void);

        // Apply dynamic @attr="expr" attributes
        self.emit_dynamic_attrs(dynamic_attrs);
    }

    fn emit_dynamic_attrs(&mut self, dynamic_attrs: &[(String, String)]) {
        if dynamic_attrs.is_empty() {
            return;
        }
        for (attr_name, expr_str) in dynamic_attrs {
            let val = self.lower_raw_expr_str(expr_str);
            let name_val = self.fb.const_string(attr_name);
            self.fb.system_call(
                "SugarCube.Output",
                "set_attribute",
                &[name_val, val],
                Type::Void,
            );
        }
    }

    fn emit_line_break(&mut self) {
        if self.suppress_output || self.suppress_line_breaks {
            return;
        }
        self.fb
            .system_call("SugarCube.Output", "break", &[], Type::Void);
    }

    // ── setup object helpers ────────────────────────────────────────────

    /// Read `setup.field` as `SugarCube.Setup.get("field")`.
    fn setup_get(&mut self, field: &str) -> ValueId {
        let n = self.fb.const_string(field);
        let ty = self.fb.fresh_var();
        self.fb.system_call("SugarCube.Setup", "get", &[n], ty)
    }

    /// Write `setup.field = value` as `SugarCube.Setup.set("field", value)`.
    fn setup_set(&mut self, field: &str, value: ValueId) {
        let n = self.fb.const_string(field);
        self.fb
            .system_call("SugarCube.Setup", "set", &[n, value], Type::Void);
    }

    /// A bare identifier is a global lookup in the runtime (`globalThis[name]`, then the
    /// passage registry). The runtime's typed `resolve` overloads are its contract for
    /// which globals translated code may name; any other name (`window`, `globalThis`,
    /// `Function`, `Macro`, ...) could reach arbitrary runtime state the translation does
    /// not model, so it is refused rather than looked up by name.
    fn resolve_global(&mut self, name: &str) -> ValueId {
        if !RUNTIME_GLOBALS.contains(&name) {
            return self.unhandled(format!(
                "global identifier `{name}` (only the globals the runtime's `resolve` declares are supported)"
            ));
        }
        let n = self.fb.const_string(name);
        let ty = self.fb.fresh_var();
        self.fb.system_call("SugarCube.Engine", "resolve", &[n], ty)
    }

    // ── Result types ────────────────────────────────────────────────────

    /// A type the inputs determine, or a type variable where they do not.
    fn type_or_var(&mut self, ty: Option<Type>) -> Type {
        ty.unwrap_or_else(|| self.fb.fresh_var())
    }

    fn operand(&self, value: ValueId) -> types::Operand {
        types::Operand {
            ty: self.fb.value_type(value),
            is_null: matches!(self.fb.try_get_const(value), Some(Constant::Null)),
        }
    }

    /// ECMA-262 `ToNumeric`: a Number, or the value itself if it is a BigInt.
    fn to_numeric(&mut self, value: ValueId) -> ValueId {
        match types::to_numeric(&self.operand(value)) {
            types::Numeric::Number => value,
            types::Numeric::Converted => self.fb.coerce(value, Type::Float(64)),
            types::Numeric::Unknown => {
                let ty = self.fb.fresh_var();
                self.fb
                    .system_call("SugarCube.Engine", "to_numeric", &[value], ty)
            }
        }
    }

    /// The operand of an operator that applies `ToNumeric`, converted here if its type
    /// says that it is some other primitive than a Number.
    fn known_number(&mut self, value: ValueId) -> ValueId {
        match types::to_numeric(&self.operand(value)) {
            types::Numeric::Converted => self.fb.coerce(value, Type::Float(64)),
            types::Numeric::Number | types::Numeric::Unknown => value,
        }
    }

    /// A JavaScript arithmetic operator other than `+`, as the engine method `name`.
    fn arithmetic(&mut self, name: &str, lhs: ValueId, rhs: ValueId) -> ValueId {
        let ty = types::arithmetic(&self.operand(lhs), &self.operand(rhs));
        let ty = self.type_or_var(ty);
        let lhs = self.known_number(lhs);
        let rhs = self.known_number(rhs);
        self.fb
            .system_call("SugarCube.Engine", name, &[lhs, rhs], ty)
    }

    /// The JavaScript `+` operator.
    fn addition(&mut self, lhs: ValueId, rhs: ValueId) -> ValueId {
        let ty = types::addition(&self.operand(lhs), &self.operand(rhs));
        // Of the primitives, only a String makes `+` a concatenation.
        let (lhs, rhs) = if ty == Some(Type::Float(64)) {
            (self.known_number(lhs), self.known_number(rhs))
        } else {
            (lhs, rhs)
        };
        let ty = self.type_or_var(ty);
        self.fb
            .system_call("SugarCube.Engine", "add", &[lhs, rhs], ty)
    }

    /// A JavaScript bitwise operator whose result is an Int32.
    ///
    /// The builder gives the result the type of its left operand; the JavaScript
    /// result is an integer whatever that was, so both operands are converted with
    /// `ToInt32` first.
    fn bitwise(
        &mut self,
        op: fn(&mut FunctionBuilder, ValueId, ValueId) -> ValueId,
        lhs: ValueId,
        rhs: ValueId,
    ) -> ValueId {
        let lhs = self.int32_operand(lhs);
        let rhs = self.int32_operand(rhs);
        op(&mut self.fb, lhs, rhs)
    }

    fn int32_operand(&mut self, value: ValueId) -> ValueId {
        if self.fb.value_type(value) == Type::Int(32) {
            value
        } else {
            self.fb.coerce(value, Type::Int(32))
        }
    }

    fn read_property(&mut self, obj: ValueId, name: &str) -> ValueId {
        let ty = types::property(&self.fb.value_type(obj), name);
        let ty = self.type_or_var(ty);
        self.fb.get_field(obj, name, ty)
    }

    /// Lower a call as JavaScript evaluates it: the object of the callee, then the
    /// arguments, then the call with the object as `this`.
    fn lower_oxc_call(&mut self, call: &js::CallExpression<'_>, pp: &Preprocessed) -> ValueId {
        let mut callee = &call.callee;
        while let js::Expression::ParenthesizedExpression(paren) = callee {
            callee = &paren.expression;
        }
        // The name of a global, if that is what the expression reads.
        let global = |ctx: &Self, expr: &js::Expression<'_>| match expr {
            js::Expression::Identifier(ident)
                if RUNTIME_GLOBALS.contains(&ident.name.as_str())
                    && !ctx.local_params.contains_key(ident.name.as_str()) =>
            {
                Some(ident.name.to_string())
            }
            _ => None,
        };
        match callee {
            js::Expression::StaticMemberExpression(mem)
                if !mem.optional && !is_setup_ident(&mem.object) =>
            {
                let name = mem.property.name.as_str();
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let ty = match global(self, &mem.object) {
                    Some(global) => types::global_method_call(&global, name),
                    None => types::method_call(&self.fb.value_type(obj), name),
                };
                let ty = self.type_or_var(ty);
                // The emitted call reads the method where it is printed, which is after
                // any argument that takes statements of its own.
                let arguments = Effects::of_arguments(&call.arguments);
                if arguments.any && arguments.statements {
                    return self.unhandled(format!(
                        "call of the method `{name}` with arguments that have side effects and \
                         do not print as expressions: the method is read before the arguments, \
                         and the IR has no call of a function value with a `this`"
                    ));
                }
                let args = self.lower_oxc_arguments(&call.arguments, pp);
                self.fb.call_method(obj, name, &args, ty)
            }
            js::Expression::ComputedMemberExpression(mem) if !mem.optional => {
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let idx = self.lower_oxc_expr(&mem.expression, pp);
                if Effects::of_arguments(&call.arguments).any {
                    return self.unhandled(
                        "call of a computed method with arguments that have side effects: the \
                         method is read before the arguments, and the IR has no call of a \
                         function value with a `this`",
                    );
                }
                let args = self.lower_oxc_arguments(&call.arguments, pp);
                let ty = self.fb.fresh_var();
                let method = self.fb.get_index(obj, idx, ty);
                let ty = self.fb.fresh_var();
                self.fb.call_indirect(method, &args, ty)
            }
            _ => {
                let ty = global(self, callee).and_then(|name| types::global_call(&name));
                let ty = self.type_or_var(ty);
                let function = self.lower_oxc_expr(callee, pp);
                let args = self.lower_oxc_arguments(&call.arguments, pp);
                self.fb.call_indirect(function, &args, ty)
            }
        }
    }

    fn lower_oxc_arguments(
        &mut self,
        arguments: &[js::Argument<'_>],
        pp: &Preprocessed,
    ) -> Vec<ValueId> {
        arguments
            .iter()
            .map(|a| self.lower_oxc_argument(a, pp))
            .collect()
    }

    // ── Temp variables ─────────────────────────────────────────────────

    /// SugarCube temp variables (`_x`) live in `State.tempVars`, shared by the passage,
    /// every widget and include it runs, closures and any JavaScript. Function-local
    /// storage cannot model that sharing, so every temp variable access is refused.
    fn refuse_temp(&mut self, name: &str) -> ValueId {
        self.unhandled(format!(
            "temp variable `_{name}` (it is shared through `State.tempVars` with widgets, \
             includes, closures and JavaScript; function-local storage does not model that)"
        ))
    }

    // ── Expression lowering (oxc-based) ───────────────────────────────

    /// Lower an `Expr` (byte range) by extracting the source text and parsing with oxc.
    pub fn lower_expr(&mut self, expr: &Expr) -> ValueId {
        let src = self.source.clone();
        let text = &src[expr.start..expr.end];
        self.lower_raw_expr_str(text)
    }

    /// Lower a `CaseArg` per SugarCube's `parseArgs()` tokenizer semantics.
    ///
    /// Case values are NOT TwineScript expressions — they are matched with `===`.
    /// Variables and backtick expressions are evaluated; barewords are literal values.
    fn lower_case_arg(&mut self, arg: &CaseArg) -> ValueId {
        match arg {
            CaseArg::Variable(expr) => self.lower_expr(expr),
            CaseArg::BacktickExpr(expr) => self.lower_expr(expr),
            CaseArg::StringLit(expr) => self.lower_expr(expr),
            CaseArg::Null => self.fb.const_null(),
            CaseArg::Undefined => {
                self.unhandled("`undefined` case value (the IR has no undefined constant)")
            }
            CaseArg::True => self.fb.const_bool(true),
            CaseArg::False => self.fb.const_bool(false),
            CaseArg::Nan => self.fb.const_float(f64::NAN),
            CaseArg::Number(n) => self.fb.const_float(*n),
            CaseArg::Bareword(s) => self.fb.const_string(s.as_str()),
            CaseArg::SquareBracket(s) => self.unhandled(format!(
                "`[[{s}]]` case value (the runtime has no link parser)"
            )),
        }
    }

    /// Lower a raw expression string through the preprocess → oxc → IR pipeline.
    fn lower_raw_expr_str(&mut self, text: &str) -> ValueId {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return self.unhandled("empty expression");
        }

        // Preprocess SugarCube keywords → JS
        let pp = preprocess::preprocess(trimmed);

        // Parse with oxc
        let allocator = Allocator::default();
        let source_type = SourceType::mjs();
        let result = OxcParser::new(&allocator, &pp.js, source_type).parse_expression();

        match result {
            Ok(oxc_expr) => self.lower_oxc_expr(&oxc_expr, &pp),
            Err(errs) => self.unhandled(format!(
                "expression that does not parse as JavaScript: `{trimmed}` ({} error(s))",
                errs.len()
            )),
        }
    }

    /// Lower a raw string as statements (try expression first, fall back to program).
    /// Used by `<<run>>` which can contain JS statements like `for(...)`, `throw`, etc.
    fn lower_raw_statement_str(&mut self, text: &str) {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return;
        }

        // Preprocess SugarCube keywords → JS
        let pp = preprocess::preprocess(trimmed);

        // Try as expression first (most common case)
        let allocator = Allocator::default();
        let source_type = SourceType::mjs();
        let result = OxcParser::new(&allocator, &pp.js, source_type).parse_expression();
        if let Ok(oxc_expr) = result {
            self.lower_oxc_expr(&oxc_expr, &pp);
            return;
        }

        // Fall back to program parsing for statements
        let allocator2 = Allocator::default();
        let prog_result = OxcParser::new(&allocator2, &pp.js, source_type).parse();
        if prog_result.errors.is_empty() {
            for stmt in &prog_result.program.body {
                self.lower_oxc_statement(stmt, &pp);
            }
        } else {
            self.unhandled(format!(
                "statement that does not parse as JavaScript: `{trimmed}` ({} error(s))",
                prog_result.errors.len()
            ));
        }
    }

    /// Walk an oxc AST expression and produce IR.
    fn lower_oxc_expr(&mut self, expr: &js::Expression<'_>, pp: &Preprocessed) -> ValueId {
        // Rewrite `setup.X` → `SugarCube.Setup.get("X")` at the call site rather
        // than going through `Engine.resolve("setup")` first.
        if let js::Expression::StaticMemberExpression(mem) = expr {
            if is_setup_ident(&mem.object) {
                return self.setup_get(mem.property.name.as_str());
            }
        }
        match expr {
            js::Expression::BooleanLiteral(lit) => self.fb.const_bool(lit.value),
            js::Expression::NullLiteral(_) => self.fb.const_null(),
            js::Expression::NumericLiteral(lit) => self.fb.const_float(lit.value),
            js::Expression::BigIntLiteral(lit) => {
                self.unhandled(format!("BigInt literal `{}`", lit.value))
            }
            js::Expression::StringLiteral(lit) => self.fb.const_string(lit.value.as_str()),
            js::Expression::RegExpLiteral(lit) => {
                // new RegExp(pattern, flags)
                let pattern = self.fb.const_string(lit.regex.pattern.text.as_str());
                let flags_str = lit.regex.flags.to_string();
                let flags = self.fb.const_string(&flags_str);
                let regexp_name = self.fb.const_string("RegExp");
                let resolve_ty = self.fb.fresh_var();
                let regexp =
                    self.fb
                        .system_call("SugarCube.Engine", "resolve", &[regexp_name], resolve_ty);
                let mut new_args = vec![regexp, pattern];
                if !flags_str.is_empty() {
                    new_args.push(flags);
                }
                let ty = self.fb.fresh_var();
                self.fb
                    .system_call("SugarCube.Engine", "new", &new_args, ty)
            }
            js::Expression::TemplateLiteral(tl) => self.lower_template_literal(tl, pp),
            js::Expression::Identifier(ident) => {
                let name = ident.name.as_str();
                // Check SugarCube variable sigils
                if let Some(var_name) = name.strip_prefix('$') {
                    let n = self.fb.const_string(var_name);
                    let ty = self.fb.fresh_var();
                    return self.fb.system_call("SugarCube.State", "get", &[n], ty);
                }
                if let Some(stripped) = name.strip_prefix('_') {
                    // Temp variable (only if followed by alphanumeric, which the
                    // identifier always is since _ alone isn't a SugarCube var)
                    if !stripped.is_empty() {
                        return self.refuse_temp(stripped);
                    }
                }
                // Check if identifier is a known local parameter
                if let Some(&param_val) = self.local_params.get(name) {
                    return param_val;
                }
                if name == "undefined" {
                    return self.unhandled(
                        "`undefined` (the IR has no undefined constant; null is a different value)",
                    );
                }
                self.resolve_global(name)
            }
            js::Expression::StaticMemberExpression(mem) => {
                if mem.optional {
                    return self.unhandled(
                        "optional chaining link that is not the tail of its chain \
                         (short-circuit of the rest of the chain is not lowered)",
                    );
                }
                let obj = self.lower_oxc_expr(&mem.object, pp);
                self.read_property(obj, mem.property.name.as_str())
            }
            js::Expression::ComputedMemberExpression(mem) => {
                if mem.optional {
                    return self.unhandled(
                        "optional chaining link that is not the tail of its chain \
                         (short-circuit of the rest of the chain is not lowered)",
                    );
                }
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let idx = self.lower_oxc_expr(&mem.expression, pp);
                let ty = self.fb.fresh_var();
                self.fb.get_index(obj, idx, ty)
            }
            js::Expression::CallExpression(call) => {
                if call.optional {
                    return self.unhandled(
                        "optional chaining link that is not the tail of its chain \
                         (short-circuit of the rest of the chain is not lowered)",
                    );
                }
                self.lower_oxc_call(call, pp)
            }
            js::Expression::NewExpression(new) => {
                let callee = self.lower_oxc_expr(&new.callee, pp);
                let mut all_args = vec![callee];
                for a in &new.arguments {
                    all_args.push(self.lower_oxc_argument(a, pp));
                }
                let ty = self.fb.fresh_var();
                self.fb
                    .system_call("SugarCube.Engine", "new", &all_args, ty)
            }
            js::Expression::UnaryExpression(unary) => self.lower_oxc_unary(unary, pp),
            js::Expression::UpdateExpression(update) => self.lower_oxc_update(update, pp),
            js::Expression::BinaryExpression(bin) => self.lower_oxc_binary(bin, pp),
            js::Expression::LogicalExpression(log) => self.lower_oxc_logical(log, pp),
            js::Expression::ConditionalExpression(cond) => self.lower_oxc_ternary(cond, pp),
            js::Expression::AssignmentExpression(assign) => self.lower_oxc_assign(assign, pp),
            js::Expression::SequenceExpression(seq) => {
                let mut last = self.fb.const_null();
                for e in &seq.expressions {
                    last = self.lower_oxc_expr(e, pp);
                }
                last
            }
            js::Expression::ArrayExpression(arr) => {
                let vals: Vec<ValueId> = arr
                    .elements
                    .iter()
                    .map(|e| match e {
                        js::ArrayExpressionElement::SpreadElement(spread) => {
                            let val = self.lower_oxc_expr(&spread.argument, pp);
                            self.fb.spread(val)
                        }
                        js::ArrayExpressionElement::Elision(_) => {
                            self.unhandled("array elision (hole) in array literal")
                        }
                        _ => self.lower_oxc_expr(e.to_expression(), pp),
                    })
                    .collect();
                let ty = self.fb.fresh_var();
                self.fb.array_init(&vals, ty)
            }
            js::Expression::ObjectExpression(obj) => {
                let fields: Vec<(String, ValueId)> = obj
                    .properties
                    .iter()
                    .map(|prop| match prop {
                        js::ObjectPropertyKind::ObjectProperty(p) => {
                            if p.kind != js::PropertyKind::Init {
                                self.unhandled("getter/setter in object literal");
                            }
                            let key = self.oxc_property_key_name(&p.key, pp);
                            let val = self.lower_oxc_expr(&p.value, pp);
                            (key, val)
                        }
                        js::ObjectPropertyKind::SpreadProperty(_) => {
                            let v = self.unhandled("object spread in object literal");
                            (String::new(), v)
                        }
                    })
                    .collect();
                self.fb.struct_init("Object", fields)
            }
            js::Expression::ArrowFunctionExpression(_) => self.unhandled(
                "arrow function: it would be a closure, which the backend has no lowering for",
            ),
            js::Expression::ParenthesizedExpression(paren) => {
                self.lower_oxc_expr(&paren.expression, pp)
            }
            js::Expression::TaggedTemplateExpression(tagged) => {
                let _ = tagged;
                self.unhandled(
                    "tagged template literal (the tag receives the string parts and values separately)",
                )
            }
            js::Expression::ChainExpression(chain) => {
                // Optional chaining: a?.b, a?.(), a?.[b]
                self.lower_oxc_chain(&chain.expression, pp)
            }
            js::Expression::YieldExpression(_)
            | js::Expression::AwaitExpression(_)
            | js::Expression::ClassExpression(_)
            | js::Expression::FunctionExpression(_)
            | js::Expression::ImportExpression(_)
            | js::Expression::MetaProperty(_)
            | js::Expression::Super(_)
            | js::Expression::ThisExpression(_)
            | js::Expression::TSAsExpression(_)
            | js::Expression::TSSatisfiesExpression(_)
            | js::Expression::TSTypeAssertion(_)
            | js::Expression::TSNonNullExpression(_)
            | js::Expression::TSInstantiationExpression(_)
            | js::Expression::PrivateFieldExpression(_)
            | js::Expression::PrivateInExpression(_)
            | js::Expression::JSXElement(_)
            | js::Expression::JSXFragment(_)
            | js::Expression::V8IntrinsicExpression(_) => {
                let span = expr.span();
                let text = &pp.js[span.start as usize..span.end as usize];
                self.unhandled(format!("JavaScript expression `{text}`"))
            }
        }
    }

    fn lower_oxc_argument(&mut self, arg: &js::Argument<'_>, pp: &Preprocessed) -> ValueId {
        match arg {
            js::Argument::SpreadElement(spread) => {
                let val = self.lower_oxc_expr(&spread.argument, pp);
                self.fb.spread(val)
            }
            _ => self.lower_oxc_expr(arg.to_expression(), pp),
        }
    }

    fn lower_oxc_unary(&mut self, unary: &js::UnaryExpression<'_>, pp: &Preprocessed) -> ValueId {
        // Check if this `typeof` is actually a `def`, `ndef`, or `clone`
        if unary.operator == js::UnaryOperator::Typeof {
            let expr_start = unary.span.start as usize;
            if pp.def_positions.contains(&expr_start) {
                let val = self.lower_oxc_expr(&unary.argument, pp);
                return self
                    .fb
                    .system_call("SugarCube.Engine", "def", &[val], Type::Bool);
            }
            if pp.ndef_positions.contains(&expr_start) {
                let val = self.lower_oxc_expr(&unary.argument, pp);
                return self
                    .fb
                    .system_call("SugarCube.Engine", "ndef", &[val], Type::Bool);
            }
            if pp.clone_positions.contains(&expr_start) {
                self.lower_oxc_expr(&unary.argument, pp);
                return self.unhandled("`clone` (deep copy) is not implemented");
            }
        }

        let val = self.lower_oxc_expr(&unary.argument, pp);
        match unary.operator {
            js::UnaryOperator::UnaryNegation => {
                let ty = types::negation(&self.operand(val));
                let ty = self.type_or_var(ty);
                let val = self.known_number(val);
                self.fb.system_call("SugarCube.Engine", "neg", &[val], ty)
            }
            js::UnaryOperator::UnaryPlus => self.fb.coerce(val, Type::Float(64)),
            js::UnaryOperator::LogicalNot => self.fb.not(val),
            js::UnaryOperator::BitwiseNot => {
                let val = self.int32_operand(val);
                self.fb.bit_not(val)
            }
            js::UnaryOperator::Typeof => {
                self.fb
                    .system_call("SugarCube.Engine", "typeof", &[val], Type::String)
            }
            js::UnaryOperator::Void => self
                .unhandled("`void` (the IR has no undefined constant; null is a different value)"),
            js::UnaryOperator::Delete => {
                self.fb
                    .system_call("SugarCube.Engine", "delete", &[val], Type::Bool)
            }
        }
    }

    /// Evaluate what an assignment assigns to, once and before its right side
    /// (ECMA-262, "Assignment Operators").
    fn lower_oxc_place(
        &mut self,
        target: &js::SimpleAssignmentTarget<'_>,
        pp: &Preprocessed,
    ) -> Option<Place> {
        match target {
            js::SimpleAssignmentTarget::AssignmentTargetIdentifier(ident) => {
                let name = ident.name.as_str();
                if let Some(var_name) = name.strip_prefix('$') {
                    return Some(Place::StoryVar(var_name.to_string()));
                }
                match name.strip_prefix('_') {
                    Some(temp) if !temp.is_empty() => self.refuse_temp(temp),
                    _ => self.unhandled(format!(
                        "assignment to the bare identifier `{name}` (not a `$story` or `_temp` variable)"
                    )),
                };
                None
            }
            js::SimpleAssignmentTarget::StaticMemberExpression(mem) => {
                let name = mem.property.name.to_string();
                if is_setup_ident(&mem.object) {
                    return Some(Place::Setup(name));
                }
                let object = self.lower_oxc_expr(&mem.object, pp);
                Some(Place::Field(object, name))
            }
            js::SimpleAssignmentTarget::ComputedMemberExpression(mem) => {
                let object = self.lower_oxc_expr(&mem.object, pp);
                let index = self.lower_oxc_expr(&mem.expression, pp);
                Some(Place::Index(object, index))
            }
            _ => {
                self.unhandled("assignment to a private field or a TypeScript expression");
                None
            }
        }
    }

    fn read_place(&mut self, place: &Place) -> ValueId {
        match place {
            Place::StoryVar(name) => {
                let n = self.fb.const_string(name.as_str());
                let ty = self.fb.fresh_var();
                self.fb.system_call("SugarCube.State", "get", &[n], ty)
            }
            Place::Setup(name) => self.setup_get(name),
            Place::Field(object, name) => self.read_property(*object, name),
            Place::Index(object, index) => {
                let ty = self.fb.fresh_var();
                self.fb.get_index(*object, *index, ty)
            }
        }
    }

    fn write_place(&mut self, place: &Place, value: ValueId) {
        match place {
            Place::StoryVar(name) => {
                let n = self.fb.const_string(name.as_str());
                self.fb
                    .system_call("SugarCube.State", "set", &[n, value], Type::Void);
            }
            Place::Setup(name) => self.setup_set(name, value),
            Place::Field(object, name) => self.fb.set_field(*object, name.as_str(), value),
            Place::Index(object, index) => self.fb.set_index(*object, *index, value),
        }
    }

    fn lower_oxc_update(
        &mut self,
        update: &js::UpdateExpression<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        let Some(place) = self.lower_oxc_place(&update.argument, pp) else {
            return self.fb.const_null();
        };
        let val = self.read_place(&place);
        let val = self.to_numeric(val);
        let one = self.fb.const_float(1.0);
        // A BigInt is added a BigInt, so the result is what an unknown operand is.
        let ty = match self.fb.value_type(val) {
            unknown @ Type::InferVar(_) => unknown,
            _ => Type::Float(64),
        };
        let method = match update.operator {
            js::UpdateOperator::Increment => "add",
            js::UpdateOperator::Decrement => "sub",
        };
        let new_val = self
            .fb
            .system_call("SugarCube.Engine", method, &[val, one], ty);
        self.write_place(&place, new_val);
        if update.prefix {
            new_val
        } else {
            val
        }
    }

    fn lower_oxc_binary(&mut self, bin: &js::BinaryExpression<'_>, pp: &Preprocessed) -> ValueId {
        let lhs = self.lower_oxc_expr(&bin.left, pp);
        let rhs = self.lower_oxc_expr(&bin.right, pp);

        match bin.operator {
            // JavaScript arithmetic is dynamically typed — use engine system calls.
            js::BinaryOperator::Addition => self.addition(lhs, rhs),
            js::BinaryOperator::Subtraction => self.arithmetic("sub", lhs, rhs),
            js::BinaryOperator::Multiplication => self.arithmetic("mul", lhs, rhs),
            js::BinaryOperator::Division => self.arithmetic("div", lhs, rhs),
            js::BinaryOperator::Remainder => self.arithmetic("rem", lhs, rhs),
            js::BinaryOperator::Exponential => self.arithmetic("pow", lhs, rhs),
            js::BinaryOperator::Equality => {
                self.fb
                    .system_call("SugarCube.Engine", "loose_eq", &[lhs, rhs], Type::Bool)
            }
            js::BinaryOperator::Inequality => {
                self.fb
                    .system_call("SugarCube.Engine", "loose_ne", &[lhs, rhs], Type::Bool)
            }
            js::BinaryOperator::StrictEquality => self.fb.cmp(CmpKind::Eq, lhs, rhs),
            js::BinaryOperator::StrictInequality => self.fb.cmp(CmpKind::Ne, lhs, rhs),
            js::BinaryOperator::LessThan => self.fb.cmp(CmpKind::Lt, lhs, rhs),
            js::BinaryOperator::LessEqualThan => self.fb.cmp(CmpKind::Le, lhs, rhs),
            js::BinaryOperator::GreaterThan => self.fb.cmp(CmpKind::Gt, lhs, rhs),
            js::BinaryOperator::GreaterEqualThan => self.fb.cmp(CmpKind::Ge, lhs, rhs),
            js::BinaryOperator::BitwiseAnd => self.bitwise(FunctionBuilder::bit_and, lhs, rhs),
            js::BinaryOperator::BitwiseOR => self.bitwise(FunctionBuilder::bit_or, lhs, rhs),
            js::BinaryOperator::BitwiseXOR => self.bitwise(FunctionBuilder::bit_xor, lhs, rhs),
            js::BinaryOperator::ShiftLeft => self.bitwise(FunctionBuilder::shl, lhs, rhs),
            js::BinaryOperator::ShiftRight => self.bitwise(FunctionBuilder::shr, lhs, rhs),
            js::BinaryOperator::ShiftRightZeroFill => self.fb.ushr(lhs, rhs),
            js::BinaryOperator::In => {
                self.fb
                    .system_call("SugarCube.Engine", "in", &[lhs, rhs], Type::Bool)
            }
            js::BinaryOperator::Instanceof => {
                self.call_builtin(super::INSTANCEOF, &[lhs, rhs], Type::Bool)
            }
        }
    }

    fn lower_oxc_logical(&mut self, log: &js::LogicalExpression<'_>, pp: &Preprocessed) -> ValueId {
        let lhs = self.lower_oxc_expr(&log.left, pp);
        // `??` tests the left operand for null; `&&` and `||` test its truth.
        let cond = match log.operator {
            js::LogicalOperator::And | js::LogicalOperator::Or => lhs,
            js::LogicalOperator::Coalesce => {
                self.fb
                    .system_call("SugarCube.Engine", "is_nullish", &[lhs], Type::Bool)
            }
        };
        let lhs_block = self.fb.current_block();
        let rhs_block = self.fb.create_block();
        let merge_block = self.fb.create_block();

        self.fb.switch_to_block(rhs_block);
        let rhs = self.lower_oxc_expr(&log.right, pp);
        let rhs_end = self.fb.current_block();

        // The left operand is the result only when it is falsy (`&&`), truthy
        // (`||`) or not null (`??`). No IR type is the falsy or truthy part of
        // another, so two different types leave the result undetermined.
        let (lhs_ty, rhs_ty) = (self.fb.value_type(lhs), self.fb.value_type(rhs));
        let ty = (lhs_ty == rhs_ty).then_some(lhs_ty);
        let ty = self.type_or_var(ty);
        let merge_param = self.fb.add_block_params(merge_block, &[ty])[0];

        self.fb.switch_to_block(lhs_block);
        let branch = match log.operator {
            js::LogicalOperator::And | js::LogicalOperator::Coalesce => {
                self.fb.br_if(cond, rhs_block, &[], merge_block, &[lhs])
            }
            js::LogicalOperator::Or => self.fb.br_if(cond, merge_block, &[lhs], rhs_block, &[]),
        };
        if let Err(e) = branch {
            self.record_core_error(e);
        }
        self.fb.switch_to_block(rhs_end);
        if let Err(e) = self.fb.br(merge_block, &[rhs]) {
            self.record_core_error(e);
        }
        self.fb.switch_to_block(merge_block);
        merge_param
    }

    fn lower_oxc_ternary(
        &mut self,
        cond: &js::ConditionalExpression<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        let cond_val = self.lower_oxc_expr(&cond.test, pp);
        let then_block = self.fb.create_block();
        let else_block = self.fb.create_block();
        let merge_block = self.fb.create_block();
        if let Err(e) = self.fb.br_if(cond_val, then_block, &[], else_block, &[]) {
            self.record_core_error(e);
        }
        self.fb.switch_to_block(then_block);
        let then_val = self.lower_oxc_expr(&cond.consequent, pp);
        let then_end = self.fb.current_block();
        self.fb.switch_to_block(else_block);
        let else_val = self.lower_oxc_expr(&cond.alternate, pp);
        let else_end = self.fb.current_block();

        let ty = types::either(&self.operand(then_val), &self.operand(else_val));
        let ty = self.type_or_var(ty);
        let merge_param = self.fb.add_block_params(merge_block, &[ty])[0];
        for (block, value) in [(then_end, then_val), (else_end, else_val)] {
            self.fb.switch_to_block(block);
            if let Err(e) = self.fb.br(merge_block, &[value]) {
                self.record_core_error(e);
            }
        }
        self.fb.switch_to_block(merge_block);
        merge_param
    }

    fn lower_oxc_assign(
        &mut self,
        assign: &js::AssignmentExpression<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        let Some(target) = assign.left.as_simple_assignment_target() else {
            return self.unhandled("assignment to a destructuring pattern");
        };
        let place = self.lower_oxc_place(target, pp);
        let current = match &place {
            Some(place) if assign.operator != js::AssignmentOperator::Assign => {
                Some(self.read_place(place))
            }
            _ => None,
        };
        let mut value = self.lower_oxc_expr(&assign.right, pp);
        if let Some(current) = current {
            value = self.apply_oxc_compound_op(assign.operator, current, value);
        }
        if let Some(place) = place {
            self.write_place(&place, value);
        }
        value
    }

    fn apply_oxc_compound_op(
        &mut self,
        op: js::AssignmentOperator,
        lhs: ValueId,
        rhs: ValueId,
    ) -> ValueId {
        match op {
            // JavaScript compound assignment is dynamically typed — use engine system calls.
            js::AssignmentOperator::Addition => self.addition(lhs, rhs),
            js::AssignmentOperator::Subtraction => self.arithmetic("sub", lhs, rhs),
            js::AssignmentOperator::Multiplication => self.arithmetic("mul", lhs, rhs),
            js::AssignmentOperator::Division => self.arithmetic("div", lhs, rhs),
            js::AssignmentOperator::Remainder => self.arithmetic("rem", lhs, rhs),
            js::AssignmentOperator::Exponential => self.arithmetic("pow", lhs, rhs),
            js::AssignmentOperator::BitwiseAnd => self.bitwise(FunctionBuilder::bit_and, lhs, rhs),
            js::AssignmentOperator::BitwiseOR => self.bitwise(FunctionBuilder::bit_or, lhs, rhs),
            js::AssignmentOperator::BitwiseXOR => self.bitwise(FunctionBuilder::bit_xor, lhs, rhs),
            js::AssignmentOperator::ShiftLeft => self.bitwise(FunctionBuilder::shl, lhs, rhs),
            js::AssignmentOperator::ShiftRight => self.bitwise(FunctionBuilder::shr, lhs, rhs),
            js::AssignmentOperator::ShiftRightZeroFill => self.fb.ushr(lhs, rhs),
            js::AssignmentOperator::LogicalAnd
            | js::AssignmentOperator::LogicalOr
            | js::AssignmentOperator::LogicalNullish => {
                self.unhandled("logical assignment operator (`&&=`, `||=`, `??=`)")
            }
            js::AssignmentOperator::Assign => {
                unreachable!("plain assignment is not a compound operator")
            }
        }
    }

    fn lower_template_literal(
        &mut self,
        tl: &js::TemplateLiteral<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        let mut result: Option<ValueId> = None;

        for (i, quasi) in tl.quasis.iter().enumerate() {
            // String part
            let Some(cooked) = quasi.value.cooked.as_ref() else {
                self.unhandled("template literal with an invalid escape sequence");
                continue;
            };
            let text = cooked.as_str();
            if !text.is_empty() {
                let s = self.fb.const_string(text);
                result = Some(match result {
                    Some(acc) => self.call_builtin("concat_str", &[acc, s], Type::String),
                    None => s,
                });
            }
            // Expression part (if not the last quasi)
            if i < tl.expressions.len() {
                let val = self.lower_oxc_expr(&tl.expressions[i], pp);
                let str_val =
                    self.fb
                        .system_call("SugarCube.Engine", "to_string", &[val], Type::String);
                result = Some(match result {
                    Some(acc) => self.call_builtin("concat_str", &[acc, str_val], Type::String),
                    None => str_val,
                });
            }
        }

        result.unwrap_or_else(|| self.fb.const_string(""))
    }

    fn lower_oxc_statement(&mut self, stmt: &js::Statement<'_>, pp: &Preprocessed) {
        match stmt {
            js::Statement::ExpressionStatement(es) => {
                self.lower_oxc_expr(&es.expression, pp);
            }
            js::Statement::ReturnStatement(ret) => {
                let val = ret.argument.as_ref().map(|e| self.lower_oxc_expr(e, pp));
                self.fb.ret(val);
            }
            js::Statement::VariableDeclaration(_) => {
                self.unhandled("JavaScript local variable declaration (`var`/`let`/`const`)");
            }
            js::Statement::IfStatement(if_stmt) => {
                let cond = self.lower_oxc_expr(&if_stmt.test, pp);
                let then_block = self.fb.create_block();
                let else_block = self.fb.create_block();
                let merge_block = self.fb.create_block();
                if let Err(e) = self.fb.br_if(cond, then_block, &[], else_block, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(then_block);
                self.lower_oxc_statement(&if_stmt.consequent, pp);
                if let Err(e) = self.fb.br(merge_block, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(else_block);
                if let Some(alt) = &if_stmt.alternate {
                    self.lower_oxc_statement(alt, pp);
                }
                if let Err(e) = self.fb.br(merge_block, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(merge_block);
            }
            js::Statement::ForStatement(for_stmt) => {
                if let Some(init) = &for_stmt.init {
                    match init {
                        js::ForStatementInit::VariableDeclaration(_) => {
                            self.unhandled(
                                "JavaScript local variable declaration (`var`/`let`/`const`)",
                            );
                        }
                        _ => {
                            self.lower_oxc_expr(init.to_expression(), pp);
                        }
                    }
                }
                let header = self.fb.create_block();
                let body = self.fb.create_block();
                let latch = self.fb.create_block();
                let exit = self.fb.create_block();
                if let Err(e) = self.fb.br(header, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(header);
                let cond = if let Some(test) = &for_stmt.test {
                    self.lower_oxc_expr(test, pp)
                } else {
                    self.fb.const_bool(true)
                };
                if let Err(e) = self.fb.br_if(cond, body, &[], exit, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(body);
                self.lower_oxc_statement(&for_stmt.body, pp);
                if let Err(e) = self.fb.br(latch, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(latch);
                if let Some(update) = &for_stmt.update {
                    self.lower_oxc_expr(update, pp);
                }
                if let Err(e) = self.fb.br(header, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(exit);
            }
            js::Statement::ForInStatement(_) | js::Statement::ForOfStatement(_) => {
                self.unhandled("JavaScript `for...in` / `for...of` statement");
            }
            js::Statement::ThrowStatement(_) => {
                self.unhandled(
                    "JavaScript `throw` statement (the IR has no raise; see docs/design/exceptions.md)",
                );
            }
            js::Statement::BlockStatement(block) => {
                for s in &block.body {
                    self.lower_oxc_statement(s, pp);
                }
            }
            js::Statement::SwitchStatement(_) => {
                self.unhandled(
                    "JavaScript `switch` statement (fallthrough and `break` are not lowered)",
                );
            }
            js::Statement::WhileStatement(while_stmt) => {
                let header = self.fb.create_block();
                let body_block = self.fb.create_block();
                let exit = self.fb.create_block();
                if let Err(e) = self.fb.br(header, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(header);
                let cond = self.lower_oxc_expr(&while_stmt.test, pp);
                if let Err(e) = self.fb.br_if(cond, body_block, &[], exit, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(body_block);
                self.lower_oxc_statement(&while_stmt.body, pp);
                if let Err(e) = self.fb.br(header, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(exit);
            }
            js::Statement::DoWhileStatement(do_while) => {
                let body_block = self.fb.create_block();
                let exit = self.fb.create_block();
                if let Err(e) = self.fb.br(body_block, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(body_block);
                self.lower_oxc_statement(&do_while.body, pp);
                let cond = self.lower_oxc_expr(&do_while.test, pp);
                if let Err(e) = self.fb.br_if(cond, body_block, &[], exit, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(exit);
            }
            js::Statement::EmptyStatement(_) => {}
            other => {
                let span = other.span();
                let text = &pp.js[span.start as usize..span.end as usize];
                self.unhandled(format!("JavaScript statement `{text}`"));
            }
        }
    }

    fn lower_oxc_chain(&mut self, expr: &js::ChainElement<'_>, pp: &Preprocessed) -> ValueId {
        match expr {
            js::ChainElement::CallExpression(call) => {
                let callee = self.lower_oxc_expr(&call.callee, pp);
                let args: Vec<ValueId> = call
                    .arguments
                    .iter()
                    .map(|a| self.lower_oxc_argument(a, pp))
                    .collect();
                if call.optional {
                    // Optional call: callee?.()
                    let is_null = self.fb.system_call(
                        "SugarCube.Engine",
                        "is_nullish",
                        &[callee],
                        Type::Bool,
                    );
                    let call_block = self.fb.create_block();
                    let merge_block = self.fb.create_block();
                    let null = self.fb.const_null();
                    let ty = self.fb.fresh_var();
                    let merge_params = self.fb.add_block_params(merge_block, &[ty]);
                    let merge_param = merge_params[0];
                    if let Err(e) = self
                        .fb
                        .br_if(is_null, merge_block, &[null], call_block, &[])
                    {
                        self.record_core_error(e);
                    }
                    self.fb.switch_to_block(call_block);
                    let ty = self.fb.fresh_var();
                    let result = self.fb.call_indirect(callee, &args, ty);
                    if let Err(e) = self.fb.br(merge_block, &[result]) {
                        self.record_core_error(e);
                    }
                    self.fb.switch_to_block(merge_block);
                    merge_param
                } else {
                    let ty = self.fb.fresh_var();
                    self.fb.call_indirect(callee, &args, ty)
                }
            }
            js::ChainElement::StaticMemberExpression(mem) => {
                let obj = self.lower_oxc_expr(&mem.object, pp);
                if mem.optional {
                    let is_null =
                        self.fb
                            .system_call("SugarCube.Engine", "is_nullish", &[obj], Type::Bool);
                    let access_block = self.fb.create_block();
                    let merge_block = self.fb.create_block();
                    let null = self.fb.const_null();
                    let ty = self.fb.fresh_var();
                    let merge_params = self.fb.add_block_params(merge_block, &[ty]);
                    let merge_param = merge_params[0];
                    if let Err(e) = self
                        .fb
                        .br_if(is_null, merge_block, &[null], access_block, &[])
                    {
                        self.record_core_error(e);
                    }
                    self.fb.switch_to_block(access_block);
                    let field_ty = self.fb.fresh_var();
                    let result = self.fb.get_field(obj, mem.property.name.as_str(), field_ty);
                    if let Err(e) = self.fb.br(merge_block, &[result]) {
                        self.record_core_error(e);
                    }
                    self.fb.switch_to_block(merge_block);
                    merge_param
                } else {
                    let ty = self.fb.fresh_var();
                    self.fb.get_field(obj, mem.property.name.as_str(), ty)
                }
            }
            js::ChainElement::ComputedMemberExpression(mem) => {
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let idx = self.lower_oxc_expr(&mem.expression, pp);
                if mem.optional {
                    let is_null =
                        self.fb
                            .system_call("SugarCube.Engine", "is_nullish", &[obj], Type::Bool);
                    let access_block = self.fb.create_block();
                    let merge_block = self.fb.create_block();
                    let null = self.fb.const_null();
                    let ty = self.fb.fresh_var();
                    let merge_params = self.fb.add_block_params(merge_block, &[ty]);
                    let merge_param = merge_params[0];
                    if let Err(e) = self
                        .fb
                        .br_if(is_null, merge_block, &[null], access_block, &[])
                    {
                        self.record_core_error(e);
                    }
                    self.fb.switch_to_block(access_block);
                    let ty = self.fb.fresh_var();
                    let result = self.fb.get_index(obj, idx, ty);
                    if let Err(e) = self.fb.br(merge_block, &[result]) {
                        self.record_core_error(e);
                    }
                    self.fb.switch_to_block(merge_block);
                    merge_param
                } else {
                    let ty = self.fb.fresh_var();
                    self.fb.get_index(obj, idx, ty)
                }
            }
            js::ChainElement::PrivateFieldExpression(_) => {
                self.unhandled("private field access in optional chain")
            }
            js::ChainElement::TSNonNullExpression(_) => {
                self.unhandled("TypeScript non-null assertion in optional chain")
            }
        }
    }

    fn oxc_property_key_name(&mut self, key: &js::PropertyKey<'_>, _pp: &Preprocessed) -> String {
        match key {
            js::PropertyKey::StaticIdentifier(ident) => ident.name.to_string(),
            js::PropertyKey::StringLiteral(s) => s.value.to_string(),
            js::PropertyKey::NumericLiteral(n) => format!("{}", n.value),
            _ => {
                self.unhandled("computed property key in object literal");
                String::new()
            }
        }
    }

    // ── Node lowering ──────────────────────────────────────────────────

    pub fn lower_node(&mut self, node: &Node) {
        match &node.kind {
            NodeKind::Text(text) => {
                if !text.is_empty() {
                    self.emit_text(text);
                }
            }
            NodeKind::Macro(mac) => self.lower_macro(mac),
            NodeKind::Link(link) => self.lower_link(link),
            NodeKind::VarInterp(expr) => {
                let val = self.lower_expr(expr);
                self.emit_print(val);
            }
            NodeKind::Image { src, link } => {
                if src.contains('|') {
                    self.unhandled(
                        "`[img[title|src]]` image title (the whole text is used as the src)",
                    );
                }
                let src_val = self.fb.const_string(src.as_str());
                let args = vec![src_val];
                if let Some(link_target) = link {
                    self.unhandled(format!(
                        "`[img[...][{link_target}]]` linked image (the runtime does not tell \
                         passage links from external links)"
                    ));
                }
                self.fb
                    .system_call("SugarCube.Output", "image", &args, Type::Void);
            }
            NodeKind::HtmlOpen {
                tag,
                attrs,
                dynamic_attrs,
            } => self.emit_structured_open(tag, attrs, dynamic_attrs),
            NodeKind::HtmlClose(_) => self.emit_structured_close(),
            NodeKind::HtmlVoid {
                tag,
                attrs,
                dynamic_attrs,
            } => self.emit_structured_void(tag, attrs, dynamic_attrs),
            NodeKind::Comment(_) => {
                // Comments produce no output
            }
            NodeKind::LineBreak => {
                self.emit_line_break();
            }
        }
    }

    pub fn lower_nodes(&mut self, nodes: &[Node]) {
        for node in nodes {
            if let NodeKind::Text(text) = &node.kind {
                self.reject_wiki_markup(text);
            }
            self.lower_node(node);
        }
    }

    /// Text is emitted literally, but SugarCube wikifies it. Text is lowered only when
    /// it is provably plain: every character is one that cannot begin any wikifier
    /// rule (a letter, a digit, whitespace, or one of `, . ( ) + %`). Anything else
    /// may be markup (formatting, links, lists, entities, templates, URLs, ...).
    fn reject_wiki_markup(&mut self, text: &str) {
        let provably_plain = |c: char| {
            c.is_alphanumeric()
                || c.is_whitespace()
                || matches!(c, ',' | '.' | '(' | ')' | '+' | '%')
        };
        if let Some(c) = text.chars().find(|&c| !provably_plain(c)) {
            self.unhandled(format!(
                "text `{}` contains `{c}`, which may begin SugarCube wikifier markup that is \
                 not lowered",
                text.trim()
            ));
        }
    }

    /// Bodies of deferred macros (`<<link>>`, `<<timed>>`, `<<repeat>>`, `<<type>>`,
    /// `<<done>>`) run later in SugarCube but are lowered inline, so they are only
    /// faithful when the body has no executable content.
    fn require_inert_body(&mut self, mac: &MacroNode) {
        for clause in &mac.clauses {
            for node in &clause.body {
                let bad: Option<String> = match &node.kind {
                    NodeKind::Text(_)
                    | NodeKind::LineBreak
                    | NodeKind::Comment(_)
                    | NodeKind::HtmlClose(_) => None,
                    NodeKind::Image { src, .. } if !src.contains('|') => None,
                    NodeKind::HtmlOpen { dynamic_attrs, .. }
                    | NodeKind::HtmlVoid { dynamic_attrs, .. }
                        if dynamic_attrs.is_empty() =>
                    {
                        None
                    }
                    NodeKind::Link(l)
                        if l.setters.is_empty() && matches!(l.target, LinkTarget::Name(_)) =>
                    {
                        None
                    }
                    NodeKind::Macro(m) => Some(format!("`<<{}>>`", m.name)),
                    other => Some(format!("{other:?}")),
                };
                if let Some(what) = bad {
                    self.unhandled(format!(
                        "{what} inside the deferred body of `<<{}>>` (the body runs later in \
                         SugarCube but is lowered inline; a `<<next>>` delay would also be lost)",
                        mac.name
                    ));
                }
            }
        }
    }

    fn lower_link(&mut self, link: &LinkNode) {
        // Build link text value
        let text_val = match &link.text {
            LinkText::Plain(s) => self.fb.const_string(s.as_str()),
            LinkText::Expr(e) => self.lower_expr(e),
        };

        // Build target value
        let target_val = match &link.target {
            LinkTarget::Name(name) => self.fb.const_string(name.as_str()),
            LinkTarget::Expr(e) => self.lower_expr(e),
        };

        // 2.36 builds the setter with `createShadowSetterCallback`, which captures the temporary
        // variables when the link is created and runs the setter on click; a setter lowered
        // inline would read the temporaries at click time instead.
        if !link.setters.is_empty() {
            self.unhandled("link setter (2.36 runs it against temporary variables captured when the link is created)");
            return;
        }

        let args = vec![text_val, target_val];

        self.fb
            .system_call("SugarCube.Output", "link", &args, Type::Void);
    }

    // ── Macro lowering ─────────────────────────────────────────────────

    /// Get the primary args from a macro. For block macros, args live in the
    /// first clause; for self-closing macros, they're in `mac.args` directly.
    fn primary_args<'a>(&self, mac: &'a MacroNode) -> &'a MacroArgs {
        if mac.clauses.is_empty() {
            &mac.args
        } else {
            &mac.clauses[0].args
        }
    }

    pub fn lower_macro(&mut self, mac: &MacroNode) {
        match mac.name.as_str() {
            // Assignment macros
            "set" => self.lower_set(mac),
            "unset" => self.lower_unset(mac),
            "run" => self.lower_run(mac),

            // Output macros
            "print" | "=" | "-" => self.lower_print(mac),

            // Control flow
            "if" => self.lower_if(mac),
            "for" => self.lower_for(mac),
            "switch" => {
                self.unhandled(
                    "`<<switch>>` (clause-to-body lowering was incorrect and has been removed)",
                );
            }
            "break" | "continue" => {
                self.unhandled(format!(
                    "`<<{}>>` (the runtime throws a sentinel that IR loops do not catch)",
                    mac.name
                ));
            }

            // Navigation
            "goto" => self.lower_goto(mac),
            "back" | "return" => self.lower_nav(mac),

            // Link/button block macros
            "link" => self.lower_link_macro(mac),
            "linkappend" | "linkprepend" | "linkreplace" | "button" => {
                self.unhandled(format!(
                    "`<<{}>>` (the runtime does not implement it; 2.36 keeps or removes the link \
                     text and inserts the body differently from the link block)",
                    mac.name
                ));
            }

            // Include
            "include" => self.lower_include(mac),

            // Output suppression
            "nobr" => self.lower_nobr(mac),
            "silently" => self.lower_silently(mac),

            // Capture: the captured variable list is not honoured by this lowering.
            "capture" => {
                self.unhandled("`<<capture>>` (the captured variables are ignored)");
            }

            // Sub-tags of `<<listbox>>`/`<<cycle>>` and `<<timed>>`: no lowering exists.
            "option" | "optionsfrom" => {
                self.unhandled(format!(
                    "`<<{}>>` (listbox/cycle options have no lowering)",
                    mac.name
                ));
            }
            "next" => {
                self.unhandled("`<<next>>` (the per-segment delay would be lost)");
            }

            // Widget definition
            "widget" => self.lower_widget(mac),

            // Script (raw JS)
            "script" => {
                self.unhandled("`<<script>>` (the script body is not lowered)");
            }

            // Audio macros
            "audio" | "masteraudio" | "cacheaudio" => self.lower_audio_macro(mac),
            "waitforaudio" | "removeaudiogroup" | "removeplaylist" | "playlist"
            | "createplaylist" | "createaudiogroup" => {
                self.unhandled(format!(
                    "`<<{}>>` (the runtime does not implement track groups, playlists or \
                     `<<waitforaudio>>`; `<<track>>` payloads are not lowered)",
                    mac.name
                ));
            }

            // DOM macros
            "replace" | "append" | "prepend" | "remove" | "addclass" | "removeclass"
            | "toggleclass" => {
                self.lower_dom_macro(mac);
            }
            "copy" => {
                self.unhandled(
                    "`<<copy>>` (2.36 appends the first match's HTML at the current output \
                     position; the runtime does not implement it)",
                );
            }

            // Interactive element macros
            "textbox" | "textarea" | "numberbox" | "radiobutton" | "checkbox" | "listbox"
            | "cycle" => {
                self.unhandled(format!(
                    "`<<{}>>` (the runtime does not implement the SugarCube input macros)",
                    mac.name
                ));
            }

            // Timed/repeat macros
            "timed" | "repeat" => self.lower_timed_macro(mac),

            // type macro (animated typing)
            "type" => {
                self.unhandled(
                    "`<<type>>` (the runtime does not implement the typing effect, cursor or skip key)",
                );
            }

            // done macro (deferred execution)
            "done" => self.lower_done(mac),

            // `<<stop>>` terminates the enclosing `<<repeat>>`, not the passage.
            "stop" => {
                self.unhandled("`<<stop>>` (lowering returned from the passage function)");
            }

            // A `<<widget>>` defined in this story.
            name if self.known_widgets.contains(name) => self.lower_unknown_macro(mac),

            other => {
                self.unhandled(format!(
                    "`<<{other}>>` is not a built-in macro this translator implements, a \
                     `Macro.add` registration, or a `<<widget>>` defined in the story"
                ));
            }
        }
    }

    fn lower_set(&mut self, mac: &MacroNode) {
        match &mac.args {
            MacroArgs::AssignList(exprs) => {
                for expr in exprs {
                    self.lower_expr(expr);
                }
            }
            MacroArgs::Expr(expr) => {
                self.lower_expr(expr);
            }
            other => {
                self.unhandled(format!("`<<set>>` with arguments {other:?}"));
            }
        }
    }

    fn lower_unset(&mut self, mac: &MacroNode) {
        match &mac.args {
            MacroArgs::AssignList(exprs) => {
                for expr in exprs {
                    self.lower_unset_expr(expr);
                }
            }
            MacroArgs::Expr(expr) => {
                self.lower_unset_expr(expr);
            }
            other => {
                self.unhandled(format!("`<<unset>>` with arguments {other:?}"));
            }
        }
    }

    fn lower_unset_expr(&mut self, expr: &Expr) {
        let src = self.source.clone();
        let text = expr.text(&src).trim();
        match text.strip_prefix('$') {
            Some(var_name)
                if !var_name.is_empty()
                    && var_name.chars().all(|c| c.is_alphanumeric() || c == '_') =>
            {
                let n = self.fb.const_string(var_name);
                self.fb
                    .system_call("SugarCube.State", "unset", &[n], Type::Void);
            }
            _ => {
                self.unhandled(format!(
                    "`<<unset {text}>>` (only a plain `$story` variable is supported)"
                ));
            }
        }
    }

    fn lower_run(&mut self, mac: &MacroNode) {
        if let MacroArgs::Expr(expr) = &mac.args {
            let src = self.source.clone();
            let text = &src[expr.start..expr.end];
            self.lower_raw_statement_str(text);
        } else {
            self.unhandled(format!("`<<run>>` with arguments {:?}", mac.args));
        }
    }

    fn lower_print(&mut self, mac: &MacroNode) {
        if let MacroArgs::Expr(expr) = &mac.args {
            let val = self.lower_expr(expr);
            self.emit_print(val);
        } else {
            self.unhandled(format!("`<<{}>>` with arguments {:?}", mac.name, mac.args));
        }
    }

    fn lower_if(&mut self, mac: &MacroNode) {
        if mac.clauses.is_empty() {
            self.unhandled("`<<if>>` without clauses");
            return;
        }

        let merge_block = self.fb.create_block();
        self.lower_if_clauses(&mac.clauses, 0, merge_block);
        self.fb.switch_to_block(merge_block);
    }

    fn lower_if_clauses(&mut self, clauses: &[MacroClause], index: usize, merge_block: BlockId) {
        if index >= clauses.len() {
            if let Err(e) = self.fb.br(merge_block, &[]) {
                self.record_core_error(e);
            }
            return;
        }

        let clause = &clauses[index];

        if clause.kind == "else" {
            self.lower_nodes(&clause.body);
            if let Err(e) = self.fb.br(merge_block, &[]) {
                self.record_core_error(e);
            }
            return;
        }

        let cond = match &clause.args {
            MacroArgs::Expr(expr) => self.lower_expr(expr),
            other => self.unhandled(format!("`<<{}>>` clause condition {other:?}", clause.kind)),
        };

        let then_block = self.fb.create_block();
        let else_block = self.fb.create_block();

        if let Err(e) = self.fb.br_if(cond, then_block, &[], else_block, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(then_block);
        self.lower_nodes(&clause.body);
        if let Err(e) = self.fb.br(merge_block, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(else_block);
        self.lower_if_clauses(clauses, index + 1, merge_block);
    }

    fn lower_for(&mut self, mac: &MacroNode) {
        let args = self.primary_args(mac).clone();
        match &args {
            MacroArgs::ForCStyle { init, cond, update } => {
                self.lower_for_cstyle(init, cond, update, &mac.clauses);
            }
            MacroArgs::ForIn { .. } => {
                self.unhandled("`<<for ... range ...>>` has no lowering");
            }
            other => {
                self.unhandled(format!("`<<for>>` with arguments {other:?}"));
            }
        }
    }

    fn lower_for_cstyle(
        &mut self,
        init: &Option<Box<Expr>>,
        cond: &Option<Box<Expr>>,
        update: &Option<Box<Expr>>,
        clauses: &[MacroClause],
    ) {
        if let Some(init_expr) = init {
            self.lower_expr(init_expr);
        }

        let header_block = self.fb.create_block();
        let body_block = self.fb.create_block();
        let latch_block = self.fb.create_block();
        let exit_block = self.fb.create_block();

        if let Err(e) = self.fb.br(header_block, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(header_block);
        let cond_val = if let Some(cond_expr) = cond {
            self.lower_expr(cond_expr)
        } else {
            self.fb.const_bool(true)
        };
        if let Err(e) = self.fb.br_if(cond_val, body_block, &[], exit_block, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(body_block);
        for clause in clauses {
            self.lower_nodes(&clause.body);
        }
        if let Err(e) = self.fb.br(latch_block, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(latch_block);
        if let Some(update_expr) = update {
            self.lower_expr(update_expr);
        }
        if let Err(e) = self.fb.br(header_block, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(exit_block);
    }

    fn lower_goto(&mut self, mac: &MacroNode) {
        match &mac.args {
            MacroArgs::Expr(expr) => {
                let target = self.lower_expr(expr);
                self.fb
                    .system_call("SugarCube.Navigation", "goto", &[target], Type::Void);
            }
            MacroArgs::Raw(s) => {
                let target = self.fb.const_string(s.trim());
                self.fb
                    .system_call("SugarCube.Navigation", "goto", &[target], Type::Void);
            }
            other => {
                self.unhandled(format!("`<<goto>>` with arguments {other:?}"));
            }
        }
    }

    fn lower_nav(&mut self, mac: &MacroNode) {
        let method = mac.name.as_str();
        match &mac.args {
            MacroArgs::Expr(expr) => {
                let val = self.lower_expr(expr);
                self.fb
                    .system_call("SugarCube.Navigation", method, &[val], Type::Void);
            }
            MacroArgs::Raw(s) if !s.trim().is_empty() => {
                let val = self.fb.const_string(s.trim());
                self.fb
                    .system_call("SugarCube.Navigation", method, &[val], Type::Void);
            }
            _ => {
                self.fb
                    .system_call("SugarCube.Navigation", method, &[], Type::Void);
            }
        }
    }

    fn lower_link_macro(&mut self, mac: &MacroNode) {
        let variant = mac.name.as_str();
        let args = self.primary_args(mac).clone();
        let (text_val, passage_val) = match &args {
            MacroArgs::LinkArgs { text, passage } => {
                let t = match text {
                    LinkText::Plain(s) => self.fb.const_string(s.as_str()),
                    LinkText::Expr(e) => self.lower_expr(e),
                };
                let p = passage.as_ref().map(|t| match t {
                    LinkTarget::Name(s) => self.fb.const_string(s.as_str()),
                    LinkTarget::Expr(e) => self.lower_expr(e),
                });
                (t, p)
            }
            MacroArgs::Expr(expr) => {
                let t = self.lower_expr(expr);
                (t, None)
            }
            other => {
                let t = self.unhandled(format!("`<<{variant}>>` with arguments {other:?}"));
                (t, None)
            }
        };

        if passage_val.is_some() && matches!(variant, "linkappend" | "linkprepend" | "linkreplace")
        {
            self.unhandled(format!(
                "`<<{variant}>>` second argument (a transition keyword, not a passage)"
            ));
        }
        self.require_inert_body(mac);

        let variant_val = self.fb.const_string(variant);
        let mut args = vec![variant_val, text_val];
        if let Some(p) = passage_val {
            args.push(p);
        }

        self.fb
            .system_call("SugarCube.Output", "link_block_start", &args, Type::Void);

        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }

        self.fb
            .system_call("SugarCube.Output", "link_block_end", &[], Type::Void);
    }

    fn lower_include(&mut self, mac: &MacroNode) {
        match &mac.args {
            MacroArgs::Expr(expr) => {
                let target = self.lower_expr(expr);
                self.fb
                    .system_call("SugarCube.Navigation", "include", &[target], Type::Void);
            }
            MacroArgs::Raw(s) if !s.trim().is_empty() => {
                let target = self.fb.const_string(s.trim());
                self.fb
                    .system_call("SugarCube.Navigation", "include", &[target], Type::Void);
            }
            other => {
                self.unhandled(format!("`<<include>>` with arguments {other:?}"));
            }
        }
    }

    fn lower_nobr(&mut self, mac: &MacroNode) {
        let was = self.suppress_line_breaks;
        self.suppress_line_breaks = true;
        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }
        self.suppress_line_breaks = was;
    }

    fn lower_silently(&mut self, mac: &MacroNode) {
        let was_suppressed = self.suppress_output;
        self.suppress_output = true;
        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }
        self.suppress_output = was_suppressed;
    }

    fn lower_widget(&mut self, mac: &MacroNode) {
        let args = self.primary_args(mac).clone();
        if let MacroArgs::WidgetDef { name } = &args {
            if name.is_empty()
                || name.contains(|c: char| c.is_whitespace() || c == '"' || c == '\'')
            {
                self.unhandled(format!(
                    "`<<widget>>` definition with arguments `{name}` (only a single widget name \
                     is supported; `container` and other options are not)"
                ));
            }
            let mut body_nodes = Vec::new();
            for clause in &mac.clauses {
                body_nodes.extend(clause.body.clone());
            }
            self.widgets
                .push((name.clone(), body_nodes, self.source.clone()));
        } else {
            self.unhandled(format!("`<<widget>>` with arguments {args:?}"));
        }
    }

    fn lower_audio_macro(&mut self, mac: &MacroNode) {
        let method = mac.name.as_str();
        let args = self.collect_macro_args(mac);
        self.fb
            .system_call("SugarCube.Audio", method, &args, Type::Void);
    }

    fn lower_dom_macro(&mut self, mac: &MacroNode) {
        let method = mac.name.as_str();
        let args = self.collect_macro_args(mac);

        self.fb.system_call(
            "SugarCube.DOM",
            format!("{method}_start"),
            &args,
            Type::Void,
        );

        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }

        self.fb
            .system_call("SugarCube.DOM", format!("{method}_end"), &[], Type::Void);
    }

    fn lower_timed_macro(&mut self, mac: &MacroNode) {
        self.require_inert_body(mac);
        let method = mac.name.as_str();
        let args = self.collect_macro_args(mac);

        self.fb.system_call(
            "SugarCube.Output",
            format!("{method}_start"),
            &args,
            Type::Void,
        );

        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }

        self.fb
            .system_call("SugarCube.Output", format!("{method}_end"), &[], Type::Void);
    }

    fn lower_done(&mut self, _mac: &MacroNode) {
        self.unhandled(
            "`<<done>>` (the runtime does not defer the body until after the passage is rendered)",
        );
    }

    fn lower_unknown_macro(&mut self, mac: &MacroNode) {
        if !mac.clauses.is_empty() {
            self.unhandled(format!(
                "`<<{}>>` called with a content block (the runtime's `Widget.call` runs the \
                 widget before `content_start`/`content_end` capture the block, so `_contents` \
                 would not be set when the widget runs)",
                mac.name
            ));
        }
        let name_val = self.fb.const_string(mac.name.as_str());
        let args = self.collect_macro_args(mac);
        let mut all_args = vec![name_val];
        all_args.extend(args);

        self.fb
            .system_call("SugarCube.Widget", "call", &all_args, Type::Void);
    }

    fn collect_macro_args(&mut self, mac: &MacroNode) -> Vec<ValueId> {
        let args = self.primary_args(mac).clone();
        match &args {
            MacroArgs::None => vec![],
            MacroArgs::Expr(expr) => vec![self.lower_expr(expr)],
            MacroArgs::AssignList(exprs) => exprs.iter().map(|e| self.lower_expr(e)).collect(),
            MacroArgs::Raw(s) => {
                if s.trim().is_empty() {
                    vec![]
                } else if is_plain_bareword(s) {
                    vec![self.fb.const_string(s.trim())]
                } else {
                    self.unhandled(format!(
                        "`<<{}>>` arguments `{}` (SugarCube's argument tokenization is not modelled; \
                         only a single bareword is passed through)",
                        mac.name,
                        s.trim()
                    ));
                    vec![]
                }
            }
            MacroArgs::LinkArgs { text, passage } => {
                let mut args = vec![match text {
                    LinkText::Plain(s) => self.fb.const_string(s.as_str()),
                    LinkText::Expr(e) => self.lower_expr(e),
                }];
                if let Some(t) = passage {
                    args.push(match t {
                        LinkTarget::Name(s) => self.fb.const_string(s.as_str()),
                        LinkTarget::Expr(e) => self.lower_expr(e),
                    });
                }
                args
            }
            MacroArgs::CaseValues(args) => args.iter().map(|a| self.lower_case_arg(a)).collect(),
            other @ (MacroArgs::Switch(_)
            | MacroArgs::WidgetDef { .. }
            | MacroArgs::ForCStyle { .. }
            | MacroArgs::ForIn { .. }) => {
                self.unhandled(format!("`<<{}>>` with arguments {other:?}", mac.name));
                vec![]
            }
        }
    }
}

/// Result of translating a passage AST.
pub struct TranslateResult {
    /// The main passage function.
    pub func: Function,
    /// Widget definitions extracted from the passage (name, body, source).
    pub widgets: Vec<(String, Vec<Node>, String)>,
}

/// Returns `true` if `expr` is exactly the bare identifier `setup` — not a
/// `$setup` story var or a `_setup` temp var, just the SugarCube global object.
fn is_setup_ident(expr: &js::Expression<'_>) -> bool {
    matches!(expr, js::Expression::Identifier(id) if id.name.as_str() == "setup")
}

/// True if `s` is a single token that SugarCube's `parseArgs()` yields as a plain
/// string (a bareword): no quoting, no variable/expression syntax, not a number or
/// keyword literal.
fn is_plain_bareword(s: &str) -> bool {
    let s = s.trim();
    !s.is_empty()
        && !s.chars().any(|c| {
            c.is_whitespace()
                || matches!(
                    c,
                    '"' | '\'' | '`' | ',' | '[' | ']' | '(' | ')' | '{' | '}'
                )
        })
        && !s.starts_with(['$', '_'])
        && !s.starts_with("settings.")
        && !s.starts_with("setup.")
        && s.parse::<f64>().is_err()
        && !matches!(
            s,
            "null" | "undefined" | "true" | "false" | "NaN" | "Infinity" | "-Infinity"
        )
}

/// Collect the names of every `<<widget>>` defined in a passage AST.
pub fn collect_widget_names(nodes: &[Node], out: &mut Vec<String>) {
    for node in nodes {
        if let NodeKind::Macro(m) = &node.kind {
            if m.name == "widget" {
                for clause in &m.clauses {
                    if let MacroArgs::WidgetDef { name } = &clause.args {
                        out.push(name.clone());
                    }
                }
            }
            for clause in &m.clauses {
                collect_widget_names(&clause.body, out);
            }
        }
    }
}

/// Translate a parsed passage AST into an IR Function.
pub fn translate_passage(
    name: &str,
    ast: &PassageAst,
    widgets: &HashSet<String>,
    registry: &HashMap<String, FuncId>,
    type_vars: &TypeVarAllocator,
) -> Result<TranslateResult, CoreError> {
    let func_name = passage_func_name(name);
    let mut ctx = TranslateCtx::new(&func_name, &ast.source, registry, type_vars);
    ctx.known_widgets = widgets.clone();

    ctx.lower_nodes(&ast.body);

    // Terminate the function if not already terminated
    ctx.fb.ret(None);
    ctx.check()?;

    let widgets = std::mem::take(&mut ctx.widgets);
    Ok(TranslateResult {
        func: ctx.fb.build(),
        widgets,
    })
}

/// Translate a widget body into an IR Function.
pub fn translate_widget(
    name: &str,
    body: &[Node],
    source: &str,
    widgets: &HashSet<String>,
    registry: &HashMap<String, FuncId>,
    type_vars: &TypeVarAllocator,
) -> Result<Function, CoreError> {
    let func_name = format!("widget_{name}");
    let mut ctx = TranslateCtx::new(&func_name, source, registry, type_vars);
    ctx.known_widgets = widgets.clone();
    ctx.lower_nodes(body);
    ctx.fb.ret(None);
    ctx.check()?;

    Ok(ctx.fb.build())
}

/// Convert a passage name to a function name.
pub fn passage_func_name(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("passage_{sanitized}")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sugarcube::parser;

    /// The runtime registry of a module with the SugarCube primitives registered.
    fn test_registry() -> HashMap<String, FuncId> {
        let mut mb = reincarnate_core::ir::ModuleBuilder::new("test");
        crate::sugarcube::register_primitives(&mut mb).unwrap();
        mb.runtime_registry().clone()
    }

    /// The signature a SugarCube primitive is registered with.
    fn test_module_sig(name: &str) -> FunctionSig {
        let mut mb = reincarnate_core::ir::ModuleBuilder::new("test");
        crate::sugarcube::register_primitives(&mut mb).unwrap();
        let id = mb.runtime_registry()[name];
        mb.module_mut().functions[id].sig.clone()
    }

    /// Helper: parse a passage and translate it, returning the Function.
    fn translate(source: &str) -> Function {
        let ast = parser::parse(source);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let result = translate_passage(
            "test",
            &ast,
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new(),
        )
        .unwrap();
        result.func
    }

    #[test]
    fn plain_text_emits_output() {
        let func = translate("Hello world");
        assert!(!func.blocks.values().next().unwrap().insts.is_empty());
    }

    #[test]
    fn story_var_read() {
        let func = translate("<<print $name>>");
        let inst_count: usize = func.blocks.values().map(|b| b.insts.len()).sum();
        assert!(
            inst_count >= 2,
            "expected at least 2 instructions, got {inst_count}"
        );
    }

    #[test]
    fn temp_variables_are_refused() {
        for src in [
            "<<set _x to 42>>",
            "<<set _x to 42>><<print _x>>",
            "<<print _x>>",
            "<<for _i to 0; _i lt 10; _i to _i + 1>>item<</for>>",
            "<<run [1].forEach(function () { return _x; })>>",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate_passage(
                    "test",
                    &ast,
                    &HashSet::new(),
                    &test_registry(),
                    &TypeVarAllocator::new()
                )
                .is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    /// `clone` is refused: SugarCube's deep copy needs host operations the IR
    /// cannot express and a type-preserving signature the type system cannot declare.
    #[test]
    fn clone_is_refused() {
        for src in ["<<set $y to clone $x>>", "<<set $y to clone($x)>>"] {
            let ast = parser::parse(src);
            match translate_passage(
                "test",
                &ast,
                &HashSet::new(),
                &test_registry(),
                &TypeVarAllocator::new(),
            ) {
                Ok(_) => panic!("expected a hard error for {src}"),
                Err(e) => assert!(
                    e.to_string().contains("`clone`"),
                    "expected the `clone` refusal for {src}, got: {e}"
                ),
            }
        }
    }

    /// `throw` is refused: the IR has no raise, so statements after it would still run.
    #[test]
    fn throw_is_refused() {
        let ast = parser::parse("<<run throw new Error('x')>>");
        match translate_passage(
            "test",
            &ast,
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new(),
        ) {
            Ok(_) => panic!("expected a hard error for `throw`"),
            Err(e) => assert!(
                e.to_string().contains("`throw`"),
                "expected the `throw` refusal, got: {e}"
            ),
        }
    }

    /// The core builtins called by the translated function, in order, with the
    /// result type of each call.
    fn calls(func: &Function, module_names: &HashMap<FuncId, String>) -> Vec<(String, Type)> {
        func.insts
            .values()
            .filter_map(|inst| match &inst.op {
                reincarnate_core::ir::Op::Call { func: f, .. } => Some((
                    module_names[f].clone(),
                    func.value_types[inst.result.unwrap()].clone(),
                )),
                _ => None,
            })
            .collect()
    }

    fn registry_names() -> HashMap<FuncId, String> {
        test_registry()
            .into_iter()
            .map(|(name, id)| (id, name))
            .collect()
    }

    /// The result types of the calls to `system.method`, in order.
    fn syscall_types(func: &Function, method: &str) -> Vec<Type> {
        use reincarnate_core::ir::Op;
        func.insts
            .values()
            .filter(|i| matches!(&i.op, Op::SystemCall { method: m, .. } if m == method))
            .map(|i| func.value_types[i.result.unwrap()].clone())
            .collect()
    }

    /// What the entry block reads, writes and calls, in order.
    fn evaluation(func: &Function) -> Vec<String> {
        use reincarnate_core::ir::Op;
        let name = |v: &ValueId| {
            func.insts
                .values()
                .find(|i| i.result == Some(*v))
                .and_then(|i| match &i.op {
                    Op::Const(Constant::String(s)) => Some(s.clone()),
                    _ => None,
                })
                .unwrap_or_default()
        };
        func.blocks[func.entry]
            .insts
            .iter()
            .filter_map(|&i| match &func.insts[i].op {
                Op::SystemCall {
                    system,
                    method,
                    args,
                } if system == "SugarCube.State" => Some(format!("{method} ${}", name(&args[0]))),
                Op::GetField { field, .. } => Some(format!("get .{field}")),
                Op::SetField { field, .. } => Some(format!("set .{field}")),
                Op::GetIndex { .. } => Some("get []".into()),
                Op::SetIndex { .. } => Some("set []".into()),
                Op::MethodCall { method, .. } => Some(format!("call .{method}")),
                Op::CallIndirect { .. } => Some("call".into()),
                _ => None,
            })
            .collect()
    }

    fn refusal(source: &str) -> String {
        match translate_passage(
            "test",
            &parser::parse(source),
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new(),
        ) {
            Ok(_) => panic!("expected a refusal of {source}"),
            Err(e) => e.to_string(),
        }
    }

    /// ECMA-262 `EvaluateCall` and `AssignmentExpression`; the values agree with
    /// SugarCube 2.31.1 and 2.36.1.
    #[test]
    fn operands_are_evaluated_from_left_to_right() {
        for (source, order) in [
            ("<<run $f($x)>>", &["get $f", "get $x", "call"] as &[&str]),
            ("<<run $o.m($x)>>", &["get $o", "get $x", "call .m"]),
            ("<<run ($o.m)($x)>>", &["get $o", "get $x", "call .m"]),
            (
                "<<run $n += $f()>>",
                &["get $n", "get $f", "call", "set $n"],
            ),
            (
                "<<run $o.n += $f()>>",
                &["get $o", "get .n", "get $f", "call", "set .n"],
            ),
            (
                "<<run $o.n = $f()>>",
                &["get $o", "get $f", "call", "set .n"],
            ),
        ] {
            assert_eq!(evaluation(&translate(source)), order, "{source}");
        }
    }

    /// The emitted call would read `m` after the statements of its arguments.
    #[test]
    fn a_method_read_before_statements_is_refused() {
        let error = refusal("<<run $o.m($n gt 3 ? $f() : 2)>>");
        assert!(error.contains("side effects"), "{error}");
        translate("<<run $o.m($n gt 3 ? 1 : 2)>>");
    }

    /// The object and the index of the target are evaluated once.
    #[test]
    fn an_assignment_target_is_evaluated_once() {
        for source in ["<<run $a[$f()] += 1>>", "<<run $a[$f()]++>>"] {
            assert_eq!(
                evaluation(&translate(source)),
                ["get $a", "get $f", "call", "get []", "set []"],
                "{source}"
            );
        }
    }

    /// ECMA-262 `UpdateExpression`: the operand goes through `ToNumeric`, and a
    /// postfix operator gives that value.
    #[test]
    fn an_update_converts_its_operand() {
        let func = translate("<<run $x++>>");
        assert!(matches!(
            syscall_types(&func, "to_numeric")[..],
            [Type::InferVar(_)]
        ));
        for expr in ["$x++", "--$x"] {
            assert!(matches!(printed_type(expr), Type::InferVar(_)), "{expr}");
        }
    }

    #[test]
    fn known_primitives_are_converted_for_arithmetic() {
        use reincarnate_core::ir::{CastKind, Op};
        for (expr, conversions) in [
            ("$x - \"5\"", 1),
            ("true * null", 2),
            ("-\"3\"", 1),
            ("1 + true", 1),
            ("\"a\" + true", 0),
            ("$x + 1", 0),
            ("$x * 2", 0),
        ] {
            let func = translate(&format!("<<print {expr}>>"));
            let found = func
                .insts
                .values()
                .filter(|i| matches!(i.op, Op::Cast(_, Type::Float(64), CastKind::Coerce)))
                .count();
            assert_eq!(found, conversions, "{expr}");
        }
    }

    /// The type of the value a passage that prints one expression prints.
    fn printed_type(expr: &str) -> Type {
        use reincarnate_core::ir::Op;
        let func = translate(&format!("<<print {expr}>>"));
        let printed = func
            .insts
            .values()
            .find_map(|i| match &i.op {
                Op::SystemCall { system, args, .. } if system == "SugarCube.Output" => {
                    args.last().copied()
                }
                _ => None,
            })
            .expect("a print");
        func.value_types[printed].clone()
    }

    /// `-`, `*`, `/`, `%`, `**` and unary `-` (ECMA-262
    /// `ApplyStringOrNumericBinaryOperator`): a BigInt result needs every operand
    /// to be a BigInt.
    #[test]
    fn arithmetic_is_a_number_unless_every_operand_may_be_a_bigint() {
        for expr in [
            "$x - 1",
            "2 * $x",
            "$x / \"2\"",
            "$x % 2",
            "$x ** 2",
            "null - $x",
            "-(\"3\")",
            "-(+$x)",
        ] {
            assert_eq!(printed_type(expr), Type::Float(64), "{expr}");
        }
        for expr in ["$x - $y", "$x * $y", "-$x"] {
            assert!(matches!(printed_type(expr), Type::InferVar(_)), "{expr}");
        }
    }

    /// `+` (ECMA-262 `ApplyStringOrNumericBinaryOperator`, steps 1-2).
    #[test]
    fn addition_concatenates_a_string_and_adds_known_numbers() {
        assert_eq!(printed_type("$x + \" gold\""), Type::String);
        assert_eq!(printed_type("1 + true"), Type::Float(64));
        assert_eq!(printed_type("null + 1"), Type::Float(64));
        // `$x` may be a string.
        assert!(matches!(printed_type("$x + 1"), Type::InferVar(_)));
        // The result of `+=` and `-=`.
        let func = translate("<<set $x += \"a\">><<set $x -= 1>>");
        assert_eq!(syscall_types(&func, "add"), [Type::String]);
        assert_eq!(syscall_types(&func, "sub"), [Type::Float(64)]);
    }

    /// The result of a bitwise operator does not depend on its operands' types.
    #[test]
    fn bitwise_results_are_integers() {
        for expr in ["$x | 0", "\"5\" | 0", "1.5 & $x", "~$x", "true ^ 1"] {
            assert_eq!(printed_type(expr), Type::Int(32), "{expr}");
        }
    }

    #[test]
    fn a_conditional_has_the_type_of_its_branches() {
        assert_eq!(printed_type("($x ? \"a\" : \"b\")"), Type::String);
        assert_eq!(
            printed_type("($x ? \"a\" : 1)"),
            Type::Union(vec![Type::String, Type::Float(64)])
        );
        assert_eq!(
            printed_type("($x ? \"a\" : null)"),
            Type::Option(Box::new(Type::String))
        );
        assert!(matches!(
            printed_type("($x ? \"a\" : $y)"),
            Type::InferVar(_)
        ));
    }

    #[test]
    fn a_logical_operator_has_the_type_its_operands_share() {
        assert_eq!(printed_type("($x gt 1 and $y gt 1)"), Type::Bool);
        // `$z` is unknown.
        assert!(matches!(printed_type("($x gt 1 or $z)"), Type::InferVar(_)));
        // `false` or a string: no IR type is only `false`.
        assert!(matches!(
            printed_type("($x gt 1 and \"a\")"),
            Type::InferVar(_)
        ));
    }

    #[test]
    fn calls_of_built_ins_have_their_result_types() {
        for (expr, ty) in [
            ("Math.floor($x)", Type::Float(64)),
            ("parseInt($x)", Type::Float(64)),
            ("visited()", Type::Float(64)),
            ("isNaN($x)", Type::Bool),
            ("String($x)", Type::String),
            ("[1, 2].includes($x)", Type::Bool),
            ("[1, 2].length", Type::Float(64)),
            ("\"a\".concat($x)", Type::String),
            ("Number($x).toFixed(2)", Type::String),
        ] {
            assert_eq!(printed_type(expr), ty, "{expr}");
        }
        // The receiver, or the element, is unknown.
        for expr in ["$x.includes(1)", "$x.length", "[1, 2].pop()"] {
            assert!(matches!(printed_type(expr), Type::InferVar(_)), "{expr}");
        }
    }

    #[test]
    fn ushr_and_ushr_assign_call_lshr_i32_returning_uint32() {
        for src in ["<<set $y to ($x >>> 1)>>", "<<set ($y >>>= 1)>>"] {
            let func = translate(src);
            let lshr: Vec<_> = calls(&func, &registry_names())
                .into_iter()
                .filter(|(n, _)| n == "lshr_i32")
                .collect();
            assert_eq!(
                lshr,
                vec![("lshr_i32".to_string(), Type::UInt(32))],
                "{src}"
            );
        }
    }

    /// `instanceof` calls the registered `instanceof_val` primitive and yields a `Bool`.
    #[test]
    fn instanceof_calls_the_registered_primitive() {
        let func = translate("<<set $y to $x instanceof $z>>");
        let found: Vec<_> = calls(&func, &registry_names())
            .into_iter()
            .filter(|(n, _)| n == "instanceof_val")
            .collect();
        assert_eq!(found, vec![("instanceof_val".to_string(), Type::Bool)]);
        let sig = &test_module_sig("instanceof_val");
        assert_eq!(sig.params, vec![Type::Value, Type::Value]);
        assert_eq!(sig.return_ty, Type::Bool);
    }

    #[test]
    fn if_else_creates_blocks() {
        let func = translate("<<if $x>>yes<<else>>no<</if>>");
        assert!(
            func.blocks.len() >= 3,
            "expected at least 3 blocks, got {}",
            func.blocks.len()
        );
    }

    #[test]
    fn link_produces_syscall() {
        let func = translate("[[Go somewhere|destination]]");
        let inst_count: usize = func.blocks.values().map(|b| b.insts.len()).sum();
        assert!(inst_count >= 1, "expected at least 1 instruction for link");
    }

    #[test]
    fn for_loop_creates_blocks() {
        let func = translate("<<for $i to 0; $i lt 10; $i to $i + 1>>item<</for>>");
        assert!(
            func.blocks.len() >= 4,
            "expected at least 4 blocks, got {}",
            func.blocks.len()
        );
    }

    #[test]
    fn widget_extraction() {
        let source = "<<widget \"myWidget\">>body<</widget>>";
        let ast = parser::parse(source);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        assert_eq!(ast.body.len(), 1, "expected 1 node, got: {:#?}", ast.body);
        if let NodeKind::Macro(m) = &ast.body[0].kind {
            assert_eq!(m.name, "widget");
            assert!(!m.clauses.is_empty(), "expected clauses");
            assert!(
                matches!(&m.clauses[0].args, MacroArgs::WidgetDef { name } if name == "myWidget"),
                "unexpected clause args: {:?}",
                m.clauses[0].args
            );
        } else {
            panic!("expected Macro node, got: {:?}", ast.body[0].kind);
        }
        let result = translate_passage(
            "test",
            &ast,
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new(),
        )
        .unwrap();
        assert_eq!(result.widgets.len(), 1);
        assert_eq!(result.widgets[0].0, "myWidget");
    }

    #[test]
    fn arrow_functions_are_refused() {
        for source in [
            "<<run [1,2].forEach((x) => x + 1)>>",
            "<<run [1,2].forEach(x => x + 1)>>",
        ] {
            let ast = parser::parse(source);
            assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
            assert!(
                translate_passage(
                    "test",
                    &ast,
                    &HashSet::new(),
                    &test_registry(),
                    &TypeVarAllocator::new()
                )
                .is_err(),
                "expected a hard error for {source}"
            );
        }
    }

    #[test]
    fn passage_func_name_sanitization() {
        assert_eq!(passage_func_name("Start"), "passage_Start");
        assert_eq!(passage_func_name("My Passage"), "passage_My_Passage");
        assert_eq!(passage_func_name("a-b.c"), "passage_a_b_c");
    }

    #[test]
    fn undefined_is_an_error() {
        let ast = parser::parse("<<set $x to undefined>>");
        assert!(translate_passage(
            "test",
            &ast,
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new()
        )
        .is_err());
    }

    #[test]
    fn capture_next_option_script_break_are_errors() {
        for src in [
            "<<capture _i>>x<</capture>>",
            "<<timed 1s>>a<<next 2s>>b<</timed>>",
            "<<listbox \"$x\">><<option \"a\">><</listbox>>",
            "<<script>>var x = 1;<</script>>",
            "<<for _i to 0; _i lt 3; _i to _i + 1>><<break>><</for>>",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate_passage(
                    "test",
                    &ast,
                    &HashSet::new(),
                    &test_registry(),
                    &TypeVarAllocator::new()
                )
                .is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn unknown_macro_is_an_error_unless_widget_is_defined() {
        let ast = parser::parse("<<mystery>>");
        assert!(translate_passage(
            "test",
            &ast,
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new()
        )
        .is_err());
        let widgets: HashSet<String> = ["mystery".to_string()].into();
        assert!(translate_passage(
            "test",
            &ast,
            &widgets,
            &test_registry(),
            &TypeVarAllocator::new()
        )
        .is_ok());
    }

    #[test]
    fn widget_call_with_content_block_is_an_error() {
        let ast = parser::parse("<<mystery>>body<</mystery>>");
        let widgets: HashSet<String> = ["mystery".to_string()].into();
        assert!(translate_passage(
            "test",
            &ast,
            &widgets,
            &test_registry(),
            &TypeVarAllocator::new()
        )
        .is_err());
    }

    #[test]
    fn unlisted_globals_are_errors() {
        for src in [
            "<<run window.x = 1>>",
            "<<run Macro.get(\"a\")>>",
            "<<print globalThis>>",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate_passage(
                    "test",
                    &ast,
                    &HashSet::new(),
                    &test_registry(),
                    &TypeVarAllocator::new()
                )
                .is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn deferred_body_with_macro_is_an_error() {
        let ast = parser::parse("<<link \"go\">><<set $x to 1>><</link>>");
        assert!(translate_passage(
            "test",
            &ast,
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new()
        )
        .is_err());
        let ast = parser::parse("<<link \"go\">>plain text<</link>>");
        assert!(translate_passage(
            "test",
            &ast,
            &HashSet::new(),
            &test_registry(),
            &TypeVarAllocator::new()
        )
        .is_ok());
    }

    #[test]
    fn unprovable_text_is_an_error() {
        for src in ["don't", "a //b// c", "<<for _i range [1, 2]>>x<</for>>"] {
            let ast = parser::parse(src);
            assert!(
                translate_passage(
                    "test",
                    &ast,
                    &HashSet::new(),
                    &test_registry(),
                    &TypeVarAllocator::new()
                )
                .is_err(),
                "expected a hard error for {src}"
            );
        }
    }
}
