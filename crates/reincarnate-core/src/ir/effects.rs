//! What an operation can read, write or raise, and which operations may
//! change places.
//!
//! Lowering prints a value where it is used instead of where the IR computes
//! it, and the syntax tree passes do the same with variables. Either is only
//! allowed when no two operations that [`Effects::conflicts_with`] says can
//! interact change places.

use std::collections::{BTreeSet, HashSet};

use super::ast::{Expr, Stmt};
use super::inst::CastKind;
use super::primitive::Primitive;
use super::ty::Type;

/// What evaluating an expression or running a statement can do.
///
/// Memory is not divided: any write to it may change any read. A field may be
/// computed from others by its class, and two names may be one object.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Effects {
    /// It reads or writes something that code outside the function can reach:
    /// fields, elements, and locals that a closure captured.
    reads: bool,
    writes: bool,
    /// Local variables of the emitted function that it reads and writes.
    reads_vars: BTreeSet<String>,
    writes_vars: BTreeSet<String>,
    /// It can raise an error, so what follows may not run.
    raises: bool,
    /// It can leave the statement list (`return`, `break`, ...) or never
    /// finish (a loop), so what follows may not run.
    exits: bool,
    /// Each evaluation makes a new object.
    allocates: bool,
}

/// Local variables of the function that code outside it can reach, because a
/// closure holds them or their address was taken.
pub(crate) type Escaped = HashSet<String>;

impl Effects {
    pub fn none() -> Self {
        Effects::default()
    }

    /// Code whose effects are not known.
    pub fn unknown() -> Self {
        Effects {
            reads: true,
            writes: true,
            raises: true,
            allocates: true,
            ..Default::default()
        }
    }

    pub fn allocates() -> Self {
        Effects {
            allocates: true,
            ..Default::default()
        }
    }

    pub fn exits() -> Self {
        Effects {
            exits: true,
            ..Default::default()
        }
    }

    pub fn reads_memory() -> Self {
        Effects {
            reads: true,
            ..Default::default()
        }
    }

    pub fn read_var(name: &str, escaped: &Escaped) -> Self {
        Effects {
            reads: escaped.contains(name),
            reads_vars: BTreeSet::from([name.to_string()]),
            ..Default::default()
        }
    }

    pub fn write_var(name: &str, escaped: &Escaped) -> Self {
        Effects {
            writes: escaped.contains(name),
            writes_vars: BTreeSet::from([name.to_string()]),
            ..Default::default()
        }
    }

    /// Reading a field or an element of a value of type `object`, or of a value
    /// whose type is not known. An element outside the collection is not an
    /// error: the IR gives it no meaning, and the emitted read gives a value.
    pub fn read_member(object: Option<&Type>) -> Self {
        Effects {
            reads: true,
            raises: object.is_none_or(may_lack_members),
            ..Default::default()
        }
    }

    /// Writing a field or an element. The class of the object may have its own
    /// code for it.
    pub fn write_member() -> Self {
        Effects::unknown()
    }

    /// `...value`: the elements are read where the spread stands. Spreading
    /// anything but an array runs its iterator.
    pub fn spread(value: Option<&Type>) -> Self {
        match value {
            Some(Type::Array(_) | Type::Tuple(_)) => Effects::reads_memory(),
            _ => Effects::unknown(),
        }
    }

    /// A conversion or cast of a `from` to a `to`.
    pub fn cast(from: &Type, to: &Type, kind: CastKind) -> Self {
        match kind {
            // Gives null where it fails.
            CastKind::NullableCoerce => Effects::none(),
            CastKind::Coerce if from == to => Effects::none(),
            // Converting an object to a scalar runs its conversion methods.
            CastKind::Coerce if is_scalar(to) && !is_scalar(from) => Effects::unknown(),
            CastKind::Coerce if is_scalar(to) || may_lack_members(to) => Effects::none(),
            // The value may not be of the type.
            CastKind::Coerce => Effects {
                raises: true,
                ..Default::default()
            },
        }
    }

