//! AST node types for Harlowe passage content.
//!
//! The AST represents what a passage shows: elements, text, and what is replaced when
//! the passage is run, which is `(macro:)` calls with `[hook]` content blocks,
//! `[[links]]` and variable interpolation (`$var`). Expression nodes use a separate `Expr`/`ExprKind` hierarchy
//! for Harlowe's custom expression language.

/// Byte offset span in the passage source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }
}

/// Result of parsing a single passage.
#[derive(Debug)]
pub struct PassageAst {
    pub body: Vec<Node>,
}

/// A single AST node in a passage body.
#[derive(Debug, Clone)]
pub struct Node {
    pub kind: NodeKind,
    #[allow(dead_code)]
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum NodeKind {
    /// Plain text content (including whitespace).
    Text(String),
    /// An HTML element, which a tag or markup made.
    Element {
        tag: String,
        attrs: Vec<(String, String)>,
        children: Vec<Node>,
    },
    /// A Harlowe macro invocation: `(name: args)`.
    Macro(MacroNode),
    /// A hook that is not attached to a changer.
    Hook(Hook),
    /// A `[[link]]` or `[[text->passage]]` navigation link.
    Link(LinkNode),
    /// Inline variable reference: `$name` or `_name` (implicit print).
    VarInterp(String),
    /// A variable before a hook, to which it is attached if it is a changer.
    ChangerApply { name: String, hook: Hook },
    /// Something whose translation would not show what Harlowe shows.
    Unsupported(String),
}

/// A `[hook]`.
#[derive(Debug, Clone)]
pub struct Hook {
    /// The name of `|name>[hook]`, in lower case and without `-` and `_`.
    pub name: Option<String>,
    /// Whether it is not shown at first, as `|name)[hook]` is.
    pub hidden: bool,
    /// Whether there is whitespace between it and the macro or variable it is attached to.
    pub is_apart: bool,
    pub body: Vec<Node>,
}

/// A Harlowe macro invocation: `(name: args)[hook]`.
#[derive(Debug, Clone)]
pub struct MacroNode {
    /// The macro name (e.g. `set`, `if`, `color`, `link`).
    pub name: String,
    /// Parsed arguments/expressions for the macro.
    pub args: Vec<Expr>,
    /// Optional hook content attached with `[...]` immediately after.
    pub hook: Option<Hook>,
    /// For `(if:)` chains: the else-if and else clauses that follow.
    pub clauses: Vec<IfClause>,
    /// Byte offset span of the macro invocation, without hook and clauses.
    pub span: Span,
}

/// An else-if or else clause in a Harlowe `(if:)` chain.
#[derive(Debug, Clone)]
pub struct IfClause {
    /// What separates the clause from the hook before it: whitespace and line
    /// breaks, which are shown whichever clause is taken.
    pub gap: Vec<Node>,
    /// `"else-if"` or `"else"`.
    pub kind: String,
    /// The condition expression (None for `(else:)`).
    pub cond: Option<Expr>,
    pub hook: Hook,
}

/// A link to a passage: `[[text->passage]]` or `(link-goto: text, passage)`.
#[derive(Debug, Clone)]
pub struct LinkNode {
    /// What the link shows.
    pub content: Vec<Node>,
    /// The name of the passage: the text that its name in the source shows as markup.
    /// `None` if that is not known before the story runs.
    pub passage: Option<String>,
    /// The text that is both the text of the link and, as it is, the name of a passage
    /// that is preferred to `passage` if the story has it (after Harlowe 3.0).
    pub own_name: Option<String>,
    /// Whether the name in the source shows any elements. The text of a link to `own_name`
    /// is not read as markup then.
    pub has_elements: bool,
}

// ── Expressions (Harlowe) ──────────────────────────────────────────────

/// A Harlowe expression with span.
#[derive(Debug, Clone)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone)]
pub enum ExprKind {
    /// A numeric literal.
    Number(f64),
    /// A string literal (`"hello"` or `'world'`).
    Str(String),
    /// A boolean literal (`true` or `false`).
    Bool(bool),
    /// An identifier (e.g. `red`, `green`, `fade` — used as values/keywords).
    Ident(String),
    /// A story variable: `$name`.
    StoryVar(String),
    /// A temporary variable: `_name`.
    TempVar(String),
    /// `it` — the target of the enclosing `to`, or the left operand of the last
    /// comparison. A comparison written without a left operand has an `It` of an
    /// empty span.
    It,
    /// Binary operation: `x + y`, `x is y`, `x contains y`, etc.
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    /// Unary operation: `not x`, `-x`.
    Unary { op: UnaryOp, operand: Box<Expr> },
    /// Function/macro call within an expression: `(random: 1, 10)`.
    Call { name: String, args: Vec<Expr> },
    /// Possessive access: `$arr's 1st`, `$obj's name`.
    Possessive {
        object: Box<Expr>,
        property: Box<Expr>,
    },
    /// `of` access: `1st of $arr`, `name of $obj`.
    Of {
        property: Box<Expr>,
        object: Box<Expr>,
    },
    /// Grouped expression: `(expr)` when not a macro call.
    Paren(Box<Expr>),
    /// Time literal: `2s`, `500ms`.
    TimeLiteral(f64),
    /// Color literal: `red`, `green`, `#FF0000`, `magenta+white`.
    ColorLiteral(String),
    /// Ordinal accessor: `1st`, `2nd`, `3rd`, `last`.
    Ordinal(Ordinal),
    /// Assignment target in `(set:)`: `$var to expr`.
    Assign { target: Box<Expr>, value: Box<Expr> },
    /// Named hook selector: `?name`.
    /// Lowered to a CSS selector string `tw-hook[name='name']` for DOM targeting.
    HookSelector(String),
    /// Lambda expression: `each _var` or `each _var where condition`.
    /// Used as the first argument to `(for:)`.
    Lambda { var: String },
    /// `via` transform lambda: `via expr` — transforms each element.
    /// Uses `it`/`its` inside `expr` to refer to the current element.
    ViaLambda,
    /// Fold lambda: `each _item making _acc via expr`.
    /// Used as the first argument to `(folded:)`.
    /// The emitted callback takes `(item, acc)` and returns the new accumulator.
    FoldLambda { item_var: String, acc_var: String },
    /// Spread expression: `...$arr` or `...(expr)`.
    /// Expands an iterable into the surrounding argument list.
    Spread,
    /// Unknown macro call: `($var: args)` — callee is a story/temp var holding a custom macro.
    /// Lowered to `CallIndirect { callee, args }` in the IR.
    DynCall { callee: Box<Expr>, args: Vec<Expr> },
    /// `bind $var` / `2bind $var` — variable binding descriptor for interactive macros.
    /// Lowered to `Harlowe.State.bind_ref(name)` which returns a `{ get, set }` object.
    /// `two_way` = true for `2bind` (initializes input from current variable value).
    Bind { two_way: bool, target: Box<Expr> },
    /// Error placeholder for malformed expressions.
    #[allow(dead_code)]
    Error(String),
}

/// Binary operators in Harlowe expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinaryOp {
    // Arithmetic
    Add,
    Sub,
    Mul,
    Div,
    Mod,

