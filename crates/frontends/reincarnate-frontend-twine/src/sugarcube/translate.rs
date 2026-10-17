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
    BlockId, CmpKind, Function, FunctionBuilder, FunctionSig, MethodKind, Type,
    ValueId, Visibility,
};

use super::ast::*;
use super::preprocess::{self, Preprocessed};

/// Translation context for a single passage/widget function.
pub struct TranslateCtx {
    /// The IR function builder.
    pub fb: FunctionBuilder,
    /// Map from temp variable name → alloc ValueId.
    ///
    /// Only contains vars that have been genuinely accessed (read or write) by
    /// the body translation.  Arrow-function captures are built from this map
    /// only, so spuriously pre-scanned vars do not leak into closure captures.
    temp_vars: HashMap<String, ValueId>,
    /// True once a (non-protocol) temp variable has been written in this function.
    /// Temp writes are function-local; an opaque call after one could observe a
    /// stale `State.temporary`, so that is an error.
    temps_written: bool,
    /// Nesting depth of closure/setter bodies being lowered. Temp variables are
    /// not shared with closures, so any temp access inside one is an error.
    closure_depth: usize,
    /// True while lowering a `<<widget>>` body.
    in_widget: bool,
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
    /// Set of macro names that have been overridden by the game via `Macro.add()`.
    /// When a built-in macro name appears here, it is lowered as an unknown macro
    /// (i.e. `SugarCube.Widget.call`) rather than using built-in lowering logic.
    overridden_macros: HashSet<String>,
    /// Constructs this translator does not implement, one message each. Any entry
    /// makes translation of the enclosing function fail.
    errors: Vec<String>,
}

impl TranslateCtx {
    pub fn new(name: &str, source: &str) -> Self {
        Self::new_with_overrides(name, source, HashSet::new())
    }

