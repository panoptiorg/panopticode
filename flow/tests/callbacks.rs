//! The call of a function value that the caller gives or that a closure
//! holds: where the result goes, what a write through a captured variable or
//! a shared object reaches, and which guesses stay on the finding. Each
//! program has a flow that happens (into `t.Do`) and, where the shape has
//! one, a flow that cannot happen (into `f.Do`).

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "t.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "f.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;

fn solve(p: &Program, on: bool) -> Vec<Finding> {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = on;
    s.limits.object_writes = on;
    s.limits.typed_paths = on;
    s.solve_all();
    s.findings()
}

/// The tiers of the findings at the sink of the flow that happens.
fn real(fs: &[Finding]) -> Vec<u8> {
    fs.iter()
        .filter(|f| f.sink_class == "sql")
        .map(|f| f.tier)
        .collect()
}

/// The tiers of the findings at the sink of the flow that cannot happen.
fn unreal(fs: &[Finding]) -> Vec<u8> {
    fs.iter()
        .filter(|f| f.sink_class == "log")
        .map(|f| f.tier)
        .collect()
}

fn source(p: &mut Program, b: &mut FuncBuilder) -> NodeId {
    let c = p.extern_callee("src.Get");
    b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0]
}

fn sink(p: &mut Program, b: &mut FuncBuilder, name: &str, v: NodeId) {
    let c = p.extern_callee(name);
    b.call(Disp::Static, static_call(c), false, &[v], &[]);
}

fn call(b: &mut FuncBuilder, f: u32, args: &[NodeId], results: &[Class]) -> Vec<NodeId> {
    b.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        args,
        results,
    )
    .1
}

/// `func() string { return x }` with `x` captured.
fn getter(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let x = b.capture_param(0, 0, S);
    let r = b.ret(0, S);
    b.copy(x, r);
    b.finish(p);
    id
}

/// `func run(f func()) { f() }`
fn runner(p: &mut Program) -> u32 {
    let id = p.declare("run");
    let mut b = FuncBuilder::new(id, "run");
    let f = b.param(0, F);
    b.call_value(f, &[], &[]);
    b.finish(p);
    id
}

/// A function calls its parameter. The result goes where the body of the
/// function puts it, not to the result of the function.
#[test]
fn the_result_of_a_parameter_call_goes_to_the_place_of_the_call() {
    let mut p = Program::new();
    let get = getter(&mut p, "get");

    // func logs(f) { t.Do(f()) }
    let logs = p.declare("logs");
    let mut b = FuncBuilder::new(logs, "logs");
    let f = b.param(0, F);
    let r = b.call_value(f, &[], &[S]).1[0];
    sink(&mut p, &mut b, "t.Do", r);
    b.finish(&mut p);

    // func drops(f) string { _ = f(); return "c" }
    let drops = p.declare("drops");
    let mut b = FuncBuilder::new(drops, "drops");
    let f = b.param(0, F);
    b.call_value(f, &[], &[S]);
    let c = b.constant(&mut p, "c", S);
    let ret = b.ret(0, S);
    b.copy(c, ret);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let x = source(&mut p, &mut b);
    let fv = b.func_ref(get);
    b.store(x, Content::capture(0), fv);
    call(&mut b, logs, &[fv], &[]);
    let s = call(&mut b, drops, &[fv], &[S])[0];
    sink(&mut p, &mut b, "f.Do", s);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(unreal(&on).is_empty(), "{on:#?}");
}

/// A closure that a helper runs writes into the list of a captured
/// variable: the closure holds the variable, so the function that made the
/// closure reads the write. The other list stays clean.
#[test]
fn a_write_through_a_captured_variable_comes_back() {
    let mut p = Program::new();
    let run = runner(&mut p);

    // func() { list[i] = src.Get() } with the variable `list` captured
    let fill = p.declare("fill");
    let mut b = FuncBuilder::new(fill, "fill");
    let var = b.capture_param(0, 0, P);
    let list = b.local(P);
    b.load(var, Content::deref(), list);
    let v = source(&mut p, &mut b);
    b.store(v, Content::element(), list);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let list = b.local(P);
    let var = b.local(P);
    b.store(list, Content::deref(), var);
    let other = b.local(P);
    let fv = b.func_ref(fill);
    b.store(var, Content::capture(0), fv);
    call(&mut b, run, &[fv], &[]);
    let after = b.local(P);
    b.load(var, Content::deref(), after);
    let x = b.local(S);
    b.load(after, Content::element(), x);
    sink(&mut p, &mut b, "t.Do", x);
    let y = b.local(S);
    b.load(other, Content::element(), y);
    sink(&mut p, &mut b, "f.Do", y);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(unreal(&on).is_empty(), "{on:#?}");
}

