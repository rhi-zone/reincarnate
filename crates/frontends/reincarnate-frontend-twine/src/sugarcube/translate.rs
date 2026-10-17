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
    BlockId, CmpKind, Function, FunctionBuilder, FunctionSig, MethodKind, Type, ValueId, Visibility,
};

use super::ast::*;
use super::preprocess::{self, Preprocessed};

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
    /// The passage/widget function name (used to generate unique setter names).
    func_name: String,
    /// Counter for generating unique setter callback names.
    setter_count: usize,
    /// Counter for generating unique arrow function names.
    arrow_count: usize,
    /// Setter callback functions generated for link setters.
    pub setter_callbacks: Vec<Function>,
    /// The full passage source text (for slicing Expr byte ranges).
    source: String,
    /// Constructs this translator does not implement, one message each. Any entry
    /// makes translation of the enclosing function fail.
    errors: Vec<String>,
    /// The first builder error (a builtin missing from the registry). `check` returns it
    /// as is, ahead of `errors`.
    core_error: Option<CoreError>,
}

impl TranslateCtx {
    pub fn new(name: &str, source: &str) -> Self {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            defaults: vec![],
            has_rest_param: false,
        };
        let fb = FunctionBuilder::new(name, sig, Visibility::Public);
        Self {
            fb,
            known_widgets: HashSet::new(),
            local_params: HashMap::new(),
            suppress_output: false,
            suppress_line_breaks: false,
            widgets: Vec::new(),
            func_name: name.to_string(),
            setter_count: 0,
            arrow_count: 0,
            setter_callbacks: Vec::new(),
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
                let ty = self.fb.fresh_var();
                self.fb.get_field(obj, mem.property.name.as_str(), ty)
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
                let args: Vec<ValueId> = call
                    .arguments
                    .iter()
                    .map(|a| self.lower_oxc_argument(a, pp))
                    .collect();
                let callee = self.lower_oxc_expr(&call.callee, pp);
                let ty = self.fb.fresh_var();
                self.fb.call_indirect(callee, &args, ty)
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
            js::Expression::ArrowFunctionExpression(arrow) => self.lower_oxc_arrow(arrow, pp),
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
        let ty = self.fb.fresh_var();
        match unary.operator {
            js::UnaryOperator::UnaryNegation => {
                self.fb.system_call("SugarCube.Engine", "neg", &[val], ty)
            }
            js::UnaryOperator::UnaryPlus => self.fb.coerce(val, Type::Float(64)),
            js::UnaryOperator::LogicalNot => self.fb.not(val),
            js::UnaryOperator::BitwiseNot => self.fb.bit_not(val),
            js::UnaryOperator::Typeof => {
                self.fb
                    .system_call("SugarCube.Engine", "typeof", &[val], Type::String)
            }
            js::UnaryOperator::Void => self
                .unhandled("`void` (the IR has no undefined constant; null is a different value)"),
            js::UnaryOperator::Delete => {
                self.fb
                    .system_call("SugarCube.Engine", "delete", &[val], ty)
            }
        }
    }

    /// Read the current value from a SimpleAssignmentTarget (used by update expressions).
    fn lower_simple_assignment_target_read(
        &mut self,
        target: &js::SimpleAssignmentTarget<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        match target {
            js::SimpleAssignmentTarget::AssignmentTargetIdentifier(ident) => {
                let name = ident.name.as_str();
                if let Some(var_name) = name.strip_prefix('$') {
                    let n = self.fb.const_string(var_name);
                    let ty = self.fb.fresh_var();
                    self.fb.system_call("SugarCube.State", "get", &[n], ty)
                } else if let Some(stripped) = name.strip_prefix('_') {
                    if !stripped.is_empty() {
                        self.refuse_temp(stripped)
                    } else {
                        self.unhandled("update expression on the bare identifier `_`")
                    }
                } else if let Some(&param_val) = self.local_params.get(name) {
                    param_val
                } else {
                    self.resolve_global(name)
                }
            }
            _ => {
                if let Some(member) = target.as_member_expression() {
                    match member {
                        js::MemberExpression::StaticMemberExpression(mem) => {
                            if is_setup_ident(&mem.object) {
                                return self.setup_get(mem.property.name.as_str());
                            }
                            let obj = self.lower_oxc_expr(&mem.object, pp);
                            let ty = self.fb.fresh_var();
                            self.fb.get_field(obj, mem.property.name.as_str(), ty)
                        }
                        js::MemberExpression::ComputedMemberExpression(mem) => {
                            let obj = self.lower_oxc_expr(&mem.object, pp);
                            let idx = self.lower_oxc_expr(&mem.expression, pp);
                            let ty = self.fb.fresh_var();
                            self.fb.get_index(obj, idx, ty)
                        }
                        _ => self.unhandled("update expression on a private field"),
                    }
                } else {
                    self.unhandled("update expression on an unsupported assignment target")
                }
            }
        }
    }