    /// A call of a core primitive.
    ///
    /// `Module::register_core_builtins` states what each computes. All are
    /// functions of their operands; operands for which a result is not defined
    /// are excluded by the caller, so that is not an effect. Those that take an
    /// array read its elements.
    pub fn primitive(primitive: Primitive) -> Self {
        match primitive {
            Primitive::AddF64
            | Primitive::SubF64
            | Primitive::MulF64
            | Primitive::DivF64
            | Primitive::RemF64
            | Primitive::AddI32
            | Primitive::SubI32
            | Primitive::MulI32
            | Primitive::ConcatStr
            | Primitive::NegF64
            | Primitive::NotBool
            | Primitive::AndBool
            | Primitive::OrBool
            | Primitive::BitandI32
            | Primitive::BitorI32
            | Primitive::BitxorI32
            | Primitive::ShlI32
            | Primitive::ShrI32
            | Primitive::LshrI32
            | Primitive::BitnotI32
            | Primitive::BitandI64
            | Primitive::BitorI64
            | Primitive::BitxorI64
            | Primitive::ShlI64
            | Primitive::BitnotI64
            | Primitive::ShrI64
            | Primitive::AddI64
            | Primitive::SubI64
            | Primitive::MulI64
            | Primitive::DivI64
            | Primitive::TruncF64I64
            | Primitive::StringLengthStr
            | Primitive::StringCodeUnitAtStr
            | Primitive::StringSliceStr
            | Primitive::StringCharacterCountStr
            | Primitive::StringCharacterSliceStr
            | Primitive::StringCodePointAtStr
            | Primitive::StringFromCodePointI32
            | Primitive::StringIndexOfStr
            | Primitive::RoundF64F32
            | Primitive::FormatFF64
            | Primitive::FormatEF64
            | Primitive::ParseF64Str
            | Primitive::SinF64
            | Primitive::CosF64
            | Primitive::TanF64
            | Primitive::AsinF64
            | Primitive::AcosF64
            | Primitive::AtanF64
            | Primitive::SqrtF64
            | Primitive::ExpF64
            | Primitive::LnF64
            | Primitive::Log2F64
            | Primitive::Log10F64
            | Primitive::AbsF64
            | Primitive::FloorF64
            | Primitive::CeilF64
            | Primitive::TruncF64
            | Primitive::SignF64
            | Primitive::Atan2F64
            | Primitive::PowF64
            | Primitive::HypotF64
            | Primitive::MinF64
            | Primitive::MaxF64
            | Primitive::Select
            | Primitive::CmpEq
            | Primitive::CmpNe
            | Primitive::CmpLt
            | Primitive::CmpLe
            | Primitive::CmpGe
            | Primitive::CmpGt => Effects::none(),
            Primitive::StringSplitStr => Effects::allocates(),
            Primitive::ArrayLengthArr | Primitive::ArrayContainsArr | Primitive::StringJoinArr => {
                Effects::reads_memory()
            }
        }
    }

    /// A call in the syntax tree, which names the function. What a function that
    /// is not a primitive does is not known: no declaration states it.
    fn call(name: &str) -> Self {
        match name {
            // The names `rewrite_minmax` gives its calls.
            "Math.max" | "Math.min" => Effects::none(),
            _ => Primitive::from_name(name).map_or_else(Effects::unknown, Effects::primitive),
        }
    }

    pub fn add(&mut self, other: &Effects) {
        self.reads |= other.reads;
        self.writes |= other.writes;
        self.reads_vars.extend(other.reads_vars.iter().cloned());
        self.writes_vars.extend(other.writes_vars.iter().cloned());
        self.raises |= other.raises;
        self.exits |= other.exits;
        self.allocates |= other.allocates;
    }

    pub fn and(mut self, other: &Effects) -> Self {
        self.add(other);
        self
    }

