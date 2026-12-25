//! Emitted code does what the IR does in the order the IR does it.
//!
//! Each program here is run twice: by [`Reference`], which executes the
//! instructions one after another as they stand, and as emitted code. Both
//! record every call with its arguments, and both give the final state.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt::Write as _;
use std::rc::Rc;
use std::time::{Duration, Instant};

use reincarnate_core::error::CoreError;
use reincarnate_core::ir::builder::{FunctionBuilder, ModuleBuilder};
use reincarnate_core::ir::inst::Terminator;
use reincarnate_core::ir::structurize::{compute_dominators_lt, structurize};
use reincarnate_core::ir::value::ValueId;
use reincarnate_core::ir::{
    BlockId, CmpKind, Constant, FieldDef, FuncId, Function, FunctionSig, Module, Op, StructDef,
    Type, Visibility,
};
use reincarnate_core::pipeline::{DebugConfig, LoweringConfig, Transform};
use reincarnate_core::project::RuntimeConfig;
use reincarnate_core::transforms::util::{branch_targets, dom_tree_preorder};
use reincarnate_core::transforms::Mem2Reg;
use reincarnate_core::typecheck::{check_module, Rule};

use super::write_flat;

const NUM: Type = Type::Float(64);

/// The functions the programs call. All but `push` leave a trace.
///
/// - `get()`: the hidden number.
/// - `set(v)`: makes `v` the hidden number, and gives it.
/// - `bump(v)`: adds `v` to `o.a` and to `list[0]`, and gives the old `o.a`.
/// - `flag(v)`: whether `v` is above 2.
/// - `say(a, b)`: only a trace.
/// - `sum(...values)`: gives their sum.
/// - `push(list, v)`: adds `v` to the end of `list`, and gives the new length. It is
///   printed as a method of its first argument.
const PROBES: &str = r#"
let hidden = 0; let trace = []; let obj = null; let arr = null;
const at = (...parts) => trace.push(parts.join(" "));
function get() { at("get"); return hidden; }
function set(v) { at("set", v); hidden = v; return v; }
function bump(v) { at("bump", v); const old = obj.a; obj.a += v; arr[0] += v; return old; }
function flag(v) { at("flag", v); return v > 2; }
function say(a, b) { at("say", a, b); }
function sum(...values) { at("sum", ...values); return values.reduce((a, b) => a + b, 0); }
function run(f) {
  hidden = 1; trace = []; obj = { a: 2, b: 3 }; arr = [4, 5, 6];
  let result;
  try { result = f(obj, arr, 7, true); } catch (e) { result = e instanceof TypeError ? "raised" : String(e); }
  return [...trace, "-> " + result, "end " + [hidden, obj.a, obj.b, ...arr].join(" ")].join("; ");
}
"#;

// ---------------------------------------------------------------------------
// Building programs
// ---------------------------------------------------------------------------

/// A module of functions `(o: Pair, list: number[], n: number, c: boolean)`.
struct Programs {
    mb: ModuleBuilder,
    pair: Type,
    probes: HashMap<&'static str, FuncId>,
    functions: Vec<Function>,
}

impl Programs {
    fn new() -> Self {
        let mut mb = ModuleBuilder::new("test");
        let field = |name: &str| FieldDef {
            name: name.into(),
            ty: NUM,
            default: None,
        };
        let pair = mb
            .add_struct(StructDef {
                name: "Pair".into(),
                namespace: Vec::new(),
                fields: vec![field("a"), field("b")],
                visibility: Visibility::Public,
            })
            .unwrap();
        let mut probes = HashMap::new();
        for (name, params, return_ty, has_rest_param) in [
            ("get", vec![], NUM, false),
            ("set", vec![NUM], NUM, false),
            ("bump", vec![NUM], NUM, false),
            ("flag", vec![NUM], Type::Bool, false),
            ("say", vec![NUM, NUM], Type::Void, false),
            ("sum", vec![Type::Array(Box::new(NUM))], NUM, true),
            ("push", vec![Type::Array(Box::new(NUM)), NUM], NUM, false),
        ] {
            let sig = FunctionSig {
                params,
                return_ty,
                has_rest_param,
                ..Default::default()
            };
            probes.insert(name, mb.register_runtime(name, sig).unwrap());
        }
        Programs {
            mb,
            pair: Type::Instance(pair, vec![]),
            probes,
            functions: Vec::new(),
        }
    }

    fn add(&mut self, build: impl FnOnce(&mut Program)) {
        let sig = FunctionSig {
            params: vec![
                self.pair.clone(),
                Type::Array(Box::new(NUM)),
                NUM,
                Type::Bool,
            ],
            return_ty: NUM,
            ..Default::default()
        };
        let name = format!("case{}", self.functions.len());
        let mut fb = FunctionBuilder::new(&name, sig, Visibility::Public, self.mb.type_vars());
        for (i, name) in ["o", "list", "n", "c"].into_iter().enumerate() {
            fb.name_value(fb.param(i), name.into());
        }
        let mut program = Program {
            o: fb.param(0),
            list: fb.param(1),
            n: fb.param(2),
            c: fb.param(3),
            fb,
            probes: &self.probes,
            cells: Vec::new(),
        };
        build(&mut program);
        let cells = program.cells;
        let mut function = program.fb.build();
        for cell in cells {
            function.value_types[cell] = NUM;
        }
        self.functions.push(function);
    }

    /// Run every program both ways, and compare. Gives the emitted code.
    #[track_caller]
    fn check(self) -> String {
        self.check_with(&LoweringConfig::default(), false)
    }

    #[track_caller]
    fn check_with(mut self, config: &LoweringConfig, promote: bool) -> String {
        let names: HashMap<FuncId, &str> = self.probes.iter().map(|(&n, &f)| (f, n)).collect();
        for function in &self.functions {
            self.mb.add_function(function.clone()).unwrap();
        }
        let module: Module = self.mb.build();
        // None for a program that is not worth running.
        let expected: Vec<Option<String>> = self
            .functions
            .iter()
            .map(|f| Reference::run(&module, &names, f))
            .collect();
        let mut module = if promote {
            Mem2Reg.apply(module, None).unwrap().module
        } else {
            module
        };
        let printed: Vec<String> = (0..self.functions.len())
            .map(|i| {
                let name = format!("case{i}");
                let mut functions = module.functions.values();
                functions.find(|f| f.name == name).unwrap().to_string()
            })
            .collect();
        let runtime: RuntimeConfig = serde_json::from_str(
            r#"{
                "engine": "Twine",
                "function_bindings": { "push": { "method": ["push"] } },
                "function_modules": [{"path": "probes", "names": ["get", "set", "bump", "flag", "say", "sum"]}],
                "scaffold": {}
            }"#,
        )
        .unwrap();
        // The checker has no rule for elements and spreads yet; everything else
        // in these programs it has to accept.
        if let Err(e) = check_module(module.clone()) {
            let CoreError::IllTyped { refusals, .. } = &e else {
                panic!("{e}");
            };
            for refusal in refusals {
                let spread_argument = refusal.site.starts_with("Call of `sum`");
                assert!(
                    refusal.rule == Rule::Unestablished || spread_argument,
                    "{refusal:?}"
                );
            }
        }
        let code = write_flat(&mut module, config, Some(&runtime), &DebugConfig::none()).unwrap();
        let case = |i: usize| {
            let start = code.find(&format!("function case{i}(")).unwrap();
            let end = start + code[start..].find("\n}\n").unwrap() + 3;
            &code[start..end]
        };
        let mut script = String::from(PROBES);
        let ending: Vec<(usize, &String)> = (0..)
            .zip(&expected)
            .filter_map(|(i, e)| Some((i, e.as_ref()?)))
            .collect();
        assert!(
            ending.len() * 2 >= expected.len(),
            "most of these programs do not end"
        );
        for (i, _) in &ending {
            writeln!(script, "{}console.log(run(case{i}));", case(*i)).unwrap();
        }
        let mut got = run_script(&script);
        if got.len() < ending.len() {
            got.push("does not end".to_string());
        }
        // The smallest of the programs that differ says the most.
        let results: HashMap<usize, (&String, &String)> = ending
            .iter()
            .zip(&got)
            .map(|(&(i, expected), got)| (i, (expected, got)))
            .collect();
        let differing: Vec<usize> = ending
            .iter()
            .map(|&(i, _)| i)
            .filter(|i| {
                results
                    .get(i)
                    .is_some_and(|(expected, got)| expected != got)
            })
            .collect();
        if let Some(&i) = differing.iter().min_by_key(|&&i| printed[i].len()) {
            panic!(
                "{} of {} programs differ; case {i}\n  IR:      {}\n  emitted: {}\n{}\n{}",
                differing.len(),
                got.len(),
                results[&i].0,
                results[&i].1,
                printed[i],
                case(i)
            );
        }
        (0..expected.len()).map(case).collect()
    }
}

