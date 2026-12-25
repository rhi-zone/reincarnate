//! Backend-local JavaScript/TypeScript AST types.
//!
//! These types sit between the engine-agnostic core AST (`Stmt`/`Expr`) and
//! TypeScript source output. The mechanical `lower` pass produces a 1:1
//! `JsStmt`/`JsExpr` tree. For GameMaker a separate pass (`rewrites::gamemaker`)
//! then resolves the runtime calls that have no implementation of their own into
//! concrete JS constructs. The printer handles the final tree with zero engine
//! knowledge.

use reincarnate_core::ir::ast::Label;
use reincarnate_core::ir::{CastKind, CmpKind, Constant, MethodKind, Type, Visibility};

/// Binary operators: arithmetic, bitwise, and `instanceof`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
    Ushr,
    /// `lhs instanceof rhs` where `rhs` is a runtime value (not a static type).
    Instanceof,
}

/// Unary operators.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    Neg,
    BitNot,
}

// ---------------------------------------------------------------------------
// Expressions
// ---------------------------------------------------------------------------

/// A JavaScript/TypeScript expression.
#[derive(Debug, Clone, PartialEq)]
pub enum JsExpr {
    /// Literal constant.
    Literal(Constant),
    /// Variable reference.
    Var(String),
    /// `this` reference (resolved from self parameter during lowering).
    This,
    /// Binary operation: `lhs op rhs`.
    Binary {
        op: BinOp,
        lhs: Box<JsExpr>,
        rhs: Box<JsExpr>,
    },
    /// Unary operation: `op expr`.
    Unary { op: UnaryOp, expr: Box<JsExpr> },
    /// Comparison: `lhs cmp rhs`.
    Cmp {
        kind: CmpKind,
        lhs: Box<JsExpr>,
        rhs: Box<JsExpr>,
    },
    /// Field access: `object.field`.
    Field { object: Box<JsExpr>, field: String },
    /// Index access: `collection[index]`.
    Index {
        collection: Box<JsExpr>,
        index: Box<JsExpr>,
    },
    /// Function/method call: `callee(args...)`.
    ///
    /// Unified representation — the callee is an expression:
    /// - Method call: `Field(object, method)` as callee
    /// - Function call: `Var(name)` as callee
    /// - Indirect call: any expression as callee
    Call {
        callee: Box<JsExpr>,
        args: Vec<JsExpr>,
    },
    /// Ternary: `cond ? then_val : else_val`.
    Ternary {
        cond: Box<JsExpr>,
        then_val: Box<JsExpr>,
        else_val: Box<JsExpr>,
    },
    /// Short-circuit OR: `lhs || rhs`.
    LogicalOr { lhs: Box<JsExpr>, rhs: Box<JsExpr> },
    /// Short-circuit AND: `lhs && rhs`.
    LogicalAnd { lhs: Box<JsExpr>, rhs: Box<JsExpr> },
    /// Type cast: `expr as Type`.
    Cast {
        expr: Box<JsExpr>,
        /// The type of `expr`.
        from: Type,
        ty: Type,
        kind: CastKind,
    },
    /// Runtime type check (`instanceof` / `typeof ===` / `isType()`).
    ///
    /// When `use_instanceof` is true the printer emits `expr instanceof T`
    /// (correct for GML where all objects are classes). When false it emits
    /// `isType(expr, T)` which also handles AS3 interface checks (Flash).
    TypeCheck {
        expr: Box<JsExpr>,
        ty: Type,
        /// Use `instanceof` instead of `isType()`. Set by the GML rewrite pass.
        use_instanceof: bool,
    },
    /// Array literal: `[elements...]`.
    ArrayInit(Vec<JsExpr>),
    /// Object literal: `{ key: value, ... }`.
    ObjectInit(Vec<(String, JsExpr)>),
    /// Tuple literal (emitted as array): `[elements...]`.
    TupleInit(Vec<JsExpr>),
    /// Logical NOT: `!expr`.
    Not(Box<JsExpr>),
    /// Post-increment: `expr++`.
    PostIncrement(Box<JsExpr>),
    /// Spread: `...expr`.
    Spread(Box<JsExpr>),
    /// Generator create (call to generator function).
    GeneratorCreate { func: String, args: Vec<JsExpr> },
    /// Generator resume: `expr.next()`.
    GeneratorResume(Box<JsExpr>),
    /// Yield expression.
    Yield(Option<Box<JsExpr>>),