    /// Whether swapping two adjacent operations could be observed.
    pub fn conflicts_with(&self, other: &Effects) -> bool {
        // What follows an operation that may stop does not run, so nothing
        // that can be observed may cross it. An error is observed itself: the
        // first of two is the one that is raised.
        let stops = |e: &Effects| e.raises || e.exits;
        let observed = |e: &Effects| stops(e) || e.writes;
        self.writes && (other.writes || other.reads)
            || self.reads && other.writes
            || !self.writes_vars.is_disjoint(&other.writes_vars)
            || !self.writes_vars.is_disjoint(&other.reads_vars)
            || !self.reads_vars.is_disjoint(&other.writes_vars)
            || stops(self) && observed(other)
            || stops(other) && observed(self)
    }

    /// Whether running this only sometimes, instead of always, cannot be
    /// observed.
    pub fn may_be_skipped(&self) -> bool {
        !self.raises && !self.changes_state()
    }

    /// Whether running this twice in a row, instead of once, cannot be
    /// observed.
    pub fn may_be_repeated(&self) -> bool {
        !self.allocates && !self.changes_state()
    }

    /// Whether this does something besides computing a value or raising.
    pub fn changes_state(&self) -> bool {
        self.exits || self.writes || !self.writes_vars.is_empty()
    }

    pub fn reads_var(&self, name: &str) -> bool {
        self.reads_vars.contains(name)
    }
}

/// Whether a value of this type is a number, a string, a Boolean or absent, all
/// of which cannot change and have no code of their own.
fn is_scalar(ty: &Type) -> bool {
    match ty {
        Type::Void | Type::Bool | Type::Int(_) | Type::UInt(_) | Type::Float(_) | Type::String => {
            true
        }
        Type::Option(inner) => is_scalar(inner),
        Type::Union(members) => members.iter().all(is_scalar),
        _ => false,
    }
}

/// Whether some value of this type has no members to read (null, for one).
fn may_lack_members(ty: &Type) -> bool {
    matches!(
        ty,
        Type::Void | Type::Option(_) | Type::Union(_) | Type::InferVar(_) | Type::Value
    )
}

// ---------------------------------------------------------------------------
// The syntax tree
// ---------------------------------------------------------------------------

/// What evaluating `expr` can do.
pub(crate) fn expr_effects(expr: &Expr, escaped: &Escaped) -> Effects {
    let mut walk = Walk::new(None, escaped);
    walk.expr(expr);
    walk.effects
}

/// What evaluating the parts of the assignment target `target` can do, not the
/// write itself.
pub(crate) fn target_effects(target: &Expr, escaped: &Escaped) -> Effects {
    let mut walk = Walk::new(None, escaped);
    walk.target(target);
    walk.effects
}

/// What running `stmt` can do.
pub(crate) fn stmt_effects(stmt: &Stmt, escaped: &Escaped) -> Effects {
    let mut walk = Walk::new(None, escaped);
    walk.stmt(stmt);
    walk.effects
}

/// What running `stmt` can do before it reads the variable `name`. The read
/// must be one that `count_unconditional_reads` counts.
pub(crate) fn effects_before_read(stmt: &Stmt, name: &str, escaped: &Escaped) -> Effects {
    let mut walk = Walk::new(Some(name), escaped);
    walk.stmt(stmt);
    walk.effects
}

/// The variables of a function body that closures in it capture.
pub(crate) fn escaped_vars(body: &[Stmt]) -> Escaped {
    let mut escaped = Escaped::new();
    let none = Escaped::new();
    let mut walk = Walk::new(None, &none);
    walk.captures = Some(&mut escaped);
    walk.stmts(body);
    escaped
}

/// Visits a syntax tree in the order it is evaluated.
struct Walk<'a> {
    /// The variable whose first read ends the walk.
    until: Option<&'a str>,
    escaped: &'a Escaped,
    captures: Option<&'a mut Escaped>,
    done: bool,
    effects: Effects,
}