/// The lines that `script` prints. If it does not end, those until then.
fn run_script(script: &str) -> Vec<String> {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("programs.ts");
    let printed = dir.path().join("printed");
    std::fs::write(&file, script).unwrap();
    let mut bun = std::process::Command::new("bun")
        .arg("run")
        .arg(&file)
        .stdout(std::fs::File::create(&printed).unwrap())
        .spawn()
        .expect("bun is required for this test");
    let start = Instant::now();
    loop {
        if let Some(status) = bun.try_wait().unwrap() {
            assert!(status.success(), "bun failed");
            break;
        }
        if start.elapsed() > Duration::from_secs(60) {
            bun.kill().unwrap();
            bun.wait().unwrap();
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    std::fs::read_to_string(&printed)
        .unwrap()
        .lines()
        .map(str::to_string)
        .collect()
}

struct Program<'a> {
    fb: FunctionBuilder,
    probes: &'a HashMap<&'static str, FuncId>,
    o: ValueId,
    list: ValueId,
    n: ValueId,
    c: ValueId,
    cells: Vec<ValueId>,
}

impl Program<'_> {
    fn call(&mut self, name: &str, args: &[ValueId]) -> ValueId {
        let ty = match name {
            "flag" => Type::Bool,
            "say" => Type::Void,
            _ => NUM,
        };
        self.fb.call(self.probes[name], args, ty)
    }

    fn num(&mut self, v: f64) -> ValueId {
        self.fb.const_float(v)
    }

    fn set(&mut self, v: f64) -> ValueId {
        let v = self.num(v);
        self.call("set", &[v])
    }

    fn field(&mut self, name: &str) -> ValueId {
        self.fb.get_field(self.o, name, NUM)
    }

    fn element(&mut self, index: i32) -> ValueId {
        let index = self.fb.const_int(index);
        self.fb.get_index(self.list, index, NUM)
    }

    fn cell(&mut self, name: &str, init: ValueId) -> ValueId {
        let cell = self.fb.alloc(NUM);
        self.fb.name_value(cell, name.into());
        self.fb.store(cell, init);
        self.cells.push(cell);
        cell
    }

    fn load(&mut self, cell: ValueId) -> ValueId {
        self.fb.load(cell, NUM)
    }

    fn add(&mut self, a: ValueId, b: ValueId) -> ValueId {
        self.fb.add(a, b).unwrap()
    }

    fn sub(&mut self, a: ValueId, b: ValueId) -> ValueId {
        self.fb.sub(a, b).unwrap()
    }

    fn ret(&mut self, v: ValueId) {
        self.fb.ret(Some(v));
    }
}

// ---------------------------------------------------------------------------
// The reference
// ---------------------------------------------------------------------------

#[derive(Clone, Debug)]
enum Value {
    Num(f64),
    Bool(bool),
    List(Rc<RefCell<Vec<Value>>>),
    Object(Rc<RefCell<BTreeMap<String, Value>>>),
    Cell(Rc<RefCell<Value>>),
    Spread(Vec<Value>),
    Absent,
}

impl Value {
    fn num(&self) -> f64 {
        match self {
            Value::Num(n) => *n,
            other => panic!("not a number: {other:?}"),
        }
    }

    fn truth(&self) -> bool {
        match self {
            Value::Bool(b) => *b,
            other => panic!("not a Boolean: {other:?}"),
        }
    }
}

struct Raised;

/// Executes a function instruction by instruction.
struct Reference<'a> {
    module: &'a Module,
    probes: &'a HashMap<FuncId, &'a str>,
    values: HashMap<ValueId, Value>,
    trace: Vec<String>,
    hidden: f64,
    object: Rc<RefCell<BTreeMap<String, Value>>>,
    list: Rc<RefCell<Vec<Value>>>,
}

impl Reference<'_> {
    fn run(module: &Module, probes: &HashMap<FuncId, &str>, func: &Function) -> Option<String> {
        let num = |n: f64| Value::Num(n);
        let object = BTreeMap::from([("a".to_string(), num(2.0)), ("b".to_string(), num(3.0))]);
        let mut state = Reference {
            module,
            probes,
            values: HashMap::new(),
            trace: Vec::new(),
            hidden: 1.0,
            object: Rc::new(RefCell::new(object)),
            list: Rc::new(RefCell::new(vec![num(4.0), num(5.0), num(6.0)])),
        };
        let args = [
            Value::Object(state.object.clone()),
            Value::List(state.list.clone()),
            num(7.0),
            Value::Bool(true),
        ];
        let result = match state.function(func, args.to_vec()) {
            Ok(Some(Value::Num(n))) => n.to_string(),
            Ok(Some(other)) => panic!("returned {other:?}"),
            Ok(None) => return None,
            Err(Raised) => "raised".to_string(),
        };
        let mut end = vec![state.hidden];
        end.extend(state.object.borrow().values().map(Value::num));
        end.extend(state.list.borrow().iter().map(Value::num));
        let end: Vec<String> = end.iter().map(f64::to_string).collect();
        state.trace.push(format!("-> {result}"));
        state.trace.push(format!("end {}", end.join(" ")));
        Some(state.trace.join("; "))
    }

    /// None if the function does not seem to end, or its numbers get too large.
    fn function(&mut self, func: &Function, args: Vec<Value>) -> Result<Option<Value>, Raised> {
        let (mut block, mut args) = (func.entry, args);
        for _ in 0..500 {
            for (param, arg) in func.blocks[block].params.iter().zip(args) {
                self.values.insert(param.value, arg);
            }
            for &inst in &func.blocks[block].insts {
                let inst = &func.insts[inst];
                let value = self.op(&inst.op)?;
                // Larger ones are not exact, and written in another way.
                if matches!(value, Value::Num(n) if n.abs() > 9e15) {
                    return Ok(None);
                }
                if let Some(result) = inst.result {
                    self.values.insert(result, value);
                }
            }
            let (target, sources) = match &func.blocks[block].terminator {
                Terminator::Return(v) => return Ok(Some(self.get(v.unwrap()))),
                Terminator::Br { target, args } => (*target, args),
                Terminator::BrIf {
                    cond,
                    then_target,
                    then_args,
                    else_target,
                    else_args,
                } => {
                    if self.get(*cond).truth() {
                        (*then_target, then_args)
                    } else {
                        (*else_target, else_args)
                    }
                }
                Terminator::Switch {
                    value,
                    cases,
                    default,
                } => {
                    let value = self.get(*value).num();
                    cases
                        .iter()
                        .find(|(c, ..)| matches!(c, Constant::Float(f) if *f == value))
                        .map_or((default.0, &default.1), |(_, target, args)| (*target, args))
                }
            };
            args = sources.iter().map(|&v| self.get(v)).collect();
            block = target;
        }
        Ok(None)
    }

    fn get(&self, v: ValueId) -> Value {
        self.values[&v].clone()
    }

    fn all(&self, values: &[ValueId]) -> Vec<Value> {
        let mut out = Vec::new();
        for &v in values {
            match self.get(v) {
                Value::Spread(elements) => out.extend(elements),
                value => out.push(value),
            }
        }
        out
    }

    fn op(&mut self, op: &Op) -> Result<Value, Raised> {
        Ok(match op {
            Op::Const(Constant::Float(n)) => Value::Num(*n),
            Op::Const(Constant::Int(n)) => Value::Num(f64::from(*n)),
            Op::Const(Constant::Bool(b)) => Value::Bool(*b),
            Op::Alloc(_) => Value::Cell(Rc::new(RefCell::new(Value::Absent))),
            Op::Load(cell) => match self.get(*cell) {
                Value::Cell(cell) => cell.borrow().clone(),
                other => panic!("load from {other:?}"),
            },
            Op::Store { ptr, value } => match self.get(*ptr) {
                Value::Cell(cell) => {
                    *cell.borrow_mut() = self.get(*value);
                    Value::Absent
                }
                other => panic!("store to {other:?}"),
            },
            Op::GetField { object, field } => match self.get(*object) {
                Value::Object(o) => o.borrow()[field].clone(),
                _ => return Err(Raised),
            },
            Op::SetField {
                object,
                field,
                value,
            } => match self.get(*object) {
                Value::Object(o) => {
                    o.borrow_mut().insert(field.clone(), self.get(*value));
                    Value::Absent
                }
                _ => return Err(Raised),
            },
            Op::GetIndex { collection, index } => match self.get(*collection) {
                Value::List(l) => l.borrow()[self.get(*index).num() as usize].clone(),
                _ => return Err(Raised),
            },
            Op::SetIndex {
                collection,
                index,
                value,
            } => match self.get(*collection) {
                Value::List(l) => {
                    l.borrow_mut()[self.get(*index).num() as usize] = self.get(*value);
                    Value::Absent
                }
                _ => return Err(Raised),
            },
            Op::ArrayInit(elements) => Value::List(Rc::new(RefCell::new(self.all(elements)))),
            Op::Spread(v) => match self.get(*v) {
                Value::List(l) => Value::Spread(l.borrow().clone()),
                other => panic!("spread of {other:?}"),
            },
            Op::Call { func, args } => {
                let args = self.all(args);
                match self.probes.get(func) {
                    Some(&"push") => {
                        let Value::List(list) = &args[0] else {
                            panic!("push to {:?}", args[0]);
                        };
                        list.borrow_mut().push(args[1].clone());
                        Value::Num(list.borrow().len() as f64)
                    }
                    Some(name) => self.probe(name, &args),
                    None => builtin(self.module.func_name(*func), &args),
                }
            }
            other => panic!("not used in these tests: {other:?}"),
        })
    }

    fn probe(&mut self, name: &str, args: &[Value]) -> Value {
        let args: Vec<f64> = args.iter().map(Value::num).collect();
        let words = std::iter::once(name.to_string()).chain(args.iter().map(f64::to_string));
        self.trace.push(words.collect::<Vec<_>>().join(" "));
        match name {
            "get" => Value::Num(self.hidden),
            "set" => {
                self.hidden = args[0];
                Value::Num(args[0])
            }
            "bump" => {
                let old = self.object.borrow()["a"].num();
                self.object
                    .borrow_mut()
                    .insert("a".into(), Value::Num(old + args[0]));
                let first = self.list.borrow()[0].num();
                self.list.borrow_mut()[0] = Value::Num(first + args[0]);
                Value::Num(old)
            }
            "flag" => Value::Bool(args[0] > 2.0),
            "say" => Value::Absent,
            "sum" => Value::Num(args.iter().sum()),
            other => panic!("no such function: {other}"),
        }
    }
}