    // Comparison
    Is,
    IsNot,
    Lt,
    Lte,
    Gt,
    Gte,

    // Logical
    And,
    Or,

    // Membership
    Contains,
    IsIn,
    IsNotIn,

    // Type check
    IsA,
    IsNotA,

    // String/changer composition
    #[allow(dead_code)]
    Plus, // `+` on changers composes them (reuses Add for arithmetic)
}

impl BinaryOp {
    /// Whether the operator is one of Harlowe's `comparisonOpTypes`.
    pub fn is_comparison(self) -> bool {
        matches!(
            self,
            Self::Is
                | Self::IsNot
                | Self::Lt
                | Self::Lte
                | Self::Gt
                | Self::Gte
                | Self::Contains
                | Self::IsIn
                | Self::IsNotIn
                | Self::IsA
                | Self::IsNotA
        )
    }

    /// The operator `op` with `a op b` = `b op.reversed() a`, as Harlowe reverses it
    /// (`reverseComparisonOperator`): `is not in` is left as it is, though it is not
    /// symmetric. The reverse of `is a` has no syntax.
    pub fn reversed(self) -> Option<Self> {
        Some(match self {
            Self::Lt => Self::Gt,
            Self::Gt => Self::Lt,
            Self::Lte => Self::Gte,
            Self::Gte => Self::Lte,
            Self::Contains => Self::IsIn,
            Self::IsIn => Self::Contains,
            Self::Is | Self::IsNot | Self::IsNotIn => self,
            _ => return None,
        })
    }
}

/// Unary operators in Harlowe expressions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnaryOp {
    /// `not`
    Not,
    /// `-` (negation)
    Neg,
}

/// Ordinal accessor (`1st`, `2nd`, `3rd`, `last`, `2ndlast`, `1stto4th`, etc.).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Ordinal {
    /// 1-based forward index: `1st` = Nth(1), `2nd` = Nth(2), etc.
    Nth(u32),
    /// Reverse index: `2ndlast` = NthLast(2) — second from the end.
    NthLast(u32),
    /// `last` — last element (shorthand for NthLast(1)).
    Last,
    /// `length` — the number of elements.
    Length,
    /// Range slice: `1stto4th`, `2ndto2ndlast`, `lasttolast`.
    Range { from: RangeEnd, to: RangeEnd },
}

/// One endpoint of a range slice ordinal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RangeEnd {
    /// 1-based forward position.
    Nth(u32),
    /// Reverse position from end: `2ndlast` = NthLast(2).
    NthLast(u32),
    /// The last element (`-1`).
    Last,
}
