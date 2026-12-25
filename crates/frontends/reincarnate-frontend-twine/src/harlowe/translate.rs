//! Harlowe AST → IR translation.
//!
//! Translates parsed Harlowe passage AST nodes into reincarnate-core IR
//! functions that call the Harlowe runtime (`runtime_fns`).
//!
//! Passage functions receive the runtime (`_rt`) and the renderer (`h`), and
//! produce output by calling content functions on the renderer, each of which
//! creates and appends a DOM node.

use std::collections::HashMap;

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::{
    BlockId, CmpKind, Constant, FuncId, Function, FunctionBuilder, FunctionSig, ModuleBuilder,
    Type, ValueId, Visibility,
};

use super::ast::*;
use super::expr;
use super::macros::{self, MacroKind};
use super::runtime_fns::{CONTEXT, FUNCTIONS, PASSAGE_DATAMAP, RUNTIME};
use super::FormatVersion;
use crate::extract::Passage;
use crate::runtime_fns::{self, ir_type};

/// Result of translating a Harlowe passage.
pub struct TranslateResult {
    /// The main passage function.
    pub func: Function,
}

/// Sanitize a passage name into a valid function name.
pub fn passage_func_name(name: &str) -> String {
    let sanitized: String = name
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '_' {
                c
            } else {
                '_'
            }
        })
        .collect();
    format!("passage_{sanitized}")
}

/// What the translation of a passage takes from the story it is in.
pub struct StoryContext<'a> {
    pub version: FormatVersion,
    pub passages: &'a [Passage],
    /// The function returning the datamap of the current passage
    /// (`current_passage_datamap`), if the story has any use for it.
    pub current_passage: Option<FuncId>,
}

/// Whether a passage's source has a call to one of the macros `names`.
fn calls_macro(source: &str, names: &[&str]) -> bool {
    source.match_indices('(').any(|(i, _)| {
        source[i + 1..]
            .split_once(':')
            .is_some_and(|(name, _)| names.contains(&macros::normalize_macro_name(name).as_str()))
    })
}

/// Emit the datamap that `(passage:)` returns for a passage (`passages`, 3.0.2 to 3.3.9).
fn passage_datamap(
    mb: &mut ModuleBuilder,
    fb: &mut FunctionBuilder,
    rt: ValueId,
    passage: &Passage,
    version: FormatVersion,
) -> Result<ValueId, String> {
    // 3.0.2 has none of these; which version before 3.2.1 added them is not known.
    if version > FormatVersion::new(3, 0, 2)
        && calls_macro(
            &passage.source,
            &["metadata", "storylet", "exclusivity", "urgency"],
        )
    {
        return Err(format!(
            "(passage:) of `{}`, whose metadata macros add entries to its datamap",
            passage.name
        ));
    }
    let tags: Vec<ValueId> = passage
        .tags_attribute
        .split(is_js_whitespace)
        .map(|tag| fb.const_string(tag))
        .collect();
    let tags = fb.array_init(&tags, Type::String);
    let args = [
        rt,
        fb.const_string("source"),
        fb.const_string(passage.source.as_str()),
        fb.const_string("tags"),
        tags,
        fb.const_string("name"),
        fb.const_string(passage.name.as_str()),
    ];
    runtime_fns::call(mb, fb, FUNCTIONS, "passage_datamap", &args, None).map_err(|e| e.to_string())
}

/// The characters `\s` matches in a JavaScript regular expression.
fn is_js_whitespace(c: char) -> bool {
    c == '\u{feff}' || c != '\u{85}' && c.is_whitespace()
}

/// Build the function that returns the datamap of the passage that is current when it
/// is called, if some passage uses it and every passage's datamap can be built.
pub fn current_passage_datamap(
    mb: &mut ModuleBuilder,
    passages: &[Passage],
    version: FormatVersion,
) -> Result<Option<Function>, CoreError> {
    if !passages
        .iter()
        .any(|p| calls_macro(&p.source, &["passage"]))
    {
        return Ok(None);
    }
    let sig = FunctionSig {
        params: vec![ir_type(mb, RUNTIME)],
        return_ty: ir_type(mb, PASSAGE_DATAMAP),
        defaults: vec![],
        has_rest_param: false,
    };
    let mut fb = FunctionBuilder::new(
        "current_passage_datamap",
        sig,
        Visibility::Public,
        mb.type_vars(),
    );
    let rt = fb.param(0);
    fb.name_value(rt, "_rt".to_string());
    let name = runtime_fns::call(mb, &mut fb, FUNCTIONS, "navigation_current", &[rt], None)?;
    let start = fb.current_block();
    let mut cases = Vec::new();
    for passage in passages {
        let block = fb.create_block();
        fb.switch_to_block(block);
        let Ok(datamap) = passage_datamap(mb, &mut fb, rt, passage, version) else {
            return Ok(None);
        };
        fb.ret(Some(datamap));
        cases.push((Constant::String(passage.name.clone()), block, vec![]));
    }
    fb.switch_to_block(start);
    // The current passage is one of the story's, so it is the last if no other.
    if let Some((_, last, _)) = cases.pop() {
        fb.switch(name, cases, (last, vec![]))?;
    }
    Ok(Some(fb.build()))
}

/// Translate a parsed Harlowe passage AST into an IR Function.
pub fn translate_passage(
    name: &str,
    ast: &PassageAst,
    source: &str,
    story: &StoryContext,
    mb: &mut ModuleBuilder,
) -> Result<TranslateResult, CoreError> {
    let func_name = passage_func_name(name);
    let sig = FunctionSig {
        params: vec![ir_type(mb, RUNTIME), ir_type(mb, CONTEXT)],
        return_ty: Type::Void,
        defaults: vec![],
        has_rest_param: false,
    };
    let mut fb = FunctionBuilder::new(&func_name, sig, Visibility::Public, mb.type_vars());
    let (rt, h) = (fb.param(0), fb.param(1));
    fb.name_value(rt, "_rt".to_string());
    fb.name_value(h, "h".to_string());
    let mut ctx = TranslateCtx {
        mb,
        fb,
        rt,
        h,
        story,
        temp_vars: HashMap::new(),
        it: None,
        passage_name: name.to_string(),
        source: source.to_string(),
        errors: Vec::new(),
    };

    ctx.emit_content(&ast.body);
    ctx.fb.ret(None);

    if !ctx.errors.is_empty() {
        return Err(crate::translation_error(&func_name, &ctx.errors));
    }

    Ok(TranslateResult {
        func: ctx.fb.build(),
    })
}

/// What `it` stands for (`section.Identifiers.it`).
#[derive(Clone)]
enum It {
    /// The current value of the target of the enclosing `to`.
    Target(Expr),
    /// The left operand of the last comparison.
    Operand(ValueId),
}

struct TranslateCtx<'a> {
    mb: &'a mut ModuleBuilder,
    fb: FunctionBuilder,
    /// The runtime, which the passage receives.
    rt: ValueId,
    /// The renderer, which the passage receives.
    h: ValueId,
    story: &'a StoryContext<'a>,
    temp_vars: HashMap<String, ValueId>,
    /// What `it` stands for at this point of the evaluation of a macro's arguments.
    it: Option<It>,
    /// Passage name, for diagnostic messages.
    passage_name: String,
    /// Raw passage source text, for span-based diagnostic context.
    source: String,
    /// Constructs this translator does not implement, one message each. Any entry
    /// makes translation of the passage fail.
    errors: Vec<String>,
}

/// Extract a short snippet of source text around a span for diagnostic messages.
/// Shows up to 60 chars of context, trimming leading/trailing whitespace.
fn source_context(source: &str, start: usize, end: usize) -> String {
    let src_bytes = source.as_bytes();
    let len = src_bytes.len();
    // Find line start/end
    let line_start = src_bytes[..start.min(len)]
        .iter()
        .rposition(|&b| b == b'\n')
        .map(|i| i + 1)
        .unwrap_or(0);
    let line_end = src_bytes[end.min(len)..]
        .iter()
        .position(|&b| b == b'\n')
        .map(|i| end + i)
        .unwrap_or(len);
    let line = &source[line_start..line_end.min(len)];
    let trimmed = line.trim();
    if trimmed.len() > 80 {
        format!("{}…", &trimmed[..80])
    } else {
        trimmed.to_string()
    }
}

/// The two sides of a comparison, if Harlowe's swapping them (as a token list, before
/// parsing it) gives the comparison of the same two expressions: not if the left side is
/// missing, or itself has an operator of the same precedence.
fn swappable(expr: &Expr, op: BinaryOp) -> Option<(&Expr, &Expr)> {
    let ExprKind::Binary { left, right, .. } = &expr.kind else {
        return None;
    };
    let missing = matches!(left.kind, ExprKind::It) && left.span.start == left.span.end;
    let regroups = matches!(
        &left.kind,
        ExprKind::Binary { op: inner, .. }
            if expr::precedence(*inner) == expr::precedence(op)
    );
    (!missing && !regroups).then_some((left, right))
}

/// The entry of a passage's datamap that `property` of `object` is, with its type, if
/// `object` is a call to `(passage:)` and always has it.
fn passage_entry(object: &Expr, property: &Expr) -> Option<(&'static str, Type)> {
    let (ExprKind::Ident(property) | ExprKind::Str(property)) = &property.kind else {
        return None;
    };
    match &object.kind {
        ExprKind::Paren(inner) => {
            let property = Expr {
                kind: ExprKind::Str(property.clone()),
                span: object.span,
            };
            passage_entry(inner, &property)
        }
        ExprKind::Call { name, .. } if macros::normalize_macro_name(name) == "passage" => {
            match property.as_str() {
                "source" => Some(("source", Type::String)),
                "name" => Some(("name", Type::String)),
                "tags" => Some(("tags", Type::Array(Box::new(Type::String)))),
                _ => None,
            }
        }
        _ => None,
    }
}

/// The operands of a chain of the logical operator `op`.
fn collect_operands<'e>(expr: &'e Expr, op: BinaryOp, operands: &mut Vec<&'e Expr>) {
    match &expr.kind {
        ExprKind::Binary {
            op: inner,
            left,
            right,
        } if *inner == op => {
            collect_operands(left, op, operands);
            collect_operands(right, op, operands);
        }
        _ => operands.push(expr),
    }
}