fn builtin(name: &str, args: &[Value]) -> Value {
    let n = |i: usize| args[i].num();
    match name {
        "add_f64" => Value::Num(n(0) + n(1)),
        "sub_f64" => Value::Num(n(0) - n(1)),
        "cmp_lt" => Value::Bool(n(0) < n(1)),
        "cmp_ge" => Value::Bool(n(0) >= n(1)),
        "cmp_gt" => Value::Bool(n(0) > n(1)),
        "cmp_eq" => Value::Bool(n(0) == n(1)),
        "not_bool" => Value::Bool(!args[0].truth()),
        "and_bool" => Value::Bool(args[0].truth() && args[1].truth()),
        "or_bool" => Value::Bool(args[0].truth() || args[1].truth()),
        "select" => args[if args[0].truth() { 1 } else { 2 }].clone(),
        "array_length_arr" => match &args[0] {
            Value::List(l) => Value::Num(l.borrow().len() as f64),
            other => panic!("length of {other:?}"),
        },
        other => panic!("not used in these tests: {other}"),
    }
}

// ---------------------------------------------------------------------------
// Programs written by hand
// ---------------------------------------------------------------------------

/// Check one program. `lines` are lines its code has to contain.
#[track_caller]
fn check(build: impl FnOnce(&mut Program), lines: &[&str]) {
    let mut programs = Programs::new();
    programs.add(build);
    let code = programs.check();
    for line in lines {
        assert!(
            code.lines().any(|l| l.trim() == *line),
            "no line `{line}` in\n{code}"
        );
    }
}

/// A function that is a method of its first argument in the target.
#[test]
fn a_method_call_keeps_the_order_of_its_arguments() {
    check(
        |p| {
            let v = p.call("bump", &[p.n]);
            let r = p.call("push", &[p.list, v]);
            p.ret(r);
        },
        &["return list.push(bump(n));"],
    );
    check(
        |p| {
            let first = p.element(0);
            let length = p.call("push", &[p.list, p.n]);
            let old = p.call("bump", &[length]);
            let r = p.call("sum", &[old, first]);
            p.ret(r);
        },
        &["const v5 = list[0];", "return sum(bump(list.push(n)), v5);"],
    );
}

/// `$r = $n + ($n = 9)`
#[test]
fn a_read_stays_before_a_later_write() {
    check(
        |p| {
            let old = p.call("get", &[]);
            let new = p.set(9.0);
            let sum = p.add(old, new);
            p.ret(sum);
        },
        &["return get() + set(9.0);"],
    );
    // `$n = 9` as a statement of its own.
    check(
        |p| {
            let old = p.call("get", &[]);
            let nine = p.num(9.0);
            p.call("say", &[nine, nine]);
            let again = p.call("get", &[]);
            let sum = p.add(old, again);
            p.ret(sum);
        },
        &["const v4 = get();", "return v4 + get();"],
    );
}

/// `[$n++, $n, $n++]`
#[test]
fn elements_are_evaluated_in_their_order() {
    check(
        |p| {
            let one = p.num(1.0);
            let first = p.call("get", &[]);
            let next = p.add(first, one);
            p.call("set", &[next]);
            let second = p.call("get", &[]);
            let third = p.call("get", &[]);
            let next = p.add(third, one);
            p.call("set", &[next]);
            let r = p.call("sum", &[first, second, third]);
            p.ret(r);
        },
        &[],
    );
}

/// Arguments computed from the last to the first, as GameMaker does.
#[test]
fn arguments_computed_in_reverse_are_not_printed_in_place() {
    check(
        |p| {
            let second = p.set(3.0);
            let first = p.call("get", &[]);
            p.call("say", &[first, second]);
            p.ret(p.n);
        },
        &["say(get(), v5);"],
    );
    // Reads cannot be told apart.
    check(
        |p| {
            let second = p.field("a");
            let first = p.element(0);
            p.call("say", &[first, second]);
            p.ret(p.n);
        },
        &["say(list[0], o.a);"],
    );
}

#[test]
fn fields_and_elements_are_read_before_the_store_that_follows() {
    check(
        |p| {
            let a = p.field("a");
            let e = p.element(0);
            let nine = p.num(9.0);
            p.fb.set_field(p.o, "a", nine);
            let zero = p.fb.const_int(0);
            p.fb.set_index(p.list, zero, nine);
            let sum = p.add(a, e);
            p.ret(sum);
        },
        &[],
    );
    // A call can store too.
    check(
        |p| {
            let a = p.field("a");
            let e = p.element(0);
            let old = p.call("bump", &[p.n]);
            let sum = p.call("sum", &[old, a, e]);
            p.ret(sum);
        },
        &[],
    );
    check(
        |p| {
            let a = p.field("a");
            let old = p.call("bump", &[p.n]);
            let sum = p.add(a, old);
            p.ret(sum);
        },
        &["return o.a + bump(n);"],
    );
}

/// `list[i()] = v()`, and the same computed the other way round.
#[test]
fn an_assignment_evaluates_its_target_first() {
    for value_first in [false, true] {
        check(
            |p| {
                let one = p.num(1.0);
                let (index, value);
                if value_first {
                    value = p.set(2.0);
                    index = p.call("get", &[]);
                } else {
                    index = p.call("get", &[]);
                    value = p.set(2.0);
                }
                let index = p.fb.sub(index, one).unwrap();
                p.fb.set_index(p.list, index, value);
                p.ret(p.n);
            },
            &[],
        );
    }
}

/// `f() && g()` where the IR calls both: the calls were not conditional.
#[test]
fn operands_that_may_not_run_are_computed_before() {
    for op in 0..3 {
        check(
            |p| {
                let one = p.num(1.0);
                let first = p.call("flag", &[one]);
                let second = p.call("flag", &[p.n]);
                let both = match op {
                    0 => p.fb.bool_and(first, second),
                    1 => p.fb.bool_or(second, first),
                    _ => p.fb.select(first, second, second, Type::Bool),
                };
                let r = p.fb.select(both, p.n, one, NUM);
                p.ret(r);
            },
            &[],
        );
    }
    // Reads may be left out.
    check(
        |p| {
            let a = p.field("a");
            let b = p.field("b");
            let r = p.fb.select(p.c, a, b, NUM);
            p.ret(r);
        },
        &["return c ? o.a : o.b;"],
    );
}