/// `b := &box{}; h := &P{b}; h.b.s = src.Get()` writes `b.s`. The box of
/// another holder stays clean.
#[test]
fn a_write_into_a_held_object_reaches_the_object() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let held = p.field("b");
    let s = p.field("s");
    let a = b.local(P);
    let c = b.local(P);
    let h = b.local(P);
    let k = b.local(P);
    b.store(a, held, h);
    b.store(c, held, k);
    let t = b.local(P);
    b.load(h, held, t);
    let v = source(&mut p, &mut b);
    b.store(v, s, t);
    let x = b.local(S);
    b.load(a, s, x);
    sink(&mut p, &mut b, "t.Do", x);
    let y = b.local(S);
    b.load(c, s, y);
    sink(&mut p, &mut b, "f.Do", y);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(unreal(&on).is_empty(), "{on:#?}");
}

/// `f := func() string { return x }; g := func() { t.Do(f()) };
/// h := func() { g() }; h()`: the sink uses the result of a captured
/// function, two closures deep.
#[test]
fn a_sink_two_closures_deep_sees_the_result_of_a_captured_function() {
    let mut p = Program::new();
    let get = getter(&mut p, "get");
    let clean = p.declare("clean");
    let mut b = FuncBuilder::new(clean, "clean");
    let c = b.constant(&mut p, "c", S);
    let r = b.ret(0, S);
    b.copy(c, r);
    b.finish(&mut p);

    // func() { <sink>(f()) } with f captured
    let user = |p: &mut Program, name: &str, to: &str| {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        let f = b.capture_param(0, 0, F);
        let r = b.call_value(f, &[], &[S]).1[0];
        sink(p, &mut b, to, r);
        b.finish(p);
        id
    };
    let good = user(&mut p, "good", "t.Do");
    let bad = user(&mut p, "bad", "f.Do");

    // func() { g() } with g captured
    let outer = p.declare("outer");
    let mut b = FuncBuilder::new(outer, "outer");
    let g = b.capture_param(0, 0, F);
    b.call_value(g, &[], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let x = source(&mut p, &mut b);
    let f = b.func_ref(get);
    b.store(x, Content::capture(0), f);
    let c = b.func_ref(clean);
    for (inner, value) in [(good, f), (bad, c)] {
        let g = b.func_ref(inner);
        b.store(value, Content::capture(0), g);
        let h = b.func_ref(outer);
        b.store(g, Content::capture(0), h);
        b.call_value(h, &[], &[]);
    }
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(unreal(&on).is_empty(), "{on:#?}");
}

/// The function value comes from an interface call with two targets, so
/// which function it is is a guess. The guess stays on the finding of its
/// call.
#[test]
fn a_guess_on_the_way_of_a_function_value_stays_on_the_finding() {
    let mut p = Program::new();
    // func(s) { <sink>(s) }
    let shows = |p: &mut Program, name: &str, to: &str| {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        let s = b.param(0, S);
        sink(p, &mut b, to, s);
        b.finish(p);
        id
    };
    let first = shows(&mut p, "first", "t.Do");
    let second = shows(&mut p, "second", "t.Do");
    let picks: Vec<Candidate> = [("A.Pick", first), ("B.Pick", second)]
        .into_iter()
        .map(|(name, f)| {
            let id = p.declare(name);
            let mut b = FuncBuilder::new(id, name);
            let _recv = b.receiver(P);
            let v = b.func_ref(f);
            let r = b.ret(0, F);
            b.copy(v, r);
            b.finish(&mut p);
            Candidate {
                callee: Callee::Func(id),
                recv_type: 0,
            }
        })
        .collect();

    // func apply(f, s) { f(s) }
    let apply = p.declare("apply");
    let mut b = FuncBuilder::new(apply, "apply");
    let f = b.param(0, F);
    let s = b.param(1, S);
    b.call_value(f, &[s], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let picker = b.local(P);
    let w = b.call(Disp::Interface, picks, true, &[picker], &[F]).1[0];
    let x = source(&mut p, &mut b);
    call(&mut b, apply, &[w, x], &[]);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert!(!on.is_empty(), "{on:#?}");
    assert!(on.iter().all(|f| f.tier == 2), "{on:#?}");
}

/// A wrapper in a wrapper: the same closure body is opened twice under one
/// call, `run(wrap(wrap(show)))`. The second opening reaches the sink.
#[test]
fn the_second_opening_of_one_function_is_not_lost() {
    let mut p = Program::new();
    let run = runner(&mut p);
    let shows = |p: &mut Program, name: &str, to: &str| {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        let x = b.capture_param(0, 0, S);
        sink(p, &mut b, to, x);
        b.finish(p);
        id
    };
    let show = shows(&mut p, "show", "t.Do");
    let other = shows(&mut p, "other", "f.Do");
    // func() { next() } with next captured
    let wrap = p.declare("wrap");
    let mut b = FuncBuilder::new(wrap, "wrap");
    let next = b.capture_param(0, 0, F);
    b.call_value(next, &[], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let x = source(&mut p, &mut b);
    let c = b.constant(&mut p, "c", S);
    for (body, value) in [(show, x), (other, c)] {
        let f = b.func_ref(body);
        b.store(value, Content::capture(0), f);
        let w1 = b.func_ref(wrap);
        b.store(f, Content::capture(0), w1);
        let w2 = b.func_ref(wrap);
        b.store(w1, Content::capture(0), w2);
        call(&mut b, run, &[w2], &[]);
    }
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(!unreal(&on).contains(&1), "{on:#?}");
}

/// `inner` calls the functions in two fields of its parameter, and `outer`
/// only hands the parameter on. The data of the call of `t.b` reaches the
/// function in `t.b`, not the one in `t.a`.
#[test]
fn an_open_call_below_a_parameter_keeps_its_place_in_the_next_caller() {
    let mut p = Program::new();
    let shows = |p: &mut Program, name: &str, to: &str| {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        let x = b.param(0, S);
        sink(p, &mut b, to, x);
        b.finish(p);
        id
    };
    let in_a = shows(&mut p, "in_a", "f.Do");
    let in_b = shows(&mut p, "in_b", "t.Do");
    let fa = p.field("a");
    let fb = p.field("b");

    // func inner(t, x) { t.a("c"); t.b(x) }
    let inner = p.declare("inner");
    let mut b = FuncBuilder::new(inner, "inner");
    let t = b.param(0, P);
    let x = b.param(1, S);
    let a = b.local(F);
    b.load(t, fa, a);
    let c = b.constant(&mut p, "c", S);
    b.call_value(a, &[c], &[]);
    let g = b.local(F);
    b.load(t, fb, g);
    b.call_value(g, &[x], &[]);
    b.finish(&mut p);

    let outer = p.declare("outer");
    let mut b = FuncBuilder::new(outer, "outer");
    let t = b.param(0, P);
    let x = b.param(1, S);
    call(&mut b, inner, &[t, x], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let t = b.local(P);
    let va = b.func_ref(in_a);
    b.store(va, fa, t);
    let vb = b.func_ref(in_b);
    b.store(vb, fb, t);
    let x = source(&mut p, &mut b);
    call(&mut b, outer, &[t, x], &[]);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(unreal(&on).is_empty(), "{on:#?}");
}

/// A text has no fields. A path below a value of a text type is the other
/// branch of a type test and does not flow.
#[test]
fn a_field_below_a_text_does_not_flow() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let s = p.field("s");
    let obj = b.local(P);
    let v = source(&mut p, &mut b);
    b.store(v, s, obj);
    let x = b.local(S);
    b.load(obj, s, x);
    sink(&mut p, &mut b, "t.Do", x);
    let text = b.local(S);
    b.copy(obj, text);
    let y = b.local(S);
    b.load(text, s, y);
    sink(&mut p, &mut b, "f.Do", y);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(unreal(&on).is_empty(), "{on:#?}");
}

/// `var p, q *T; if c { p = &T{A: x} }; if d { q = &T{} }`. The frontend has
/// one node for every nil of a type, and it says "one object" for each copy.
/// Two variables that can be nil are not one object because of it.
#[test]
fn a_nil_does_not_join_two_variables() {
    let mut p = Program::new();
    let a = p.field("T.A");
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let nil = b.constant(&mut p, "nil", P);
    let x = source(&mut p, &mut b);
    let mut vars = Vec::new();
    for _ in 0..2 {
        let (object, var) = (b.local(P), b.local(P));
        for from in [nil, object] {
            b.copy(from, var);
            b.same(from, var);
        }
        vars.push((object, var));
    }
    b.store(x, a, vars[0].0);
    for (name, (_, var)) in ["t.Do", "f.Do"].into_iter().zip(&vars) {
        let v = b.local(S);
        b.load(*var, a, v);
        sink(&mut p, &mut b, name, v);
    }
    b.finish(&mut p);
    assert_eq!(
        (real(&solve(&p, true)), unreal(&solve(&p, true))),
        (vec![1], vec![])
    );
    assert_eq!(unreal(&solve(&p, false)), vec![1], "without the option");
}

/// `v := one; if c { v = two }`: a read of `v` sees both objects, and a write
/// through `v` reaches both. A write into `one` does not reach `two`.
#[test]
fn two_objects_that_meet_in_a_variable_stay_two() {
    let program = |write_through: bool, read_variable: bool| {
        let mut p = Program::new();
        let a = p.field("T.A");
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let (one, two, var) = (b.local(P), b.local(P), b.local(P));
        for from in [one, two] {
            b.copy(from, var);
            b.same(from, var);
        }
        let x = source(&mut p, &mut b);
        b.store(x, a, if write_through { var } else { one });
        let v = b.local(S);
        b.load(if read_variable { var } else { two }, a, v);
        sink(&mut p, &mut b, "t.Do", v);
        b.finish(&mut p);
        solve(&p, true).len()
    };
    assert_eq!(
        program(false, true),
        1,
        "a write into an object, a read of the variable"
    );
    assert_eq!(
        program(true, false),
        1,
        "a write through the variable, a read of an object"
    );
    assert_eq!(
        program(false, false),
        0,
        "a write into one object, a read of the other"
    );
}

/// `for v := first; v != nil; v = v.Next { v.A = x }`: the variable of the
/// loop stays one object with the next element, so the write is found at every
/// depth and without a guess.
#[test]
fn a_write_in_a_walk_along_a_chain_is_sure() {
    let mut p = Program::new();
    let (a, next) = (p.field("T.A"), p.field("T.Next"));
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let (first, last, var, step) = (b.local(P), b.local(P), b.local(P), b.local(P));
    b.store(last, next, first);
    for from in [first, step] {
        b.copy(from, var);
        b.same(from, var);
    }
    b.load(var, next, step);
    let x = source(&mut p, &mut b);
    b.store(x, a, var);
    let v = b.local(S);
    b.load(last, a, v);
    sink(&mut p, &mut b, "t.Do", v);
    b.finish(&mut p);
    assert_eq!(real(&solve(&p, true)), vec![1]);
}

/// `v.(string)` on a value that the callee gives whole: only the value itself
/// can be the text, not a part of an object that the value refers to.
#[test]
fn a_part_of_an_object_does_not_pass_a_check_for_a_text() {
    let x = Row::<MinSets>::new(
        Port::Param(0),
        Path::EMPTY,
        Port::Node(1),
        Path::of(&[Content::field(1)]),
        true,
        vec![Group::new(1, MinSets::one())],
    );
    let mut text = Row::<MinSets>::new(
        Port::Node(1),
        Path::EMPTY,
        Port::Return(0),
        Path::EMPTY,
        false,
        vec![Group::new(1, MinSets::one())],
    );
    assert!(compose(&x, &text).is_some());
    text.labels.no_parts = true;
    assert!(compose(&x, &text).is_none());
}

/// `func add(o *T, v string) { o.s += v }`, and six calls with one object: a
/// fact has more writes than it can know the moments of. The solve ends, and
/// what the object holds reaches the sink.
#[test]
fn more_writes_than_a_fact_knows_come_to_an_end() {
    let mut p = Program::new();
    let s = p.field("s");
    let add = p.declare("add");
    let mut b = FuncBuilder::new(add, "add");
    let o = b.param(0, P);
    let v = b.param(1, S);
    let old = b.local(S);
    b.load(o, s, old);
    let new = b.local(S);
    b.copy(old, new);
    b.copy(v, new);
    b.store(new, s, o);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(P);
    let v = source(&mut p, &mut b);
    for _ in 0..6 {
        call(&mut b, add, &[o, v], &[]);
    }
    let x = b.local(S);
    b.load(o, s, x);
    sink(&mut p, &mut b, "t.Do", x);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
}

/// `func(yield) { yield(x) }` with `x` captured: a sequence of one value.
fn sequence(p: &mut Program) -> u32 {
    let id = p.declare("sequence");
    let mut b = FuncBuilder::new(id, "sequence");
    let yields = b.param(0, F);
    let x = b.capture_param(1, 0, S);
    b.call_value(yields, &[x], &[]);
    b.finish(p);
    id
}

/// `func(yield) { in(yield) }` with `in` captured.
fn passes_on(p: &mut Program) -> u32 {
    let id = p.declare("passes_on");
    let mut b = FuncBuilder::new(id, "passes_on");
    let yields = b.param(0, F);
    let inner = b.capture_param(1, 0, F);
    b.call_value(inner, &[yields], &[]);
    b.finish(p);
    id
}

/// `func(yield) { in(func(v) { yield(v) }) }` with `in` captured.
fn wraps(p: &mut Program) -> u32 {
    let each = p.declare("each");
    let mut b = FuncBuilder::new(each, "each");
    let v = b.param(0, S);
    let yields = b.capture_param(1, 0, F);
    b.call_value(yields, &[v], &[]);
    b.finish(p);

    let id = p.declare("wraps");
    let mut b = FuncBuilder::new(id, "wraps");
    let yields = b.param(0, F);
    let inner = b.capture_param(1, 0, F);
    let fv = b.func_ref(each);
    b.store(yields, Content::capture(0), fv);
    b.call_value(inner, &[fv], &[]);
    b.finish(p);
    id
}

/// A callback goes through a wrapper into another callback, as in a chain of
/// iterators: `for v := range Map(Of(x), f) { list = append(list, v) }`. What
/// it writes is in the variable that it captured. The list that no callback
/// has stays clean.
#[test]
fn a_callback_that_goes_on_into_another_callback_writes_back() {
    for (name, wrapper) in [
        ("passes on", passes_on as fn(&mut Program) -> u32),
        ("wraps", wraps),
    ] {
        for levels in 1..=3 {
            let mut p = Program::new();
            let seq = sequence(&mut p);
            let wrap = wrapper(&mut p);

            // func(v) { list[i] = v } with the variable `list` captured
            let add = p.declare("add");
            let mut b = FuncBuilder::new(add, "add");
            let v = b.param(0, S);
            let var = b.capture_param(1, 0, P);
            let list = b.local(P);
            b.load(var, Content::deref(), list);
            b.store(v, Content::element(), list);
            b.finish(&mut p);

            let main = p.declare("main");
            let mut b = FuncBuilder::new(main, "main");
            let x = source(&mut p, &mut b);
            let mut h = b.func_ref(seq);
            b.store(x, Content::capture(0), h);
            for _ in 0..levels {
                let w = b.func_ref(wrap);
                b.store(h, Content::capture(0), w);
                h = w;
            }
            let list = b.local(P);
            let var = b.local(P);
            b.store(list, Content::deref(), var);
            let other = b.local(P);
            let fv = b.func_ref(add);
            b.store(var, Content::capture(0), fv);
            b.call_value(h, &[fv], &[]);
            let after = b.local(P);
            b.load(var, Content::deref(), after);
            let y = b.local(S);
            b.load(after, Content::element(), y);
            sink(&mut p, &mut b, "t.Do", y);
            let z = b.local(S);
            b.load(other, Content::element(), z);
            sink(&mut p, &mut b, "f.Do", z);
            b.finish(&mut p);

            let on = solve(&p, true);
            // one body that is open two times inside itself: the paths of both
            // meet, and the route is found with a guess
            let twice = name == "wraps" && levels > 1;
            assert!(
                !real(&on).is_empty() && (twice || real(&on) == [1]),
                "{name}, {levels} levels: {on:#?}"
            );
            assert!(unreal(&on).is_empty(), "{name}, {levels} levels: {on:#?}");
        }
    }
}

/// The function gives a struct value to a callback. The callback writes into
/// its copy, and into the object behind a pointer of it. The caller sees the
/// second write only.
#[test]
fn a_callback_that_gets_a_struct_value_writes_behind_its_pointers() {
    let mut p = Program::new();
    let (text, held) = (p.field("text"), p.field("held"));

    // func apply(c C, f func(C)) { f(c) }
    let apply = p.declare("apply");
    let mut b = FuncBuilder::new(apply, "apply");
    let c = b.param(0, Class::TypeStruct);
    let f = b.param(1, F);
    b.call_value(f, &[c], &[]);
    b.finish(&mut p);

    // func(c C) { c.text = src.Get(); c.held.text = src.Get() }
    let writes = p.declare("writes");
    let mut b = FuncBuilder::new(writes, "writes");
    let c = b.param(0, Class::TypeStruct);
    let own = source(&mut p, &mut b);
    b.store(own, text, c);
    let behind = b.local(P);
    b.load(c, held, behind);
    let v = source(&mut p, &mut b);
    b.store(v, text, behind);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let object = b.local(P);
    let c = b.local(Class::TypeStruct);
    b.store(object, held, c);
    let fv = b.func_ref(writes);
    call(&mut b, apply, &[c, fv], &[]);
    let x = b.local(S);
    b.load(object, text, x);
    sink(&mut p, &mut b, "t.Do", x);
    let y = b.local(S);
    b.load(c, text, y);
    sink(&mut p, &mut b, "f.Do", y);
    b.finish(&mut p);

    let on = solve(&p, true);
    assert_eq!(real(&on), vec![1], "{on:#?}");
    assert!(unreal(&on).is_empty(), "{on:#?}");
}
