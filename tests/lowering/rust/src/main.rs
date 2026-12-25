#![deny(warnings)]
use gc_arena::{Collect, Gc, Mutation, Rootable, collect::Trace, lock::{Lock, RefLock}};
use std::cell::Cell;
mod support;
use support::{Captured, Function, Str, family, handle};

// ---- shared by every emitted program
#[derive(Clone, Copy)]
pub struct Rt<'gc> { pub mc: &'gc Mutation<'gc>, pub state: Gc<'gc, State<'gc>>, pub text: &'gc dyn TextOutput }
#[derive(Collect, Clone, Copy)] #[collect(no_drop)]
pub struct SourceError<'gc> { pub message: Str<'gc> }
pub struct Raised<'gc>(pub SourceError<'gc>);
type Fallible<'gc, T> = Result<T, Raised<'gc>>;
fn error<'gc>(rt: Rt<'gc>, message: &str) -> Raised<'gc> { Raised(SourceError { message: Str::new(rt.mc, message) }) }

#[derive(Collect)] #[collect(no_drop)]
pub struct Array<'gc, T: Collect<'gc> + 'gc>(Gc<'gc, RefLock<Vec<T>>>);
impl<'gc, T: Collect<'gc> + 'gc> Clone for Array<'gc, T> { fn clone(&self) -> Self { *self } }
impl<'gc, T: Collect<'gc> + 'gc> Copy for Array<'gc, T> {}
impl<'gc, T: Collect<'gc> + Copy + 'gc> Array<'gc, T> {
    pub fn of(rt: Rt<'gc>, items: &[T]) -> Self { Array(Gc::new(rt.mc, RefLock::new(items.to_vec()))) }
    pub fn len(self) -> i32 { self.0.borrow().len() as i32 }
    pub fn is_empty(self) -> bool { self.len() == 0 }
    pub fn get(self, i: i32) -> Option<T> { self.0.borrow().get(usize::try_from(i).ok()?).copied() }
    pub fn set(self, rt: Rt<'gc>, i: i32, v: T) { self.0.borrow_mut(rt.mc)[i as usize] = v }
    pub fn push(self, rt: Rt<'gc>, v: T) { self.0.borrow_mut(rt.mc).push(v) }
}

// ---- host interface: only scalars and strings cross it
pub trait TextOutput { fn append_text(&self, text: &str); fn append_link(&self, label: &str, event: i32); }

#[derive(Collect, Clone, Copy)] #[collect(no_drop)]
pub enum NumberOrString<'gc> { Number(f64), String(Str<'gc>) }
#[derive(Collect, Clone, Copy)] #[collect(no_drop)]
pub enum NumberOrStringOrUndefined<'gc> { Number(f64), String(Str<'gc>), Undefined }
impl<'gc> From<NumberOrString<'gc>> for NumberOrStringOrUndefined<'gc> {
    fn from(v: NumberOrString<'gc>) -> Self { match v { NumberOrString::Number(n) => Self::Number(n), NumberOrString::String(s) => Self::String(s) } }
}
pub type Callback<'gc> = Function<'gc, Rt<'gc>, (), Fallible<'gc, ()>>;
pub struct State<'gc> { pub gold: Lock<NumberOrString<'gc>>, pub bag: Array<'gc, Str<'gc>>, pub callbacks: Array<'gc, Callback<'gc>> }
// SAFETY: traces every field.
unsafe impl<'gc> Collect<'gc> for State<'gc> { fn trace<T: Trace<'gc>>(&self, cc: &mut T) { cc.trace(&self.gold); cc.trace(&self.bag); cc.trace(&self.callbacks) } }
fn set_gold<'gc>(rt: Rt<'gc>, v: NumberOrString<'gc>) { gc_arena::barrier::field!(Gc::write(rt.mc, rt.state), State, gold).unlock().set(v) }

// ---- GameMaker
fn gml_index_error<'gc>(rt: Rt<'gc>, index: i32, length: i32) -> Raised<'gc> { error(rt, &format!("index {index} out of range [{length}]")) }

pub fn total<'gc>(rt: Rt<'gc>, prices: Array<'gc, f64>, n: i32) -> Fallible<'gc, f64> {
    let mut sum = 0.0;
    let mut i = 0;
    while i < n {
        sum += prices.get(i).ok_or_else(|| gml_index_error(rt, i, prices.len()))?;
        i += 1;
    }
    Ok(sum)
}