/// A read before a branch, used in the branch after a store.
#[test]
fn a_read_moves_into_a_branch_only_up_to_a_store() {
    let program = |store: bool| {
        move |p: &mut Program| {
            let a = p.field("a");
            let (then, done) = (p.fb.create_block(), p.fb.create_block());
            p.fb.br_if(p.c, then, &[], done, &[]).unwrap();
            p.fb.switch_to_block(then);
            if store {
                p.fb.set_field(p.o, "a", p.n);
            }
            p.call("say", &[a, p.n]);
            p.fb.br(done, &[]).unwrap();
            p.fb.switch_to_block(done);
            p.ret(p.n);
        }
    };
    check(program(false), &["say(o.a, n);"]);
    check(program(true), &["say(v4, n);"]);
}

/// A call before a loop runs once, whatever the loop does with its result.
#[test]
fn a_value_used_in_a_loop_is_computed_before_it() {
    for read in [false, true] {
        check(
            |p| {
                let zero = p.num(0.0);
                let one = p.num(1.0);
                let limit = if read {
                    p.field("a")
                } else {
                    p.call("get", &[])
                };
                let (header, i) = p.fb.create_block_with_params(&[NUM]);
                let (body, done) = (p.fb.create_block(), p.fb.create_block());
                p.fb.br(header, &[zero]).unwrap();
                p.fb.switch_to_block(header);
                let more = p.fb.cmp(CmpKind::Lt, i[0], limit);
                p.fb.br_if(more, body, &[], done, &[]).unwrap();
                p.fb.switch_to_block(body);
                p.fb.set_field(p.o, "a", one);
                p.call("say", &[i[0], one]);
                let next = p.add(i[0], one);
                p.fb.br(header, &[next]).unwrap();
                p.fb.switch_to_block(done);
                p.ret(i[0]);
            },
            &[],
        );
    }
}

/// `sum(...list, bump(n))` reads the elements first.
#[test]
fn a_spread_reads_the_elements_where_it_stands() {
    check(
        |p| {
            let all = p.fb.spread(p.list);
            let old = p.call("bump", &[p.n]);
            let r = p.call("sum", &[all, old]);
            p.ret(r);
        },
        &["return sum(...list, bump(n));"],
    );
    check(
        |p| {
            let all = p.fb.spread(p.list);
            let old = p.call("bump", &[p.n]);
            let r = p.call("sum", &[old, all]);
            p.ret(r);
        },
        &["const v4 = [...list];", "return sum(bump(n), ...v4);"],
    );
}

/// `x = f(x)` and `y = g(x)` on one edge, in both orders.
#[test]
fn values_passed_to_a_block_together_keep_their_order() {
    for flip in [false, true] {
        check(
            |p| {
                let zero = p.num(0.0);
                let one = p.num(1.0);
                let four = p.num(4.0);
                let (header, v) = p.fb.create_block_with_params(&[NUM, NUM]);
                p.fb.name_value(v[0], "x".into());
                p.fb.name_value(v[1], "y".into());
                let (body, done) = (p.fb.create_block(), p.fb.create_block());
                p.fb.br(header, &[zero, one]).unwrap();
                p.fb.switch_to_block(header);
                let more = p.fb.cmp(CmpKind::Lt, v[0], four);
                p.fb.br_if(more, body, &[], done, &[]).unwrap();
                p.fb.switch_to_block(body);
                let first = p.call("bump", &[v[1]]);
                let second = p.add(v[0], one);
                let third = p.call("set", &[second]);
                let args = if flip { [third, first] } else { [first, third] };
                let args = [args[0], args[1]];
                let x = p.add(v[0], one);
                let y = p.add(args[0], args[1]);
                p.fb.br(header, &[x, y]).unwrap();
                p.fb.switch_to_block(done);
                p.ret(v[1]);
            },
            &[],
        );
    }
}

/// Two values of one variable that are needed at the same time.
#[test]
fn an_old_value_survives_a_new_one_of_the_same_name() {
    check(
        |p| {
            let one = p.num(1.0);
            let old = p.call("get", &[]);
            let new = p.call("set", &[p.n]);
            p.fb.name_value(old, "x".into());
            p.fb.name_value(new, "x".into());
            p.call("say", &[new, one]);
            p.call("say", &[old, new]);
            p.ret(old);
        },
        &[],
    );
}

/// Check that a program does what its graph says, whatever `n` and `c` are.
/// Gives the emitted code. `build` gets the two values.
#[track_caller]
fn check_paths(build: impl Fn(&mut Program, ValueId, ValueId)) -> String {
    let mut emitted = String::new();
    for n in 0..4 {
        for c in [false, true] {
            for promote in [false, true] {
                let mut programs = Programs::new();
                programs.add(|p| {
                    // Not constants, so that every path is emitted.
                    let n = p.num(n as f64);
                    let n = p.call("set", &[n]);
                    let limit = p.num(if c { 3.0 } else { 0.0 });
                    let c = p.call("flag", &[limit]);
                    build(p, n, c);
                });
                emitted = programs.check_with(&LoweringConfig::default(), promote);
            }
        }
    }
    emitted
}

fn say(p: &mut Program, a: f64) {
    let a = p.num(a);
    p.call("say", &[a, a]);
}

fn blocks<const N: usize>(p: &mut Program) -> [BlockId; N] {
    std::array::from_fn(|_| p.fb.create_block())
}

/// `1` and the default meet again after the `switch`, and `2` returns.
#[test]
fn a_switch_case_returns_and_the_others_meet() {
    let code = check_paths(|p, n, _| {
        let [one, two, other, after] = blocks(p);
        let cases = vec![
            (Constant::Float(1.0), one, vec![]),
            (Constant::Float(2.0), two, vec![]),
        ];
        p.fb.switch(n, cases, (other, vec![])).unwrap();
        for (block, v) in [(one, 1.0), (other, 3.0)] {
            p.fb.switch_to_block(block);
            say(p, v);
            p.fb.br(after, &[]).unwrap();
        }
        p.fb.switch_to_block(two);
        p.ret(n);
        p.fb.switch_to_block(after);
        say(p, 4.0);
        p.ret(p.n);
    });
    assert_eq!(code.matches("say(4.0").count(), 1, "{code}");
    assert!(!code.contains("unreachable"), "{code}");
}

/// The loop's test and a `break` lead to one block, and the body returns too.
#[test]
fn a_loop_breaks_and_returns() {
    let code = check_paths(|p, n, c| {
        let [header, body, rest, leave, next, after, join] = blocks(p);
        let one = p.num(1.0);
        let equal = p.fb.cmp(CmpKind::Eq, n, one);
        p.fb.br_if(equal, join, &[], header, &[]).unwrap();
        p.fb.switch_to_block(header);
        let times = p.call("bump", &[one]);
        let four = p.num(4.0);
        let more = p.fb.cmp(CmpKind::Lt, times, four);
        p.fb.br_if(more, body, &[], after, &[]).unwrap();
        p.fb.switch_to_block(body);
        p.fb.br_if(c, leave, &[], rest, &[]).unwrap();
        p.fb.switch_to_block(leave);
        say(p, 1.0);
        p.ret(times);
        p.fb.switch_to_block(rest);
        let equal = p.fb.cmp(CmpKind::Eq, times, n);
        p.fb.br_if(equal, after, &[], next, &[]).unwrap();
        p.fb.switch_to_block(next);
        say(p, 2.0);
        p.fb.br(header, &[]).unwrap();
        p.fb.switch_to_block(after);
        say(p, 3.0);
        p.fb.br(join, &[]).unwrap();
        p.fb.switch_to_block(join);
        say(p, 4.0);
        p.ret(p.n);
    });
    for said in ["say(3.0", "say(4.0"] {
        assert_eq!(code.matches(said).count(), 1, "{code}");
    }
}

/// `if (c) { if (..) { while (..) {..} return } .. } ..`
#[test]
fn a_return_after_a_loop_in_a_nested_branch() {
    let code = check_paths(|p, n, c| {
        let [outer, header, body, end, rest, after] = blocks(p);
        let one = p.num(1.0);
        p.fb.br_if(c, outer, &[], after, &[]).unwrap();
        p.fb.switch_to_block(outer);
        let equal = p.fb.cmp(CmpKind::Eq, n, one);
        p.fb.br_if(equal, header, &[], rest, &[]).unwrap();
        p.fb.switch_to_block(header);
        let times = p.call("bump", &[one]);
        let four = p.num(4.0);
        let more = p.fb.cmp(CmpKind::Lt, times, four);
        p.fb.br_if(more, body, &[], end, &[]).unwrap();
        p.fb.switch_to_block(body);
        say(p, 1.0);
        p.fb.br(header, &[]).unwrap();
        p.fb.switch_to_block(end);
        p.ret(n);
        p.fb.switch_to_block(rest);
        say(p, 2.0);
        p.fb.br(after, &[]).unwrap();
        p.fb.switch_to_block(after);
        say(p, 3.0);
        p.ret(p.n);
    });
    assert_eq!(code.matches("say(3.0").count(), 1, "{code}");
}

