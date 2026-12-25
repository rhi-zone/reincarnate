//! SugarCube AST → reincarnate-core IR translation.
//!
//! Translates parsed SugarCube passage ASTs into IR `Function`s. Each passage
//! becomes a free function (`passage_<name>()`), and widget definitions become
//! separate callable functions.
//!
//! Each function receives the runtime (`_rt`); what it calls is listed in
//! `runtime_fns`.

use std::collections::HashSet;

use oxc_allocator::Allocator;
use oxc_ast::ast as js;
use oxc_parser::Parser as OxcParser;
use oxc_span::{GetSpan, SourceType};

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{
    BlockId, CmpKind, Constant, Function, FunctionBuilder, FunctionSig, ModuleBuilder, Type,
    ValueId, Visibility,
};

use super::ast::*;
use super::preprocess::{self, Preprocessed};
use super::runtime_fns::{self as functions, FUNCTIONS, RUNTIME};
use super::types;
use crate::runtime_fns::{self, ir_type};

/// The globals a passage may name.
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

/// What the translation of a passage takes from the story it is in.
pub struct StoryContext {
    /// Names of the `<<widget>>`s defined anywhere in the story.
    pub widgets: HashSet<String>,
    /// Names of the passages.
    pub passages: HashSet<String>,
}

/// Translation context for a single passage/widget function.
struct TranslateCtx<'a> {
    mb: &'a mut ModuleBuilder,
    story: &'a StoryContext,
    /// The runtime, which the function receives.
    rt: ValueId,
    /// The IR function builder.
    fb: FunctionBuilder,
    /// Whether we're inside a `<<silently>>` block.
    suppress_output: bool,
    /// Extracted widget definitions (name, body nodes, source) accumulated during translation.
    widgets: Vec<(String, Vec<Node>, String)>,
    /// The passage/widget function name (for diagnostic messages).
    func_name: String,
    /// The full passage source text (for slicing Expr byte ranges).
    source: String,
    /// Constructs this translator does not implement, one message each. Any entry
    /// makes translation of the enclosing function fail.
    errors: Vec<String>,
    /// The first error of the IR builder. `check` returns it as is, ahead of `errors`.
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

/// Whether the text of a link or the name of a passage that does not exist is what
/// SugarCube shows for it. It evaluates the text as TwineScript, and shows the text itself
/// if that throws or gives something else than a string or a number
/// (`Wikifier.helpers.evalText`).
///
/// It is if the text does not parse, and if it is one name that starts with a capital
/// letter: no property of the global object with such a name is a string, or a number that
/// is written otherwise. (`name` and `length`, for example, are properties of the window.)
fn evaluates_to_itself(text: &str) -> bool {
    let is_name = text.starts_with(|c: char| c.is_ascii_uppercase())
        && text.chars().all(|c| c.is_ascii_alphanumeric());
    let js = preprocess::preprocess(text).js;
    let allocator = Allocator::default();
    is_name
        || !OxcParser::new(&allocator, &js, SourceType::cjs())
            .parse()
            .errors
            .is_empty()
}