    pub fn new_with_overrides(
        name: &str,
        source: &str,
        overridden_macros: HashSet<String>,
    ) -> Self {
        let sig = FunctionSig {
            params: vec![],
            return_ty: Type::Void,
            defaults: vec![],
            has_rest_param: false,
        };
        let fb = FunctionBuilder::new(name, sig, Visibility::Public);
        Self {
            fb,
            temp_vars: HashMap::new(),
            temps_written: false,
            closure_depth: 0,
            in_widget: false,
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
            overridden_macros,
            errors: Vec::new(),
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
    fn check(&self) -> Result<(), CoreError> {
        if self.errors.is_empty() {
            Ok(())
        } else {
            Err(crate::translation_error(&self.func_name, &self.errors))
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

    // ── Temp variable helpers ──────────────────────────────────────────

    /// Temp variables the widget-call protocol sets in `State` before the callee runs
    /// (`SugarCube.Widget.call` sets `_args`, `content_end` sets `_contents`).
    fn is_protocol_temp(name: &str) -> bool {
        matches!(name, "args" | "contents")
    }

    fn alloc_temp(&mut self, name: &str) -> ValueId {
        if let Some(&alloc) = self.temp_vars.get(name) {
            return alloc;
        }
        let ty = self.fb.fresh_var();
        let alloc = self.fb.alloc(ty);
        self.fb.name_value(alloc, format!("_{name}"));
        self.temp_vars.insert(name.to_string(), alloc);
        alloc
    }

    /// The alloc for a temp variable being written.
    fn temp_for_write(&mut self, name: &str) -> ValueId {
        if self.closure_depth > 0 {
            self.unhandled(format!(
                "write to temp variable `_{name}` inside a closure or link setter \
                 (temp variables are not shared with closures)"
            ));
        } else if self.in_widget && !Self::is_protocol_temp(name) {
            self.unhandled(format!(
                "write to temp variable `_{name}` inside a widget \
                 (the write is not visible to the caller)"
            ));
        }
        if !Self::is_protocol_temp(name) {
            self.temps_written = true;
        }
        self.alloc_temp(name)
    }

    /// The alloc for a temp variable being read.
    fn temp_for_read(&mut self, name: &str) -> ValueId {
        if self.closure_depth > 0 {
            self.unhandled(format!(
                "read of temp variable `_{name}` inside a closure or link setter \
                 (temp variables are not shared with closures)"
            ));
        } else if !self.temp_vars.contains_key(name) {
            self.unhandled(format!(
                "read of temp variable `_{name}` before any assignment in this function \
                 (temp variables are not shared across functions)"
            ));
        }
        self.alloc_temp(name)
    }

    /// Record a call that may observe `State.temporary` (widget, include, ...).
    fn note_opaque_call(&mut self, what: &str) {
        if self.temps_written {
            self.unhandled(format!(
                "{what} after a temp variable was written in this function \
                 (temp writes are function-local and not visible to the callee)"
            ));
        }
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
            CaseArg::Undefined => self.unhandled("`undefined` case value (the IR has no undefined constant)"),
            CaseArg::True => self.fb.const_bool(true),
            CaseArg::False => self.fb.const_bool(false),
            CaseArg::Nan => self.fb.const_float(f64::NAN),
            CaseArg::Number(n) => self.fb.const_float(*n),
            CaseArg::Bareword(s) => self.fb.const_string(s.as_str()),
            CaseArg::SquareBracket(s) => {
                // [[text|passage]] or [[passage]] — create a link object.
                // Comparing a link object with === in a switch is almost never meaningful,
                // but we emit correctly for completeness.
                let src = self.fb.const_string(s.as_str());
                let ty = self.fb.fresh_var();
                self.fb
                    .system_call("SugarCube.Engine", "parseLink", &[src], ty)
            }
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
                        let alloc = self.temp_for_read(stripped);
                        let ty = self.fb.fresh_var();
                        return self.fb.load(alloc, ty);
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
                // Bare identifier — global function ref or runtime lookup
                let n = self.fb.const_string(name);
                let ty = self.fb.fresh_var();
                self.fb.system_call("SugarCube.Engine", "resolve", &[n], ty)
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
                let val = self.lower_oxc_expr(&unary.argument, pp);
                let ty = self.fb.fresh_var();
                return self.fb.system_call("SugarCube.Engine", "clone", &[val], ty);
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
            js::UnaryOperator::Void => {
                self.unhandled("`void` (the IR has no undefined constant; null is a different value)")
            }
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
                        let alloc = self.temp_for_read(stripped);
                        let ty = self.fb.fresh_var();
                        self.fb.load(alloc, ty)
                    } else {
                        self.unhandled("update expression on the bare identifier `_`")
                    }
                } else if let Some(&param_val) = self.local_params.get(name) {
                    param_val
                } else {
                    let n = self.fb.const_string(name);
                    let ty = self.fb.fresh_var();
                    self.fb.system_call("SugarCube.Engine", "resolve", &[n], ty)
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
                self.fb
                    .system_call("SugarCube.Engine", "ushr", &[lhs, rhs], ty)
            }
            js::BinaryOperator::In => {
                self.fb
                    .system_call("SugarCube.Engine", "in", &[lhs, rhs], Type::Bool)
            }
            js::BinaryOperator::Instanceof => {
                self.fb
                    .system_call("SugarCube.Engine", "instanceof", &[lhs, rhs], Type::Bool)
            }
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
                self.fb.br_if(lhs, rhs_block, &[], merge_block, &[lhs]);
                self.fb.switch_to_block(rhs_block);
                let rhs = self.lower_oxc_expr(&log.right, pp);
                self.fb.br(merge_block, &[rhs]);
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
                self.fb.br_if(lhs, merge_block, &[lhs], rhs_block, &[]);
                self.fb.switch_to_block(rhs_block);
                let rhs = self.lower_oxc_expr(&log.right, pp);
                self.fb.br(merge_block, &[rhs]);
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
                self.fb.br_if(is_null, rhs_block, &[], merge_block, &[lhs]);
                self.fb.switch_to_block(rhs_block);
                let rhs = self.lower_oxc_expr(&log.right, pp);
                self.fb.br(merge_block, &[rhs]);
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
        self.fb.br_if(cond_val, then_block, &[], else_block, &[]);
        self.fb.switch_to_block(then_block);
        let then_val = self.lower_oxc_expr(&cond.consequent, pp);
        self.fb.br(merge_block, &[then_val]);
        self.fb.switch_to_block(else_block);
        let else_val = self.lower_oxc_expr(&cond.alternate, pp);
        self.fb.br(merge_block, &[else_val]);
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
                self.fb
                    .system_call("SugarCube.Engine", "ushr", &[lhs, rhs], ty)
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
                        let alloc = self.temp_for_read(stripped);
                        let ty = self.fb.fresh_var();
                        self.fb.load(alloc, ty)
                    } else {
                        self.unhandled("compound assignment to the bare identifier `_`")
                    }
                } else {
                    let n = self.fb.const_string(name);
                    let ty = self.fb.fresh_var();
                    self.fb.system_call("SugarCube.Engine", "resolve", &[n], ty)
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
                        let alloc = self.temp_for_write(stripped);
                        self.fb.store(alloc, value);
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
                        let alloc = self.temp_for_write(stripped);
                        self.fb.store(alloc, value);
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
                    Some(acc) => self.fb.call_named("concat_str", &[acc, s], Type::String),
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
                    Some(acc) => self
                        .fb
                        .call_named("concat_str", &[acc, str_val], Type::String),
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
        let saved_temps = std::mem::take(&mut self.temp_vars);
        let saved_params = std::mem::replace(&mut self.local_params, arrow_params);
        self.closure_depth += 1;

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
        self.temp_vars = saved_temps;
        self.local_params = saved_params;
        self.closure_depth -= 1;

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
                self.fb.br_if(cond, then_block, &[], else_block, &[]);
                self.fb.switch_to_block(then_block);
                self.lower_oxc_statement(&if_stmt.consequent, pp);
                self.fb.br(merge_block, &[]);
                self.fb.switch_to_block(else_block);
                if let Some(alt) = &if_stmt.alternate {
                    self.lower_oxc_statement(alt, pp);
                }
                self.fb.br(merge_block, &[]);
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
                self.fb.br(header, &[]);
                self.fb.switch_to_block(header);
                let cond = if let Some(test) = &for_stmt.test {
                    self.lower_oxc_expr(test, pp)
                } else {
                    self.fb.const_bool(true)
                };
                self.fb.br_if(cond, body, &[], exit, &[]);
                self.fb.switch_to_block(body);
                self.lower_oxc_statement(&for_stmt.body, pp);
                self.fb.br(latch, &[]);
                self.fb.switch_to_block(latch);
                if let Some(update) = &for_stmt.update {
                    self.lower_oxc_expr(update, pp);
                }
                self.fb.br(header, &[]);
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
                self.fb.br(header, &[]);
                self.fb.switch_to_block(header);
                let cond = self.lower_oxc_expr(&while_stmt.test, pp);
                self.fb.br_if(cond, body_block, &[], exit, &[]);
                self.fb.switch_to_block(body_block);
                self.lower_oxc_statement(&while_stmt.body, pp);
                self.fb.br(header, &[]);
                self.fb.switch_to_block(exit);
            }
            js::Statement::DoWhileStatement(do_while) => {
                let body_block = self.fb.create_block();
                let exit = self.fb.create_block();
                self.fb.br(body_block, &[]);
                self.fb.switch_to_block(body_block);
                self.lower_oxc_statement(&do_while.body, pp);
                let cond = self.lower_oxc_expr(&do_while.test, pp);
                self.fb.br_if(cond, body_block, &[], exit, &[]);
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
                    self.fb
                        .br_if(is_null, merge_block, &[null], call_block, &[]);
                    self.fb.switch_to_block(call_block);
                    let ty = self.fb.fresh_var();
                    let result = self.fb.call_indirect(callee, &args, ty);
                    self.fb.br(merge_block, &[result]);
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
                    self.fb
                        .br_if(is_null, merge_block, &[null], access_block, &[]);
                    self.fb.switch_to_block(access_block);
                    let field_ty = self.fb.fresh_var();
                    let result = self.fb.get_field(obj, mem.property.name.as_str(), field_ty);
                    self.fb.br(merge_block, &[result]);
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
                    self.fb
                        .br_if(is_null, merge_block, &[null], access_block, &[]);
                    self.fb.switch_to_block(access_block);
                    let ty = self.fb.fresh_var();
                    let result = self.fb.get_index(obj, idx, ty);
                    self.fb.br(merge_block, &[result]);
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
                    self.unhandled("`[img[title|src]]` image title (the whole text is used as the src)");
                }
                let src_val = self.fb.const_string(src.as_str());
                let mut args = vec![src_val];
                if let Some(link_target) = link {
                    let link_val = self.fb.const_string(link_target.as_str());
                    args.push(link_val);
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
        for (i, node) in nodes.iter().enumerate() {
            if let NodeKind::Text(text) = &node.kind {
                let line_start = i == 0 || matches!(nodes[i - 1].kind, NodeKind::LineBreak);
                self.reject_wiki_markup(text, line_start);
            }
            self.lower_node(node);
        }
    }

    /// Text is emitted literally, but SugarCube wikifies it. Text containing wiki
    /// markup is therefore not faithfully lowered.
    fn reject_wiki_markup(&mut self, text: &str, line_start: bool) {
        const INLINE: [&str; 9] = ["\'\'", "//", "@@", "~~", "__", "==", "^^", "{{{", "\"\"\""];
        let scrubbed = text.replace("://", "");
        let hit = INLINE
            .iter()
            .find(|m| scrubbed.contains(*m))
            .map(|m| m.to_string())
            .or_else(|| {
                if text.starts_with("----") {
                    Some("----".to_string())
                } else if line_start {
                    text.chars()
                        .next()
                        .filter(|c| matches!(c, '!' | '*' | '#' | '>' | ';' | ':' | '|'))
                        .map(|c| c.to_string())
                } else {
                    None
                }
            });
        if let Some(m) = hit {
            self.unhandled(format!(
                "wiki markup `{m}` in text `{}` (SugarCube wikifier markup is not lowered)",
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
            let saved_temps = std::mem::take(&mut self.temp_vars);
            self.closure_depth += 1;

            for setter_expr in &link.setters {
                self.lower_expr(setter_expr);
            }
            self.fb.ret(None);

            self.closure_depth -= 1;
            let built_fb = std::mem::replace(&mut self.fb, saved_fb);
            self.temp_vars = saved_temps;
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
        // Custom Macro.add() overrides shadow built-in lowering — EXCEPT for
        // "widget", which is a compile-time definition macro. Games override
        // "widget" to patch registration behavior (e.g. DoL adds DOL.Stack /
        // vStack frame management), but the compile-time outcome is identical:
        // the body must become a named widget_<name>() function. We can't
        // support the runtime wikifyEval() path used by the overriding handler,
        // so lower_widget always wins for <<widget>> regardless of override.
        if self.overridden_macros.contains(mac.name.as_str()) && mac.name != "widget" {
            return self.lower_unknown_macro(mac);
        }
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
            "link" | "linkappend" | "linkprepend" | "linkreplace" | "button" => {
                self.lower_link_macro(mac);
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
            "audio" | "masteraudio" | "cacheaudio" | "waitforaudio" | "removeaudiogroup"
            | "removeplaylist" | "playlist" | "createplaylist" | "createaudiogroup" => {
                self.lower_audio_macro(mac);
            }

            // DOM macros
            "replace" | "append" | "prepend" | "remove" | "copy" | "addclass" | "removeclass"
            | "toggleclass" => {
                self.lower_dom_macro(mac);
            }

            // Interactive element macros
            "textbox" | "textarea" | "numberbox" | "radiobutton" | "checkbox" | "listbox"
            | "cycle" => {
                self.lower_input_macro(mac);
            }

            // Timed/repeat macros
            "timed" | "repeat" => self.lower_timed_macro(mac),

            // type macro (animated typing)
            "type" => self.lower_timed_macro(mac),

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
            self.fb.br(merge_block, &[]);
            return;
        }

        let clause = &clauses[index];

        if clause.kind == "else" {
            self.lower_nodes(&clause.body);
            self.fb.br(merge_block, &[]);
            return;
        }

        let cond = match &clause.args {
            MacroArgs::Expr(expr) => self.lower_expr(expr),
            other => self.unhandled(format!(
                "`<<{}>>` clause condition {other:?}",
                clause.kind
            )),
        };

        let then_block = self.fb.create_block();
        let else_block = self.fb.create_block();

        self.fb.br_if(cond, then_block, &[], else_block, &[]);

        self.fb.switch_to_block(then_block);
        self.lower_nodes(&clause.body);
        self.fb.br(merge_block, &[]);

        self.fb.switch_to_block(else_block);
        self.lower_if_clauses(clauses, index + 1, merge_block);
    }

    fn lower_for(&mut self, mac: &MacroNode) {
        let args = self.primary_args(mac).clone();
        match &args {
            MacroArgs::ForCStyle { init, cond, update } => {
                self.lower_for_cstyle(init, cond, update, &mac.clauses);
            }
            MacroArgs::ForIn {
                value_var,
                key_var,
                collection,
            } => {
                self.lower_for_in(value_var, key_var.as_deref(), collection, &mac.clauses);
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

        self.fb.br(header_block, &[]);

        self.fb.switch_to_block(header_block);
        let cond_val = if let Some(cond_expr) = cond {
            self.lower_expr(cond_expr)
        } else {
            self.fb.const_bool(true)
        };
        self.fb.br_if(cond_val, body_block, &[], exit_block, &[]);

        self.fb.switch_to_block(body_block);
        for clause in clauses {
            self.lower_nodes(&clause.body);
        }
        self.fb.br(latch_block, &[]);

        self.fb.switch_to_block(latch_block);
        if let Some(update_expr) = update {
            self.lower_expr(update_expr);
        }
        self.fb.br(header_block, &[]);

        self.fb.switch_to_block(exit_block);
    }

    fn lower_for_in(
        &mut self,
        value_var: &str,
        key_var: Option<&str>,
        collection: &Expr,
        clauses: &[MacroClause],
    ) {
        let Some(value_name) = value_var.strip_prefix('_') else {
            self.unhandled(format!(
                "`<<for {value_var} range ...>>` (loop variable is not a `_temp` variable)"
            ));
            return;
        };
        if key_var.is_some() {
            self.unhandled(
                "two-variable `<<for _k, _v range ...>>` (SugarCube's first variable is the key; \
                 the parser and lowering treat it as the value)",
            );
            return;
        }
        let coll = self.lower_expr(collection);

        let iter_ty = self.fb.fresh_var();
        let iter = self
            .fb
            .system_call("SugarCube.Engine", "iterate", &[coll], iter_ty);

        let header_block = self.fb.create_block();
        let body_block = self.fb.create_block();
        let exit_block = self.fb.create_block();

        self.fb.br(header_block, &[]);

        self.fb.switch_to_block(header_block);
        let has_next =
            self.fb
                .system_call("SugarCube.Engine", "iterator_has_next", &[iter], Type::Bool);
        self.fb.br_if(has_next, body_block, &[], exit_block, &[]);

        self.fb.switch_to_block(body_block);
        let val_ty = self.fb.fresh_var();
        let next_val =
            self.fb
                .system_call("SugarCube.Engine", "iterator_next_value", &[iter], val_ty);
        let val_alloc = self.temp_for_write(value_name);
        self.fb.store(val_alloc, next_val);

        for clause in clauses {
            self.lower_nodes(&clause.body);
        }
        self.fb.br(header_block, &[]);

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
        self.note_opaque_call("`<<include>>`");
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

    fn lower_input_macro(&mut self, mac: &MacroNode) {
        let method = mac.name.as_str();
        let args = self.collect_macro_args(mac);
        self.fb
            .system_call("SugarCube.Input", method, &args, Type::Void);

        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }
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

    fn lower_done(&mut self, mac: &MacroNode) {
        self.require_inert_body(mac);
        self.fb
            .system_call("SugarCube.Engine", "done_start", &[], Type::Void);

        for clause in &mac.clauses {
            self.lower_nodes(&clause.body);
        }

        self.fb
            .system_call("SugarCube.Engine", "done_end", &[], Type::Void);
    }

    fn lower_unknown_macro(&mut self, mac: &MacroNode) {
        self.note_opaque_call(&format!("call to `<<{}>>`", mac.name));
        let name_val = self.fb.const_string(mac.name.as_str());
        let args = self.collect_macro_args(mac);
        let mut all_args = vec![name_val];
        all_args.extend(args);

        self.fb
            .system_call("SugarCube.Widget", "call", &all_args, Type::Void);

        if !mac.clauses.is_empty() {
            self.fb
                .system_call("SugarCube.Widget", "content_start", &[], Type::Void);
            for clause in &mac.clauses {
                self.lower_nodes(&clause.body);
            }
            self.fb
                .system_call("SugarCube.Widget", "content_end", &[], Type::Void);
        }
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
                self.unhandled(format!(
                    "`<<{}>>` with arguments {other:?}",
                    mac.name
                ));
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
            c.is_whitespace() || matches!(c, '"' | '\'' | '`' | ',' | '[' | ']' | '(' | ')' | '{' | '}')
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
pub fn collect_widget_names(nodes: &[Node], out: &mut HashSet<String>) {
    for node in nodes {
        if let NodeKind::Macro(m) = &node.kind {
            if m.name == "widget" {
                for clause in &m.clauses {
                    if let MacroArgs::WidgetDef { name } = &clause.args {
                        out.insert(name.clone());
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
    registry: Option<&super::custom_macros::CustomMacroRegistry>,
    widgets: &HashSet<String>,
) -> Result<TranslateResult, CoreError> {
    let func_name = passage_func_name(name);
    let overrides = registry
        .map(|r| r.keys().cloned().collect())
        .unwrap_or_default();
    let mut ctx = TranslateCtx::new_with_overrides(&func_name, &ast.source, overrides);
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
    registry: Option<&super::custom_macros::CustomMacroRegistry>,
    widgets: &HashSet<String>,
) -> Result<(Function, Vec<Function>), CoreError> {
    let func_name = format!("widget_{name}");
    let overrides = registry
        .map(|r| r.keys().cloned().collect())
        .unwrap_or_default();
    let mut ctx = TranslateCtx::new_with_overrides(&func_name, source, overrides);
    ctx.known_widgets = widgets.clone();
    ctx.in_widget = true;

    // `_args` and `_contents` are set in State by the widget-call protocol
    // (`SugarCube.Widget.call` / `content_end`); read them at entry.
    for protocol in ["args", "contents"] {
        let state_name = ctx.fb.const_string(format!("_{protocol}"));
        let ty = ctx.fb.fresh_var();
        let val = ctx
            .fb
            .system_call("SugarCube.State", "get", &[state_name], ty);
        let alloc = ctx.alloc_temp(protocol);
        ctx.fb.store(alloc, val);
    }

    ctx.lower_nodes(body);
    ctx.fb.ret(None);
    ctx.check()?;

    let callbacks = std::mem::take(&mut ctx.setter_callbacks);
    Ok((ctx.fb.build(), callbacks))
}

/// Translate a user `<script>` block into an IR Function that evals the code.
pub fn translate_user_script(index: usize, code: &str) -> Function {
    let func_name = format!("__user_script_{index}");
    let mut ctx = TranslateCtx::new(&func_name, "");
    let code_val = ctx.fb.const_string(code);
    ctx.fb
        .system_call("SugarCube.Engine", "eval", &[code_val], Type::Void);
    ctx.fb.ret(None);
    ctx.fb.build()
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
        let ast = parser::parse(source, None);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let result = translate_passage("test", &ast, None, &HashSet::new()).unwrap();
        result.func
    }

    #[test]
    fn plain_text_emits_output() {
        let func = translate("Hello, world!");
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
    fn temp_var_alloc_and_use() {
        let func = translate("<<set _x to 42>><<print _x>>");
        let inst_count: usize = func.blocks.values().map(|b| b.insts.len()).sum();
        assert!(
            inst_count >= 3,
            "expected at least 3 instructions, got {inst_count}"
        );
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
        let func = translate("<<for _i to 0; _i lt 10; _i to _i + 1>>item<</for>>");
        assert!(
            func.blocks.len() >= 4,
            "expected at least 4 blocks, got {}",
            func.blocks.len()
        );
    }

    #[test]
    fn widget_extraction() {
        let source = "<<widget \"myWidget\">>body<</widget>>";
        let ast = parser::parse(source, None);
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
        let result = translate_passage("test", &ast, None, &HashSet::new()).unwrap();
        assert_eq!(result.widgets.len(), 1);
        assert_eq!(result.widgets[0].0, "myWidget");
    }

    #[test]
    fn arrow_params_not_resolved() {
        let source = "<<run [1,2].forEach((x) => x + 1)>>";
        let ast = parser::parse(source, None);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let result = translate_passage("test", &ast, None, &HashSet::new()).unwrap();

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
        let ast = parser::parse(source, None);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let result = translate_passage("test", &ast, None, &HashSet::new()).unwrap();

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

    /// A temp var read before any write is an error: temp variables are not shared
    /// across functions, so there is nothing to read it from.
    #[test]
    fn temp_var_read_before_write_is_an_error() {
        let ast = parser::parse("<<print _x>>", None);
        assert!(ast.errors.is_empty(), "parse errors: {:?}", ast.errors);
        let err = translate_passage("test", &ast, None, &HashSet::new()).err().unwrap();
        assert!(err.to_string().contains("before any assignment"), "{err}");
    }

    #[test]
    fn undefined_is_an_error() {
        let ast = parser::parse("<<set $x to undefined>>", None);
        assert!(translate_passage("test", &ast, None, &HashSet::new()).is_err());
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
            let ast = parser::parse(src, None);
            assert!(
                translate_passage("test", &ast, None, &HashSet::new()).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn unknown_macro_is_an_error_unless_widget_is_defined() {
        let ast = parser::parse("<<mystery>>", None);
        assert!(translate_passage("test", &ast, None, &HashSet::new()).is_err());
        let widgets: HashSet<String> = ["mystery".to_string()].into();
        assert!(translate_passage("test", &ast, None, &widgets).is_ok());
    }

    #[test]
    fn temp_write_then_widget_call_is_an_error() {
        let ast = parser::parse("<<set _x to 1>><<mystery>>", None);
        let widgets: HashSet<String> = ["mystery".to_string()].into();
        assert!(translate_passage("test", &ast, None, &widgets).is_err());
    }

    #[test]
    fn deferred_body_with_macro_is_an_error() {
        let ast = parser::parse("<<link \"go\">><<set $x to 1>><</link>>", None);
        assert!(translate_passage("test", &ast, None, &HashSet::new()).is_err());
        let ast = parser::parse("<<link \"go\">>plain text<</link>>", None);
        assert!(translate_passage("test", &ast, None, &HashSet::new()).is_ok());
    }
}