impl TranslateCtx<'_> {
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

    /// Call a function of the renderer. All but `h_display_passage` return the DOM node
    /// they created.
    fn content(&mut self, name: &str, args: &[ValueId]) -> ValueId {
        let args: Vec<ValueId> = std::iter::once(self.h)
            .chain(args.iter().copied())
            .collect();
        self.call(name, &args, None)
    }

    /// Call a function of the runtime object.
    fn runtime(&mut self, name: &str, args: &[ValueId], known: Option<Type>) -> ValueId {
        let args: Vec<ValueId> = std::iter::once(self.rt)
            .chain(args.iter().copied())
            .collect();
        self.call(name, &args, known)
    }

    fn known_type(&self, value: ValueId) -> Option<Type> {
        Some(self.fb.value_type(value)).filter(|ty| !matches!(ty, Type::InferVar(_)))
    }

    /// The type that all of the values have, if it is known.
    fn common_type(&self, values: &[ValueId]) -> Option<Type> {
        let (first, rest) = values.split_first()?;
        let ty = self.known_type(*first)?;
        rest.iter()
            .all(|&value| self.fb.value_type(value) == ty)
            .then_some(ty)
    }

    /// Show a value as `(print:)` does.
    fn print(&mut self, value: ValueId) -> ValueId {
        match self.fb.value_type(value) {
            Type::Float(64) | Type::Bool => self.content("h_print", &[value]),
            _ => self.content("h_print_markup", &[value]),
        }
    }

    /// Read the story variable `$name`.
    fn story_variable(&mut self, name: &str) -> ValueId {
        let name = self.fb.const_string(name);
        self.runtime("state_get", &[name], None)
    }

    /// Emit a passage link. Harlowe renders its text as markup, and does the same to a
    /// passage name that no passage has.
    fn passage_link(&mut self, text: ValueId, passage: ValueId) -> ValueId {
        for (value, what) in [(text, "text"), (passage, "passage name")] {
            match self.fb.try_get_const(value).cloned() {
                Some(Constant::String(s)) => {
                    let names_passage =
                        what == "passage name" && self.story.passages.iter().any(|p| p.name == s);
                    if !names_passage {
                        self.require_plain_text(&s);
                    }
                }
                Some(Constant::Null) => {}
                _ => {
                    self.unhandled(format!(
                        "link whose {what} is computed: Harlowe renders it as markup"
                    ));
                }
            }
        }
        self.content("h_link", &[text, passage])
    }

    /// Emit an element with the attributes `attrs` and the given content.
    fn element(
        &mut self,
        tag: &str,
        attrs: &[(String, String)],
        children: Vec<ValueId>,
    ) -> ValueId {
        let shorthand = match tag {
            "strong" => Some("h_strong"),
            "em" => Some("h_em"),
            "del" => Some("h_del"),
            "sup" => Some("h_sup"),
            "sub" => Some("h_sub"),
            _ => None,
        };
        if let (Some(name), []) = (shorthand, attrs) {
            return self.content(name, &children);
        }
        let mut args = vec![self.fb.const_string(tag)];
        if attrs.is_empty() {
            args.extend(children);
            return self.content("h_element", &args);
        }
        let attributes = self.attributes(attrs);
        args.push(self.fb.array_init(&attributes, Type::String));
        args.extend(children);
        self.content("h_element_with_attributes", &args)
    }

    fn attributes(&mut self, attrs: &[(String, String)]) -> Vec<ValueId> {
        attrs
            .iter()
            .flat_map(|(name, value)| [name, value])
            .map(|s| self.fb.const_string(s.as_str()))
            .collect()
    }

    /// Call the value macro `name` (normalized), or return `None` if it is not one the
    /// runtime implements. The types are the ones Harlowe 3.3.5 declares (`Macros.add(name,
    /// returnType, ...)` in `macrolib/values` and `macrolib/datastructures`), as far as the
    /// IR has them.
    fn value_macro(&mut self, name: &str, args: &[ValueId]) -> Option<ValueId> {
        // The macros that are a function of numbers: what computes them, and whether that
        // is a function of the runtime, which reports a result that is not a number.
        let (function, of_runtime, arity) = match name {
            "floor" => ("floor_f64", false, 1),
            "ceil" => ("ceil_f64", false, 1),
            "abs" => ("abs_f64", false, 1),
            "sign" => ("sign_f64", false, 1),
            "trunc" => ("trunc_f64", false, 1),
            "sin" => ("sin_f64", false, 1),
            "cos" => ("cos_f64", false, 1),
            "tan" => ("tan_f64", false, 1),
            "exp" => ("exp_f64", false, 1),
            "round" => ("math_round", false, 1),
            "sqrt" => ("math_sqrt", true, 1),
            "log" => ("math_log", true, 1),
            "log10" => ("math_log10", true, 1),
            "log2" => ("math_log2", true, 1),
            "pow" => ("math_pow", true, 2),
            "num" | "number" => ("num", true, 1),
            "min" | "max" => {
                let function = if name == "min" { "min_f64" } else { "max_f64" };
                return Some(match args.split_first() {
                    Some((&first, rest)) => rest.iter().fold(first, |a, &b| {
                        self.call(function, &[a, b], Some(Type::Float(64)))
                    }),
                    None => self.unhandled(format!("`({name}:)` without an argument")),
                });
            }
            "random" => {
                return Some(match args.len() {
                    1 | 2 => self.runtime("random", args, None),
                    n => self.unhandled(format!("`(random:)` with {n} arguments")),
                });
            }
            "str" | "string" => return Some(self.string_of(args)),
            "a" | "array" => {
                return Some(match self.common_type(args) {
                    Some(ty) => self.fb.array_init(args, ty),
                    None => {
                        let ty = Type::Array(Box::new(self.fb.fresh_var()));
                        self.runtime("array", args, Some(ty))
                    }
                });
            }
            "dm" | "datamap" => {
                let ty = Type::Map(
                    Box::new(Type::Union(vec![Type::String, Type::Float(64)])),
                    Box::new(self.fb.fresh_var()),
                );
                return Some(self.runtime("datamap", args, Some(ty)));
            }
            "ds" | "dataset" => return Some(self.runtime("dataset", args, None)),
            "either" => {
                let function = match self.common_type(args) {
                    Some(Type::Float(64)) => "either_num",
                    Some(Type::String) => "either_str",
                    Some(Type::Bool) => "either_bool",
                    _ => "either",
                };
                return Some(self.runtime(function, args, None));
            }
            _ => return None,
        };
        if args.len() != arity {
            return Some(self.unhandled(format!("`({name}:)` with {} arguments", args.len())));
        }
        Some(if of_runtime {
            self.runtime(function, args, None)
        } else {
            self.call(function, args, Some(Type::Float(64)))
        })
    }

    /// `(str:)`: its arguments as strings, joined.
    fn string_of(&mut self, args: &[ValueId]) -> ValueId {
        let known =
            |ty: Option<Type>| matches!(ty, Some(Type::String | Type::Float(64) | Type::Bool));
        if args.is_empty() || !args.iter().all(|&arg| known(self.known_type(arg))) {
            return self.runtime("str", args, None);
        }
        let mut result = None;
        for &arg in args {
            let text = match self.fb.value_type(arg) {
                Type::String => arg,
                _ => self.call("primitive_to_str", &[arg], Some(Type::String)),
            };
            result = Some(match result {
                Some(before) => self.call("concat_str", &[before, text], Some(Type::String)),
                None => text,
            });
        }
        result.expect("there is an argument")
    }

    /// The type of `lhs + rhs` or `lhs - rhs`. Harlowe raises an error for operands
    /// of different types (`twinescript/operations`), and either operator on two
    /// numbers or two strings gives a value of that type, so one known operand
    /// settles the result.
    fn plus_minus_type(&mut self, lhs: ValueId, rhs: ValueId) -> Type {
        [lhs, rhs]
            .into_iter()
            .map(|v| self.fb.value_type(v))
            .find(|ty| matches!(ty, Type::Float(64) | Type::String))
            .unwrap_or_else(|| self.fb.fresh_var())
    }

    /// The type of `object`'s `property`, which the object's type settles only for
    /// the length of a sequence.
    fn property_type(&mut self, object: ValueId, property: ValueId) -> Type {
        let is_length = matches!(
            self.fb.try_get_const(property),
            Some(Constant::String(name)) if name == "length"
        );
        if is_length && matches!(self.fb.value_type(object), Type::Array(_) | Type::String) {
            Type::Float(64)
        } else {
            self.fb.fresh_var()
        }
    }

    /// Record a construct that has no faithful lowering. The returned value is a
    /// placeholder for the caller's data flow; it is never emitted, because a
    /// recorded error makes the enclosing translation fail.
    fn unhandled(&mut self, what: impl std::fmt::Display) -> ValueId {
        self.errors
            .push(format!("in passage '{}': {what}", self.passage_name));
        self.fb.const_null()
    }

    /// Record an IR-builder refusal (e.g. a branch whose argument count does not
    /// match its target block) as the translation's error.
    fn record_core_error(&mut self, e: reincarnate_core::error::CoreError) {
        self.errors
            .push(format!("in passage '{}': {e}", self.passage_name));
    }

    /// `unhandled` for a macro call, with the source text of the call.
    fn unhandled_macro(&mut self, mac: &MacroNode, what: &str) -> ValueId {
        let snippet = source_context(&self.source, mac.span.start, mac.span.end);
        self.unhandled(format!("({}:) {what}\n  {snippet}", mac.name))
    }

    /// Harlowe matches hook names case-, dash- and underscore-insensitively, and `?page`,
    /// `?passage`, `?sidebar`, `?link` and `?this` select built-in structures rather than named
    /// hooks. The runtime matches the `name` attribute literally, so a name that is not already
    /// in canonical form, or that is a built-in name, is refused. Returns whether it is usable.
    fn check_hook_name(&mut self, name: &str) -> bool {
        let canonical = macros::normalize_macro_name(name) == name;
        let built_in = matches!(
            macros::normalize_macro_name(name).as_str(),
            "page" | "passage" | "sidebar" | "link" | "this"
        );
        if canonical && !built_in {
            return true;
        }
        self.unhandled(format!(
            "hook name `{name}`: Harlowe matches hook names case-, dash- and \
             underscore-insensitively and gives `page`, `passage`, `sidebar`, `link` and `this` \
             built-in meanings, which the runtime's literal attribute match does not"
        ));
        false
    }

    /// `(replace:)`-family macros take a hook reference. A string target (which Harlowe reads as
    /// a search for that text) has no lowering; only a `?name` hook reference does.
    fn check_hook_target(&mut self, mac: &MacroNode) -> bool {
        if matches!(
            mac.args.first().map(|a| &a.kind),
            Some(ExprKind::HookSelector(_))
        ) {
            return true;
        }
        self.unhandled_macro(
            mac,
            "with a first argument that is not a `?name` hook reference",
        );
        false
    }

    // ── Content emission (side-effect only) ─────────────────────────

    /// Emit content nodes as h.* calls in sequence. Side-effect only.
    fn emit_content(&mut self, nodes: &[Node]) {
        let mut i = 0;
        while i < nodes.len() {
            match &nodes[i].kind {
                NodeKind::HtmlOpen { tag, attrs } => {
                    let tag = tag.clone();
                    let attrs = attrs.clone();
                    let (children_end, _) = self.emit_html_element(nodes, i, &tag, &attrs);
                    i = children_end;
                }
                NodeKind::HtmlClose(_) => {
                    // Stray close tag — skip
                    i += 1;
                }
                // A changer without a hook in statement position (see `refuse_unattached_changer`).
                NodeKind::Macro(mac)
                    if mac.hook.is_none()
                        && macros::macro_kind(&mac.name) == MacroKind::Changer =>
                {
                    self.refuse_unattached_changer(mac);
                    i += 1;
                }
                _ => {
                    self.emit_node(&nodes[i]);
                    i += 1;
                }
            }
        }
    }

    /// Emit an HTML element: create element with children, append to current container.
    /// Returns (next_index_after_close, ()).
    fn emit_html_element(
        &mut self,
        nodes: &[Node],
        open_idx: usize,
        tag: &str,
        attrs: &[(String, String)],
    ) -> (usize, ()) {
        // Collect children as values (for nesting via arguments)
        let (children_end, child_vals) =
            self.collect_html_children_as_values(nodes, open_idx + 1, tag);
        self.element(tag, attrs, child_vals);

        (children_end, ())
    }

    /// Collect children between HtmlOpen and matching HtmlClose as ValueIds
    /// (for use as arguments to element methods).
    fn collect_html_children_as_values(
        &mut self,
        nodes: &[Node],
        start: usize,
        close_tag: &str,
    ) -> (usize, Vec<ValueId>) {
        let mut vals = Vec::new();
        let mut i = start;
        while i < nodes.len() {
            match &nodes[i].kind {
                NodeKind::HtmlClose(tag) if tag == close_tag => {
                    return (i + 1, vals);
                }
                NodeKind::HtmlOpen { tag, attrs } => {
                    let tag = tag.clone();
                    let attrs = attrs.clone();
                    let val = self.lower_html_element_as_value(nodes, i, &tag, &attrs);
                    vals.push(val.0);
                    i = val.1;
                }
                NodeKind::HtmlClose(_) => {
                    // Mismatched close tag — stop here
                    return (i + 1, vals);
                }
                NodeKind::Macro(mac)
                    if mac.hook.is_none()
                        && macros::macro_kind(&mac.name) == MacroKind::Changer =>
                {
                    vals.push(self.refuse_unattached_changer(mac));
                    i += 1;
                }
                _ => {
                    if let Some(v) = self.lower_node_as_value(&nodes[i]) {
                        vals.push(v);
                    }
                    i += 1;
                }
            }
        }
        (i, vals)
    }

    /// Lower an HTML element as a value (for nesting inside parent elements).
    /// Returns (value, next_index).
    fn lower_html_element_as_value(
        &mut self,
        nodes: &[Node],
        open_idx: usize,
        tag: &str,
        attrs: &[(String, String)],
    ) -> (ValueId, usize) {
        let (children_end, child_vals) =
            self.collect_html_children_as_values(nodes, open_idx + 1, tag);
        let val = self.element(tag, attrs, child_vals);
        (val, children_end)
    }

    /// Emit a single node as a side effect (h.* call).
    fn emit_node(&mut self, node: &Node) {
        match &node.kind {
            NodeKind::Text(text) => {
                self.require_plain_text(text);
                if !text.is_empty() {
                    let s = self.fb.const_string(text);
                    self.content("h_text", &[s]);
                }
            }
            NodeKind::Macro(mac) => {
                self.emit_macro(mac);
            }
            NodeKind::Hook(nodes) => {
                // Bare hook: emit content inline
                self.emit_content(nodes);
            }
            NodeKind::Link(link) => {
                let text = self.fb.const_string(&link.text);
                let passage = self.fb.const_string(&link.passage);
                self.passage_link(text, passage);
            }
            NodeKind::VarInterp(name) => {
                let val = self.load_variable(name);
                self.print(val);
            }
            NodeKind::HtmlOpen { tag, attrs } => {
                // Standalone open tag without matching close — emit as element
                self.emit_standalone_element(tag, attrs);
            }
            NodeKind::HtmlClose(_) => {}
            NodeKind::HtmlVoid { tag, attrs } => {
                self.emit_void_element(tag, attrs);
            }
            NodeKind::Markup { tag, .. } => {
                self.refuse_markup(tag);
            }
            NodeKind::ChangerApply { name, hook } => {
                self.emit_changer_apply(name, hook);
            }
            NodeKind::LineBreak => {
                self.content("h_br", &[]);
            }
            NodeKind::NamedHook { name, body } => {
                if name.is_empty() {
                    // Anonymous right-sided hook `[content]` — render body inline
                    for node in body {
                        self.emit_node(node);
                    }
                } else if self.check_hook_name(name) {
                    let name_val = self.fb.const_string(name);
                    let children = self.lower_children_as_values(body);
                    let mut args = vec![name_val];
                    args.extend(children);
                    self.content("h_named_hook", &args);
                }
            }
        }
    }

    /// Lower a single node as a value (for use as argument to parent element).
    fn lower_node_as_value(&mut self, node: &Node) -> Option<ValueId> {
        match &node.kind {
            NodeKind::Text(text) => {
                self.require_plain_text(text);
                if text.is_empty() {
                    None
                } else {
                    let s = self.fb.const_string(text);
                    Some(self.content("h_text", &[s]))
                }
            }
            NodeKind::Macro(mac) => self.lower_macro_as_value(mac),
            NodeKind::Hook(nodes) => {
                // Emit children inline — each produces its own h.* call
                for node in nodes {
                    self.emit_node(node);
                }
                None
            }
            NodeKind::Link(link) => {
                let text = self.fb.const_string(&link.text);
                let passage = self.fb.const_string(&link.passage);
                Some(self.passage_link(text, passage))
            }
            NodeKind::VarInterp(name) => {
                let val = self.load_variable(name);
                Some(self.print(val))
            }
            NodeKind::HtmlOpen { tag, attrs } => {
                Some(self.lower_standalone_element_as_value(tag, attrs))
            }
            NodeKind::HtmlClose(_) => None,
            NodeKind::HtmlVoid { tag, attrs } => Some(self.lower_void_element(tag, attrs)),
            NodeKind::Markup { tag, .. } => Some(self.refuse_markup(tag)),
            NodeKind::ChangerApply { name, hook } => {
                Some(self.lower_changer_apply_as_value(name, hook))
            }
            NodeKind::LineBreak => Some(self.content("h_br", &[])),
            NodeKind::NamedHook { name, body } => {
                if name.is_empty() {
                    // Anonymous right-sided hook — emit body inline, no value
                    for node in body {
                        self.emit_node(node);
                    }
                    None
                } else if self.check_hook_name(name) {
                    let name_val = self.fb.const_string(name);
                    let children = self.lower_children_as_values(body);
                    let mut args = vec![name_val];
                    args.extend(children);
                    Some(self.content("h_named_hook", &args))
                } else {
                    None
                }
            }
        }
    }

    // ── Node helpers ────────────────────────────────────────────────

    fn load_variable(&mut self, name: &str) -> ValueId {
        if let Some(stripped) = name.strip_prefix('$') {
            self.story_variable(stripped)
        } else if let Some(stripped) = name.strip_prefix('_') {
            self.get_or_load_temp(stripped)
        } else {
            self.story_variable(name)
        }
    }

    fn emit_standalone_element(&mut self, tag: &str, attrs: &[(String, String)]) {
        self.element(tag, attrs, Vec::new());
    }

    fn lower_standalone_element_as_value(
        &mut self,
        tag: &str,
        attrs: &[(String, String)],
    ) -> ValueId {
        self.element(tag, attrs, Vec::new())
    }

    fn emit_void_element(&mut self, tag: &str, attrs: &[(String, String)]) {
        self.lower_void_element(tag, attrs);
    }

    fn lower_void_element(&mut self, tag: &str, attrs: &[(String, String)]) -> ValueId {
        match tag {
            "br" => self.content("h_br", &[]),
            "hr" => self.content("h_hr", &[]),
            "img" if attrs.iter().any(|(k, _)| k != "src") => {
                self.unhandled("`<img>` with attributes other than `src`")
            }
            "img" => {
                let src = attrs
                    .iter()
                    .find(|(k, _)| k == "src")
                    .map(|(_, v)| v.as_str())
                    .unwrap_or("");
                let src_val = self.fb.const_string(src);
                self.content("h_img", &[src_val])
            }
            _ => {
                let tag_val = self.fb.const_string(tag);
                let mut args = vec![tag_val];
                args.extend(self.attributes(attrs));
                self.content("h_void_element", &args)
            }
        }
    }

    /// Harlowe's inline markup (`**`, `//`, `~~`, `^^`, `*`, `''`) is recognised by an
    /// approximation of Harlowe's lexer and is not lowered.
    fn refuse_markup(&mut self, tag: &str) -> ValueId {
        self.unhandled(format!(
            "`<{tag}>` inline markup (the markup parser only approximates Harlowe's lexer)"
        ))
    }

    /// Text is emitted literally, but Harlowe's lexer gives meaning to many characters
    /// (markup, headings, rules, lists, tables, hook names, escapes, ...). Text is
    /// lowered only when it is provably plain: every character is a letter, a digit,
    /// whitespace, or one of `, + %`.
    fn require_plain_text(&mut self, text: &str) {
        let provably_plain =
            |c: char| c.is_alphanumeric() || c.is_whitespace() || matches!(c, ',' | '+' | '%');
        if let Some(c) = text.chars().find(|&c| !provably_plain(c)) {
            self.unhandled(format!(
                "text `{}` contains `{c}`, which may begin Harlowe markup that is not lowered",
                text.trim()
            ));
        }
    }

    fn emit_changer_apply(&mut self, name: &str, hook: &[Node]) {
        self.lower_changer_apply_as_value(name, hook);
    }

    fn lower_changer_apply_as_value(&mut self, name: &str, hook: &[Node]) -> ValueId {
        let changer = if let Some(stripped) = name.strip_prefix('$') {
            self.story_variable(stripped)
        } else {
            let stripped = name.strip_prefix('_').unwrap_or(name);
            self.get_or_load_temp(stripped)
        };
        let children: Vec<ValueId> = self.lower_children_as_values(hook);
        let mut args = vec![changer];
        args.extend(children);
        self.content("h_styled", &args)
    }

    /// Lower children as values (for element method arguments).
    fn lower_children_as_values(&mut self, nodes: &[Node]) -> Vec<ValueId> {
        let mut vals = Vec::new();
        let mut i = 0;
        while i < nodes.len() {
            match &nodes[i].kind {
                NodeKind::HtmlOpen { tag, attrs } => {
                    let tag = tag.clone();
                    let attrs = attrs.clone();
                    let (val, end) = self.lower_html_element_as_value(nodes, i, &tag, &attrs);
                    vals.push(val);
                    i = end;
                }
                NodeKind::HtmlClose(_) => {
                    i += 1;
                }
                // A changer without a hook in content position (see `refuse_unattached_changer`).
                NodeKind::Macro(mac)
                    if mac.hook.is_none()
                        && macros::macro_kind(&mac.name) == MacroKind::Changer =>
                {
                    vals.push(self.refuse_unattached_changer(mac));
                    i += 1;
                }
                _ => {
                    if let Some(v) = self.lower_node_as_value(&nodes[i]) {
                        vals.push(v);
                    }
                    i += 1;
                }
            }
        }
        vals
    }

    // ── Macro emission (side-effect context) ────────────────────────

    fn emit_macro(&mut self, mac: &MacroNode) {
        self.it = None;
        // Unknown macro call: `($storyVar: args)` or `(_tempVar: args)` in statement position.
        // The callee variable holds a custom macro closure created with `(macro:)`.
        if let Some(var_name) = mac.name.strip_prefix('$') {
            let callee_val = self.story_variable(var_name);
            let arg_vals: Vec<ValueId> = mac.args.iter().map(|a| self.lower_expr(a)).collect();
            let ty = self.fb.fresh_var();
            self.fb.call_indirect(callee_val, &arg_vals, ty);
            return;
        }
        if let Some(var_name) = mac.name.strip_prefix('_') {
            let callee_val = self.get_or_load_temp(var_name);
            let arg_vals: Vec<ValueId> = mac.args.iter().map(|a| self.lower_expr(a)).collect();
            let ty = self.fb.fresh_var();
            self.fb.call_indirect(callee_val, &arg_vals, ty);
            return;
        }
        match mac.name.as_str() {
            // State (side effects)
            "set" => self.lower_set(mac),
            "put" => self.lower_put(mac),

            // Control flow — emit directly (no value)
            "if" | "unless" => {
                self.emit_if(mac);
            }
            "for" | "loop" => {
                self.emit_for(mac);
            }

            // Navigation (side effect)
            "goto" => self.lower_goto(mac),

            // Display (side effect — emits inline)
            "display" => self.emit_display(mac),

            // Print (side effect — emits text)
            "print" => self.emit_print(mac),

            // Links (side effect — emits link element)
            "link" | "linkreplace" => {
                self.emit_link_macro(mac);
            }
            "linkgoto" => {
                self.emit_link_goto(mac);
            }

            // URL navigation
            "openurl" => self.lower_open_url(mac),

            // Changers (side effect when hook present, otherwise create changer value)
            "color" | "colour" | "textcolour" | "textcolor" | "textstyle" | "font"
            | "transition" | "t8n" | "transitionarrive" | "transitiondepart" | "hoverstyle"
            | "css" | "background" | "opacity" => {
                self.emit_changer(mac);
            }

            // Timed
            "live" => {
                self.emit_live(mac);
            }
            "stop" => {
                self.unhandled_macro(mac, "has no lowering");
            }

            // Value macros — print result
            "str" | "string" | "num" | "number" | "random" | "either" | "a" | "array" | "dm"
            | "datamap" | "ds" | "dataset" => {
                self.emit_value_macro_standalone(mac);
            }

            // DOM manipulation (side effects)
            "replace" | "append" | "prepend" => {
                self.lower_dom_macro(mac);
            }

            // Click (side effects)
            "clickreplace" | "clickappend" | "clickprepend" => {
                self.lower_click_macro(mac);
            }

            "ignore" => {
                self.unhandled_macro(mac, "has no lowering");
            }

            // Storylet system (Harlowe 3.3+) and sidebar icons
            "storylet" | "exclusivity" | "iconundo" | "iconredo" | "iconrestart" => {
                self.unhandled_macro(mac, "has no runtime implementation");
            }

            // HAL (Harlowe Audio Library) macros
            "track" => self.lower_hal(mac, "audio_track"),
            "playlist" => self.lower_hal(mac, "audio_playlist"),
            "group" => self.lower_hal(mac, "audio_group"),
            "masteraudio" => self.lower_hal(mac, "audio_master_audio"),
            "newtrack" => self.lower_hal(mac, "audio_define_track"),
            "newplaylist" => self.lower_hal(mac, "audio_define_playlist"),
            "newgroup" => self.lower_hal(mac, "audio_define_group"),

            // Undo — navigate back one turn
            "undo" => {
                self.runtime("navigation_undo", &[], None);
            }

            // `(else-if:)` / `(else:)` outside an if-chain depend on the state of the
            // previous hook, which is not modelled.
            "elseif" | "else" => {
                self.unhandled_macro(mac, "outside an if-chain");
            }

            // Custom macro definitions (`(macro:)`) and their `(output:)` returns have no
            // lowering: the parameter type annotations are checked by Harlowe at call time.
            "macro" | "output" | "outputdata" => {
                self.unhandled_macro(mac, "custom macros have no lowering");
            }

            // Unknown — route via macro_kind() before falling to unknown
            _ => match macros::macro_kind(&mac.name) {
                MacroKind::Changer => {
                    self.emit_changer(mac);
                }
                MacroKind::Value => {
                    self.emit_value_macro_standalone(mac);
                }
                _ => {
                    self.unhandled_macro(mac, "is not a macro this translator implements");
                }
            },
        }
    }

    // ── Macro lowering as value (for nesting inside elements) ───────

    fn lower_macro_as_value(&mut self, mac: &MacroNode) -> Option<ValueId> {
        self.it = None;
        // Unknown macro call in value position: `($storyVar: args)` or `(_tempVar: args)`.
        if let Some(var_name) = mac.name.strip_prefix('$') {
            let callee_val = self.story_variable(var_name);
            let arg_vals: Vec<ValueId> = mac.args.iter().map(|a| self.lower_expr(a)).collect();
            let ty = self.fb.fresh_var();
            return Some(self.fb.call_indirect(callee_val, &arg_vals, ty));
        }
        if let Some(var_name) = mac.name.strip_prefix('_') {
            let callee_val = self.get_or_load_temp(var_name);
            let arg_vals: Vec<ValueId> = mac.args.iter().map(|a| self.lower_expr(a)).collect();
            let ty = self.fb.fresh_var();
            return Some(self.fb.call_indirect(callee_val, &arg_vals, ty));
        }
        match mac.name.as_str() {
            // State macros don't produce values
            "set" | "put" => {
                self.emit_macro(mac);
                None
            }

            // Control flow — not yet supported as value child
            "if" | "unless" => {
                self.emit_if(mac);
                None
            }
            "for" | "loop" => {
                self.emit_for(mac);
                None
            }

            "goto" => {
                self.lower_goto(mac);
                None
            }

            "display" => {
                self.emit_display(mac);
                None
            }

            "print" => {
                if let Some(arg) = mac.args.first() {
                    let val = self.lower_expr(arg);
                    Some(self.print(val))
                } else {
                    None
                }
            }

            "link" | "linkreplace" => Some(self.lower_link_macro_as_value(mac)),
            "linkgoto" => Some(self.lower_link_goto_as_value(mac)),
            "openurl" => {
                self.lower_open_url(mac);
                None
            }

            "color" | "colour" | "textcolour" | "textcolor" | "textstyle" | "font"
            | "transition" | "t8n" | "transitionarrive" | "transitiondepart" | "hoverstyle"
            | "css" | "background" | "opacity" => self.lower_changer_as_value(mac),

            "live" => Some(self.lower_live_as_value(mac)),

            "stop" => Some(self.unhandled_macro(mac, "has no lowering")),

            "str" | "string" | "num" | "number" | "random" | "either" | "a" | "array" | "dm"
            | "datamap" | "ds" | "dataset" => Some(self.lower_value_macro_as_value(mac)),

            // Custom macro definitions (`(macro:)`) and their `(output:)` returns have no
            // lowering: the parameter type annotations are checked by Harlowe at call time.
            "macro" | "output" | "outputdata" => {
                Some(self.unhandled_macro(mac, "custom macros have no lowering"))
            }

            // Unknown — route via macro_kind() before falling back
            _ => match macros::macro_kind(&mac.name) {
                MacroKind::Changer => self.lower_changer_as_value(mac),
                MacroKind::Value => Some(self.lower_value_macro_as_value(mac)),
                _ => {
                    self.emit_macro(mac);
                    None
                }
            },
        }
    }

    // ── (set:) ─────────────────────────────────────────────────────

    fn lower_set(&mut self, mac: &MacroNode) {
        for arg in &mac.args {
            self.lower_assignment(arg);
        }
    }

    fn lower_put(&mut self, mac: &MacroNode) {
        for arg in &mac.args {
            self.lower_assignment(arg);
        }
    }

    fn lower_assignment(&mut self, expr: &Expr) {
        match &expr.kind {
            ExprKind::Assign { target, value } => {
                self.lower_assign(target, value);
            }
            _ => {
                self.unhandled("(set:)/(put:) argument that is not an assignment");
            }
        }
    }

    fn lower_assign(&mut self, target: &Expr, value: &Expr) -> ValueId {
        self.it = Some(It::Target(target.clone()));
        let val = self.lower_expr(value);
        self.store_to_target(target, val);
        val
    }

    fn store_to_target(&mut self, target: &Expr, value: ValueId) {
        match &target.kind {
            ExprKind::StoryVar(name) => {
                let n = self.fb.const_string(name.as_str());
                self.runtime("state_set", &[n, value], None);
            }
            ExprKind::TempVar(name) => {
                let n = self.fb.const_string(name.as_str());
                // Harlowe stores a copy of a collection.
                if !matches!(
                    self.fb.value_type(value),
                    Type::Float(64) | Type::String | Type::Bool
                ) {
                    self.runtime("state_check_temp_set", &[n, value], None);
                }
                let alloc = self.get_or_create_temp(name);
                self.fb.store(alloc, value);
            }
            ExprKind::Possessive { object, property } => {
                let obj = self.lower_expr(object);
                let prop = self.lower_expr(property);
                self.runtime("set_property", &[obj, prop, value], None);
            }
            _ => {
                self.unhandled("assignment to something that is not a variable or property");
            }
        }
    }

    // ── (if:) / (unless:) / (else-if:) / (else:) ──────────────────

    /// Emit if/unless as control flow — no value, just side effects.
    fn emit_if(&mut self, mac: &MacroNode) {
        let merge_block = self.fb.create_block();

        // Main condition
        let cond = if mac.args.is_empty() {
            self.unhandled_macro(mac, "without a condition")
        } else {
            let raw_cond = self.lower_expr(&mac.args[0]);
            self.check_boolean(raw_cond, &format!("the condition of `({}:)`", mac.name));
            if mac.name == "unless" {
                self.fb.not(raw_cond)
            } else {
                raw_cond
            }
        };

        let then_block = self.fb.create_block();
        let else_block = self.fb.create_block();

        if let Err(e) = self.fb.br_if(cond, then_block, &[], else_block, &[]) {
            self.record_core_error(e);
        }

        // Then body (hook)
        self.fb.switch_to_block(then_block);
        if let Some(ref hook) = mac.hook {
            self.emit_content(hook);
        }
        self.emit_gaps(&mac.clauses);
        if let Err(e) = self.fb.br(merge_block, &[]) {
            self.record_core_error(e);
        }

        // Else chain
        self.fb.switch_to_block(else_block);
        self.emit_if_clauses(&mac.clauses, 0, merge_block);

        self.fb.switch_to_block(merge_block);
    }

    /// Emit what separates clauses that are not taken.
    fn emit_gaps(&mut self, clauses: &[IfClause]) {
        for clause in clauses {
            self.emit_content(&clause.gap);
        }
    }

    fn emit_if_clauses(&mut self, clauses: &[IfClause], index: usize, merge_block: BlockId) {
        if index >= clauses.len() {
            // No else — just jump to merge
            if let Err(e) = self.fb.br(merge_block, &[]) {
                self.record_core_error(e);
            }
            return;
        }

        let clause = &clauses[index];
        self.emit_content(&clause.gap);

        if clause.kind == "else" {
            self.emit_content(&clause.body);
            if let Err(e) = self.fb.br(merge_block, &[]) {
                self.record_core_error(e);
            }
            return;
        }

        // else-if
        let cond = if let Some(ref cond_expr) = clause.cond {
            self.it = None;
            let cond = self.lower_expr(cond_expr);
            self.check_boolean(cond, &format!("the condition of `({}:)`", clause.kind));
            cond
        } else {
            self.unhandled(format!("`{}` clause without a condition", clause.kind))
        };

        let then_block = self.fb.create_block();
        let next_else = self.fb.create_block();

        if let Err(e) = self.fb.br_if(cond, then_block, &[], next_else, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(then_block);
        self.emit_content(&clause.body);
        self.emit_gaps(&clauses[index + 1..]);
        if let Err(e) = self.fb.br(merge_block, &[]) {
            self.record_core_error(e);
        }

        self.fb.switch_to_block(next_else);
        self.emit_if_clauses(clauses, index + 1, merge_block);
    }

    // ── (for:) ─────────────────────────────────────────────────────

    fn emit_for(&mut self, mac: &MacroNode) {
        self.refuse_closure(&format!("({}:)", mac.name), "its hook");
    }

    /// Refuse a construct whose lowering is a closure. The backend has no lowering for a
    /// closure reference (it carries a function name and captures, not the body), so the
    /// construct would fail at emit; it is refused here, naming it.
    fn refuse_closure(&mut self, construct: &str, what: &str) -> ValueId {
        self.unhandled(format!(
            "{construct}: {what} would be a closure, which the backend has no lowering for"
        ))
    }

    // ── (goto:) ────────────────────────────────────────────────────

    fn lower_goto(&mut self, mac: &MacroNode) {
        if let Some(arg) = mac.args.first() {
            let target = self.lower_expr(arg);
            self.runtime("navigation_goto", &[target], None);
        } else {
            self.unhandled_macro(mac, "without an argument");
        }
    }

    // ── (display:) ─────────────────────────────────────────────────

    fn emit_display(&mut self, mac: &MacroNode) {
        if let Some(arg) = mac.args.first() {
            let target = self.lower_expr(arg);
            self.content("h_display_passage", &[target]);
        } else {
            self.unhandled_macro(mac, "without an argument");
        }
    }

    // ── (print:) ───────────────────────────────────────────────────

    fn emit_print(&mut self, mac: &MacroNode) {
        if let Some(arg) = mac.args.first() {
            let val = self.lower_expr(arg);
            self.print(val);
        } else {
            self.unhandled_macro(mac, "without an argument");
        }
    }

    // ── (link:) ────────────────────────────────────────────────────

    fn emit_link_macro(&mut self, mac: &MacroNode) {
        self.lower_link_macro_as_value(mac);
    }

    fn lower_link_macro_as_value(&mut self, mac: &MacroNode) -> ValueId {
        if let Some(arg) = mac.args.first() {
            let text = self.lower_expr(arg);

            if mac.hook.is_some() {
                self.refuse_closure("(link:)", "its hook")
            } else {
                self.print(text)
            }
        } else {
            self.unhandled_macro(mac, "without an argument")
        }
    }

    fn emit_link_goto(&mut self, mac: &MacroNode) {
        self.lower_link_goto_as_value(mac);
    }

    fn lower_link_goto_as_value(&mut self, mac: &MacroNode) -> ValueId {
        if mac.args.len() >= 2 {
            let text = self.lower_expr(&mac.args[0]);
            let passage = self.lower_expr(&mac.args[1]);
            self.passage_link(text, passage)
        } else if let Some(arg) = mac.args.first() {
            let text = self.lower_expr(arg);
            self.passage_link(text, text)
        } else {
            self.unhandled_macro(mac, "without arguments")
        }
    }

    // ── Changers ───────────────────────────────────────────────────

    fn emit_changer(&mut self, mac: &MacroNode) {
        self.lower_changer_as_value(mac);
    }

    /// A changer in passage content that has no hook of its own is either composed with the
    /// changers after it (`(ch1)+(ch2)[hook]`, `(ch1)(ch2)[hook]`), which the runtime cannot do
    /// (it has no composed changer value), or not attached to anything, which Harlowe reports
    /// as an error. Both are refused.
    fn refuse_unattached_changer(&mut self, mac: &MacroNode) -> ValueId {
        self.unhandled_macro(
            mac,
            "without its own hook: composing changers is not implemented, and Harlowe reports \
             an unattached changer as an error",
        )
    }

    /// Lower an argument of the changer macro `name`. A colour name given directly to
    /// `(text-colour:)` or `(background:)` is passed as the string the runtime's colour
    /// resolver reads; any other colour use is refused by `lower_expr`.
    ///
    /// A string is a colour of CSS to `(text-colour:)`, where `"red"` is not Harlowe's `red`,
    /// and the address of an image to `(background:)`. Both take one that
    /// [`is_colour_code`] accepts as the colour it is.
    fn lower_changer_arg(&mut self, name: &str, arg: &Expr) -> ValueId {
        if !matches!(
            name,
            "color" | "colour" | "textcolour" | "textcolor" | "background"
        ) {
            return self.lower_expr(arg);
        }
        if let ExprKind::ColorLiteral(color) = &arg.kind {
            return self.fb.const_string(color.as_str());
        }
        let value = self.lower_expr(arg);
        let is_code = matches!(self.fb.try_get_const(value),
            Some(Constant::String(s)) if is_colour_code(s));
        if self.fb.value_type(value) == Type::String && !is_code {
            return self.unhandled(format!(
                "`({name}:)` of a string that is not known to be a colour such as `#fff` or \
                 `rgb(1, 2, 3)`"
            ));
        }
        value
    }

    fn lower_changer_as_value(&mut self, mac: &MacroNode) -> Option<ValueId> {
        let builder_name = match mac.name.as_str() {
            "color" | "colour" | "textcolour" | "textcolor" => "h_color",
            "background" => "h_background",
            "textstyle" => "h_text_style",
            "font" => "h_font",
            "opacity" => "h_opacity",
            "css" => "h_css",
            "transition" | "t8n" | "transitionarrive" => "h_transition",
            "transitiondepart" => "h_transition_depart",
            "hoverstyle" => "h_hover_style",
            _ => {
                return Some(
                    self.unhandled_macro(mac, "changer has no runtime function to lower to"),
                );
            }
        };

        // Every remaining runtime builder takes exactly one value before its children; any
        // further argument would be read as hook content. (`(text-style:)` takes several
        // styles in Harlowe, which the runtime does not.)
        if mac.args.len() != 1 {
            return Some(self.unhandled_macro(mac, "must be given exactly one argument"));
        }

        if let Some(ref hook) = mac.hook {
            // Changer with hook → h.color("red", child1, child2)
            let mut call_args: Vec<ValueId> = mac
                .args
                .iter()
                .map(|a| self.lower_changer_arg(&mac.name, a))
                .collect();
            let children: Vec<ValueId> = self.lower_children_as_values(hook);
            call_args.extend(children);
            Some(self.content(builder_name, &call_args))
        } else if !matches!(
            mac.name.as_str(),
            "color" | "colour" | "background" | "font" | "opacity" | "css" | "transition"
        ) {
            // The runtime applies a changer value by its own (hyphenated) name; only the
            // names above are spelled identically after Harlowe name normalisation.
            Some(self.unhandled_macro(
                mac,
                "changer value: the runtime does not recognise this normalised name",
            ))
        } else {
            // Changer in expression context (no hook) → create_changer value
            let changer_name = self.fb.const_string(&mac.name);
            let args: Vec<ValueId> = mac
                .args
                .iter()
                .map(|a| self.lower_changer_arg(&mac.name, a))
                .collect();
            let mut call_args = vec![changer_name];
            call_args.extend(args);
            Some(self.runtime("create_changer", &call_args, None))
        }
    }

    // ── (live:) ────────────────────────────────────────────────────

    fn emit_live(&mut self, mac: &MacroNode) {
        self.lower_live_as_value(mac);
    }

    fn lower_live_as_value(&mut self, mac: &MacroNode) -> ValueId {
        if mac.args.is_empty() {
            self.unhandled_macro(mac, "without an interval");
        }

        if mac.hook.is_some() {
            self.refuse_closure("(live:)", "its hook")
        } else {
            self.unhandled_macro(mac, "without a hook")
        }
    }

    // ── Value macros (standalone) ──────────────────────────────────

    fn emit_value_macro_standalone(&mut self, mac: &MacroNode) {
        let val = self.lower_value_macro_as_value(mac);
        // If it has a hook, the styled call already emitted; otherwise print it
        if mac.hook.is_none() {
            self.print(val);
        }
    }

    fn lower_value_macro_as_value(&mut self, mac: &MacroNode) -> ValueId {
        let args: Vec<ValueId> = mac.args.iter().map(|a| self.lower_expr(a)).collect();
        let Some(result) = self.value_macro(&mac.name, &args) else {
            return self.unhandled_macro(mac, "has no function in the runtime");
        };
        if let Some(ref hook) = mac.hook {
            // Value macro with hook — use styled()
            let children: Vec<ValueId> = self.lower_children_as_values(hook);
            let mut styled_args = vec![result];
            styled_args.extend(children);
            self.content("h_styled", &styled_args)
        } else {
            result
        }
    }

    // ── DOM macros ─────────────────────────────────────────────────

    fn lower_dom_macro(&mut self, mac: &MacroNode) {
        if !self.check_hook_target(mac) {
            return;
        }
        if mac.hook.is_some() {
            self.refuse_closure(&format!("({}:)", mac.name), "its hook");
        } else {
            self.unhandled_macro(mac, "without a hook");
        }
    }

    // ── Click macros ───────────────────────────────────────────────

    fn lower_click_macro(&mut self, mac: &MacroNode) {
        if !self.check_hook_target(mac) {
            return;
        }
        if mac.hook.is_some() {
            self.refuse_closure(&format!("({}:)", mac.name), "its hook");
        } else {
            self.unhandled_macro(mac, "without a hook");
        }
    }

    // ── open-url ───────────────────────────────────────────────────

    /// `(open-url: url)` — open a URL in a new browser window.
    fn lower_open_url(&mut self, mac: &MacroNode) {
        if let Some(arg) = mac.args.first() {
            let url = self.lower_expr(arg);
            self.runtime("open_url", &[url], None);
        } else {
            self.unhandled_macro(mac, "without an argument");
        }
    }

    // ── HAL (Harlowe Audio Library) macros ─────────────────────────

    /// Forward a HAL macro to the function `name` of the audio runtime.
    fn lower_hal(&mut self, mac: &MacroNode, name: &str) {
        let args: Vec<ValueId> = mac.args.iter().map(|a| self.lower_expr(a)).collect();
        self.runtime(name, &args, None);
    }

    // ── Temp variable helpers ──────────────────────────────────────

    fn get_or_create_temp(&mut self, name: &str) -> ValueId {
        if let Some(&alloc) = self.temp_vars.get(name) {
            return alloc;
        }
        let ty = self.fb.fresh_var();
        let alloc = self.fb.alloc(ty);
        self.fb.name_value(alloc, format!("_{name}"));
        self.temp_vars.insert(name.to_string(), alloc);
        alloc
    }

    fn get_or_load_temp(&mut self, name: &str) -> ValueId {
        let alloc = self.get_or_create_temp(name);
        let ty = self.fb.fresh_var();
        self.fb.load(alloc, ty)
    }

    // ── Expression lowering ────────────────────────────────────────

    fn lower_expr(&mut self, expr: &Expr) -> ValueId {
        match &expr.kind {
            ExprKind::Number(n) => self.fb.const_float(*n),
            ExprKind::Str(s) => self.fb.const_string(s.as_str()),
            ExprKind::Bool(b) => self.fb.const_bool(*b),
            ExprKind::It => match self.it.clone() {
                Some(It::Target(target)) => self.lower_expr(&target),
                Some(It::Operand(value)) => value,
                None => self.unhandled(
                    "`it` that neither a `to` nor a comparison in the same macro call sets",
                ),
            },
            ExprKind::StoryVar(name) => self.story_variable(name),
            ExprKind::TempVar(name) => self.get_or_load_temp(name),
            ExprKind::Ident(name) => {
                // Harlowe keyword variables: special built-in values usable without ()
                match name.as_str() {
                    "visits" => {
                        // Harlowe's `visits` counts passages and `turns` counts moves
                        // (`State.turns`, `Identifiers.visits`): both are numbers.
                        self.runtime("state_current_visits", &[], None)
                    }
                    "turns" => self.runtime("state_turns", &[], None),
                    _ => self.unhandled(format!("bareword `{name}`")),
                }
            }
            // A Harlowe colour is a value of its own (it prints as a swatch, `+` blends two, `is`
            // compares them); the runtime has only strings. The one place a colour name is
            // faithfully a string is the argument of a colour changer (`lower_changer_arg`).
            ExprKind::ColorLiteral(color) => self.unhandled(format!(
                "colour `{color}` outside the argument of (text-colour:) or (background:): the \
                 runtime represents colours as strings"
            )),
            ExprKind::TimeLiteral(secs) => {
                self.unhandled(format!("time literal ({secs} seconds): it has no lowering"))
            }
            ExprKind::Ordinal(ord) => self.lower_ordinal(ord),
            ExprKind::Binary { op, left, right } => self.lower_binary(op, left, right),
            ExprKind::Unary { op, operand } => self.lower_unary(op, operand),
            ExprKind::Assign { target, value } => self.lower_assign(target, value),
            ExprKind::Call { name, args } => self.lower_call(name, args),
            ExprKind::Possessive { object, property } | ExprKind::Of { property, object } => {
                self.lower_property(object, property)
            }
            ExprKind::Paren(inner) => self.lower_expr(inner),
            // Named hook selector `?name` → CSS selector string for querySelectorAll
            ExprKind::HookSelector(name) => {
                if self.check_hook_name(name) {
                    let sel = format!("tw-hook[name='{name}']");
                    self.fb.const_string(sel.as_str())
                } else {
                    self.fb.const_null()
                }
            }
            // A spread must expand into separate arguments, which a value cannot do.
            ExprKind::Spread => self.unhandled("`...` spread"),
            ExprKind::Lambda { var } => self.refuse_closure(&format!("lambda `each _{var}`"), "it"),
            ExprKind::ViaLambda => self.refuse_closure("`via` lambda", "it"),
            ExprKind::FoldLambda { item_var, acc_var } => self.refuse_closure(
                &format!("lambda `each _{item_var} making _{acc_var}`"),
                "it",
            ),
            // Unknown macro call: `($var: args)` — callee holds a custom macro function.
            ExprKind::DynCall { callee, args } => {
                let callee_val = self.lower_expr(callee);
                let arg_vals: Vec<ValueId> = args.iter().map(|a| self.lower_expr(a)).collect();
                let ty = self.fb.fresh_var();
                self.fb.call_indirect(callee_val, &arg_vals, ty)
            }
            // `bind $var` / `2bind $var` — produce a { get, set } bind-ref object.
            // The runtime uses this to initialize the input and update the variable on change.
            ExprKind::Bind { two_way, target } => {
                // Temp variables are locals of the translated passage, not entries of the
                // runtime's temp store `bind_ref` reads and writes, so they cannot be bound.
                let name = match &target.kind {
                    ExprKind::StoryVar(n) => n.clone(),
                    ExprKind::TempVar(n) => {
                        return self.unhandled(format!("`bind` of the temp variable `_{n}`"));
                    }
                    _ => {
                        return self.unhandled("`bind` of something other than a story variable");
                    }
                };
                let name_val = self.fb.const_string(&name);
                let two_way_val = self.fb.const_bool(*two_way);
                let is_story_val = self.fb.const_bool(true);
                self.runtime(
                    "state_bind_ref",
                    &[name_val, is_story_val, two_way_val],
                    None,
                )
            }
            ExprKind::Error(msg) => {
                self.unhandled(format!("expression that failed to parse: {msg:?}"))
            }
        }
    }

    fn lower_property(&mut self, object: &Expr, property: &Expr) -> ValueId {
        let obj = self.lower_expr(object);
        let (prop, ty) = if let Some((entry, ty)) = passage_entry(object, property) {
            (self.fb.const_string(entry), ty)
        } else {
            let prop = self.lower_expr(property);
            (prop, self.property_type(obj, prop))
        };
        self.runtime("get_property", &[obj, prop], Some(ty))
    }

    /// `(passage:)`, `(passage: "")` and `(passage: name)`.
    fn lower_passage(&mut self, args: &[Expr]) -> ValueId {
        let story = self.story;
        let name = match args {
            [] => "",
            [Expr {
                kind: ExprKind::Str(name),
                ..
            }] => name,
            _ => {
                return self.unhandled(
                    "`(passage:)` with a computed name: Harlowe reports an error if no passage \
                     has it",
                );
            }
        };
        if name.is_empty() {
            return match story.current_passage {
                Some(func) => {
                    let ty = ir_type(self.mb, PASSAGE_DATAMAP);
                    self.fb.call(func, &[self.rt], ty)
                }
                None => self.unhandled(
                    "`(passage:)` of the current passage: a passage of the story has metadata \
                     macros, which add entries to its datamap",
                ),
            };
        }
        let Some(passage) = story.passages.iter().find(|p| p.name == name) else {
            return self.unhandled(format!(
                "`(passage: \"{name}\")`: no passage has the name, which Harlowe reports as an error"
            ));
        };
        match passage_datamap(self.mb, &mut self.fb, self.rt, passage, story.version) {
            Ok(datamap) => datamap,
            Err(e) => self.unhandled(e),
        }
    }

    fn lower_ordinal(&mut self, ord: &Ordinal) -> ValueId {
        match ord {
            Ordinal::Length => self.fb.const_string("length"),
            Ordinal::Nth(_) | Ordinal::NthLast(_) | Ordinal::Last | Ordinal::Range { .. } => self
                .unhandled(
                    "ordinal (`1st`, `last`, `2ndlast`, ranges): an ordinal is not a number, and \
                     the IR has no ordinal value",
                ),
        }
    }

    /// Whether the value stands for an expression already refused (`unhandled`), whose
    /// type says nothing. Harlowe has no null of its own.
    fn is_refused(&self, value: ValueId) -> bool {
        matches!(self.fb.try_get_const(value), Some(Constant::Null))
    }

    /// Refuse a value that is known not to be the boolean Harlowe requires. A value of
    /// a type that is not known yet is left to whatever determines the type: `fb.not`
    /// and its like take booleans only.
    fn check_boolean(&mut self, value: ValueId, what: &str) {
        let ty = self.fb.value_type(value);
        if !self.is_refused(value) && !matches!(ty, Type::Bool | Type::InferVar(_)) {
            self.unhandled(format!(
                "{what} is not a boolean, which Harlowe reports as an error"
            ));
        }
    }

    fn lower_binary(&mut self, op: &BinaryOp, left: &Expr, right: &Expr) -> ValueId {
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            return self.lower_logical(*op, left, right);
        }
        let lhs = self.lower_expr(left);
        let rhs = self.lower_expr(right);

        match op {
            BinaryOp::Add | BinaryOp::Plus => {
                let string = Some(Type::String);
                if self.known_type(lhs) == string && self.known_type(rhs) == string {
                    return self.call("concat_str", &[lhs, rhs], string);
                }
                self.plus_or_minus(FunctionBuilder::add, "plus", lhs, rhs)
            }
            BinaryOp::Sub => self.plus_or_minus(FunctionBuilder::sub, "minus", lhs, rhs),
            BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => self.unhandled(
                "`*` / `/` / `%`: Harlowe raises an error for non-number operands and for \
                 results that are not finite numbers; plain arithmetic does neither",
            ),
            _ => self.lower_comparison(*op, lhs, rhs),
        }
    }

    /// `lhs + rhs` or `lhs - rhs`: `numbers` if both are numbers, or else the runtime
    /// function `name`.
    fn plus_or_minus(
        &mut self,
        numbers: fn(&mut FunctionBuilder, ValueId, ValueId) -> Result<ValueId, CoreError>,
        name: &str,
        lhs: ValueId,
        rhs: ValueId,
    ) -> ValueId {
        if self.common_type(&[lhs, rhs]) == Some(Type::Float(64)) {
            return numbers(&mut self.fb, lhs, rhs).unwrap_or_else(|e| self.unhandled(e));
        }
        let ty = self.plus_minus_type(lhs, rhs);
        self.runtime(name, &[lhs, rhs], Some(ty))
    }

    /// Lower a comparison, which makes its left operand `it`.
    fn lower_comparison(&mut self, op: BinaryOp, lhs: ValueId, rhs: ValueId) -> ValueId {
        self.it = Some(It::Operand(lhs));
        let inequality = match op {
            BinaryOp::Lt => CmpKind::Lt,
            BinaryOp::Lte => CmpKind::Le,
            BinaryOp::Gt => CmpKind::Gt,
            BinaryOp::Gte => CmpKind::Ge,
            BinaryOp::Contains => {
                return self.runtime("contains", &[lhs, rhs], None);
            }
            BinaryOp::IsIn | BinaryOp::IsNotIn => {
                let is_in = self.runtime("is_in", &[lhs, rhs], None);
                if op == BinaryOp::IsIn {
                    return is_in;
                }
                if self.story.version < FormatVersion::new(3, 2, 1) {
                    return self.unhandled(
                        "`is not in`: Harlowe 3.0.2 has no such operator, and which version \
                         before 3.2.1 added it is not known",
                    );
                }
                return self.fb.not(is_in);
            }
            BinaryOp::Is | BinaryOp::IsNot => {
                return self.unhandled(
                    "`is` / `is not`: Harlowe compares structurally (arrays, datamaps, datasets), \
                     which a plain equality comparison does not",
                );
            }
            BinaryOp::IsA | BinaryOp::IsNotA => {
                return self.unhandled(
                    "`is a` / `is not a`: Harlowe's right-hand side is a datatype value, which the \
                     IR has no representation for",
                );
            }
            _ => unreachable!("{op:?} is not a comparison"),
        };
        for operand in [lhs, rhs] {
            let ty = self.fb.value_type(operand);
            if !self.is_refused(operand) && !matches!(ty, Type::Float(64) | Type::InferVar(_)) {
                return self.unhandled(format!(
                    "`{inequality:?}` with an operand that is not a number, which Harlowe reports \
                     as an error"
                ));
            }
        }
        self.fb.cmp(inequality, lhs, rhs)
    }

    fn lower_unary(&mut self, op: &UnaryOp, operand: &Expr) -> ValueId {
        let val = self.lower_expr(operand);
        match op {
            UnaryOp::Not => {
                self.check_boolean(val, "the operand of `not`");
                self.fb.not(val)
            }
            UnaryOp::Neg if !matches!(operand.kind, ExprKind::Number(_)) => self.unhandled(
                "unary `-` on a non-literal operand: Harlowe raises an error for a non-number \
                 operand; plain subtraction yields NaN",
            ),
            UnaryOp::Neg => {
                let zero = self.fb.const_float(0.0);
                match self.fb.sub(zero, val) {
                    Ok(v) => v,
                    Err(e) => self.unhandled(e),
                }
            }
        }
    }

    /// Lower `and` or `or`. Harlowe evaluates both operands and requires booleans of
    /// both (`operations`, `and` and `or`). If only one side is a comparison, an operand
    /// on the other side that is not a boolean is compared by the same operator:
    /// `$x > 1 and 5` is `$x > 1 and it > 5` (`elidedComparisonOperator`).
    fn lower_logical(&mut self, op: BinaryOp, left: &Expr, right: &Expr) -> ValueId {
        let (lhs, rhs) = match (self.comparison_in(left, op), self.comparison_in(right, op)) {
            (Some(comparison), None) => {
                if self.refuse_ambiguous(comparison, op) {
                    return self.fb.const_bool(false);
                }
                let lhs = self.lower_expr(left);
                (lhs, self.lower_elided(op, comparison, &[right]))
            }
            (None, Some(comparison)) => {
                if self.refuse_ambiguous(comparison, op) {
                    return self.fb.const_bool(false);
                }
                // `5 < $x` is read as `$x > 5`, so that `it` is `$x`.
                let (Some(reversed), Some((compared, it))) =
                    (comparison.reversed(), swappable(right, comparison))
                else {
                    return self.unhandled(format!(
                        "`{op:?}` with a comparison on its right side only, whose sides cannot be \
                         swapped"
                    ));
                };
                let it = self.lower_expr(it);
                let compared = self.lower_expr(compared);
                let lhs = self.lower_comparison(reversed, it, compared);
                let mut operands = Vec::new();
                collect_operands(left, op, &mut operands);
                (lhs, self.lower_elided(op, reversed, &operands))
            }
            _ => (self.lower_expr(left), self.lower_expr(right)),
        };
        for operand in [lhs, rhs] {
            self.check_boolean(operand, &format!("an operand of `{op:?}`"));
        }
        self.combine(op, lhs, rhs)
    }

    fn combine(&mut self, op: BinaryOp, lhs: ValueId, rhs: ValueId) -> ValueId {
        if op == BinaryOp::And {
            self.fb.bool_and(lhs, rhs)
        } else {
            self.fb.bool_or(lhs, rhs)
        }
    }

    /// Lower the operands of `op` that are compared to `it` by `comparison` unless they
    /// are booleans. A boolean replaces what the operands before it came to.
    fn lower_elided(&mut self, op: BinaryOp, comparison: BinaryOp, operands: &[&Expr]) -> ValueId {
        let values: Vec<ValueId> = operands.iter().map(|o| self.lower_expr(o)).collect();
        let mut result = None;
        for value in values {
            result = Some(match self.fb.value_type(value) {
                Type::Bool => value,
                Type::InferVar(_) => self.unhandled(format!(
                    "`{op:?}` with a comparison on one side only: whether the other side is \
                     compared too depends on whether its value is a boolean, which is not known"
                )),
                _ => {
                    let Some(It::Operand(it)) = self.it else {
                        unreachable!("the comparison lowered before sets `it`")
                    };
                    let compared = self.lower_comparison(comparison, it, value);
                    match result {
                        Some(before) => self.combine(op, before, compared),
                        None => compared,
                    }
                }
            });
        }
        result.expect("`and` and `or` have an operand on either side")
    }

    /// Harlowe reports `__ is not __ and __` as ambiguous.
    fn refuse_ambiguous(&mut self, comparison: BinaryOp, op: BinaryOp) -> bool {
        let ambiguous = matches!(comparison, BinaryOp::IsNot | BinaryOp::IsNotA);
        if ambiguous {
            self.unhandled(format!(
                "`{comparison:?}` on one side only of `{op:?}`, which Harlowe reports as ambiguous"
            ));
        }
        ambiguous
    }

    /// The comparison an operand of the logical operator `op` consists of. It is looked
    /// for through the operands of `and` and `or` up to 3.2.2 (`compiler`), and of `op`
    /// alone from 3.3.1 (`runner`, `isComparisonOp`).
    fn comparison_in(&mut self, operand: &Expr, op: BinaryOp) -> Option<BinaryOp> {
        fn search(expr: &Expr, through: &[BinaryOp]) -> Option<BinaryOp> {
            match &expr.kind {
                ExprKind::Binary { op, .. } if op.is_comparison() => Some(*op),
                ExprKind::Binary { op, left, right } if through.contains(op) => {
                    search(left, through).or_else(|| search(right, through))
                }
                _ => None,
            }
        }
        let through_both = search(operand, &[BinaryOp::And, BinaryOp::Or]);
        let through_same = search(operand, &[op]);
        if self.story.version <= FormatVersion::new(3, 2, 2) {
            through_both
        } else if self.story.version >= FormatVersion::new(3, 3, 1) || through_both == through_same
        {
            through_same
        } else {
            self.unhandled("mixed `and` and `or` with a comparison: which Harlowe 3.3 versions look for the comparison through both is not known");
            None
        }
    }

    // ── Inline macro calls in expressions ──────────────────────────

    fn lower_call(&mut self, name: &str, args: &[Expr]) -> ValueId {
        // Names from ExprKind::Call (expression parser) may be un-normalized
        // (e.g. "sorted-by"). Normalize here so all match arms use the canonical form.
        let norm_buf;
        let name = if name.bytes().any(|b| b == b'-' || b.is_ascii_uppercase()) {
            norm_buf = macros::normalize_macro_name(name);
            norm_buf.as_str()
        } else {
            name
        };

        // Collection ops whose first argument is a lambda.
        if matches!(
            name,
            "find" | "somepass" | "allpass" | "nonepass" | "sortedby"
        ) {
            return self.refuse_closure(&format!("({name}:)"), "its lambda");
        }

        if name == "passage" {
            return self.lower_passage(args);
        }

        let lowered_args: Vec<ValueId> = args
            .iter()
            .map(|a| self.lower_changer_arg(name, a))
            .collect();
        if let Some(result) = self.value_macro(name, &lowered_args) {
            return result;
        }

        match name {
            "strreversed" | "stringreversed" | "trimmed" | "words" | "strrepeated"
            | "stringrepeated" | "strfind" | "stringfind" | "strreplaced" | "stringreplaced"
            | "replaced" | "sorted" | "reversed" | "shuffled" | "range" | "folded"
            | "interlaced" | "repeated" | "joined" | "subarray" | "substring" | "lowercase"
            | "uppercase" | "unique" => self.unhandled(format!(
                "function call `({name}:)`: the runtime has no implementation of it \
                 (it is also refused as a standalone macro)"
            )),
            "macro" | "output" | "outputdata" => self.unhandled("custom macros have no lowering"),
            name if macros::macro_kind(name) == MacroKind::Changer => {
                if !matches!(
                    name,
                    "color" | "colour" | "background" | "font" | "opacity" | "css" | "transition"
                ) {
                    return self.unhandled(format!(
                        "changer value `({name}:)` (the runtime does not recognise this normalised name)"
                    ));
                }
                let n = self.fb.const_string(name);
                let mut call_args = vec![n];
                call_args.extend(lowered_args);
                self.runtime("create_changer", &call_args, None)
            }
            _ => self.unhandled(format!("function call `({name}:)`")),
        }
    }
}