impl<'a> Walk<'a> {
    fn new(until: Option<&'a str>, escaped: &'a Escaped) -> Self {
        Walk {
            until,
            escaped,
            captures: None,
            done: false,
            effects: Effects::none(),
        }
    }

    fn does(&mut self, effects: Effects) {
        if !self.done {
            self.effects.add(&effects);
        }
    }

    fn exprs(&mut self, exprs: &[Expr]) {
        for e in exprs {
            self.expr(e);
        }
    }

    fn expr(&mut self, expr: &Expr) {
        match expr {
            Expr::Literal(_) | Expr::GlobalRef(_) => {}
            Expr::Var(name) => {
                if self.until == Some(name) {
                    self.done = true;
                }
                self.does(Effects::read_var(name, self.escaped));
            }
            Expr::Cmp { lhs, rhs, .. }
            | Expr::LogicalOr { lhs, rhs }
            | Expr::LogicalAnd { lhs, rhs } => {
                self.expr(lhs);
                self.expr(rhs);
            }
            Expr::Field { object, .. } => {
                self.expr(object);
                self.does(Effects::read_member(None));
            }
            Expr::Index { collection, index } => {
                self.expr(collection);
                self.expr(index);
                self.does(Effects::read_member(None));
            }
            Expr::Call { func, args } => {
                self.exprs(args);
                self.does(Effects::call(func));
            }
            Expr::CallIndirect { callee, args } => {
                self.expr(callee);
                self.exprs(args);
                self.does(Effects::unknown());
            }
            Expr::Ternary {
                cond,
                then_val,
                else_val,
            } => {
                self.expr(cond);
                self.expr(then_val);
                self.expr(else_val);
            }
            Expr::Cast {
                expr,
                from,
                ty,
                kind,
            } => {
                self.expr(expr);
                self.does(Effects::cast(from, ty, *kind));
            }
            Expr::TypeCheck { expr, .. } | Expr::Not(expr) => self.expr(expr),
            Expr::ArrayInit(elems) | Expr::TupleInit(elems) => {
                self.exprs(elems);
                self.does(Effects::allocates());
            }
            Expr::StructInit { fields, .. } => {
                for (_, value) in fields {
                    self.expr(value);
                }
                self.does(Effects::allocates());
            }
            Expr::MakeClosure { captures, .. } => {
                if let Some(names) = &mut self.captures {
                    names.extend(captures.iter().filter_map(|c| match c {
                        Expr::Var(name) => Some(name.clone()),
                        _ => None,
                    }));
                }
                self.exprs(captures);
                self.does(Effects::allocates());
            }
            Expr::CoroutineCreate { args, .. } => {
                self.exprs(args);
                self.does(Effects::allocates());
            }
            Expr::CoroutineResume(value) => {
                self.expr(value);
                self.does(Effects::unknown());
            }
            Expr::Yield(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
                self.does(Effects::unknown());
            }
            Expr::PostIncrement(target) => {
                self.target(target);
                if let Expr::Var(name) = target.as_ref() {
                    self.does(Effects::read_var(name, self.escaped));
                }
                self.write(target);
            }
            // `...[a, b]` reads an array that nothing else can reach.
            Expr::Spread(value) => {
                self.expr(value);
                if !matches!(value.as_ref(), Expr::ArrayInit(_)) {
                    self.does(Effects::spread(None));
                }
            }
        }
    }

    /// The parts of an assignment target that are evaluated before the value.
    fn target(&mut self, target: &Expr) {
        match target {
            Expr::Var(_) => {}
            Expr::Field { object, .. } => self.expr(object),
            Expr::Index { collection, index } => {
                self.expr(collection);
                self.expr(index);
            }
            other => self.expr(other),
        }
    }

    fn write(&mut self, target: &Expr) {
        self.does(match target {
            Expr::Var(name) => Effects::write_var(name, self.escaped),
            _ => Effects::write_member(),
        });
    }

    fn stmts(&mut self, stmts: &[Stmt]) {
        for stmt in stmts {
            self.stmt(stmt);
        }
    }