pub fn safe_total<'gc>(rt: Rt<'gc>, prices: Array<'gc, f64>, n: i32) -> f64 {
    let mut seen = 0.0;
    'protected: {
        let first = match total(rt, prices, 1) { Ok(v) => v, Err(_) => break 'protected };
        seen = 1.0;
        return first + match total(rt, prices, n) { Ok(v) => v, Err(_) => break 'protected };
    }
    -seen
}

pub fn set_extending<'gc>(rt: Rt<'gc>, a: Array<'gc, f64>, i: i32, v: f64, fill: f64) -> Fallible<'gc, ()> {
    if i < 0 { return Err(gml_index_error(rt, i, a.len())); }
    while a.len() <= i { a.push(rt, fill); }
    a.set(rt, i, v);
    Ok(())
}

// ---- Flash
#[derive(Collect)] #[collect(require_static)] pub struct ActorBase { pub hp: Cell<i32> }
#[derive(Collect)] #[collect(no_drop)] pub struct ActorData<'gc> { base: ActorBase, _gc: std::marker::PhantomData<Gc<'gc, ()>> }
#[derive(Collect)] #[collect(no_drop)] pub struct BossData<'gc> { base: ActorData<'gc>, pub armor: Cell<i32> }
handle!(PlainActor => ActorData);
handle!(Boss => BossData);
family!(Actor => ActorData { PlainActor, Boss });
impl<'gc> std::ops::Deref for ActorData<'gc> { type Target = ActorBase; fn deref(&self) -> &ActorBase { &self.base } }
impl<'gc> std::ops::Deref for BossData<'gc> { type Target = ActorData<'gc>; fn deref(&self) -> &ActorData<'gc> { &self.base } }
fn actor_data<'gc>() -> ActorData<'gc> { ActorData { base: ActorBase { hp: Cell::new(10) }, _gc: std::marker::PhantomData } }
impl<'gc> Actor<'gc> {
    pub fn new(rt: Rt<'gc>) -> Self { PlainActor(Gc::new(rt.mc, actor_data())).into() }
    pub fn hit(self, n: i32) { match self { Actor::PlainActor(_) => self.actor_hit(n), Actor::Boss(b) => b.hit(n) } }
    fn actor_hit(self, n: i32) { self.hp.set(self.hp.get() - n) }
}
impl<'gc> Boss<'gc> {
    pub fn new(rt: Rt<'gc>) -> Self { Boss(Gc::new(rt.mc, BossData { base: actor_data(), armor: Cell::new(2) })) }
    pub fn hit(self, n: i32) { Actor::from(self).actor_hit(n - self.armor.get()) }
}
fn range_error<'gc>(rt: Rt<'gc>, index: i32, length: i32) -> Raised<'gc> { error(rt, &format!("Error #1125: The index {index} is out of range {length}.")) }
fn null_error(rt: Rt<'_>) -> Raised<'_> { error(rt, "Error #1009: Cannot access a property or method of a null object reference.") }

pub fn strike<'gc>(rt: Rt<'gc>, party: Array<'gc, Actor<'gc>>, i: i32, target: Option<Actor<'gc>>) -> Fallible<'gc, i32> {
    let boss = match target { Some(Actor::Boss(b)) => Some(b), _ => None };
    party.get(i).ok_or_else(|| range_error(rt, i, party.len()))?.hit(3);
    Ok(boss.ok_or_else(|| null_error(rt))?.hp.get())
}

// ---- SugarCube
fn string_from<'gc>(rt: Rt<'gc>, v: NumberOrStringOrUndefined<'gc>) -> Str<'gc> {
    match v {
        NumberOrStringOrUndefined::Number(n) => Str::new(rt.mc, &n.to_string()),
        NumberOrStringOrUndefined::String(s) => s,
        NumberOrStringOrUndefined::Undefined => Str::new(rt.mc, "undefined"),
    }
}
pub fn passage_shop(rt: Rt<'_>) {
    set_gold(rt, match rt.state.gold.get() {
        NumberOrString::String(s) => NumberOrString::String(Str::new(rt.mc, &format!("{s}5"))),
        NumberOrString::Number(n) => NumberOrString::Number(n + 5.0),
    });
    rt.text.append_text("You have ");
    rt.text.append_text(&string_from(rt, rt.state.gold.get().into()));
    rt.text.append_text(" gold and ");
    rt.text.append_text(&string_from(rt, rt.state.bag.get(1).map_or(NumberOrStringOrUndefined::Undefined, NumberOrStringOrUndefined::String)));
}

// ---- Harlowe
fn position_error<'gc>(rt: Rt<'gc>, position: i32, length: i32) -> Raised<'gc> { error(rt, &format!("no position {position} in {length} values")) }
fn link<'gc>(rt: Rt<'gc>, label: &str, on_click: Callback<'gc>) {
    rt.text.append_link(label, rt.state.callbacks.len());
    rt.state.callbacks.push(rt, on_click);
}
pub fn passage_door<'gc>(rt: Rt<'gc>) {
    let rooms = Array::of(rt, &[Str::new(rt.mc, "hall"), Str::new(rt.mc, "attic")]);
    let n: Captured<'gc, i32> = Gc::new(rt.mc, Cell::new(0));
    link(rt, "more", Function::new(rt.mc, (rooms, n), |(rooms, n), rt, ()| {
        n.set(n.get() + 1);
        rt.text.append_text(&rooms.get(n.get() - 1).ok_or_else(|| position_error(rt, n.get(), rooms.len()))?);
        Ok(())
    }));
}