/// `switch (n) { case 1: break; case 2: ..; default: .. }`
#[test]
fn an_empty_case_does_not_run_the_next_one() {
    let code = check_paths(|p, n, _| {
        let [two, other, after] = blocks(p);
        let cases = vec![
            (Constant::Float(1.0), after, vec![]),
            (Constant::Float(2.0), two, vec![]),
        ];
        p.fb.switch(n, cases, (other, vec![])).unwrap();
        for (block, v) in [(two, 2.0), (other, 3.0)] {
            p.fb.switch_to_block(block);
            say(p, v);
            p.fb.br(after, &[]).unwrap();
        }
        p.fb.switch_to_block(after);
        p.ret(p.n);
    });
    assert!(code.contains("case 1.0:"), "{code}");
}

/// Values that lead to one block are cases of one body.
#[test]
fn values_share_a_case() {
    let code = check_paths(|p, n, _| {
        let [shared, other, after] = blocks(p);
        let cases = vec![
            (Constant::Float(1.0), shared, vec![]),
            (Constant::Float(2.0), other, vec![]),
            (Constant::Float(3.0), shared, vec![]),
        ];
        p.fb.switch(n, cases, (after, vec![])).unwrap();
        for (block, v) in [(shared, 1.0), (other, 2.0)] {
            p.fb.switch_to_block(block);
            say(p, v);
            p.fb.br(after, &[]).unwrap();
        }
        p.fb.switch_to_block(after);
        p.ret(p.n);
    });
    assert_eq!(code.matches("say(1.0").count(), 1, "{code}");
}

/// `switch (n) { case 1: ..; case 2: ..; break; default: .. }`
#[test]
fn a_case_runs_into_the_next_one() {
    let code = check_paths(|p, n, _| {
        let [one, two, other, after] = blocks(p);
        let cases = vec![
            (Constant::Float(1.0), one, vec![]),
            (Constant::Float(2.0), two, vec![]),
        ];
        p.fb.switch(n, cases, (other, vec![])).unwrap();
        for (block, v, next) in [(one, 1.0, two), (two, 2.0, after), (other, 3.0, after)] {
            p.fb.switch_to_block(block);
            say(p, v);
            p.fb.br(next, &[]).unwrap();
        }
        p.fb.switch_to_block(after);
        say(p, 4.0);
        p.ret(p.n);
    });
    assert_eq!(code.matches("say(2.0").count(), 1, "{code}");
}

/// `if (a || b) {..}` as two tests that lead to one block.
#[test]
fn two_tests_lead_to_one_block() {
    let code = check_paths(|p, n, c| {
        let [second, then, after] = blocks(p);
        p.fb.br_if(c, then, &[], second, &[]).unwrap();
        p.fb.switch_to_block(second);
        let two = p.num(2.0);
        let equal = p.fb.cmp(CmpKind::Eq, n, two);
        p.fb.br_if(equal, then, &[], after, &[]).unwrap();
        p.fb.switch_to_block(then);
        say(p, 1.0);
        p.fb.br(after, &[]).unwrap();
        p.fb.switch_to_block(after);
        p.ret(p.n);
    });
    assert_eq!(code.matches("say(1.0").count(), 1, "{code}");
    assert_eq!(code.matches("if (").count(), 1, "{code}");
}

/// The inner loop leaves the outer one, or goes on with it.
#[test]
fn an_inner_loop_breaks_and_continues_the_outer_one() {
    let code = check_paths(|p, n, c| {
        let [outer, inner, test, rest, next, after] = blocks(p);
        let one = p.num(1.0);
        p.fb.br(outer, &[]).unwrap();
        p.fb.switch_to_block(outer);
        say(p, 1.0);
        p.fb.br(inner, &[]).unwrap();
        p.fb.switch_to_block(inner);
        let times = p.call("bump", &[one]);
        let eight = p.num(8.0);
        let stop = p.fb.cmp(CmpKind::Ge, times, eight);
        p.fb.br_if(stop, after, &[], test, &[]).unwrap();
        p.fb.switch_to_block(test);
        let six = p.num(6.0);
        let sixth = p.fb.cmp(CmpKind::Eq, times, six);
        p.fb.br_if(sixth, outer, &[], rest, &[]).unwrap();
        p.fb.switch_to_block(rest);
        say(p, 2.0);
        let equal = p.fb.cmp(CmpKind::Eq, times, n);
        p.fb.br_if(equal, next, &[], inner, &[]).unwrap();
        p.fb.switch_to_block(next);
        say(p, 3.0);
        p.fb.br_if(c, outer, &[], after, &[]).unwrap();
        p.fb.switch_to_block(after);
        p.ret(p.n);
    });
    assert_eq!(code.matches("say(").count(), 3, "{code}");
}

/// A block that nothing leads to stores and goes to a reachable one.
#[test]
fn an_unreachable_block_stores() {
    check_paths(|p, n, c| {
        let [then, unreachable, after] = blocks(p);
        let cell = p.cell("m", n);
        p.fb.br_if(c, then, &[], after, &[]).unwrap();
        for block in [then, unreachable] {
            p.fb.switch_to_block(block);
            let v = p.load(cell);
            let v = p.add(v, n);
            p.fb.store(cell, v);
            p.fb.br(after, &[]).unwrap();
        }
        p.fb.switch_to_block(after);
        let v = p.load(cell);
        p.ret(v);
    });
}

/// One branch leads to a block twice, and a promoted local is live in it.
#[test]
fn a_switch_leads_to_a_block_twice() {
    check_paths(|p, n, _| {
        let [one, after] = blocks(p);
        let cell = p.cell("m", n);
        let nine = p.set(9.0);
        p.fb.store(cell, nine);
        let cases = vec![
            (Constant::Float(1.0), one, vec![]),
            (Constant::Float(2.0), after, vec![]),
        ];
        p.fb.switch(n, cases, (after, vec![])).unwrap();
        p.fb.switch_to_block(one);
        p.fb.store(cell, n);
        p.fb.br(after, &[]).unwrap();
        p.fb.switch_to_block(after);
        let v = p.load(cell);
        p.ret(v);
    });
}

/// The second value passed to the entry block reads the first one.
#[test]
fn a_loop_through_the_entry_block_assigns_the_parameters() {
    let mut programs = Programs::new();
    programs.add(|p| {
        let [again, done] = blocks(p);
        let one = p.num(1.0);
        let times = p.call("bump", &[one]);
        let three = p.num(3.0);
        let cell = p.cell("m", p.n);
        p.call("say", &[p.n, times]);
        let more = p.fb.cmp(CmpKind::Lt, times, three);
        p.fb.br_if(more, again, &[], done, &[]).unwrap();
        p.fb.switch_to_block(again);
        let greater = p.fb.cmp(CmpKind::Gt, times, p.n);
        let zero = p.set(0.0);
        p.fb.store(cell, zero);
        let entry = p.fb.entry_block();
        p.fb.br(entry, &[p.o, p.list, zero, greater]).unwrap();
        p.fb.switch_to_block(done);
        let [then, otherwise] = blocks(p);
        p.fb.br_if(p.c, then, &[], otherwise, &[]).unwrap();
        p.fb.switch_to_block(then);
        p.ret(times);
        p.fb.switch_to_block(otherwise);
        let v = p.load(cell);
        p.ret(v);
    });
    let functions = programs.functions.clone();
    programs.check();
    let mut programs = Programs::new();
    programs.functions = functions;
    programs.check_with(&LoweringConfig::default(), true);
}

/// A loop follows another one, and assigns its own parameter in each round.
#[test]
fn a_loop_after_a_loop_assigns_its_parameter() {
    check_paths(|p, n, _| {
        let [first] = blocks(p);
        let (second, v) = p.fb.create_block_with_params(&[NUM]);
        let done = p.fb.create_block();
        let one = p.num(1.0);
        p.fb.br(first, &[]).unwrap();
        p.fb.switch_to_block(first);
        let times = p.call("bump", &[one]);
        let four = p.num(4.0);
        let more = p.fb.cmp(CmpKind::Lt, times, four);
        p.fb.br_if(more, first, &[], second, &[n]).unwrap();
        p.fb.switch_to_block(second);
        let times = p.call("bump", &[one]);
        let eight = p.num(8.0);
        let more = p.fb.cmp(CmpKind::Lt, times, eight);
        let next = p.add(v[0], one);
        p.fb.br_if(more, second, &[next], done, &[]).unwrap();
        p.fb.switch_to_block(done);
        p.ret(v[0]);
    });
}

