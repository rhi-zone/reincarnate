//! What a Rust backend would keep handwritten, once for every emitted program.
use gc_arena::{collect::{DynCollect, Trace}, Collect, Gc, Mutation};
use std::cell::Cell;

/// A string value: immutable, `Copy`, collected.
#[derive(Collect, Clone, Copy)]
#[collect(no_drop)]
pub struct Str<'gc>(Gc<'gc, Box<str>>);
impl<'gc> Str<'gc> { pub fn new(mc: &Mutation<'gc>, s: &str) -> Self { Str(Gc::new(mc, s.into())) } }
impl std::ops::Deref for Str<'_> { type Target = str; fn deref(&self) -> &str { &self.0 } }
impl std::fmt::Display for Str<'_> { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { f.write_str(self) } }

/// A variable captured by reference. Numbers and booleans only; see `gc_arena::lock::GcLock` for the rest.
pub type Captured<'gc, T> = Gc<'gc, Cell<T>>;

trait Callable<'gc, X, A, R>: DynCollect<'gc> { fn call(&self, x: X, args: A) -> R; }
struct Body<C, X, A, R> { captures: C, code: fn(&C, X, A) -> R }
// SAFETY: `captures` is traced; a `fn` pointer holds no data.
unsafe impl<'gc, C: Collect<'gc>, X, A, R> Collect<'gc> for Body<C, X, A, R> {
    fn trace<T: Trace<'gc>>(&self, cc: &mut T) { cc.trace(&self.captures) }
}
impl<'gc, C: Collect<'gc>, X, A, R> Callable<'gc, X, A, R> for Body<C, X, A, R> { fn call(&self, x: X, a: A) -> R { (self.code)(&self.captures, x, a) } }
// SAFETY: forwards to the implementor's own `Collect`.
unsafe impl<'gc, X, A, R> Collect<'gc> for dyn Callable<'gc, X, A, R> + 'gc { fn trace<T: Trace<'gc>>(&self, cc: &mut T) { self.dyn_trace(cc) } }

/// A function value. `X` is the runtime parameter. The body is a non-capturing `fn`; captures are explicit and traced.
pub struct Function<'gc, X: 'gc, A: 'gc, R: 'gc>(Gc<'gc, dyn Callable<'gc, X, A, R> + 'gc>);
impl<X, A, R> Clone for Function<'_, X, A, R> { fn clone(&self) -> Self { *self } }
impl<X, A, R> Copy for Function<'_, X, A, R> {}
// SAFETY: traces its only pointer.
unsafe impl<'gc, X, A, R> Collect<'gc> for Function<'gc, X, A, R> { fn trace<T: Trace<'gc>>(&self, cc: &mut T) { cc.trace(&self.0) } }
impl<'gc, X, A, R> Function<'gc, X, A, R> {
    pub fn new<C: Collect<'gc> + 'gc>(mc: &Mutation<'gc>, captures: C, code: fn(&C, X, A) -> R) -> Self {
        Function(gc_arena::unsize!(Gc::new(mc, Body { captures, code }) => dyn Callable<'gc, X, A, R> + 'gc))
    }
    pub fn call(self, x: X, args: A) -> R { self.0.call(x, args) }
}

/// Declares the handle for one class: `Copy`, identity comparison, field access through `Deref`.
macro_rules! handle {
    ($name:ident => $data:ident) => {
        #[derive(::gc_arena::Collect, Clone, Copy)] #[collect(no_drop)]
        pub struct $name<'gc>(pub ::gc_arena::Gc<'gc, $data<'gc>>);
        impl<'gc> std::ops::Deref for $name<'gc> { type Target = $data<'gc>; fn deref(&self) -> &$data<'gc> { &self.0 } }
        impl PartialEq for $name<'_> { fn eq(&self, o: &Self) -> bool { ::gc_arena::Gc::ptr_eq(self.0, o.0) } }
    };
}
/// Declares the type "an instance of this class or any subclass": the whole program is known, so it is a closed enum.
macro_rules! family {
    ($name:ident => $data:ident { $($member:ident),+ }) => {
        #[derive(::gc_arena::Collect, Clone, Copy, PartialEq)] #[collect(no_drop)]
        pub enum $name<'gc> { $($member($member<'gc>)),+ }
        impl<'gc> std::ops::Deref for $name<'gc> { type Target = $data<'gc>; fn deref(&self) -> &$data<'gc> { match self { $($name::$member(o) => o),+ } } }
        $(impl<'gc> From<$member<'gc>> for $name<'gc> { fn from(o: $member<'gc>) -> Self { $name::$member(o) } })+
    };
}
pub(crate) use {family, handle};