/// Whether a string is a colour to Harlowe itself: `#` and 3 or 6 hexadecimal digits
/// (`Colour.isHexString`), or `rgb`, `rgba`, `hsl` or `hsla` of 3 or 4 numbers
/// (`Colour.isCSS3Function`).
fn is_colour_code(s: &str) -> bool {
    if let Some(digits) = s.strip_prefix('#') {
        return matches!(digits.len(), 3 | 6) && digits.bytes().all(|b| b.is_ascii_hexdigit());
    }
    let Some((function, rest)) = s.split_once('(') else {
        return false;
    };
    let Some(arguments) = rest.strip_suffix(')') else {
        return false;
    };
    let is_number = |text: &str| {
        let digits = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_digit());
        match text.split_once('.') {
            Some((whole, fraction)) => digits(whole) && digits(fraction),
            None => digits(text),
        }
    };
    let arguments: Vec<&str> = arguments.split(',').map(str::trim).collect();
    matches!(function, "rgb" | "rgba" | "hsl" | "hsla")
        && matches!(arguments.len(), 3 | 4)
        && arguments.iter().enumerate().all(|(i, argument)| {
            let may_be_percentage = matches!(i, 1 | 2);
            let number = argument
                .strip_suffix('%')
                .filter(|_| may_be_percentage)
                .unwrap_or(argument);
            is_number(number)
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harlowe::parser;
    use reincarnate_core::ir::inst::Op;

    /// A story of no other passages.
    fn story(version: FormatVersion) -> StoryContext<'static> {
        StoryContext {
            version,
            passages: &[],
            current_passage: None,
        }
    }

    fn translate_in(
        version: FormatVersion,
        name: &str,
        ast: &PassageAst,
        source: &str,
    ) -> Result<TranslateResult, CoreError> {
        let mut mb = ModuleBuilder::new("test");
        translate_passage(name, ast, source, &story(version), &mut mb)
    }

    /// Translate a passage on its own, in a module that only it uses.
    fn translate(name: &str, ast: &PassageAst, source: &str) -> Result<TranslateResult, CoreError> {
        translate_in(FormatVersion::new(3, 3, 5), name, ast, source)
    }

    /// Temp variables are shared by reference with hooks and lambdas, which are
    /// lowered as separate functions: every closure that could see one is refused.
    #[test]
    fn closures_with_outer_temps_are_errors() {
        for src in [
            "(set: _a to 1)(link-repeat: \"x\")[(print: _a)]",
            "(link-repeat: \"x\")[(print: _a)]",
            "(set: _a to 1)(set: $r to (find: each _x where _x > _a, 1, 2))",
            "(set: _a to 1)(set: $r to (folded: each _x making _y via _x + _y + _a, 1, 2))",
            "(set: _a to 1)(for: each _x, ...(a: 1, 2))[(print: _x)]",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate("test", &ast, "").is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn test_plain_text_emits_h_text() {
        let ast = parser::parse("Hello world");
        let result = translate("test", &ast, "").unwrap();
        assert_eq!(result.func.name, "passage_test");
        assert_eq!(result.func.sig.params.len(), 2);
        assert_eq!(result.func.sig.return_ty, Type::Void);
    }

    /// Translate a passage and give the names of the functions it calls with the types of
    /// their results, in order.
    fn calls(src: &str) -> Vec<(String, Type)> {
        let mut mb = ModuleBuilder::new("test");
        let ast = parser::parse(src);
        let story = story(FormatVersion::new(3, 3, 5));
        let func = match translate_passage("test", &ast, src, &story, &mut mb) {
            Ok(result) => result.func,
            Err(e) => panic!("{src}: {e}"),
        };
        calls_in(&func, &mb)
    }

    fn calls_in(func: &Function, mb: &ModuleBuilder) -> Vec<(String, Type)> {
        let registry = mb.runtime_registry();
        func.insts
            .values()
            .filter_map(|inst| {
                let Op::Call { func: callee, .. } = &inst.op else {
                    return None;
                };
                let (name, _) = registry.iter().find(|(_, id)| *id == callee)?;
                Some((name.clone(), func.value_types[inst.result.unwrap()].clone()))
            })
            .collect()
    }

    /// The types of the results of the calls to `name` in a passage, in order.
    fn result_types(src: &str, name: &str) -> Vec<Type> {
        let calls = calls(src).into_iter();
        calls.filter(|(n, _)| n == name).map(|(_, ty)| ty).collect()
    }

    fn names(src: &str) -> Vec<String> {
        calls(src).into_iter().map(|(name, _)| name).collect()
    }

    #[test]
    fn content_is_a_dom_node() {
        let mut mb = ModuleBuilder::new("test");
        let ast = parser::parse("Hello\n(print: 1)");
        let story = story(FormatVersion::new(3, 3, 5));
        let func = translate_passage("test", &ast, "", &story, &mut mb)
            .unwrap()
            .func;
        let calls = calls_in(&func, &mb);
        let module = mb.build();
        let name = |ty: &Type| match ty {
            Type::Instance(id, _) => module.type_name_opt(*id).map(str::to_string),
            _ => None,
        };
        let params: Vec<_> = func.sig.params.iter().map(name).collect();
        assert_eq!(
            params,
            [Some("HarloweRuntime".into()), Some("HarloweContext".into())]
        );
        assert_eq!(calls.len(), 3);
        for (function, ty) in &calls {
            assert_eq!(name(ty).as_deref(), Some("Node"), "{function}");
        }
    }

    /// Harlowe 3.3.7: `"red"` is CSS's red, and a background is an image unless it is a
    /// colour code.
    #[test]
    fn a_string_is_a_colour_only_if_it_is_a_colour_code() {
        for (src, taken) in [
            ("(color: red)[a]", true),
            ("(color: \"#fff\")[a]", true),
            ("(background: \"rgba(1, 2%, 3, 0.5)\")[a]", true),
            ("(color: \"red\")[a]", false),
            ("(background: \"blue\")[a]", false),
            ("(background: \"a.png\")[a]", false),
            ("(color: \"rgb(1, 2)\")[a]", false),
        ] {
            let result = translate("test", &parser::parse(src), src);
            assert_eq!(result.is_ok(), taken, "{src}");
        }
    }

    /// The attributes of an element are not among its content.
    #[test]
    fn attributes_are_apart_from_the_content() {
        assert_eq!(
            names("<b class=\"x\">a</b><b>c</b><em>d</em>"),
            [
                "h_text",
                "h_element_with_attributes",
                "h_text",
                "h_element",
                "h_text",
                "h_em"
            ]
        );
    }

    /// Harlowe renders the text of a link as markup.
    #[test]
    fn link_text_is_plain() {
        assert_eq!(names("[[Go on->Hall]]"), ["h_link"]);
        for src in ["[[''Go''->Hall]]", "(link-goto: $a, \"Hall\")"] {
            assert!(
                translate("test", &parser::parse(src), src).is_err(),
                "{src}"
            );
        }
    }

    /// The return types Harlowe 3.3.5 declares for its macros.
    #[test]
    fn value_macros_have_their_declared_types() {
        for (src, method, ty) in [
            ("(set: $x to (random: 1, 6))", "random", Type::Float(64)),
            ("(set: $x to (num: \"6\"))", "num", Type::Float(64)),
            ("(set: $x to (str: $y))", "str", Type::String),
            ("(set: $x to (str: 6, \"a\"))", "concat_str", Type::String),
            ("(set: $x to (round: $y))", "math_round", Type::Float(64)),
            ("(set: $x to (min: 1, 2, 3))", "min_f64", Type::Float(64)),
            ("(set: $x to (either: 1, 2))", "either_num", Type::Float(64)),
            ("(random: 1, 6)", "random", Type::Float(64)),
        ] {
            let types = result_types(src, method);
            assert!(
                !types.is_empty() && types.iter().all(|t| *t == ty),
                "{src}: {types:?}"
            );
        }
        assert!(result_types("(set: $x to (a: 1, 2))", "array").is_empty());
        let array = result_types("(set: $x to (a: 1, \"b\"))", "array");
        assert!(
            matches!(&array[..], [Type::Array(elem)] if matches!(**elem, Type::InferVar(_))),
            "{array:?}"
        );
        for (src, method) in [
            ("(set: $x to (either: 1, \"a\"))", "either"),
            ("(set: $x to (ds: 1))", "dataset"),
        ] {
            let ty = result_types(src, method);
            assert!(matches!(ty[..], [Type::InferVar(_)]), "{src}: {ty:?}");
        }
    }

    /// Harlowe's `+` and `-` raise an error for operands of different types.
    #[test]
    fn plus_and_minus_have_the_type_of_a_known_operand() {
        for (src, method, ty) in [
            ("(set: $x to $x + 1)", "plus", Type::Float(64)),
            ("(set: $x to \"a\" + $x)", "plus", Type::String),
            ("(set: $x to $x - 1)", "minus", Type::Float(64)),
        ] {
            assert_eq!(result_types(src, method), [ty], "{src}");
        }
        assert_eq!(result_types("(print: 1 + 2)", "add_f64"), [Type::Float(64)]);
        let unknown = result_types("(set: $x to $x + $y)", "plus");
        assert!(matches!(unknown[..], [Type::InferVar(_)]), "{unknown:?}");
    }

    /// Whether `condition`, which is made of literals only, is folded to true.
    fn holds(version: FormatVersion, condition: &str) -> Result<bool, CoreError> {
        use reincarnate_core::pipeline::PassConfig;
        let src = format!("(if: {condition})[Y](else:)[N]");
        let mut mb = ModuleBuilder::new("test");
        let ast = parser::parse(&src);
        let func = translate_passage("test", &ast, &src, &story(version), &mut mb)?.func;
        let id = mb.add_function(func).unwrap();
        let pipeline =
            reincarnate_core::transforms::build_pipeline(&PassConfig::default()).unwrap();
        let module = pipeline.run(mb.build()).unwrap();
        let func = &module.functions[id];
        let shown: Vec<String> = func
            .blocks
            .values()
            .flat_map(|block| &block.insts)
            .filter_map(|&inst| match &func.insts[inst].op {
                Op::Const(Constant::String(text)) => Some(text.to_string()),
                _ => None,
            })
            .collect();
        match &shown[..] {
            [text] => Ok(text == "Y"),
            _ => panic!("{src} is not folded: {shown:?}"),
        }
    }

    /// What Harlowe 3.0.2, 3.2.1, 3.3.5 and 3.3.9 give; `None` is an error.
    #[test]
    fn logical_operators_are_harlowes() {
        let versions = [(3, 0, 2), (3, 2, 1), (3, 3, 5), (3, 3, 9)]
            .map(|(major, minor, patch)| FormatVersion::new(major, minor, patch));
        for (condition, expected) in [
            ("not (2 > 1)", Some(false)),
            ("true or false and false", Some(false)),
            // An operand that is not a boolean is compared like the other side.
            ("3 > 1 and 5", Some(false)),
            ("3 > 1 and 2", Some(true)),
            ("3 > 7 or 2", Some(true)),
            ("5 and 6 < 7", Some(true)),
            ("5 and 8 and 6 < 7", Some(false)),
            ("9 or 8 < 7", Some(false)),
            // A boolean replaces what the operands before it came to.
            ("9 and true and 5 < 7", Some(true)),
            ("3 > 1 and < 5", Some(true)),
            ("3 > 1 and it < 2", Some(false)),
            ("3 > 1 and (5 > 9)", Some(false)),
            ("3 is not > 5 and 4", Some(true)),
            ("1 and true", None),
            ("not 1", None),
            ("1 < 2 and 3 > 2 and 1 and 0 + 1", Some(false)),
        ] {
            for version in versions {
                assert_eq!(
                    holds(version, condition).ok(),
                    expected,
                    "{condition} in {version:?}"
                );
            }
        }
        // Up to 3.2.2 the comparison is looked for through `or` as well as `and`.
        for (condition, old) in [
            ("3 > 1 or 2 and 5", Some(false)),
            ("3 > 1 or 2 and 1", Some(true)),
        ] {
            let results = versions.map(|version| holds(version, condition).ok());
            assert_eq!(results, [old, old, None, None], "{condition}");
        }
        assert!(holds(FormatVersion::new(3, 3, 0), "3 > 1 or 2 and 5").is_err());
    }

    /// Whether the right side is compared too depends on its value.
    #[test]
    fn an_elided_comparison_needs_the_type_of_the_operand() {
        let ok = |src: &str| translate("test", &parser::parse(src), src).is_ok();
        assert!(ok("(if: $a > 1 and $b > 1)[x]"));
        assert!(ok("(if: $a and $b)[x]"));
        assert!(!ok("(if: $a > 1 and $b)[x]"));
        assert!(!ok("(if: 5 > 1 and \"a\")[x]"));
        assert!(!ok("(if: 1)[x]"));
        assert!(!ok("(unless: \"\")[x]"));
    }

    fn passage(name: &str, tags: &str, source: &str) -> Passage {
        Passage {
            pid: 1,
            name: name.to_string(),
            tags_attribute: tags.to_string(),
            tags: tags.split_whitespace().map(String::from).collect(),
            source: source.to_string(),
        }
    }

    /// `(passage:)` in a story of `passages`, translated by `version`.
    fn translate_story(
        version: FormatVersion,
        src: &str,
        passages: &[Passage],
    ) -> Result<(Function, Vec<(String, Type)>), CoreError> {
        let mut mb = ModuleBuilder::new("test");
        let current = current_passage_datamap(&mut mb, passages, version)?
            .map(|func| mb.add_function(func).unwrap());
        let story = StoryContext {
            version,
            passages,
            current_passage: current,
        };
        let func = translate_passage("test", &parser::parse(src), src, &story, &mut mb)?.func;
        let calls = calls_in(&func, &mb);
        Ok((func, calls))
    }

    #[test]
    fn passage_is_a_datamap() {
        let old = FormatVersion::new(3, 0, 2);
        let new = FormatVersion::new(3, 3, 9);
        let passages = [
            passage("A", "x  y", "(print: (passage:)'s name)"),
            passage("B", "", "(metadata: \"k\", 1)b"),
        ];
        let ok = |version, src: &str| translate_story(version, src, &passages).is_ok();
        // The entries that every passage has have the types of their values.
        for (src, ty) in [
            ("(set: $x to (passage: \"A\")'s name)", Type::String),
            ("(set: $x to source of (passage: \"A\"))", Type::String),
            (
                "(set: $x to (passage: \"\")'s tags)",
                Type::Array(Box::new(Type::String)),
            ),
        ] {
            let (_, calls) = translate_story(old, src, &passages).unwrap();
            let types: Vec<_> = calls
                .into_iter()
                .filter(|(name, _)| name == "get_property")
                .map(|(_, ty)| ty)
                .collect();
            assert_eq!(types, [ty], "{src}");
        }
        // Metadata macros add entries, but not in 3.0.2.
        assert!(ok(old, "(set: $x to (passage: \"B\"))"));
        assert!(!ok(new, "(set: $x to (passage: \"B\"))"));
        assert!(ok(new, "(set: $x to (passage: \"A\"))"));
        assert!(!ok(new, "(set: $x to (passage:))"));
        // Harlowe reports an error if no passage has the name.
        assert!(!ok(old, "(set: $x to (passage: \"C\"))"));
        assert!(!ok(old, "(set: $x to (passage: $y))"));
    }

    /// `(attr("tags") || "").split(/\\s/)`
    #[test]
    fn tags_split_like_javascript() {
        let split = |tags: &str| {
            tags.split(is_js_whitespace)
                .map(String::from)
                .collect::<Vec<_>>()
        };
        assert_eq!(split(""), [""]);
        assert_eq!(split("a  b\u{feff}c\u{85}d"), ["a", "", "b", "c\u{85}d"]);
    }

    #[test]
    fn content_is_drawn_by_the_renderer() {
        for (src, function) in [
            ("Hello", "h_text"),
            ("[[Start->Begin]]", "h_link"),
            ("(color: green)[Hello]", "h_color"),
            ("(print: 1)", "h_print"),
            ("(print: $x)", "h_print_markup"),
        ] {
            assert!(names(src).iter().any(|n| n == function), "{src}");
        }
    }

    #[test]
    fn test_set_produces_state_set() {
        let ast = parser::parse("(set: $x to 1)");
        let result = translate("test_set", &ast, "").unwrap();
        assert_eq!(result.func.name, "passage_test_set");
    }

    #[test]
    fn test_if_creates_blocks() {
        let ast = parser::parse("(if: $x < 1)[yes](else:)[no]");
        let result = translate("test_if", &ast, "").unwrap();
        // Should have multiple blocks for the if/else
        assert!(result.func.blocks.len() >= 3);
    }

    #[test]
    fn test_goto_produces_navigation() {
        let ast = parser::parse("(goto: \"Some Passage\")");
        let result = translate("test_goto", &ast, "").unwrap();
        assert_eq!(result.func.name, "passage_test_goto");
    }

    #[test]
    fn test_passage_func_name_sanitization() {
        assert_eq!(passage_func_name("Room 1 entry"), "passage_Room_1_entry");
        assert_eq!(passage_func_name("Scene 3-check"), "passage_Scene_3_check");
    }

    #[test]
    fn test_complex_passage() {
        let src = r#"(set: $location to "the plaza")
You are at the plaza

(if: $fearStat < 70)[Normal text](else:)[(color: magenta+white)[Spooked text]]"#;
        let ast = parser::parse(src);
        let result = translate("complex", &ast, src).unwrap();
        assert!(!result.func.blocks.is_empty());
    }

    /// What `+` does to changers is decided by the runtime.
    #[test]
    fn changers_are_added_by_the_runtime() {
        let names = names("(set: $ch to (color: red) + (background: blue))");
        assert!(names.iter().any(|n| n == "plus"), "{names:?}");
    }

    #[test]
    fn test_unmapped_constructs_are_hard_errors() {
        for src in [
            "(set: $a to (text-style: \"bold\"))",
            "(print: $x's name + undefinedword)",
            "(print: it)",
            "(print: [hook literal])",
            "(set: $x to 1)(set: 5)",
            "(print: (str-reversed: \"ab\"))",
            "(print: $x's name)",
            "(print: 2nd of $a)",
            "(print: $a is $b)",
            "(print: $a is a number)",
            "(print: 2s)",
            "(print: $a * $b)",
            "(print: $a / 0)",
            "(print: -$a)",
            "(ignore: $a)[x]",
            "(set: $m to (macro: num-type _a)[(output: _a)])",
            "(set: _t to 1)(link: \"x\")[(print: _t)]",
            "(set: $b to bind _t)",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate("t", &ast, src).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    /// The placeholder of a refused operand is not taken for a wrong type.
    #[test]
    fn a_refused_operand_is_reported_once() {
        for src in [
            "(if: $a is $b)[x]",
            "(if: not ($a is $b))[x]",
            "(if: ($a is $b) and true)[x]",
            "(if: red > 1)[x]",
        ] {
            match translate("t", &parser::parse(src), src) {
                Ok(_) => panic!("expected a hard error for {src}"),
                Err(e) => assert!(!e.to_string().contains("reports"), "{src}: {e}"),
            }
        }
    }

    /// Operators the expression parser does not know, instead of the part before them.
    #[test]
    fn unknown_operators_are_refused() {
        for src in [
            "(if: $a matches 5)[x]",
            "(if: true)[y](else-if: $a matches 5)[x]",
            "(if: $a does not contain 5)[x]",
            "(if: (5 matches number) and true)[x]",
            "(print: (a: 1 matches 2, 3))",
        ] {
            match translate("t", &parser::parse(src), src) {
                Ok(_) => panic!("expected a hard error for {src}"),
                Err(e) => assert!(e.to_string().contains("unexpected token"), "{src}: {e}"),
            }
        }
    }

    /// Macros whose runtime behaviour is not Harlowe's are refused at translate time, in
    /// statement position, value position and as expression calls, under every alias spelling.
    #[test]
    fn test_unfaithful_macros_are_refused() {
        for src in [
            "(box: \"=X=\")[x]",
            "(float-box: \"=X=\", \"=Y=\")[x]",
            "(floatbox: \"=X=\", \"=Y=\")[x]",
            "(char-style: (text-colour: red))[x]",
            "(line-style: (text-colour: red))[x]",
            "(page-style: (text-colour: red))",
            "(text-indent: 5)[x]",
            "(verbatim:)[x]",
            "(v6m:)[x]",
            "(text-rotate: 5)[x]",
            "(text-rotate-x: 5)[x]",
            "(text-rotate-y: 5)[x]",
            "(text-rotate-z: 5)[x]",
            "(meter: bind $x, 10)",
            "(scroll: ?a)",
            "(animate: ?a, \"zoom\")",
            "(rerun: ?a)",
            "(checkbox: bind $x, \"y\")",
            "(input-box: bind $x)",
            "(inputbox: bind $x)",
            "(set: $x to (nth: 1, 2, 3))",
            "(print: (digit-format: \"#,###\", 1))",
            "(print: (digitformat: \"#,###\", 1))",
            "(print: (plural: 1, \"a\"))",
            "(print: (metadata:))",
            "(print: (current-date:))",
            "(print: (currentdate:))",
            "(print: (current-time:))",
            "(print: (weekday:))",
            "(print: (monthname:))",
            "(print: (yearday:))",
            "(current-time:)",
            "(storylet: when $x is 1)",
            "(print: (open-storylets:))",
            "(print: (storylets-of: ?a))",
            "(set: $x to (print: (sorted: ...$a)))",
            "(save-game: \"a\")",
            "(savegame: \"a\", \"file\")",
            "(load-game: \"a\")",
            "(forget-undos: 1)",
            "(forget-visits: 1)",
            "(link-rerun: \"x\")[y]",
            "(link-fullscreen: \"a\", \"b\")",
            "(after: 1s)[x]",
            "(align: \"==>\")[x]",
            "(set: $x to (align: \"==>\"))",
            "(print: (history:))",
            "(print: (visited: \"a\"))",
            "(set: $c to red)",
            "(print: red)",
            "(set: $c to (text-colour: red + blue))",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate("t", &ast, src).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn it_in_set_reads_the_target_variable() {
        assert_eq!(
            names("(set: $x to it + 1)"),
            ["state_get", "plus", "state_set"]
        );
    }

    /// Constructs lowered as closures are refused: the backend has no lowering for a closure
    /// reference, and the collection and string ops are not callable from translated code.
    #[test]
    fn test_closure_constructs_are_refused() {
        for src in [
            "(link: \"Continue\")[(goto: \"Next\")]",
            "(live: 5)[(stop:)]",
            "(click: ?a)[x]",
            "(replace: ?a)[x]",
            "(for: each _x, 1, 2)[x]",
            "(set: $found to (find: each _x where _x > 5, 3, 7, 9))",
            "(set: $r to (folded: each _x making _acc via _x + _acc, 0, 1, 2, 3))",
            "(set: $r to (sorted: via it, 3, 1))",
            "(set: $r to (interlaced: (a: 1, 2), (a: 3, 4)))",
            "(set: $r to (repeated: 3, \"x\"))",
            "(set: $r to (trimmed: \" x \"))",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate("t", &ast, src).is_err(),
                "expected a hard error for {src}"
            );
        }
    }

    #[test]
    fn test_changer_chains_are_refused() {
        for src in [
            "(opacity: 0.5)+(color: red)[hello]",
            "(opacity: 0.5)(color: red)[hello]",
            "(color: red) hello",
            "|a>[(color: red) hello]",
            "(restart:)",
            "(reload:)",
        ] {
            let ast = parser::parse(src);
            assert!(
                translate("t", &ast, src).is_err(),
                "expected a hard error for {src}"
            );
        }
    }
}