impl<'a> TranslateCtx<'a> {
    fn new(name: &str, source: &str, story: &'a StoryContext, mb: &'a mut ModuleBuilder) -> Self {
        let sig = FunctionSig {
            params: vec![ir_type(mb, RUNTIME)],
            return_ty: Type::Void,
            defaults: vec![],
            has_rest_param: false,
        };
        let mut fb = FunctionBuilder::new(name, sig, Visibility::Public, mb.type_vars());
        let rt = fb.param(0);
        fb.name_value(rt, "_rt".to_string());
        Self {
            mb,
            story,
            rt,
            fb,
            suppress_output: false,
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

    /// Call the function `name` of [`FUNCTIONS`]; see [`runtime_fns::call`]. An error is
    /// recorded, and the returned value is a placeholder that is never emitted.
    fn call(&mut self, name: &str, args: &[ValueId], known: Option<Type>) -> ValueId {
        match runtime_fns::call(self.mb, &mut self.fb, FUNCTIONS, name, args, known) {
            Ok(v) => v,
            Err(e) => {
                self.record_core_error(e);
                self.fb.const_null()
            }
        }
    }

    /// Call a function of the runtime object.
    fn runtime(&mut self, name: &str, args: &[ValueId]) -> ValueId {
        let args: Vec<ValueId> = std::iter::once(self.rt)
            .chain(args.iter().copied())
            .collect();
        self.call(name, &args, None)
    }

    // ── Output helpers ─────────────────────────────────────────────────

    fn emit_text(&mut self, text: &str) {
        if self.suppress_output {
            return;
        }
        let s = self.fb.const_string(text);
        self.runtime("output_text", &[s]);
    }

    fn emit_print(&mut self, value: ValueId) {
        if self.suppress_output {
            return;
        }
        let name = match self.fb.value_type(value) {
            Type::Float(64) | Type::Bool => "output_print",
            _ => "output_print_markup",
        };
        self.runtime(name, &[value]);
    }

    /// `attrs` are names and values.
    fn element_args(&mut self, tag: &str, attrs: &[(String, String)]) -> Vec<ValueId> {
        std::iter::once(tag)
            .chain(
                attrs
                    .iter()
                    .flat_map(|(name, value)| [name.as_str(), value]),
            )
            .map(|s| self.fb.const_string(s))
            .collect()
    }

    fn emit_dynamic_attrs(&mut self, dynamic_attrs: &[(String, String)]) {
        if dynamic_attrs.is_empty() {
            return;
        }
        for (attr_name, expr_str) in dynamic_attrs {
            let val = self.lower_raw_expr_str(expr_str);
            let name_val = self.fb.const_string(attr_name);
            self.runtime("output_set_attribute", &[name_val, val]);
        }
    }

    fn emit_line_break(&mut self) {
        if !self.suppress_output {
            self.runtime("output_break", &[]);
        }
    }

    // ── setup object helpers ────────────────────────────────────────────

    /// Read `setup.field`.
    fn setup_get(&mut self, field: &str) -> ValueId {
        let n = self.fb.const_string(field);
        self.runtime("setup_get", &[n])
    }

    /// Write `setup.field = value`.
    fn setup_set(&mut self, field: &str, value: ValueId) {
        let n = self.fb.const_string(field);
        self.runtime("setup_set", &[n, value]);
    }

    /// The value of a global. A name that is not in [`RUNTIME_GLOBALS`] (`window`,
    /// `globalThis`, `Function`, `Macro`, ...) could reach arbitrary state the translation
    /// does not model.
    fn global_value(&mut self, name: &str) -> ValueId {
        if !RUNTIME_GLOBALS.contains(&name) {
            return self.unhandled(format!("global identifier `{name}`"));
        }
        let n = self.fb.const_string(name);
        self.call("js_global", &[n], None)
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
    fn numeric(&mut self, value: ValueId) -> ValueId {
        match types::to_numeric(&self.operand(value)) {
            types::Numeric::Number => value,
            types::Numeric::Converted => self.converted_to_number(value),
            types::Numeric::Unknown => self.call("js_to_numeric", &[value], None),
        }
    }

    /// ECMA-262 `ToNumber` of a primitive.
    fn converted_to_number(&mut self, value: ValueId) -> ValueId {
        if self.fb.value_type(value) == Type::String {
            self.call("js_string_to_number", &[value], None)
        } else {
            self.fb.coerce(value, Type::Float(64))
        }
    }

    /// The operand of an operator that applies `ToNumeric`, as a `Float(64)` if its type
    /// says that it is a primitive.
    fn known_number(&mut self, value: ValueId) -> ValueId {
        match types::to_numeric(&self.operand(value)) {
            types::Numeric::Number if self.fb.value_type(value) == Type::Float(64) => value,
            types::Numeric::Number | types::Numeric::Converted => self.converted_to_number(value),
            types::Numeric::Unknown => value,
        }
    }

    /// Whether the value is a primitive the IR can convert to a String.
    fn is_primitive(&self, value: ValueId) -> bool {
        matches!(
            self.fb.value_type(value),
            Type::Float(64) | Type::Bool | Type::String
        )
    }

    /// ECMA-262 `ToString` of a primitive.
    fn primitive_to_string(&mut self, value: ValueId) -> ValueId {
        if self.fb.value_type(value) == Type::String {
            value
        } else {
            self.call("js_primitive_to_string", &[value], None)
        }
    }

    /// A JavaScript arithmetic operator other than `+`: the function `numbers` of two
    /// numbers, or `any` of operands of unknown types.
    fn arithmetic(&mut self, numbers: &str, any: &str, lhs: ValueId, rhs: ValueId) -> ValueId {
        let ty = types::arithmetic(&self.operand(lhs), &self.operand(rhs));
        let lhs = self.known_number(lhs);
        let rhs = self.known_number(rhs);
        let number = Type::Float(64);
        if self.fb.value_type(lhs) == number && self.fb.value_type(rhs) == number {
            self.call(numbers, &[lhs, rhs], Some(number))
        } else {
            self.call(any, &[lhs, rhs], ty)
        }
    }

    /// The JavaScript `+` operator.
    fn addition(&mut self, lhs: ValueId, rhs: ValueId) -> ValueId {
        let ty = types::addition(&self.operand(lhs), &self.operand(rhs));
        // Of the primitives, only a String makes `+` a concatenation.
        if ty == Some(Type::Float(64)) {
            return self.arithmetic("add_f64", "js_add", lhs, rhs);
        }
        if ty == Some(Type::String) && self.is_primitive(lhs) && self.is_primitive(rhs) {
            let lhs = self.primitive_to_string(lhs);
            let rhs = self.primitive_to_string(rhs);
            return self.call("concat_str", &[lhs, rhs], ty);
        }
        self.call("js_add", &[lhs, rhs], ty)
    }

    /// The JavaScript `==` operator, which is `===` for operands of one primitive type.
    fn loosely_equal(&mut self, kind: CmpKind, any: &str, lhs: ValueId, rhs: ValueId) -> ValueId {
        if self.is_primitive(lhs) && self.fb.value_type(lhs) == self.fb.value_type(rhs) {
            self.fb.cmp(kind, lhs, rhs)
        } else {
            self.call(any, &[lhs, rhs], None)
        }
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
        // A BigInt with a Number throws, so one operand that is none settles it.
        if types::arithmetic(&self.operand(lhs), &self.operand(rhs)).is_none() {
            return self.unhandled(
                "bitwise operator with operands of unknown types: two BigInts give a BigInt, not \
                 an Int32",
            );
        }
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
        if name == "length" && self.fb.value_type(obj) == Type::String {
            let length = self.call("string_length_str", &[obj], Some(Type::Int(32)));
            return self.fb.coerce(length, Type::Float(64));
        }
        let ty = types::property(&self.fb.value_type(obj), name);
        let ty = self.type_or_var(ty);
        self.fb.get_field(obj, name, ty)
    }

    /// Lower a call as JavaScript evaluates it: the object of the callee, then the
    /// arguments, then the call.
    ///
    /// A function that reads `this` needs the object of its callee. The IR has no call that
    /// passes one, so a method is called only if the type of the object, or the global it
    /// is, says which function it is.
    fn lower_oxc_call(&mut self, call: &js::CallExpression<'_>, pp: &Preprocessed) -> ValueId {
        const NO_THIS: &str = "the function is not known, and the IR has no call of a function \
                               value with a `this`";
        let mut callee = &call.callee;
        while let js::Expression::ParenthesizedExpression(paren) = callee {
            callee = &paren.expression;
        }
        let global = |expr: &js::Expression<'_>| match expr {
            js::Expression::Identifier(ident) if RUNTIME_GLOBALS.contains(&ident.name.as_str()) => {
                Some(ident.name.to_string())
            }
            _ => None,
        };
        let (function, mut args) = match callee {
            js::Expression::StaticMemberExpression(mem) if !mem.optional => {
                let name = mem.property.name.as_str();
                if let Some(global) = global(&mem.object) {
                    let Some(function) = functions::global_method(&global, name) else {
                        return self.unhandled(format!("call of `{global}.{name}`"));
                    };
                    (function, vec![])
                } else {
                    if is_setup_ident(&mem.object) {
                        return self.unhandled(format!("call of `setup.{name}`: {NO_THIS}"));
                    }
                    let object = self.lower_oxc_expr(&mem.object, pp);
                    let ty = self.fb.value_type(object);
                    let Some(function) = functions::method(&ty, name) else {
                        return self.unhandled(format!("call of the method `{name}`: {NO_THIS}"));
                    };
                    (function, vec![object])
                }
            }
            js::Expression::ComputedMemberExpression(_) => {
                return self.unhandled(format!("call of a computed method: {NO_THIS}"));
            }
            _ => {
                let args = |ctx: &mut Self| ctx.lower_oxc_arguments(&call.arguments, pp);
                let Some(name) = global(callee) else {
                    let function = self.lower_oxc_expr(callee, pp);
                    let args = args(self);
                    let ty = self.fb.fresh_var();
                    return self.fb.call_indirect(function, &args, ty);
                };
                match (name.as_str(), functions::global_function(&name)) {
                    (_, Some(function)) => (function, vec![]),
                    ("visited", _) => ("visited", vec![self.rt]),
                    ("Number" | "String", _) => {
                        let args = args(self);
                        return self.convert(&name, &args);
                    }
                    _ => return self.unhandled(format!("call of the global `{name}`")),
                }
            }
        };
        if call.arguments.iter().any(|a| a.is_spread()) {
            return self.unhandled("spread argument of a built-in function");
        }
        args.extend(self.lower_oxc_arguments(&call.arguments, pp));
        self.call(function, &args, None)
    }

    /// `Number(value)` or `String(value)`.
    fn convert(&mut self, global: &str, args: &[ValueId]) -> ValueId {
        let &[value] = args else {
            return self.unhandled(format!("`{global}` with {} arguments", args.len()));
        };
        match global {
            "Number" if self.is_primitive(value) => self.known_number(value),
            "Number" => self.call("global_number", &[value], None),
            _ if self.is_primitive(value) => self.primitive_to_string(value),
            _ => self.call("global_string", &[value], None),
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
    fn lower_expr(&mut self, expr: &Expr) -> ValueId {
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
                let pattern = self.fb.const_string(lit.regex.pattern.text.as_str());
                let flags = self.fb.const_string(lit.regex.flags.to_string());
                self.call("js_regexp", &[pattern, flags], None)
            }
            js::Expression::TemplateLiteral(tl) => self.lower_template_literal(tl, pp),
            js::Expression::Identifier(ident) => {
                let name = ident.name.as_str();
                // Check SugarCube variable sigils
                if let Some(var_name) = name.strip_prefix('$') {
                    let n = self.fb.const_string(var_name);
                    return self.runtime("state_get", &[n]);
                }
                if let Some(stripped) = name.strip_prefix('_') {
                    // Temp variable (only if followed by alphanumeric, which the
                    // identifier always is since _ alone isn't a SugarCube var)
                    if !stripped.is_empty() {
                        return self.refuse_temp(stripped);
                    }
                }
                if name == "undefined" {
                    return self.unhandled(
                        "`undefined` (the IR has no undefined constant; null is a different value)",
                    );
                }
                self.global_value(name)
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
                self.call("js_new", &all_args, None)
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
            js::Expression::ChainExpression(_) => self.unhandled(
                "optional chaining (`a?.b`): it gives `undefined`, which the IR has no constant for",
            ),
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
                return self.call("js_is_defined", &[val], None);
            }
            if pp.ndef_positions.contains(&expr_start) {
                let val = self.lower_oxc_expr(&unary.argument, pp);
                return self.call("js_is_undefined", &[val], None);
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
                let val = self.known_number(val);
                match ty {
                    Some(_) => self.call("neg_f64", &[val], ty),
                    None => self.call("js_neg", &[val], None),
                }
            }
            js::UnaryOperator::UnaryPlus => self.converted_to_number(val),
            js::UnaryOperator::LogicalNot => self.fb.not(val),
            js::UnaryOperator::BitwiseNot => {
                if types::negation(&self.operand(val)).is_none() {
                    return self.unhandled(
                        "`~` with an operand of unknown type: a BigInt gives a BigInt, not an Int32",
                    );
                }
                let val = self.int32_operand(val);
                self.fb.bit_not(val)
            }
            js::UnaryOperator::Typeof => self.call("js_typeof", &[val], None),
            js::UnaryOperator::Void => self
                .unhandled("`void` (the IR has no undefined constant; null is a different value)"),
            js::UnaryOperator::Delete => self.unhandled(
                "`delete` (it removes a property, and the IR has only the value it read)",
            ),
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
                self.runtime("state_get", &[n])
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
                self.runtime("state_set", &[n, value]);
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
        let val = self.numeric(val);
        let one = self.fb.const_float(1.0);
        let (numbers, any) = match update.operator {
            js::UpdateOperator::Increment => ("add_f64", "js_add"),
            js::UpdateOperator::Decrement => ("sub_f64", "js_sub"),
        };
        // A BigInt is added a BigInt, so the result is what an unknown operand is.
        let new_val = match self.fb.value_type(val) {
            unknown @ Type::InferVar(_) => self.call(any, &[val, one], Some(unknown)),
            _ => self.arithmetic(numbers, any, val, one),
        };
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
            js::BinaryOperator::Addition => self.addition(lhs, rhs),
            js::BinaryOperator::Subtraction => self.arithmetic("sub_f64", "js_sub", lhs, rhs),
            js::BinaryOperator::Multiplication => self.arithmetic("mul_f64", "js_mul", lhs, rhs),
            js::BinaryOperator::Division => self.arithmetic("div_f64", "js_div", lhs, rhs),
            js::BinaryOperator::Remainder => self.arithmetic("rem_f64", "js_rem", lhs, rhs),
            js::BinaryOperator::Exponential => self.arithmetic("pow_f64", "js_pow", lhs, rhs),
            js::BinaryOperator::Equality => {
                self.loosely_equal(CmpKind::Eq, "js_loose_eq", lhs, rhs)
            }
            js::BinaryOperator::Inequality => {
                self.loosely_equal(CmpKind::Ne, "js_loose_ne", lhs, rhs)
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
            js::BinaryOperator::In => self.call("js_in", &[lhs, rhs], None),
            js::BinaryOperator::Instanceof => self.call("instanceof_val", &[lhs, rhs], None),
        }
    }

    fn lower_oxc_logical(&mut self, log: &js::LogicalExpression<'_>, pp: &Preprocessed) -> ValueId {
        let lhs = self.lower_oxc_expr(&log.left, pp);
        // `??` tests the left operand for null; `&&` and `||` test its truth.
        let cond = match log.operator {
            js::LogicalOperator::And | js::LogicalOperator::Or => lhs,
            js::LogicalOperator::Coalesce => self.call("js_is_nullish", &[lhs], None),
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
            js::AssignmentOperator::Addition => self.addition(lhs, rhs),
            js::AssignmentOperator::Subtraction => self.arithmetic("sub_f64", "js_sub", lhs, rhs),
            js::AssignmentOperator::Multiplication => {
                self.arithmetic("mul_f64", "js_mul", lhs, rhs)
            }
            js::AssignmentOperator::Division => self.arithmetic("div_f64", "js_div", lhs, rhs),
            js::AssignmentOperator::Remainder => self.arithmetic("rem_f64", "js_rem", lhs, rhs),
            js::AssignmentOperator::Exponential => self.arithmetic("pow_f64", "js_pow", lhs, rhs),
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
                    Some(acc) => self.call("concat_str", &[acc, s], Some(Type::String)),
                    None => s,
                });
            }
            // Expression part (if not the last quasi)
            if i < tl.expressions.len() {
                let val = self.lower_oxc_expr(&tl.expressions[i], pp);
                let str_val = if self.is_primitive(val) {
                    self.primitive_to_string(val)
                } else {
                    self.call("js_to_string", &[val], None)
                };
                result = Some(match result {
                    Some(acc) => self.call("concat_str", &[acc, str_val], Some(Type::String)),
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

    fn lower_node(&mut self, node: &Node) {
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
                let src_val = self.fb.const_string(src.as_str());
                let args = vec![src_val];
                if let Some(link_target) = link {
                    self.unhandled(format!(
                        "`[img[...][{link_target}]]` linked image (the runtime does not tell \
                         passage links from external links)"
                    ));
                }
                self.check_evaluated(src);
                if !self.suppress_output {
                    self.runtime("output_image", &args);
                }
            }
            NodeKind::Element {
                tag,
                attrs,
                dynamic_attrs,
                children,
            } => {
                if !self.suppress_output {
                    let args = self.element_args(tag, attrs);
                    let function = match children {
                        Some(_) => "output_open_element",
                        None => "output_void_element",
                    };
                    self.runtime(function, &args);
                    self.emit_dynamic_attrs(dynamic_attrs);
                }
                if let Some(children) = children {
                    self.lower_nodes(children);
                    if !self.suppress_output {
                        self.runtime("output_close_element", &[]);
                    }
                }
            }
            NodeKind::Unsupported(what) => {
                self.unhandled(what);
            }
            NodeKind::LineBreak => {
                self.emit_line_break();
            }
        }
    }

    fn lower_nodes(&mut self, nodes: &[Node]) {
        for node in nodes {
            self.lower_node(node);
        }
    }

    /// Bodies of deferred macros (`<<link>>`, `<<timed>>`, `<<repeat>>`, `<<type>>`,
    /// `<<done>>`) run later in SugarCube but are lowered inline, so they are only
    /// faithful when the body has no executable content.
    fn require_inert_body(&mut self, mac: &MacroNode) {
        fn executable(nodes: &[Node], found: &mut Vec<String>) {
            for node in nodes {
                match &node.kind {
                    NodeKind::Text(_)
                    | NodeKind::LineBreak
                    | NodeKind::Image { .. }
                    | NodeKind::Unsupported(_) => {}
                    NodeKind::Element {
                        dynamic_attrs,
                        children,
                        ..
                    } => {
                        for (name, value) in dynamic_attrs {
                            found.push(format!("`@{name}=\"{value}\"`"));
                        }
                        executable(children.as_deref().unwrap_or_default(), found);
                    }
                    NodeKind::Link(l)
                        if l.setter.is_none() && matches!(l.target, LinkTarget::Name(_)) => {}
                    NodeKind::Macro(m) => found.push(format!("`<<{}>>`", m.name)),
                    other => found.push(format!("{other:?}")),
                }
            }
        }
        let mut found = Vec::new();
        for clause in &mac.clauses {
            executable(&clause.body, &mut found);
        }
        for what in found {
            self.unhandled(format!(
                "{what} inside the deferred body of `<<{}>>` (the body runs later in SugarCube \
                 but is lowered inline)",
                mac.name
            ));
        }
        if mac.clauses.len() > 1 {
            self.unhandled(format!(
                "a child tag of `<<{}>>` (its delay would be lost)",
                mac.name
            ));
        }
    }

    /// Refuse a link text, or the name of a passage or an image, that SugarCube may replace
    /// with its value as TwineScript.
    fn check_evaluated(&mut self, text: &str) {
        if !self.story.passages.contains(text) && !evaluates_to_itself(text) {
            self.unhandled(format!(
                "`{text}` in link or image markup, which SugarCube evaluates as TwineScript"
            ));
        }
    }

    fn lower_link(&mut self, link: &LinkNode) {
        // SugarCube evaluates the text of a link as TwineScript unless it is left out and
        // the passage exists.
        if let LinkText::Plain(text) = &link.text {
            let is_name = matches!(&link.target, LinkTarget::Name(name)
                if name == text && self.story.passages.contains(name));
            if !is_name && !evaluates_to_itself(text) {
                self.unhandled(format!(
                    "link text `{text}`, which SugarCube evaluates as TwineScript"
                ));
            }
        }
        if let LinkTarget::Name(name) = &link.target {
            self.check_evaluated(name);
        }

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
        if link.setter.is_some() {
            self.unhandled("link setter (2.36 runs it against temporary variables captured when the link is created)");
            return;
        }

        let args = vec![text_val, target_val];

        if !self.suppress_output {
            self.runtime("output_link", &args);
        }
    }

    // ── Macro lowering ─────────────────────────────────────────────────

    /// Get the primary args from a macro. For block macros, args live in the
    /// first clause; for self-closing macros, they're in `mac.args` directly.
    fn primary_args<'m>(&self, mac: &'m MacroNode) -> &'m MacroArgs {
        if mac.clauses.is_empty() {
            &mac.args
        } else {
            &mac.clauses[0].args
        }
    }

    fn lower_macro(&mut self, mac: &MacroNode) {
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
            "nobr" => {
                // The parser reads the content as `<<nobr>>` changes it.
                for clause in &mac.clauses {
                    self.lower_nodes(&clause.body);
                }
            }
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
            name if self.story.widgets.contains(name) => {
                self.unhandled(format!(
                    "`<<{name}>>` widget call (a widget reads its arguments from `_args`, which \
                     the translation has no place for)"
                ));
            }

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
                self.runtime("state_unset", &[n]);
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

        // The header is told whether it starts the first iteration if the others show a line
        // break first.
        let breaks = !self.suppress_output && clauses.iter().any(|c| c.repeats_after_break);
        let (header_block, params) = if breaks {
            self.fb.create_block_with_params(&[Type::Bool])
        } else {
            (self.fb.create_block(), vec![])
        };
        let is_first = |ctx: &mut Self, first: bool| match breaks {
            true => vec![ctx.fb.const_bool(first)],
            false => vec![],
        };
        let body_block = self.fb.create_block();
        let latch_block = self.fb.create_block();
        let exit_block = self.fb.create_block();

        let first = is_first(self, true);
        if let Err(e) = self.fb.br(header_block, &first) {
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
        if let &[first] = &params[..] {
            let break_block = self.fb.create_block();
            let content_block = self.fb.create_block();
            if let Err(e) = self.fb.br_if(first, content_block, &[], break_block, &[]) {
                self.record_core_error(e);
            }
            self.fb.switch_to_block(break_block);
            self.emit_line_break();
            if let Err(e) = self.fb.br(content_block, &[]) {
                self.record_core_error(e);
            }
            self.fb.switch_to_block(content_block);
        }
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
        let first = is_first(self, false);
        if let Err(e) = self.fb.br(header_block, &first) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(exit_block);
    }

    fn lower_goto(&mut self, mac: &MacroNode) {
        match &mac.args {
            MacroArgs::Expr(expr) => {
                let target = self.lower_expr(expr);
                self.runtime("navigation_goto", &[target]);
            }
            MacroArgs::Raw(s) => {
                let target = self.fb.const_string(s.trim());
                self.runtime("navigation_goto", &[target]);
            }
            other => {
                self.unhandled(format!("`<<goto>>` with arguments {other:?}"));
            }
        }
    }

    fn lower_nav(&mut self, mac: &MacroNode) {
        let function = match mac.name.as_str() {
            "back" => "navigation_back",
            _ => "navigation_return",
        };
        match &mac.args {
            MacroArgs::Expr(expr) => {
                let val = self.lower_expr(expr);
                self.runtime(function, &[val]);
            }
            MacroArgs::Raw(s) if !s.trim().is_empty() => {
                let val = self.fb.const_string(s.trim());
                self.runtime(function, &[val]);
            }
            _ => {
                self.runtime(function, &[]);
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

        match passage_val {
            Some(passage) => self.runtime("output_passage_link_block_start", &[text_val, passage]),
            None => self.runtime("output_link_block_start", &[text_val]),
        };

        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }

        self.runtime("output_link_block_end", &[]);
    }

    fn lower_include(&mut self, mac: &MacroNode) {
        match &mac.args {
            MacroArgs::Expr(expr) => {
                let target = self.lower_expr(expr);
                self.runtime("navigation_include", &[target]);
            }
            MacroArgs::Raw(s) if !s.trim().is_empty() => {
                let target = self.fb.const_string(s.trim());
                self.runtime("navigation_include", &[target]);
            }
            other => {
                self.unhandled(format!("`<<include>>` with arguments {other:?}"));
            }
        }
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
        let function = match mac.name.as_str() {
            "audio" => "audio_audio",
            "masteraudio" => "audio_masteraudio",
            _ => "audio_cacheaudio",
        };
        let args = self.collect_macro_args(mac);
        self.runtime(function, &args);
    }

    fn lower_dom_macro(&mut self, mac: &MacroNode) {
        let (start, end) = match mac.name.as_str() {
            "replace" => ("dom_replace_start", "dom_replace_end"),
            "append" => ("dom_append_start", "dom_append_end"),
            "prepend" => ("dom_prepend_start", "dom_prepend_end"),
            "remove" => ("dom_remove_start", "dom_remove_end"),
            "addclass" => ("dom_addclass_start", "dom_addclass_end"),
            "removeclass" => ("dom_removeclass_start", "dom_removeclass_end"),
            _ => ("dom_toggleclass_start", "dom_toggleclass_end"),
        };
        self.lower_block(mac, start, end);
    }

    fn lower_timed_macro(&mut self, mac: &MacroNode) {
        self.require_inert_body(mac);
        let (start, end) = match mac.name.as_str() {
            "timed" => ("output_timed_start", "output_timed_end"),
            _ => ("output_repeat_start", "output_repeat_end"),
        };
        self.lower_block(mac, start, end);
    }

    /// Call `start` with the arguments of a macro and `end` after its content.
    fn lower_block(&mut self, mac: &MacroNode, start: &str, end: &str) {
        let args = self.collect_macro_args(mac);
        self.runtime(start, &args);
        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }
        self.runtime(end, &[]);
    }

    fn lower_done(&mut self, _mac: &MacroNode) {
        self.unhandled(
            "`<<done>>` (the runtime does not defer the body until after the passage is rendered)",
        );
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

/// The text of a passage that SugarCube wikifies (`Passage#processText`), but for a
/// `Twine.image` passage.
pub fn processed_text(source: &str, tags: &[String]) -> String {
    if !tags.iter().any(|tag| tag == "nobr") {
        return source.to_string();
    }
    let lines: Vec<&str> = source.split('\n').filter(|line| !line.is_empty()).collect();
    lines.join(" ")
}

/// Translate a parsed passage AST into an IR Function.
pub fn translate_passage(
    name: &str,
    ast: &PassageAst,
    story: &StoryContext,
    mb: &mut ModuleBuilder,
) -> Result<TranslateResult, CoreError> {
    let func_name = passage_func_name(name);
    let mut ctx = TranslateCtx::new(&func_name, &ast.source, story, mb);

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
    story: &StoryContext,
    mb: &mut ModuleBuilder,
) -> Result<Function, CoreError> {
    let func_name = format!("widget_{name}");
    let mut ctx = TranslateCtx::new(&func_name, source, story, mb);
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
    use std::collections::HashMap;

    use reincarnate_core::ir::{FuncId, Op};

    use super::*;
    use crate::sugarcube::parser;

    /// A translated function with the names of the functions it may call.
    struct Translated {
        func: Function,
        names: HashMap<FuncId, String>,
    }

    impl std::ops::Deref for Translated {
        type Target = Function;

        fn deref(&self) -> &Function {
            &self.func
        }
    }

    impl Translated {
        /// The calls of declared functions, in order: name, arguments, result type.
        fn calls(&self) -> Vec<(&str, &[ValueId], &Type)> {
            self.func
                .insts
                .values()
                .filter_map(|inst| match &inst.op {
                    Op::Call { func, args } => Some((
                        self.names[func].as_str(),
                        &args[..],
                        &self.func.value_types[inst.result.unwrap()],
                    )),
                    _ => None,
                })
                .collect()
        }

        /// The result types of the calls to `name`, in order.
        fn result_types(&self, name: &str) -> Vec<Type> {
            let calls = self.calls().into_iter();
            calls
                .filter(|(called, ..)| *called == name)
                .map(|(.., ty)| ty.clone())
                .collect()
        }
    }

    /// Translate a passage of a story that has the widget `mystery` and a passage `next`.
    fn try_translate(source: &str) -> Result<Translated, CoreError> {
        let ast = parser::parse(source, parser::Dialect::of_version("2.36.1"));
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        try_translate_as(source, "2.36.1")
    }

    fn try_translate_as(source: &str, version: &str) -> Result<Translated, CoreError> {
        let ast = parser::parse(source, parser::Dialect::of_version(version));
        if !ast.errors.is_empty() {
            return Err(CoreError::Project(format!("{:?}", ast.errors)));
        }
        let story = StoryContext {
            widgets: ["mystery".to_string()].into(),
            passages: ["next".to_string()].into(),
        };
        let mut mb = ModuleBuilder::new("test");
        let func = translate_passage("test", &ast, &story, &mut mb)?.func;
        let registry = mb.runtime_registry().iter();
        let names = registry.map(|(name, &id)| (id, name.clone())).collect();
        Ok(Translated { func, names })
    }

    fn translate(source: &str) -> Translated {
        try_translate(source).unwrap_or_else(|e| panic!("{source}: {e}"))
    }

    fn refusal(source: &str) -> String {
        match try_translate(source) {
            Ok(_) => panic!("expected a refusal of {source}"),
            Err(e) => e.to_string(),
        }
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
            assert!(
                try_translate(src).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    /// `clone` is refused: SugarCube's deep copy needs host operations the IR
    /// cannot express and a type-preserving signature the type system cannot declare.
    #[test]
    fn clone_is_refused() {
        for src in ["<<set $y to clone $x>>", "<<set $y to clone($x)>>"] {
            let error = refusal(src);
            assert!(error.contains("`clone`"), "{src}: {error}");
        }
    }

    /// `throw` is refused: the IR has no raise, so statements after it would still run.
    #[test]
    fn throw_is_refused() {
        let error = refusal("<<run throw new Error('x')>>");
        assert!(error.contains("`throw`"), "{error}");
    }

    /// What the entry block reads, writes and calls, in order.
    fn evaluation(translated: &Translated) -> Vec<String> {
        let func = &translated.func;
        let name = |v: &ValueId| match func.insts.values().find(|i| i.result == Some(*v)) {
            Some(inst) => match &inst.op {
                Op::Const(Constant::String(s)) => s.clone(),
                _ => String::new(),
            },
            None => String::new(),
        };
        func.blocks[func.entry]
            .insts
            .iter()
            .filter_map(|&i| match &func.insts[i].op {
                Op::Call { func, args } => match translated.names[func].as_str() {
                    "state_get" => Some(format!("get ${}", name(&args[1]))),
                    "state_set" => Some(format!("set ${}", name(&args[1]))),
                    _ => None,
                },
                Op::GetField { field, .. } => Some(format!("get .{field}")),
                Op::SetField { field, .. } => Some(format!("set .{field}")),
                Op::GetIndex { .. } => Some("get []".into()),
                Op::SetIndex { .. } => Some("set []".into()),
                Op::CallIndirect { .. } => Some("call".into()),
                _ => None,
            })
            .collect()
    }

    /// ECMA-262 `EvaluateCall` and `AssignmentExpression`; the values agree with
    /// SugarCube 2.31.1 and 2.36.1.
    #[test]
    fn operands_are_evaluated_from_left_to_right() {
        for (source, order) in [
            ("<<run $f($x)>>", &["get $f", "get $x", "call"] as &[&str]),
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

    /// The IR has no call of a function value that passes a `this`.
    #[test]
    fn methods_that_are_not_known_are_refused() {
        for source in [
            "<<run $o.m($x)>>",
            "<<run ($o.m)($x)>>",
            "<<run $o[$k]($x)>>",
            "<<run setup.f($x)>>",
            "<<run [1, 2].push(3)>>",
        ] {
            let error = refusal(source);
            assert!(error.contains("`this`"), "{source}: {error}");
        }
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
            func.result_types("js_to_numeric")[..],
            [Type::InferVar(_)]
        ));
        for expr in ["$x++", "--$x"] {
            assert!(matches!(printed_type(expr), Type::InferVar(_)), "{expr}");
        }
    }

    #[test]
    fn known_primitives_are_converted_for_arithmetic() {
        use reincarnate_core::ir::CastKind;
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
            let casts = func
                .insts
                .values()
                .filter(|i| matches!(i.op, Op::Cast(_, Type::Float(64), CastKind::Coerce)))
                .count();
            let from_strings = func.result_types("js_string_to_number").len();
            assert_eq!(casts + from_strings, conversions, "{expr}");
        }
    }

    #[test]
    fn optional_chaining_is_refused() {
        for expr in ["$x?.b", "$x?.[0]", "$x?.()", "$x?.b.c"] {
            let error = refusal(&format!("<<print {expr}>>"));
            assert!(error.contains("optional chaining"), "{expr}: {error}");
        }
    }

    /// The type of the value a passage that prints one expression prints.
    fn printed_type(expr: &str) -> Type {
        let translated = translate(&format!("<<print {expr}>>"));
        let calls = translated.calls();
        let printed = calls
            .iter()
            .find(|(name, ..)| name.starts_with("output_print"))
            .and_then(|(_, args, _)| args.last())
            .expect("a print");
        translated.func.value_types[*printed].clone()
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
        assert_eq!(func.result_types("js_add"), [Type::String]);
        assert_eq!(func.result_types("js_sub"), [Type::Float(64)]);
    }

    /// ECMA-262 `NumberBitwiseOp`; two BigInts give a BigInt.
    #[test]
    fn bitwise_results_are_integers() {
        for expr in ["$x | 0", "\"5\" | 0", "1.5 & $x", "~1.5", "true ^ 1"] {
            assert_eq!(printed_type(expr), Type::Int(32), "{expr}");
        }
        for expr in ["$x | $y", "~$x", "$x << $y"] {
            let error = refusal(&format!("<<print {expr}>>"));
            assert!(error.contains("BigInt"), "{expr}: {error}");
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
            ("[1, 2].length", Type::Float(64)),
            ("\"a\".concat($x)", Type::String),
            ("Number($x).toFixed(2)", Type::String),
        ] {
            assert_eq!(printed_type(expr), ty, "{expr}");
        }
        assert!(matches!(printed_type("$x.length"), Type::InferVar(_)));
    }

    #[test]
    fn ushr_and_ushr_assign_call_lshr_i32_returning_uint32() {
        // `>>` ends a macro outside of a string.
        for src in [
            "<<set $y to `${$x >>> 1}`>>",
            "<<set $y to `${$y >>>= 1}`>>",
        ] {
            let func = translate(src);
            assert_eq!(func.result_types("lshr_i32"), [Type::UInt(32)], "{src}");
        }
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
    fn a_link_is_drawn_by_the_runtime() {
        let translated = translate("[[Go somewhere|next]]");
        assert_eq!(translated.result_types("output_link"), [Type::Void]);
    }

    /// SugarCube 2.36.1 `Wikifier.helpers.evalText` and `evalPassageId`.
    #[test]
    fn markup_that_is_evaluated_as_twinescript_is_refused() {
        for source in [
            "[[Go on|next]]",
            "[[next]]",
            "[[Go|Hall]]",
            "[img[a b.png]]",
        ] {
            translate(source);
        }
        for source in [
            "[[1+1|next]]",
            "[[name|next]]",
            "[[Go on|name]]",
            "[[Go to 5|next]]",
        ] {
            let error = refusal(source);
            assert!(error.contains("TwineScript"), "{source}: {error}");
        }
    }

    /// The HTML that a passage without control flow draws.
    fn drawn(source: &str, version: &str) -> String {
        let translated = try_translate_as(source, version).unwrap();
        let constant = |v: &ValueId| {
            let mut insts = translated.func.insts.values();
            match insts.find(|i| i.result == Some(*v)).map(|i| &i.op) {
                Some(Op::Const(Constant::String(s))) => s.clone(),
                _ => panic!("an argument that is not a string"),
            }
        };
        let escape = |s: &str| {
            s.replace('&', "&amp;")
                .replace('<', "&lt;")
                .replace('>', "&gt;")
        };
        let mut html = String::new();
        let mut open = Vec::new();
        for (name, args, _) in translated.calls() {
            let args: Vec<String> = args[1..].iter().map(constant).collect();
            match name {
                "output_text" => html += &escape(&args[0]),
                "output_break" => html += "<br>",
                "output_open_element" | "output_void_element" => {
                    html += &format!("<{}", args[0]);
                    for attr in args[1..].chunks(2) {
                        html += &format!(" {}=\"{}\"", attr[0], attr[1].replace('"', "&quot;"));
                    }
                    html += ">";
                    if name == "output_open_element" {
                        open.push(args[0].clone());
                    }
                }
                "output_close_element" => html += &format!("</{}>", open.pop().unwrap()),
                _ => panic!("call of {name}"),
            }
        }
        html
    }

    /// The HTML is what SugarCube 2.36.1 draws for the text in Chrome.
    #[test]
    fn text_is_drawn_as_sugarcube_draws_it() {
        #[rustfmt::skip]
        let cases = [
            (r#""Don't," she said: it's 50/50 -- at best; isn't it?"#, r#""Don't," she said: it's 50/50 — at best; isn't it?"#),
            ("A ''bold'' //claim//, __twice__: E = mc^^2^^, H~~2~~O, ==no==!", "A <strong>bold</strong> <em>claim</em>, <u>twice</u>: E = mc<sup>2</sup>, H<sub>2</sub>O, <s>no</s>!"),
            (r"a = b, * c, # d, 5 > 3 < 4 & more | \$5 @ 'x' [y] {z} `w` ~ _ ^ /", r"a = b, * c, # d, 5 &gt; 3 &lt; 4 &amp; more | \$5 @ 'x' [y] {z} `w` ~ _ ^ /"),
            (r#"{{{''code''}}} and """//raw//""" and <nowiki>__x__</nowiki>"#, r#"<code>''code''</code> and <span class="verbatim">//raw//</span> and <span class="verbatim">__x__</span>"#),
            ("AT&amp;T &mdash; &#39;so&#x27; &bogus; &copy", "AT&amp;T — 'so' &amp;bogus; &amp;copy"),
            ("one\\\ntwo\n  \\three \\", "onetwothree "),
            ("a/* gone */b/% gone %/c<!-- gone -->d", "abcd"),
            ("!A title\nText\n!!Another // one //", "<h1>A title</h1>Text<br><h2>Another <em> one </em></h2>"),
            ("* one\n* two\n** three\n# four\nafter", "<ul><li> one</li><li> two</li><ul><li> three</li></ul><li> four</li></ul>after"),
            ("> quoted\n>> more\nplain", "<blockquote> quoted<br><blockquote> more<br></blockquote></blockquote>plain"),
            ("text ! not * a # heading", "text ! not * a # heading"),
            ("a\n----\nb<hr>c", "a<br><hr>b<hr>c"),
            ("see https://example.com/a?b=c, ok", r#"see <a target="_blank" class="link-external" href="https://example.com/a?b=c," tabindex="0">https://example.com/a?b=c,</a> ok"#),
            ("@@.red;warn@@ and @@plain@@", r#"<span class="red">warn</span> and <span class="marked">plain</span>"#),
            ("@@#box.red;\nin a block\n@@", r#"<div class="red" id="box">in a block</div>"#),
            ("//unfinished ''business", "<em>unfinished <strong>business</strong></em>"),
            ("$$5 and 5$ and ?who", "$5 and 5$ and ?who"),
            ("a</b> <3 [[x", "a&lt;/b&gt; &lt;3 [[x"),
            ("<<silently>>it's [[next]] [img[a b.png]]<</silently>>!", "!"),
            ("<<nobr>>\nit's\n\none line.\n<</nobr>>", "it's one line."),
            ("<b><i>a</b></i>", "<b><i>a&lt;/b&gt;</i></b>"),
            (r#"<b title="it's &quot;so&quot;">x</b>"#, r#"<b title="it's &quot;so&quot;">x</b>"#),
            ("<table>\n<tr>\n<td>it's\nso</td></tr></table>", "<table><tr><td>it's<br>so</td></tr></table>"),
        ];
        for (source, html) in cases {
            assert_eq!(drawn(source, "2.36.1"), html, "{source:?}");
        }
    }

    /// SugarCube 2.36.1 and 2.31.1.
    #[test]
    fn versions_read_custom_elements_and_comments_in_arguments_differently() {
        let element = "<my-tag>x</my-tag>";
        assert_eq!(drawn(element, "2.36.1"), element);
        assert_eq!(drawn(element, "2.31.1"), "&lt;my-tag&gt;x&lt;/my-tag&gt;");
        let comment = "<<if /* >> */ 1 lt 2>>x<</if>>";
        assert!(try_translate_as(comment, "2.36.1").is_ok());
        assert!(try_translate_as(comment, "2.31.1").is_err());
        for source in [element, comment] {
            let error = try_translate_as(source, "2.33.0").err().unwrap();
            assert!(error.to_string().contains("read differently"), "{error}");
        }
    }

    /// SugarCube 2.36.1: the `nobr` macro, the `nobr` tag and `nobrTags`.
    #[test]
    fn line_breaks_are_sugarcubes() {
        for (source, html) in [
            ("a\n\nb<br>", "a<br><br>b<br>"),
            ("<<nobr>>\na\n\nb<br>c\n<</nobr>>\n", "a b<br>c<br>"),
            ("<<nobr>>a<<nobr>>\nb\n<</nobr>>c<</nobr>>", "a b c"),
        ] {
            assert_eq!(drawn(source, "2.36.1"), html, "{source:?}");
        }
        let nobr = ["nobr".to_string()];
        assert_eq!(processed_text("\n\na\n\n b\n", &nobr), "a  b");
        assert_eq!(processed_text("\na", &[]), "\na");
    }

    /// SugarCube shows an error for these, or what it shows is not known here.
    #[test]
    fn markup_without_a_translation_is_refused() {
        for (source, reason) in [
            ("<b>a", "without a closing tag"),
            ("<<if $x>><b><</if>>a</b>", "without a closing tag"),
            ("<a data-passage=\"next\">x</a>", "`data-passage` attribute"),
            ("<td>x</td>", "drops the tag"),
            ("|a|b|", "table markup"),
            ("@@color:red;x@@", "CSS property"),
            ("<svg></svg>", "`<svg` markup"),
            (
                "<<print 1>>\\\n!Title",
                "a heading, which is only markup if",
            ),
        ] {
            let error = refusal(source);
            assert!(error.contains(reason), "{source}: {error}");
        }
    }

    /// SugarCube leaves out the line break that starts the content of `<<for>>` in the first
    /// iteration only.
    #[test]
    fn for_shows_its_first_line_break_from_the_second_iteration_on() {
        let func = translate("<<for ; visited() lt 9; >>\nx\n<</for>>");
        let calls = func.calls().into_iter();
        assert_eq!(calls.filter(|call| call.0 == "output_break").count(), 1);
        let mut params = func.blocks.values().flat_map(|block| &block.params);
        assert!(params.any(|param| param.ty == Type::Bool));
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
        let ast = parser::parse(source, parser::Dialect::of_version("2.36.1"));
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
        let story = StoryContext {
            widgets: HashSet::new(),
            passages: HashSet::new(),
        };
        let mut mb = ModuleBuilder::new("test");
        let result = translate_passage("test", &ast, &story, &mut mb).unwrap();
        assert_eq!(result.widgets.len(), 1);
        assert_eq!(result.widgets[0].0, "myWidget");
    }

    #[test]
    fn arrow_functions_are_refused() {
        for source in [
            "<<run [1,2].forEach((x) => x + 1)>>",
            "<<run [1,2].forEach(x => x + 1)>>",
        ] {
            assert!(
                try_translate(source).is_err(),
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
        assert!(try_translate("<<set $x to undefined>>").is_err());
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
            assert!(
                try_translate(src).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn unknown_macros_and_widget_calls_are_errors() {
        assert!(refusal("<<mysterious>>").contains("not a built-in macro"));
        assert!(refusal("<<mystery>>").contains("widget call"));
    }

    #[test]
    fn unlisted_globals_are_errors() {
        for src in [
            "<<run window.x = 1>>",
            "<<run Macro.get(\"a\")>>",
            "<<print globalThis>>",
        ] {
            assert!(
                try_translate(src).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn deferred_body_with_macro_is_an_error() {
        assert!(try_translate("<<link \"go\">><<set $x to 1>><</link>>").is_err());
        translate("<<link \"go\">>plain text<</link>>");
    }

    #[test]
    fn range_loops_are_an_error() {
        assert!(try_translate("<<for _i range [1, 2]>>x<</for>>").is_err());
    }
}
