//! High-level AST types for backend code generation.
//!
//! The AST sits between the SSA-based IR and target-language source code.
//! The hybrid lowering pipeline (`linear`) converts `Shape + Function` into
//! `Vec<Stmt>` in three phases (linearize → resolve → emit), handling
//! expression inlining, dead code elimination, and control-flow pattern
//! detection once. Backends lower the AST further to their target (the
//! TypeScript backend converts it to its own `JsExpr` tree and runs its own
//! rewrite passes before printing).

use super::func::{MethodKind, Visibility};
use super::inst::{CastKind, CmpKind};
use super::ty::Type;
use super::value::Constant;

/// A high-level expression. Side effects come from calls (`Call`,
/// `CallIndirect`, `CoroutineCreate`),
/// `CoroutineResume`, `Yield` and `PostIncrement`.
#[derive(Debug, Clone, PartialEq)]
pub enum Expr {
    /// Literal constant.
    Literal(Constant),
    /// Named variable reference.
    Var(String),
    /// Comparison: `lhs cmp rhs`.
    Cmp {
        kind: CmpKind,
        lhs: Box<Expr>,
        rhs: Box<Expr>,
    },
    /// Field access: `object.field`.
    Field { object: Box<Expr>, field: String },
    /// Index access: `collection[index]`.
    Index {
        collection: Box<Expr>,
        index: Box<Expr>,
    },
    /// Direct function/method call: `func(args...)`.
    Call { func: String, args: Vec<Expr> },
    /// Indirect call: `callee(args...)`.
    CallIndirect { callee: Box<Expr>, args: Vec<Expr> },
    /// Ternary: `cond ? then_val : else_val`.
    Ternary {
        cond: Box<Expr>,
        then_val: Box<Expr>,
        else_val: Box<Expr>,
    },
    /// Short-circuit OR: `lhs || rhs`.
    LogicalOr { lhs: Box<Expr>, rhs: Box<Expr> },
    /// Short-circuit AND: `lhs && rhs`.
    LogicalAnd { lhs: Box<Expr>, rhs: Box<Expr> },
    /// Type cast. `from` is the type of `expr`: what a conversion does depends
    /// on both types (a 64-bit integer and a double narrow differently to
    /// 32 bits).
    Cast {
        expr: Box<Expr>,
        from: Type,
        ty: Type,
        kind: CastKind,
    },
    /// Runtime type check (returns bool).
    TypeCheck { expr: Box<Expr>, ty: Type },
    /// Array literal: `[elements...]`.
    ArrayInit(Vec<Expr>),
    /// Struct/object literal: `{ field: value, ... }`.
    StructInit {
        name: String,
        fields: Vec<(String, Expr)>,
    },
    /// Tuple literal: `(elements...)`.
    TupleInit(Vec<Expr>),
    /// Global variable reference.
    GlobalRef(String),
    /// Coroutine create.
    CoroutineCreate { func: String, args: Vec<Expr> },
    /// Coroutine resume.
    CoroutineResume(Box<Expr>),
    /// Yield expression.
    Yield(Option<Box<Expr>>),
    /// Logical NOT: `!expr` (semantic negation — distinct from bitwise NOT).
    Not(Box<Expr>),
    /// Post-increment: `expr++` (returns old value, increments by 1).
    PostIncrement(Box<Expr>),
    /// Spread: `...expr` (in arrays, objects, and call arguments).
    Spread(Box<Expr>),
    /// Closure value: a function packaged with its captured outer-scope values.
    /// `captures` are bound to the function's capture params in declaration order.
    MakeClosure { func: String, captures: Vec<Expr> },
}

/// The label of a statement, unique in its function.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Label(pub u32);

/// A high-level statement.
#[derive(Debug, Clone)]
pub enum Stmt {
    /// Variable declaration: `let/const name [: type] [= init];`
    VarDecl {
        name: String,
        ty: Option<Type>,
        init: Option<Expr>,
        mutable: bool,
    },
    /// Assignment: `target = value;`
    Assign { target: Expr, value: Expr },
    /// Expression statement (side-effecting call, void return).
    Expr(Expr),
    /// If/else.
    If {
        cond: Expr,
        then_body: Vec<Stmt>,
        else_body: Vec<Stmt>,
    },
    /// While loop with condition.
    While { cond: Expr, body: Vec<Stmt> },
    /// For loop: `for (init; cond; update) { body }`.
    For {
        init: Vec<Stmt>,
        cond: Expr,
        update: Vec<Stmt>,
        body: Vec<Stmt>,
    },
    /// Infinite loop (`while (true) { ... }`).
    Loop { body: Vec<Stmt> },
    /// For-of loop: `for (const/let binding of iterable) { body }`.
    ForOf {
        binding: String,
        /// `true` = `const binding` (new decl), `false` = bare `binding` (existing var).
        declare: bool,
        /// Optional type annotation for the loop variable (e.g. `any` for AVM2 iterators).
        binding_ty: Option<Type>,
        iterable: Expr,
        body: Vec<Stmt>,
    },
    /// Return.
    Return(Option<Expr>),
    /// Break.
    Break,
    /// Continue.
    Continue,
    /// A block that a `LabeledBreak` with its label leaves. If `body` is one
    /// loop, the label is that loop's, and a `LabeledContinue` in it starts the
    /// next iteration. No pass adds statements beside a loop that has a label.
    Labeled { label: Label, body: Vec<Stmt> },
    /// Leave the `Labeled` with this label.
    LabeledBreak { label: Label },
    /// Start the next iteration of the loop with this label.
    LabeledContinue { label: Label },
    /// `switch (value) { case X: case Y: ...; default: ...; }`. After one of
    /// the bodies the code after the `switch` runs, also if the body is empty.
    Switch {
        value: Expr,
        cases: Vec<(Vec<Constant>, Vec<Stmt>)>,
        default_body: Vec<Stmt>,
    },
}

/// A function lowered to AST form.
#[derive(Debug, Clone)]
pub struct AstFunction {
    pub name: String,
    pub params: Vec<(String, Type)>,
    /// Default values for parameters (parallel to `params`).
    /// `None` means the parameter is required; `Some(c)` means it has default `c`.
    pub param_defaults: Vec<Option<super::value::Constant>>,
    pub return_ty: Type,
    pub body: Vec<Stmt>,
    pub is_generator: bool,
    pub visibility: Visibility,
    pub method_kind: MethodKind,
    /// Whether the last parameter is a rest/variadic parameter (`...args`).
    pub has_rest_param: bool,
    /// Number of capture parameters (appended at the end of `params`).
    /// For non-closures this is always 0.
    pub num_capture_params: usize,
    /// Capture mode for each capture parameter (parallel to the last
    /// `num_capture_params` entries in `params`).  Empty when there are
    /// no captures.
    pub capture_modes: Vec<super::func::CaptureMode>,
}