/// Two values of one variable. The branch needs only the second one, and what
/// is computed from the first is needed after it.
#[test]
fn a_value_moved_into_a_branch_keeps_the_old_one_of_the_same_name() {
    check_paths(|p, n, c| {
        let [then, after] = blocks(p);
        let old = p.call("get", &[]);
        let difference = p.sub(n, old);
        p.call("say", &[old, old]);
        let new = p.element(2);
        p.fb.name_value(old, "y".into());
        p.fb.name_value(new, "y".into());
        p.fb.br_if(c, then, &[], after, &[]).unwrap();
        p.fb.switch_to_block(then);
        p.call("get", &[]);
        p.call("set", &[new]);
        p.fb.br(after, &[]).unwrap();
        p.fb.switch_to_block(after);
        p.ret(difference);
    });
}

/// Two loops that enter each other in the middle.
#[test]
fn an_irreducible_graph_is_refused() {
    let mut programs = Programs::new();
    programs.add(|p| {
        let [a, b, done] = blocks(p);
        p.fb.br_if(p.c, a, &[], b, &[]).unwrap();
        p.fb.switch_to_block(a);
        let v = p.call("flag", &[p.n]);
        p.fb.br_if(v, b, &[], done, &[]).unwrap();
        p.fb.switch_to_block(b);
        p.fb.br(a, &[]).unwrap();
        p.fb.switch_to_block(done);
        p.ret(p.n);
    });
    assert!(!is_reducible(&programs.functions[0]));
    let refusal = structurize(&programs.functions[0]).unwrap_err().to_string();
    assert!(refusal.contains("irreducible"), "{refusal}");
}

// ---------------------------------------------------------------------------
// Random programs
// ---------------------------------------------------------------------------

struct Random(u64);

impl Random {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        ((self.0 >> 20) % n as u64) as usize
    }

    fn one_in(&mut self, n: usize) -> bool {
        self.below(n) == 0
    }
}

struct Generator<'p, 'a> {
    p: &'p mut Program<'a>,
    random: Random,
    nums: Vec<ValueId>,
    bools: Vec<ValueId>,
    /// Cells that are allocated where the code being generated runs.
    cells: Vec<ValueId>,
    /// Statements left to generate.
    budget: usize,
    /// The depth of the outermost statements.
    depth: usize,
    /// The blocks around the code being generated that it may go to: what
    /// follows a branch, `switch` or loop, and the next iteration of a loop.
    targets: Vec<Target>,
}

#[derive(Clone, Copy)]
enum Target {
    /// A block that takes a number of any values.
    Join(BlockId, usize),
    /// The header of a counted loop, with the counter.
    Header(BlockId, ValueId),
}

/// What is in scope, to go back to at the end of a branch.
struct Mark(usize, usize, usize);

impl Generator<'_, '_> {
    fn mark(&self) -> Mark {
        Mark(self.nums.len(), self.bools.len(), self.cells.len())
    }

    fn reset(&mut self, mark: &Mark) {
        self.nums.truncate(mark.0);
        self.bools.truncate(mark.1);
        self.cells.truncate(mark.2);
    }

    /// Any value in scope, more likely a recent one.
    fn pick(random: &mut Random, from: &[ValueId]) -> ValueId {
        let recent = from.len().min(4);
        if random.one_in(4) {
            from[random.below(from.len())]
        } else {
            from[from.len() - 1 - random.below(recent)]
        }
    }

    fn num(&mut self) -> ValueId {
        if self.random.one_in(8) {
            let n = self.random.below(5);
            return self.p.num(n as f64);
        }
        Self::pick(&mut self.random, &self.nums)
    }

    fn truth(&mut self) -> ValueId {
        Self::pick(&mut self.random, &self.bools)
    }

    fn new_num(&mut self, v: ValueId) {
        if self.random.one_in(4) {
            let name = ["x", "y"][self.random.below(2)];
            self.p.fb.name_value(v, name.into());
        }
        self.nums.push(v);
    }

    fn new_truth(&mut self, v: ValueId) {
        if self.random.one_in(5) {
            self.p.fb.name_value(v, "t".into());
        }
        self.bools.push(v);
    }

    fn value(&mut self) {
        match self.random.below(18) {
            0 | 1 => {
                let v = self.p.call("get", &[]);
                self.new_num(v);
            }
            2 | 3 => {
                let a = self.num();
                let v = self.p.call("set", &[a]);
                self.new_num(v);
            }
            4 => {
                let a = self.num();
                let v = self.p.call("bump", &[a]);
                self.new_num(v);
            }
            5 | 6 => {
                let v = self.p.field(["a", "b"][self.random.below(2)]);
                self.new_num(v);
            }
            7 => {
                let v = self.p.element(self.random.below(3) as i32);
                self.new_num(v);
            }
            8 | 9 => {
                let (a, b) = (self.num(), self.num());
                let v = if self.random.one_in(2) {
                    self.p.add(a, b)
                } else {
                    self.p.sub(a, b)
                };
                self.new_num(v);
            }
            10 => {
                let (c, a, b) = (self.truth(), self.num(), self.num());
                let v = self.p.fb.select(c, a, b, NUM);
                self.new_num(v);
            }
            11 => {
                let list = if self.random.one_in(2) {
                    self.p.list
                } else {
                    let (a, b) = (self.num(), self.num());
                    self.p.fb.array_init(&[a, b], NUM)
                };
                let all = self.p.fb.spread(list);
                if self.random.one_in(2) {
                    self.value();
                }
                let (a, b) = (self.num(), self.num());
                let args = [[a, all, b], [all, a, b], [a, b, all]][self.random.below(3)];
                let v = self.p.call("sum", &args);
                self.new_num(v);
            }
            12 => {
                if let Some(&cell) = self.cells.last() {
                    let v = self.p.load(cell);
                    self.new_num(v);
                }
            }
            13 => {
                let a = self.num();
                let v = self.p.call("flag", &[a]);
                self.new_truth(v);
            }
            14 => {
                let (a, b) = (self.num(), self.num());
                let kind = [CmpKind::Lt, CmpKind::Ge, CmpKind::Eq, CmpKind::Gt];
                let v = self.p.fb.cmp(kind[self.random.below(4)], a, b);
                self.new_truth(v);
            }
            15 => {
                let (a, b) = (self.truth(), self.truth());
                let v = if self.random.one_in(2) {
                    self.p.fb.bool_and(a, b)
                } else {
                    self.p.fb.bool_or(a, b)
                };
                self.new_truth(v);
            }
            16 => {
                let a = self.num();
                let v = self.p.call("push", &[self.p.list, a]);
                self.new_num(v);
            }
            _ => {
                let a = self.truth();
                let v = self.p.fb.not(a);
                self.new_truth(v);
            }
        }
    }

    /// Go to one of the targets around, or return.
    fn leave(&mut self) {
        if self.targets.is_empty() || self.random.one_in(3) {
            let v = self.num();
            self.p.ret(v);
            return;
        }
        let target = self.targets[self.random.below(self.targets.len())];
        self.go_to(target);
    }

    fn go_to(&mut self, target: Target) {
        let (block, args) = match target {
            Target::Join(block, passed) => (block, (0..passed).map(|_| self.num()).collect()),
            Target::Header(block, counter) => {
                let one = self.p.num(1.0);
                let next = self.p.add(counter, one);
                (block, vec![next, self.num()])
            }
        };
        self.p.fb.br(block, &args).unwrap();
    }

    /// Generate statements. Returns whether more can come after them.
    fn statements(&mut self, depth: usize) -> bool {
        for _ in 0..1 + self.random.below(5) {
            if self.budget == 0 {
                break;
            }
            self.budget -= 1;
            for _ in 0..self.random.below(4) {
                self.value();
            }
            match self.random.below(14) {
                0 | 1 => {
                    let (a, b) = (self.num(), self.num());
                    self.p.call("say", &[a, b]);
                }
                2 => {
                    let v = self.num();
                    let field = ["a", "b"][self.random.below(2)];
                    self.p.fb.set_field(self.p.o, field, v);
                }
                3 => {
                    let v = self.num();
                    let index = self.p.fb.const_int(self.random.below(3) as i32);
                    self.p.fb.set_index(self.p.list, index, v);
                }
                4 => {
                    let v = self.num();
                    let cell = self.p.cell("m", v);
                    self.cells.push(cell);
                }
                5 | 6 => {
                    if !self.cells.is_empty() {
                        let cell = self.cells[self.random.below(self.cells.len())];
                        let v = self.num();
                        self.p.fb.store(cell, v);
                    }
                }
                7 | 8 if depth > 0 => {
                    if !self.branch(depth - 1) {
                        return false;
                    }
                }
                9 if depth > 0 => self.logical(depth - 1),
                10 if depth > 0 => self.counted_loop(depth - 1),
                11 if depth > 0 => {
                    if self.random.one_in(2) {
                        self.do_while(depth - 1);
                    } else {
                        self.switch(depth - 1);
                    }
                }
                12 if depth < self.depth && self.random.one_in(2) => {
                    self.leave();
                    if !self.random.one_in(4) {
                        return false;
                    }
                    // What follows is not reached, but may lead back to what is.
                    let unreachable = self.p.fb.create_block();
                    self.p.fb.switch_to_block(unreachable);
                }
                _ => {}
            }
        }
        true
    }