    fn lower_oxc_update(
        &mut self,
        update: &js::UpdateExpression<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        let val = self.lower_simple_assignment_target_read(&update.argument, pp);
        let one = self.fb.const_float(1.0);
        let ty = self.fb.fresh_var();
        let new_val = match update.operator {
            js::UpdateOperator::Increment => {
                self.fb
                    .system_call("SugarCube.Engine", "add", &[val, one], ty)
            }
            js::UpdateOperator::Decrement => {
                self.fb
                    .system_call("SugarCube.Engine", "sub", &[val, one], ty)
            }
        };
        self.store_to_oxc_target(&update.argument, new_val, pp);
        if update.prefix {
            new_val
        } else {
            val
        }
    }

    fn lower_oxc_binary(&mut self, bin: &js::BinaryExpression<'_>, pp: &Preprocessed) -> ValueId {
        let lhs = self.lower_oxc_expr(&bin.left, pp);
        let rhs = self.lower_oxc_expr(&bin.right, pp);
        let ty = self.fb.fresh_var();

        match bin.operator {
            // JavaScript arithmetic is dynamically typed — use engine system calls.
            js::BinaryOperator::Addition => {
                self.fb
                    .system_call("SugarCube.Engine", "add", &[lhs, rhs], ty)
            }
            js::BinaryOperator::Subtraction => {
                self.fb
                    .system_call("SugarCube.Engine", "sub", &[lhs, rhs], ty)
            }
            js::BinaryOperator::Multiplication => {
                self.fb
                    .system_call("SugarCube.Engine", "mul", &[lhs, rhs], ty)
            }
            js::BinaryOperator::Division => {
                self.fb
                    .system_call("SugarCube.Engine", "div", &[lhs, rhs], ty)
            }
            js::BinaryOperator::Remainder => {
                self.fb
                    .system_call("SugarCube.Engine", "rem", &[lhs, rhs], ty)
            }
            js::BinaryOperator::Exponential => {
                self.fb
                    .system_call("SugarCube.Engine", "pow", &[lhs, rhs], ty)
            }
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
            js::BinaryOperator::BitwiseAnd => self.fb.bit_and(lhs, rhs),
            js::BinaryOperator::BitwiseOR => self.fb.bit_or(lhs, rhs),
            js::BinaryOperator::BitwiseXOR => self.fb.bit_xor(lhs, rhs),
            js::BinaryOperator::ShiftLeft => self.fb.shl(lhs, rhs),
            js::BinaryOperator::ShiftRight => self.fb.shr(lhs, rhs),
            js::BinaryOperator::ShiftRightZeroFill => {
                self.unhandled("unsigned right shift `>>>` is not implemented")
            }
            js::BinaryOperator::In => {
                self.fb
                    .system_call("SugarCube.Engine", "in", &[lhs, rhs], Type::Bool)
            }
            js::BinaryOperator::Instanceof => self.unhandled("`instanceof` is not implemented"),
        }
    }