    // --- JS-specific constructs ---
    /// `new Ctor(args)`.
    New {
        callee: Box<JsExpr>,
        args: Vec<JsExpr>,
    },
    /// `super(args)`: the call of the parent class's constructor.
    SuperCall { args: Vec<JsExpr> },
    /// `super.method(args)`.
    SuperMethodCall { method: String, args: Vec<JsExpr> },
    /// Property/variable assignment in expression context: `lhs = rhs`.
    ///
    /// Used where an assignment must appear as an expression (e.g.
    /// `arr.length = newSize` for `array_resize_arr`).
    Assign { lhs: Box<JsExpr>, rhs: Box<JsExpr> },
    /// Loose equality: `lhs == rhs` (JavaScript coercing equality).
    LooseEq { lhs: Box<JsExpr>, rhs: Box<JsExpr> },
    /// Loose inequality: `lhs != rhs` (JavaScript coercing inequality).
    LooseNe { lhs: Box<JsExpr>, rhs: Box<JsExpr> },
    /// Strict equality: `lhs === rhs`. Unlike [`JsExpr::Cmp`] with
    /// `CmpKind::Eq`, it is never printed as `==` when an operand is `null`.
    StrictEq { lhs: Box<JsExpr>, rhs: Box<JsExpr> },
    /// Strict inequality: `lhs !== rhs` (see [`JsExpr::StrictEq`]).
    StrictNe { lhs: Box<JsExpr>, rhs: Box<JsExpr> },
    /// Non-null assertion: `expr!`.
    NonNull(Box<JsExpr>),
    /// Null-coalescing assignment: `(target ??= value)`.
    ///
    /// Emitted as a parenthesized expression so it can appear as the collection
    /// in an index expression: `(this.field ??= [])[i] = v`.
    ///
    /// Used by the GML rewrite pass to auto-initialize fields that are first
    /// written via array indexing — GML auto-creates arrays on first indexed
    /// write; TypeScript requires explicit initialization.
    NullCoalesceAssign {
        target: Box<JsExpr>,
        value: Box<JsExpr>,
    },
    /// Arrow function: `(params) => { body }`.
    ArrowFunction {
        params: Vec<(String, Type)>,
        return_ty: Type,
        body: Vec<JsStmt>,
        has_rest_param: bool,
        /// When true, omit the annotation of `Type::Value` params so TypeScript
        /// can infer param types contextually from the call site.  Non-`Value`
        /// types are always printed regardless of this flag.
        infer_param_types: bool,
    },
}

// ---------------------------------------------------------------------------
// Statements
// ---------------------------------------------------------------------------

/// A JavaScript/TypeScript statement.
#[derive(Debug, Clone, PartialEq)]
pub enum JsStmt {
    /// Variable declaration: `let/const name [: type] [= init];`.
    VarDecl {
        name: String,
        ty: Option<Type>,
        init: Option<JsExpr>,
        mutable: bool,
    },
    /// Assignment: `target = value;`.
    Assign { target: JsExpr, value: JsExpr },
    /// Compound assignment: `target op= value;`.
    CompoundAssign {
        target: JsExpr,
        op: BinOp,
        value: JsExpr,
    },
    /// Expression statement.
    Expr(JsExpr),
    /// If/else.
    If {
        cond: JsExpr,
        then_body: Vec<JsStmt>,
        else_body: Vec<JsStmt>,
    },
    /// While loop.
    While { cond: JsExpr, body: Vec<JsStmt> },
    /// For loop (init promoted out, emitted as while).
    For {
        init: Vec<JsStmt>,
        cond: JsExpr,
        update: Vec<JsStmt>,
        body: Vec<JsStmt>,
    },
    /// Infinite loop.
    Loop { body: Vec<JsStmt> },
    /// For-of loop.
    ForOf {
        binding: String,
        declare: bool,
        /// Optional type annotation for the loop variable.
        binding_ty: Option<Type>,
        iterable: JsExpr,
        body: Vec<JsStmt>,
    },
    /// Return.
    Return(Option<JsExpr>),
    /// Break.
    Break,
    /// Continue.
    Continue,
    /// `label: { body }`, or a loop with a label if `body` is one loop.
    Labeled { label: Label, body: Vec<JsStmt> },
    /// Labeled break.
    LabeledBreak { label: Label },
    /// Labeled continue, of a loop.
    LabeledContinue { label: Label },
    /// Switch statement: `switch (value) { case X: case Y: ...; default: ...; }`.
    /// No body runs into the next, also not an empty one.
    /// Case labels are `JsExpr` (not just `Constant`) so that switch recovery
    /// can produce non-literal labels like `Keyboard.UP` or `CockTypesEnum.ANEMONE`.
    Switch {
        value: JsExpr,
        cases: Vec<(Vec<JsExpr>, Vec<JsStmt>)>,
        default_body: Vec<JsStmt>,
    },

    // --- JS-specific statements ---
    /// `throw expr;`.
    Throw(JsExpr),
}

// ---------------------------------------------------------------------------
// Function
// ---------------------------------------------------------------------------

/// A function lowered to JS AST form, ready for printing.
#[derive(Debug, Clone)]
pub struct JsFunction {
    pub name: String,
    pub params: Vec<(String, Type)>,
    /// Default values for parameters (parallel to `params`).
    /// `None` means required; `Some(c)` means the parameter has a default value.
    pub param_defaults: Vec<Option<Constant>>,
    pub return_ty: Type,
    pub body: Vec<JsStmt>,
    pub is_generator: bool,
    pub visibility: Visibility,
    pub method_kind: MethodKind,
    /// Whether the last parameter is a rest/variadic parameter (`...args`).
    pub has_rest_param: bool,
    /// Number of capture parameters appended at the end of `params`.
    /// Non-zero only for `MethodKind::Closure` functions that were built
    /// with `FunctionBuilder::add_capture_params`.
    pub num_capture_params: usize,
    /// Capture mode for each capture parameter (parallel to the last
    /// `num_capture_params` entries in `params`).  Empty when there are
    /// no captures.
    pub capture_modes: Vec<reincarnate_core::ir::CaptureMode>,
}