    /// `if`, with up to two values passed to what follows. Returns whether more
    /// can come after it.
    fn branch(&mut self, depth: usize) -> bool {
        let c = self.truth();
        let (then, otherwise) = (self.p.fb.create_block(), self.p.fb.create_block());
        let passed = self.random.below(3);
        let types = vec![NUM; passed];
        let (done, params) = self.p.fb.create_block_with_params(&types);
        let direct = passed == 0 && self.random.one_in(2);
        let target = if direct { done } else { otherwise };
        self.p.fb.br_if(c, then, &[], target, &[]).unwrap();
        let mut reached = direct;
        let leavable = !self.random.one_in(3);
        if leavable {
            self.targets.push(Target::Join(done, passed));
            // A branch may go there from the inside.
            reached = true;
        }
        for block in [then, otherwise] {
            self.p.fb.switch_to_block(block);
            if direct && block == otherwise {
                // Not reached.
                let zero = self.p.num(0.0);
                self.p.ret(zero);
                continue;
            }
            let mark = self.mark();
            if self.statements(depth) {
                let args: Vec<ValueId> = (0..passed).map(|_| self.num()).collect();
                self.p.fb.br(done, &args).unwrap();
                reached = true;
            }
            self.reset(&mark);
        }
        if leavable {
            self.targets.pop();
        }
        self.p.fb.switch_to_block(done);
        for v in params {
            self.new_num(v);
        }
        if !reached {
            let zero = self.p.num(0.0);
            self.p.ret(zero);
        }
        reached
    }

    /// `a && b` or `a || b` as branches.
    fn logical(&mut self, depth: usize) {
        let c = self.truth();
        let rhs = self.p.fb.create_block();
        let (done, params) = self.p.fb.create_block_with_params(&[Type::Bool]);
        if self.random.one_in(2) {
            self.p.fb.br_if(c, done, &[c], rhs, &[]).unwrap();
        } else {
            self.p.fb.br_if(c, rhs, &[], done, &[c]).unwrap();
        }
        self.p.fb.switch_to_block(rhs);
        let mark = self.mark();
        if self.random.one_in(3) {
            self.logical(depth.saturating_sub(1));
        } else {
            for _ in 0..self.random.below(4) {
                self.value();
            }
        }
        let v = self.truth();
        self.p.fb.br(done, &[v]).unwrap();
        self.reset(&mark);
        self.p.fb.switch_to_block(done);
        self.new_truth(params[0]);
    }

    /// `for (i = 0, x = ..; i < 3; i = i + 1, x = ..)`, which `break` may leave.
    fn counted_loop(&mut self, depth: usize) {
        let (zero, one, limit) = (self.p.num(0.0), self.p.num(1.0), self.p.num(3.0));
        let start = self.num();
        let (header, params) = self.p.fb.create_block_with_params(&[NUM, NUM]);
        let (body, done) = (self.p.fb.create_block(), self.p.fb.create_block());
        self.p.fb.br(header, &[zero, start]).unwrap();
        self.p.fb.switch_to_block(header);
        self.nums.push(params[0]);
        self.new_num(params[1]);
        for _ in 0..self.random.below(3) {
            self.value();
        }
        let more = self.p.fb.cmp(CmpKind::Lt, params[0], limit);
        if self.random.one_in(4) {
            let over = self.p.fb.not(more);
            self.p.fb.br_if(over, done, &[], body, &[]).unwrap();
        } else {
            self.p.fb.br_if(more, body, &[], done, &[]).unwrap();
        }
        // The header runs before what follows the loop.
        let mark = self.mark();
        self.p.fb.switch_to_block(body);
        if self.random.one_in(3) {
            let c = self.truth();
            let rest = self.p.fb.create_block();
            self.p.fb.br_if(c, done, &[], rest, &[]).unwrap();
            self.p.fb.switch_to_block(rest);
        }
        if self.random.one_in(4) {
            let c = self.truth();
            let (skip, rest) = (self.p.fb.create_block(), self.p.fb.create_block());
            self.p.fb.br_if(c, skip, &[], rest, &[]).unwrap();
            self.p.fb.switch_to_block(skip);
            let (next, x) = (self.p.add(params[0], one), self.num());
            self.p.fb.br(header, &[next, x]).unwrap();
            self.p.fb.switch_to_block(rest);
        }
        self.targets.push(Target::Join(done, 0));
        self.targets.push(Target::Header(header, params[0]));
        if self.statements(depth) {
            let next = self.p.add(params[0], one);
            if self.random.one_in(3) {
                self.value();
            }
            let x = self.num();
            self.p.fb.br(header, &[next, x]).unwrap();
        }
        self.targets.truncate(self.targets.len() - 2);
        self.reset(&mark);
        self.p.fb.switch_to_block(done);
    }

    /// A loop that tests at its end. If it is one block, its values are used
    /// after it.
    fn do_while(&mut self, depth: usize) {
        let (zero, one, limit) = (self.p.num(0.0), self.p.num(1.0), self.p.num(3.0));
        let start = self.num();
        let (body, params) = self.p.fb.create_block_with_params(&[NUM, NUM]);
        let done = self.p.fb.create_block();
        self.p.fb.br(body, &[zero, start]).unwrap();
        self.p.fb.switch_to_block(body);
        self.nums.push(params[0]);
        self.new_num(params[1]);
        for _ in 0..1 + self.random.below(4) {
            self.value();
        }
        let mark = self.mark();
        let one_block = self.random.one_in(2);
        let mut to_end = true;
        if !one_block {
            self.targets.push(Target::Join(done, 0));
            to_end = self.statements(depth);
            self.targets.pop();
        }
        if to_end {
            let next = self.p.add(params[0], one);
            let more = self.p.fb.cmp(CmpKind::Lt, next, limit);
            let x = self.num();
            self.p.fb.br_if(more, body, &[next, x], done, &[]).unwrap();
        }
        if !one_block {
            self.reset(&mark);
        }
        self.p.fb.switch_to_block(done);
    }

    /// `switch`, where several values may lead to one case, a case may be empty
    /// or run into the next one, and a value may lead past all of them.
    fn switch(&mut self, depth: usize) {
        let on = self.num();
        let blocks: Vec<BlockId> = (0..1 + self.random.below(4))
            .map(|_| self.p.fb.create_block())
            .collect();
        let (done, params) = self.p.fb.create_block_with_params(&[NUM]);
        let target = |generator: &mut Self| {
            if generator.random.one_in(5) {
                (done, vec![generator.num()])
            } else {
                (blocks[generator.random.below(blocks.len())], vec![])
            }
        };
        let cases = (0..self.random.below(6))
            .map(|_| {
                let value = Constant::Float(self.random.below(5) as f64);
                let (block, args) = target(self);
                (value, block, args)
            })
            .collect();
        let default = target(self);
        self.p.fb.switch(on, cases, default).unwrap();
        self.targets.push(Target::Join(done, 1));
        for (i, &block) in blocks.iter().enumerate() {
            self.p.fb.switch_to_block(block);
            let mark = self.mark();
            if self.random.one_in(4) || self.statements(depth) {
                match blocks.get(i + 1) {
                    Some(&following) if self.random.one_in(3) => {
                        self.p.fb.br(following, &[]).unwrap();
                    }
                    _ => {
                        let v = self.num();
                        self.p.fb.br(done, &[v]).unwrap();
                    }
                }
            }
            self.reset(&mark);
        }
        self.targets.pop();
        self.p.fb.switch_to_block(done);
        self.new_num(params[0]);
    }
}

impl<'p, 'a> Generator<'p, 'a> {
    fn new(p: &'p mut Program<'a>, seed: u64, depth: usize) -> Self {
        Generator {
            random: Random(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1),
            nums: vec![p.n],
            bools: vec![p.c],
            cells: Vec::new(),
            budget: 14,
            depth,
            targets: Vec::new(),
            p,
        }
    }