    fn stmt(&mut self, stmt: &Stmt) {
        match stmt {
            Stmt::VarDecl { name, init, .. } => {
                if let Some(init) = init {
                    self.expr(init);
                }
                self.does(Effects::write_var(name, self.escaped));
            }
            Stmt::Assign { target, value } => {
                self.target(target);
                self.expr(value);
                self.write(target);
            }
            Stmt::Expr(e) => self.expr(e),
            Stmt::If {
                cond,
                then_body,
                else_body,
            } => {
                self.expr(cond);
                self.stmts(then_body);
                self.stmts(else_body);
            }
            Stmt::While { cond, body } => {
                self.expr(cond);
                self.stmts(body);
                self.does(Effects::exits());
            }
            Stmt::For {
                init,
                cond,
                update,
                body,
            } => {
                self.stmts(init);
                self.expr(cond);
                self.stmts(body);
                self.stmts(update);
                self.does(Effects::exits());
            }
            Stmt::Loop { body } => {
                self.stmts(body);
                self.does(Effects::exits());
            }
            Stmt::Labeled { body, .. } => self.stmts(body),
            Stmt::ForOf {
                binding,
                iterable,
                body,
                ..
            } => {
                self.expr(iterable);
                self.does(Effects::spread(None));
                self.does(Effects::write_var(binding, self.escaped));
                self.stmts(body);
                self.does(Effects::exits());
            }
            Stmt::Return(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
                self.does(Effects::exits());
            }
            Stmt::Break
            | Stmt::Continue
            | Stmt::LabeledBreak { .. }
            | Stmt::LabeledContinue { .. } => {
                self.does(Effects::exits());
            }
            Stmt::Switch {
                value,
                cases,
                default_body,
            } => {
                self.expr(value);
                for (_, body) in cases {
                    self.stmts(body);
                }
                self.stmts(default_body);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ir::Module;

    /// A primitive that takes something that can change reads it.
    #[test]
    fn primitives_that_take_an_array_read_it() {
        let module = Module::new("m".to_string());
        for (fid, function) in module.functions.iter() {
            let Some(primitive) = module.primitive(fid) else {
                continue;
            };
            let takes_array = function
                .sig
                .params
                .iter()
                .any(|ty| matches!(ty, Type::Array(_) | Type::Map(..)));
            assert_eq!(
                takes_array,
                Effects::primitive(primitive).reads,
                "{primitive:?}"
            );
        }
    }

    #[test]
    fn conflicts() {
        let escaped = Escaped::from(["shared".to_string()]);
        let object = Type::Tuple(vec![]);
        let read = Effects::read_member(Some(&object));
        let raise = Effects::read_member(None);
        let call = Effects::unknown();
        let conflicting = [
            (call.clone(), call.clone()),
            (call.clone(), read.clone()),
            (call.clone(), raise.clone()),
            (call.clone(), Effects::exits()),
            (Effects::write_member(), read.clone()),
            // The first of two errors is the one that is seen.
            (raise.clone(), raise.clone()),
            (
                Effects::write_var("x", &escaped),
                Effects::read_var("x", &escaped),
            ),
            (call.clone(), Effects::read_var("shared", &escaped)),
        ];
        for (a, b) in conflicting {
            assert!(a.conflicts_with(&b), "{a:?} / {b:?}");
            assert!(b.conflicts_with(&a), "{b:?} / {a:?}");
        }
        let independent = [
            (call.clone(), Effects::read_var("x", &escaped)),
            (call.clone(), Effects::write_var("x", &escaped)),
            (call.clone(), Effects::allocates()),
            (read.clone(), read.clone()),
            (read.clone(), Effects::exits()),
            (
                Effects::write_var("x", &escaped),
                Effects::read_var("y", &escaped),
            ),
        ];
        for (a, b) in independent {
            assert!(!a.conflicts_with(&b), "{a:?} / {b:?}");
            assert!(!b.conflicts_with(&a), "{b:?} / {a:?}");
        }
    }
}