// ---- generator, from the shared state machine
pub enum Step<Y, R> { Yielded(Y), Returned(R), Finished }
pub struct Patrol { state: Cell<u32>, i: Cell<i32>, steps: i32 }
pub fn patrol(steps: i32) -> Patrol { Patrol { state: Cell::new(0), i: Cell::new(0), steps } }
impl Patrol {
    pub fn resume(&self) -> Step<i32, &'static str> {
        match self.state.get() { 0 => self.i.set(0), 1 => self.i.set(self.i.get() + 1), _ => return Step::Finished }
        if self.i.get() < self.steps { self.state.set(1); return Step::Yielded(self.i.get()); }
        self.state.set(2); Step::Returned("home")
    }
}

struct LogOutput;
impl TextOutput for LogOutput {
    fn append_text(&self, text: &str) { println!("{text}") }
    fn append_link(&self, label: &str, event: i32) { println!("[{label}#{event}]") }
}
static LOG: LogOutput = LogOutput;
fn report<T>(r: Fallible<'_, T>) { if let Err(e) = r { println!("raised {}", e.0.message) } }

fn main() {
    let new = || gc_arena::Arena::<Rootable![Gc<'_, State<'_>>]>::new(|mc| Gc::new(mc, State {
        gold: Lock::new(NumberOrString::Number(0.0)), bag: support_array(mc, vec![Str::new(mc, "rope")]), callbacks: support_array(mc, vec![]) }));
    let (mut a, b) = (new(), new());
    a.mutate(|mc, s| {
        let rt = Rt { mc, state: *s, text: &LOG };
        let prices = Array::of(rt, &[1.0, 2.0]);
        // `+ 0.0`: Rust prints -0 as `-0`, JavaScript as `0`.
        println!("{} {} {}", safe_total(rt, prices, 2), safe_total(rt, prices, 3), safe_total(rt, Array::of(rt, &[]), 0) + 0.0);
        report(set_extending(rt, prices, 4, 9.0, 0.0));
        println!("{}", (0..prices.len()).map(|i| prices.get(i).map_or(String::new(), |v| v.to_string())).collect::<Vec<_>>().join(","));
        report(total(rt, prices, 6));
        let boss = Boss::new(rt); let first = Actor::new(rt); let party = Array::of(rt, &[first, boss.into()]);
        match strike(rt, party, 1, Some(boss.into())) { Ok(v) => println!("{v} {}", boss.hp.get()), Err(e) => report::<()>(Err(e)) }
        report(strike(rt, party, 2, Some(boss.into())));
        report(strike(rt, party, 0, Some(Actor::new(rt))));
        println!("{}", first.hp.get());
        passage_shop(rt);
    });
    b.mutate(|mc, s| { let rt = Rt { mc, state: *s, text: &LOG }; set_gold(rt, NumberOrString::String(Str::new(mc, "x"))); passage_shop(rt) });
    a.mutate(|mc, s| passage_door(Rt { mc, state: *s, text: &LOG }));
    for _ in 0..3 {
        a.finish_cycle();
        a.mutate(|mc, s| { let rt = Rt { mc, state: *s, text: &LOG }; for i in 0..s.callbacks.len() { if let Some(f) = s.callbacks.get(i) { report(f.call(rt, ())) } } });
    }
    let co = patrol(2);
    loop { match co.resume() { Step::Yielded(v) => println!("{v}"), Step::Returned(r) => { println!("{r}"); break } Step::Finished => break } }
}
fn support_array<'gc, T: Collect<'gc> + 'gc>(mc: &Mutation<'gc>, v: Vec<T>) -> Array<'gc, T> { Array(Gc::new(mc, RefLock::new(v))) }