    /// Generate blocks with edges between any two of them. The graph may be
    /// irreducible, and the program need not end.
    fn graph(&mut self) {
        let entry = self.p.fb.entry_block();
        for name in ["m", "k"] {
            let n = self.p.n;
            let cell = self.p.cell(name, n);
            self.cells.push(cell);
        }
        let count = 2 + self.random.below(10);
        let mut blocks = vec![(entry, Vec::new())];
        for _ in 0..count {
            let params = self.random.below(3).saturating_sub(1) + self.random.below(2);
            blocks.push(self.p.fb.create_block_with_params(&vec![NUM; params]));
        }
        // The edges first: they say which values each block can use.
        let targets: Vec<Vec<usize>> = (0..=count)
            .map(|from| {
                let edges = match self.random.below(8) {
                    _ if from == count => 0,
                    0 if from > 0 => 0,
                    1 | 2 => 1,
                    3 => 2 + self.random.below(4),
                    _ => 2,
                };
                (0..edges)
                    .map(|_| match self.random.below(24) {
                        0 => 0,
                        1..=5 if edges > 1 => 1 + self.random.below(count),
                        // Close ones, so that paths meet again.
                        _ => (from + 1 + self.random.below(3)).min(count),
                    })
                    .collect()
            })
            .collect();
        let mut succs = HashMap::new();
        let mut preds: HashMap<BlockId, Vec<BlockId>> = HashMap::new();
        for (from, targets) in targets.iter().enumerate() {
            let from = blocks[from].0;
            let targets: Vec<BlockId> = targets.iter().map(|&to| blocks[to].0).collect();
            for &to in &targets {
                preds.entry(to).or_default().push(from);
            }
            succs.insert(from, targets);
        }
        let idom = compute_dominators_lt(entry, &preds, &succs);
        let mut order = dom_tree_preorder(entry, &idom);
        let unreachable = blocks.iter().map(|b| b.0).filter(|b| !idom.contains_key(b));
        order.extend(unreachable);

        let mut in_scope: HashMap<BlockId, (Vec<ValueId>, Vec<ValueId>)> = HashMap::new();
        for block in order {
            let i = blocks.iter().position(|b| b.0 == block).unwrap();
            let dominator = idom.get(&block).unwrap_or(&entry);
            if block != entry {
                (self.nums, self.bools) = in_scope[dominator].clone();
            }
            self.p.fb.switch_to_block(block);
            for &param in &blocks[i].1 {
                self.new_num(param);
            }
            if !self.random.one_in(4) {
                for _ in 0..self.random.below(4) {
                    self.value();
                }
                match self.random.below(4) {
                    0 | 1 => {
                        let (a, b) = (self.p.num(i as f64), self.num());
                        self.p.call("say", &[a, b]);
                    }
                    2 => {
                        let cell = self.cells[self.random.below(2)];
                        let v = self.num();
                        self.p.fb.store(cell, v);
                    }
                    _ => {}
                }
            }
            self.graph_terminator(&blocks, &targets[i], i);
            in_scope.insert(block, (self.nums.clone(), self.bools.clone()));
        }
    }

    fn graph_terminator(
        &mut self,
        blocks: &[(BlockId, Vec<ValueId>)],
        targets: &[usize],
        from: usize,
    ) {
        let mut edges: Vec<(BlockId, Vec<ValueId>)> = targets
            .iter()
            .map(|&to| {
                let args = if to == 0 {
                    vec![self.p.o, self.p.list, self.num(), self.truth()]
                } else {
                    blocks[to].1.iter().map(|_| self.num()).collect()
                };
                (blocks[to].0, args)
            })
            .collect();
        match edges.len() {
            0 => {
                let v = self.num();
                self.p.ret(v);
            }
            1 => self.p.fb.br(edges[0].0, &edges[0].1).unwrap(),
            2 => {
                let c = if targets[0] <= from || self.random.one_in(3) {
                    // Holds a number of times, then no more.
                    let one = self.p.num(1.0);
                    let times = self.p.call("bump", &[one]);
                    let limit = self.random.below(12);
                    let limit = self.p.num(limit as f64);
                    self.p.fb.cmp(CmpKind::Lt, times, limit)
                } else {
                    self.truth()
                };
                let (then, otherwise) = (&edges[0], &edges[1]);
                self.p
                    .fb
                    .br_if(c, then.0, &then.1, otherwise.0, &otherwise.1)
                    .unwrap();
            }
            _ => {
                let on = self.num();
                let default = edges.remove(0);
                let cases = edges
                    .into_iter()
                    .map(|(block, args)| {
                        let value = Constant::Float(self.random.below(4) as f64);
                        (value, block, args)
                    })
                    .collect();
                self.p.fb.switch(on, cases, default).unwrap();
            }
        }
    }
}

fn random_program(p: &mut Program, seed: u64, depth: usize) {
    let mut generator = Generator::new(p, seed, depth);
    if generator.statements(depth) {
        let (a, b) = (generator.num(), generator.num());
        let r = generator.p.call("sum", &[a, b]);
        generator.p.ret(r);
    }
}

/// Whether the graph of `func` comes down to one block by taking each block
/// with one predecessor into that, and removing edges from a block to itself.
fn is_reducible(func: &Function) -> bool {
    let mut succs: BTreeMap<BlockId, BTreeSet<BlockId>> = BTreeMap::new();
    let mut reached = vec![func.entry];
    while let Some(block) = reached.pop() {
        if succs.contains_key(&block) {
            continue;
        }
        let targets: BTreeSet<BlockId> = match &func.blocks[block].terminator {
            // Only the first case for a value can be taken.
            Terminator::Switch { cases, default, .. } => (0..cases.len())
                .filter(|&i| cases[..i].iter().all(|earlier| earlier.0 != cases[i].0))
                .map(|i| cases[i].1)
                .chain([default.0])
                .collect(),
            other => branch_targets(other).into_iter().collect(),
        };
        reached.extend(&targets);
        succs.insert(block, targets);
    }
    loop {
        for (block, succs) in &mut succs {
            succs.remove(block);
        }
        let single = succs.keys().copied().find_map(|block| {
            let mut preds = succs.iter().filter(|(_, s)| s.contains(&block));
            let (&pred, _) = preds.next()?;
            (block != func.entry && preds.next().is_none()).then_some((block, pred))
        });
        let Some((block, pred)) = single else {
            return succs.len() == 1;
        };
        let targets = succs.remove(&block).unwrap();
        let into = succs.get_mut(&pred).unwrap();
        into.remove(&block);
        into.extend(targets);
    }
}

/// How many programs a test runs with each setting: `normally`, or what
/// `REINCARNATE_RANDOM_PROGRAMS` says.
fn count(normally: u64) -> u64 {
    match std::env::var("REINCARNATE_RANDOM_PROGRAMS") {
        Ok(n) => n.parse().unwrap(),
        Err(_) => normally,
    }
}

#[track_caller]
fn check_random(
    programs: u64,
    config: &LoweringConfig,
    promote: bool,
    build: impl Fn(&mut Program, u64),
) {
    // Other programs than without `promote`.
    let first = if promote { 1 << 40 } else { 0 };
    let seeds: Vec<u64> = (first..first + programs).collect();
    for seeds in seeds.chunks(1000) {
        let mut programs = Programs::new();
        for &seed in seeds {
            programs.add(|p| build(p, seed));
            let function = programs.functions.last().unwrap();
            if !is_reducible(function) {
                let refusal = structurize(function).unwrap_err().to_string();
                assert!(refusal.contains("irreducible"), "{refusal}");
                programs.functions.pop();
            }
        }
        assert!(programs.functions.len() * 2 >= seeds.len());
        programs.check_with(config, promote);
    }
}

fn without_optional_rewrites() -> LoweringConfig {
    LoweringConfig {
        ternary: false,
        minmax: false,
        logical_operators: false,
        while_condition_hoisting: false,
        ..LoweringConfig::default()
    }
}

#[test]
fn random_expressions() {
    for promote in [false, true] {
        let config = LoweringConfig::default();
        check_random(count(1500), &config, promote, |p, seed| {
            random_program(p, seed, 0)
        });
    }
}

#[test]
fn random_control_flow() {
    for promote in [false, true] {
        let config = LoweringConfig::default();
        check_random(count(3000), &config, promote, |p, seed| {
            random_program(p, seed, 3)
        });
    }
}

#[test]
fn random_control_flow_without_optional_rewrites() {
    for promote in [false, true] {
        let config = without_optional_rewrites();
        check_random(count(1000), &config, promote, |p, seed| {
            random_program(p, seed, 3)
        });
    }
}

#[test]
fn random_graphs() {
    for promote in [false, true] {
        let config = LoweringConfig::default();
        check_random(count(3000), &config, promote, |p, seed| {
            Generator::new(p, seed, 0).graph()
        });
    }
}

#[test]
fn random_graphs_without_optional_rewrites() {
    for promote in [false, true] {
        let config = without_optional_rewrites();
        check_random(count(1000), &config, promote, |p, seed| {
            Generator::new(p, seed, 0).graph()
        });
    }
}