    fn lower_oxc_logical(&mut self, log: &js::LogicalExpression<'_>, pp: &Preprocessed) -> ValueId {
        match log.operator {
            js::LogicalOperator::And => {
                let lhs = self.lower_oxc_expr(&log.left, pp);
                let rhs_block = self.fb.create_block();
                let merge_block = self.fb.create_block();
                let ty = self.fb.fresh_var();
                let merge_params = self.fb.add_block_params(merge_block, &[ty]);
                let merge_param = merge_params[0];
                if let Err(e) = self.fb.br_if(lhs, rhs_block, &[], merge_block, &[lhs]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(rhs_block);
                let rhs = self.lower_oxc_expr(&log.right, pp);
                if let Err(e) = self.fb.br(merge_block, &[rhs]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(merge_block);
                merge_param
            }
            js::LogicalOperator::Or => {
                let lhs = self.lower_oxc_expr(&log.left, pp);
                let rhs_block = self.fb.create_block();
                let merge_block = self.fb.create_block();
                let ty = self.fb.fresh_var();
                let merge_params = self.fb.add_block_params(merge_block, &[ty]);
                let merge_param = merge_params[0];
                if let Err(e) = self.fb.br_if(lhs, merge_block, &[lhs], rhs_block, &[]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(rhs_block);
                let rhs = self.lower_oxc_expr(&log.right, pp);
                if let Err(e) = self.fb.br(merge_block, &[rhs]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(merge_block);
                merge_param
            }
            js::LogicalOperator::Coalesce => {
                let lhs = self.lower_oxc_expr(&log.left, pp);
                let is_null =
                    self.fb
                        .system_call("SugarCube.Engine", "is_nullish", &[lhs], Type::Bool);
                let rhs_block = self.fb.create_block();
                let merge_block = self.fb.create_block();
                let ty = self.fb.fresh_var();
                let merge_params = self.fb.add_block_params(merge_block, &[ty]);
                let merge_param = merge_params[0];
                if let Err(e) = self.fb.br_if(is_null, rhs_block, &[], merge_block, &[lhs]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(rhs_block);
                let rhs = self.lower_oxc_expr(&log.right, pp);
                if let Err(e) = self.fb.br(merge_block, &[rhs]) {
                    self.record_core_error(e);
                }
                self.fb.switch_to_block(merge_block);
                merge_param
            }
        }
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
        let ty = self.fb.fresh_var();
        let merge_params = self.fb.add_block_params(merge_block, &[ty]);
        let merge_param = merge_params[0];
        if let Err(e) = self.fb.br_if(cond_val, then_block, &[], else_block, &[]) {
            self.record_core_error(e);
        }
        self.fb.switch_to_block(then_block);
        let then_val = self.lower_oxc_expr(&cond.consequent, pp);
        if let Err(e) = self.fb.br(merge_block, &[then_val]) {
            self.record_core_error(e);
        }
        self.fb.switch_to_block(else_block);
        let else_val = self.lower_oxc_expr(&cond.alternate, pp);
        if let Err(e) = self.fb.br(merge_block, &[else_val]) {
            self.record_core_error(e);
        }
        self.fb.switch_to_block(merge_block);
        merge_param
    }

    fn lower_oxc_assign(
        &mut self,
        assign: &js::AssignmentExpression<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        let rhs = self.lower_oxc_expr(&assign.right, pp);

        let final_val = if assign.operator != js::AssignmentOperator::Assign {
            // Compound assignment — load current, apply op
            let current = self.lower_oxc_assignment_target_val(&assign.left, pp);
            self.apply_oxc_compound_op(assign.operator, current, rhs)
        } else {
            rhs
        };

        self.store_to_oxc_assignment_target(&assign.left, final_val, pp);
        final_val
    }

    fn apply_oxc_compound_op(
        &mut self,
        op: js::AssignmentOperator,
        lhs: ValueId,
        rhs: ValueId,
    ) -> ValueId {
        let ty = self.fb.fresh_var();
        match op {
            // JavaScript compound assignment is dynamically typed — use engine system calls.
            js::AssignmentOperator::Addition => {
                self.fb
                    .system_call("SugarCube.Engine", "add", &[lhs, rhs], ty)
            }
            js::AssignmentOperator::Subtraction => {
                self.fb
                    .system_call("SugarCube.Engine", "sub", &[lhs, rhs], ty)
            }
            js::AssignmentOperator::Multiplication => {
                self.fb
                    .system_call("SugarCube.Engine", "mul", &[lhs, rhs], ty)
            }
            js::AssignmentOperator::Division => {
                self.fb
                    .system_call("SugarCube.Engine", "div", &[lhs, rhs], ty)
            }
            js::AssignmentOperator::Remainder => {
                self.fb
                    .system_call("SugarCube.Engine", "rem", &[lhs, rhs], ty)
            }
            js::AssignmentOperator::Exponential => {
                self.fb
                    .system_call("SugarCube.Engine", "pow", &[lhs, rhs], ty)
            }
            js::AssignmentOperator::BitwiseAnd => self.fb.bit_and(lhs, rhs),
            js::AssignmentOperator::BitwiseOR => self.fb.bit_or(lhs, rhs),
            js::AssignmentOperator::BitwiseXOR => self.fb.bit_xor(lhs, rhs),
            js::AssignmentOperator::ShiftLeft => self.fb.shl(lhs, rhs),
            js::AssignmentOperator::ShiftRight => self.fb.shr(lhs, rhs),
            js::AssignmentOperator::ShiftRightZeroFill => {
                self.unhandled("unsigned right shift assignment `>>>=` is not implemented")
            }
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

    fn lower_oxc_assignment_target_val(
        &mut self,
        target: &js::AssignmentTarget<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        match target {
            js::AssignmentTarget::AssignmentTargetIdentifier(ident) => {
                let name = ident.name.as_str();
                if let Some(var_name) = name.strip_prefix('$') {
                    let n = self.fb.const_string(var_name);
                    let ty = self.fb.fresh_var();
                    self.fb.system_call("SugarCube.State", "get", &[n], ty)
                } else if let Some(stripped) = name.strip_prefix('_') {
                    if !stripped.is_empty() {
                        self.refuse_temp(stripped)
                    } else {
                        self.unhandled("compound assignment to the bare identifier `_`")
                    }
                } else {
                    self.resolve_global(name)
                }
            }
            js::AssignmentTarget::StaticMemberExpression(mem) => {
                if is_setup_ident(&mem.object) {
                    return self.setup_get(mem.property.name.as_str());
                }
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let ty = self.fb.fresh_var();
                self.fb.get_field(obj, mem.property.name.as_str(), ty)
            }
            js::AssignmentTarget::ComputedMemberExpression(mem) => {
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let idx = self.lower_oxc_expr(&mem.expression, pp);
                let ty = self.fb.fresh_var();
                self.fb.get_index(obj, idx, ty)
            }
            _ => self.unhandled("compound assignment to a destructuring or private-field target"),
        }
    }

    fn store_to_oxc_assignment_target(
        &mut self,
        target: &js::AssignmentTarget<'_>,
        value: ValueId,
        pp: &Preprocessed,
    ) {
        match target {
            js::AssignmentTarget::AssignmentTargetIdentifier(ident) => {
                let name = ident.name.as_str();
                if let Some(var_name) = name.strip_prefix('$') {
                    let n = self.fb.const_string(var_name);
                    self.fb
                        .system_call("SugarCube.State", "set", &[n, value], Type::Void);
                } else if let Some(stripped) = name.strip_prefix('_') {
                    if !stripped.is_empty() {
                        self.refuse_temp(stripped);
                    } else {
                        self.unhandled("assignment to the bare identifier `_`");
                    }
                } else {
                    self.unhandled(format!(
                        "assignment to the bare identifier `{name}` (not a `$story` or `_temp` variable)"
                    ));
                }
            }
            js::AssignmentTarget::StaticMemberExpression(mem) => {
                if is_setup_ident(&mem.object) {
                    self.setup_set(mem.property.name.as_str(), value);
                    return;
                }
                let obj = self.lower_oxc_expr(&mem.object, pp);
                self.fb.set_field(obj, mem.property.name.as_str(), value);
            }
            js::AssignmentTarget::ComputedMemberExpression(mem) => {
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let idx = self.lower_oxc_expr(&mem.expression, pp);
                self.fb.set_index(obj, idx, value);
            }
            _ => {
                self.unhandled("assignment to a destructuring or private-field target");
            }
        }
    }

    /// Store to an update expression target (SimpleAssignmentTarget).
    fn store_to_oxc_target(
        &mut self,
        target: &js::SimpleAssignmentTarget<'_>,
        value: ValueId,
        pp: &Preprocessed,
    ) {
        match target {
            js::SimpleAssignmentTarget::AssignmentTargetIdentifier(ident) => {
                let name = ident.name.as_str();
                if let Some(var_name) = name.strip_prefix('$') {
                    let n = self.fb.const_string(var_name);
                    self.fb
                        .system_call("SugarCube.State", "set", &[n, value], Type::Void);
                } else if let Some(stripped) = name.strip_prefix('_') {
                    if !stripped.is_empty() {
                        self.refuse_temp(stripped);
                    } else {
                        self.unhandled("update expression on the bare identifier `_`");
                    }
                } else {
                    self.unhandled(format!(
                        "update expression on the bare identifier `{name}` (not a `$story` or `_temp` variable)"
                    ));
                }
            }
            js::SimpleAssignmentTarget::StaticMemberExpression(mem) => {
                if is_setup_ident(&mem.object) {
                    self.setup_set(mem.property.name.as_str(), value);
                    return;
                }
                let obj = self.lower_oxc_expr(&mem.object, pp);
                self.fb.set_field(obj, mem.property.name.as_str(), value);
            }
            js::SimpleAssignmentTarget::ComputedMemberExpression(mem) => {
                let obj = self.lower_oxc_expr(&mem.object, pp);
                let idx = self.lower_oxc_expr(&mem.expression, pp);
                self.fb.set_index(obj, idx, value);
            }
            _ => {
                self.unhandled("update expression on a private-field target");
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

    fn lower_oxc_arrow(
        &mut self,
        arrow: &js::ArrowFunctionExpression<'_>,
        pp: &Preprocessed,
    ) -> ValueId {
        let arrow_name = format!("{}_arrow_{}", self.func_name, self.arrow_count);
        self.arrow_count += 1;

        // Regular parameters from the arrow signature.
        let mut params: Vec<String> = Vec::new();
        for p in &arrow.params.items {
            if let js::BindingPattern::BindingIdentifier(ident) = &p.pattern {
                params.push(ident.name.to_string());
            } else {
                self.unhandled("arrow function parameter that is not a plain identifier");
                params.push(String::new());
            }
        }
        if arrow.params.rest.is_some() {
            self.unhandled("arrow function rest parameter");
        }

        if arrow.r#async {
            self.unhandled("async arrow function");
        }

        // Temp variables are not shared with closures (any access inside one is an
        // error), so nothing is captured.
        let capture_vals: Vec<ValueId> = Vec::new();

        // --- 2. Build the closure FunctionBuilder ---
        let param_types: Vec<Type> = (0..params.len()).map(|_| self.fb.fresh_var()).collect();
        let ret_ty = self.fb.fresh_var();
        let sig = FunctionSig {
            params: param_types,
            return_ty: ret_ty,
            defaults: vec![],
            has_rest_param: false,
        };
        let mut arrow_fb = FunctionBuilder::new(&arrow_name, sig, Visibility::Private);

        // Register regular parameter names.
        let mut arrow_params = HashMap::new();
        for (idx, name) in params.iter().enumerate() {
            let v = arrow_fb.param(idx);
            arrow_fb.name_value(v, name.clone());
            arrow_params.insert(name.clone(), v);
        }

        // --- 3. Lower arrow body in the closure context ---
        let saved_fb = std::mem::replace(&mut self.fb, arrow_fb);
        let saved_params = std::mem::replace(&mut self.local_params, arrow_params);

        if arrow.expression {
            // Expression body: `() => expr`
            if let Some(js::Statement::ExpressionStatement(es)) = arrow.body.statements.first() {
                let result = self.lower_oxc_expr(&es.expression, pp);
                self.fb.ret(Some(result));
            } else {
                self.unhandled("arrow function with an expression body that is not an expression");
                self.fb.ret(None);
            }
        } else {
            // Block body: `() => { ... }` — lower each statement.
            for stmt in &arrow.body.statements {
                self.lower_oxc_statement(stmt, pp);
            }
            self.fb.ret(None);
        }

        let built = std::mem::replace(&mut self.fb, saved_fb);
        self.local_params = saved_params;

        let mut func = built.build();
        func.method_kind = MethodKind::Closure;
        self.setter_callbacks.push(func);
        let ty = self.fb.fresh_var();

        // --- 4. Emit Op::MakeClosure in the outer builder ---
        self.fb.make_closure(&arrow_name, &capture_vals, ty)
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
            js::Statement::ThrowStatement(throw) => {
                let val = self.lower_oxc_expr(&throw.argument, pp);
                self.fb
                    .system_call("SugarCube.Engine", "throw", &[val], Type::Void);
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

        let mut args = vec![text_val, target_val];

        // Build setter callback if setters are present
        if !link.setters.is_empty() {
            let setter_name = format!("{}_setter_{}", self.func_name, self.setter_count);
            self.setter_count += 1;

            let sig = FunctionSig {
                params: vec![],
                return_ty: Type::Void,
                defaults: vec![],
                has_rest_param: false,
            };
            let setter_fb = FunctionBuilder::new(&setter_name, sig, Visibility::Public);

            let saved_fb = std::mem::replace(&mut self.fb, setter_fb);

            for setter_expr in &link.setters {
                self.lower_expr(setter_expr);
            }
            self.fb.ret(None);
            let built_fb = std::mem::replace(&mut self.fb, saved_fb);
            self.setter_callbacks.push(built_fb.build());

            let ty = self.fb.fresh_var();
            let setter_ref = self.fb.global_ref(&setter_name, ty);
            args.push(setter_ref);
        }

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
    /// Setter callback functions generated for link setters.
    pub setter_callbacks: Vec<Function>,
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
) -> Result<TranslateResult, CoreError> {
    let func_name = passage_func_name(name);
    let mut ctx = TranslateCtx::new(&func_name, &ast.source);
    ctx.known_widgets = widgets.clone();

    ctx.lower_nodes(&ast.body);

    // Terminate the function if not already terminated
    ctx.fb.ret(None);
    ctx.check()?;

    let widgets = std::mem::take(&mut ctx.widgets);
    let setter_callbacks = std::mem::take(&mut ctx.setter_callbacks);
    Ok(TranslateResult {
        func: ctx.fb.build(),
        widgets,
        setter_callbacks,
    })
}

/// Translate a widget body into an IR Function plus any auxiliary functions.
pub fn translate_widget(
    name: &str,
    body: &[Node],
    source: &str,
    widgets: &HashSet<String>,
) -> Result<(Function, Vec<Function>), CoreError> {
    let func_name = format!("widget_{name}");
    let mut ctx = TranslateCtx::new(&func_name, source);
    ctx.known_widgets = widgets.clone();
    ctx.lower_nodes(body);
    ctx.fb.ret(None);
    ctx.check()?;

    let callbacks = std::mem::take(&mut ctx.setter_callbacks);
    Ok((ctx.fb.build(), callbacks))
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

    /// Helper: parse a passage and translate it, returning the Function.
    fn translate(source: &str) -> Function {
        let ast = parser::parse(source);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let result = translate_passage("test", &ast, &HashSet::new()).unwrap();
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
                translate_passage("test", &ast, &HashSet::new()).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    /// `clone`, `>>>`, `>>>=` and `instanceof` have no runtime function to lower to.
    #[test]
    fn clone_ushr_and_instanceof_are_refused() {
        for (src, refusal) in [
            ("<<set $y to clone $x>>", "`clone`"),
            ("<<set $y to clone($x)>>", "`clone`"),
            ("[[Go|Next][$y to $x >>> 1]]", "`>>>`"),
            ("[[Go|Next][$y >>>= 1]]", "`>>>=`"),
            ("<<set $y to $x instanceof Array>>", "`instanceof`"),
        ] {
            let ast = parser::parse(src);
            match translate_passage("test", &ast, &HashSet::new()) {
                Ok(_) => panic!("expected a hard error for {src}"),
                Err(e) => assert!(
                    e.to_string().contains(refusal),
                    "expected the {refusal} refusal for {src}, got: {e}"
                ),
            }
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
        let result = translate_passage("test", &ast, &HashSet::new()).unwrap();
        assert_eq!(result.widgets.len(), 1);
        assert_eq!(result.widgets[0].0, "myWidget");
    }

    #[test]
    fn arrow_params_not_resolved() {
        let source = "<<run [1,2].forEach((x) => x + 1)>>";
        let ast = parser::parse(source);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let result = translate_passage("test", &ast, &HashSet::new()).unwrap();

        for cb in &result.setter_callbacks {
            for block in cb.blocks.values() {
                for &inst_id in &block.insts {
                    let inst = &cb.insts[inst_id];
                    if let reincarnate_core::ir::inst::Op::SystemCall { system, method, .. } =
                        &inst.op
                    {
                        assert!(
                            !(system == "SugarCube.Engine" && method == "resolve"),
                            "arrow param 'x' should not produce a resolve() call"
                        );
                    }
                }
            }
        }

        let arrow_cbs: Vec<_> = result
            .setter_callbacks
            .iter()
            .filter(|f| f.method_kind == MethodKind::Closure)
            .collect();
        assert!(
            !arrow_cbs.is_empty(),
            "expected arrow callback marked as Closure"
        );

        let has_make_closure = result.func.blocks.values().any(|block| {
            block.insts.iter().any(|&inst_id| {
                let inst = &result.func.insts[inst_id];
                matches!(&inst.op, reincarnate_core::ir::inst::Op::MakeClosure { .. })
            })
        });
        assert!(
            has_make_closure,
            "parent function should contain an Op::MakeClosure instruction"
        );
    }

    #[test]
    fn arrow_bare_param_not_resolved() {
        let source = "<<run [1,2].forEach(x => x + 1)>>";
        let ast = parser::parse(source);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let result = translate_passage("test", &ast, &HashSet::new()).unwrap();

        let arrow_cbs: Vec<_> = result
            .setter_callbacks
            .iter()
            .filter(|f| f.method_kind == MethodKind::Closure)
            .collect();
        assert!(
            !arrow_cbs.is_empty(),
            "bare-param arrow should produce a Closure callback"
        );

        for cb in &arrow_cbs {
            for block in cb.blocks.values() {
                for &inst_id in &block.insts {
                    let inst = &cb.insts[inst_id];
                    if let reincarnate_core::ir::inst::Op::SystemCall { system, method, .. } =
                        &inst.op
                    {
                        assert!(
                            !(system == "SugarCube.Engine" && method == "resolve"),
                            "bare-param arrow should not produce resolve() for param"
                        );
                    }
                }
            }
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
        assert!(translate_passage("test", &ast, &HashSet::new()).is_err());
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
                translate_passage("test", &ast, &HashSet::new()).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn unknown_macro_is_an_error_unless_widget_is_defined() {
        let ast = parser::parse("<<mystery>>");
        assert!(translate_passage("test", &ast, &HashSet::new()).is_err());
        let widgets: HashSet<String> = ["mystery".to_string()].into();
        assert!(translate_passage("test", &ast, &widgets).is_ok());
    }

    #[test]
    fn widget_call_with_content_block_is_an_error() {
        let ast = parser::parse("<<mystery>>body<</mystery>>");
        let widgets: HashSet<String> = ["mystery".to_string()].into();
        assert!(translate_passage("test", &ast, &widgets).is_err());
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
                translate_passage("test", &ast, &HashSet::new()).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn deferred_body_with_macro_is_an_error() {
        let ast = parser::parse("<<link \"go\">><<set $x to 1>><</link>>");
        assert!(translate_passage("test", &ast, &HashSet::new()).is_err());
        let ast = parser::parse("<<link \"go\">>plain text<</link>>");
        assert!(translate_passage("test", &ast, &HashSet::new()).is_ok());
    }

    #[test]
    fn unprovable_text_is_an_error() {
        for src in ["don't", "a //b// c", "<<for _i range [1, 2]>>x<</for>>"] {
            let ast = parser::parse(src);
            assert!(
                translate_passage("test", &ast, &HashSet::new()).is_err(),
                "expected a hard error for {src}"
            );
        }
    }
}
