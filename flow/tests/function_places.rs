//! Function values in places that several functions share: a package
//! variable, or a field of an object that only the outside gives. No call
//! chain leads from the store of the value to its call.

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
callee = "one.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "two.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;

struct Out {
    findings: Vec<Finding>,
    passes: u64,
    cuts: u64,
}

fn solve(p: &Program, on: bool) -> Out {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.function_places = on;
    // the guess of a place stays on the call only in the exact model of a
    // call of a function value
    s.limits.exact_callbacks = true;
    s.solve_all();
    let findings = s.findings();
    Out {
        findings,
        passes: s.stats.place_passes,
        cuts: s.stats.place_answers.get("too_many").copied().unwrap_or(0),
    }
}

/// The sink classes and tiers of the findings, sorted.
fn hits(o: &Out) -> Vec<(&str, u8)> {
    let mut v: Vec<(&str, u8)> = o
        .findings
        .iter()
        .map(|f| (f.sink_class.as_str(), f.tier))
        .collect();
    v.sort();
    v
}

/// `func(s) { <sink>(s) }`
fn shows(p: &mut Program, name: &str, to: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let s = b.param(0, S);
    let c = p.extern_callee(to);
    b.call(Disp::Static, static_call(c), false, &[s], &[]);
    b.finish(p);
    id
}

/// Calls the value `f` with the data of the source.
fn feed(p: &mut Program, b: &mut FuncBuilder, f: NodeId) {
    let c = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0];
    b.call_value(f, &[v], &[]);
}

/// `func init() { var = f }`
fn set_var(p: &mut Program, var: &str, f: u32) {
    let name = format!("pkg.init {var}");
    let id = p.declare(&name);
    let mut b = FuncBuilder::new(id, &name);
    let v = b.func_ref(f);
    let g = b.global(p, var, P);
    b.store(v, Content::deref(), g);
    b.finish(p);
}

/// The value of the variable `var`.
fn read_var(p: &mut Program, b: &mut FuncBuilder, var: &str) -> NodeId {
    let g = b.global(p, var, P);
    let x = b.local(F);
    b.load(g, Content::deref(), x);
    x
}

/// `func Use() { var(src.Get()) }`
fn use_var(p: &mut Program, var: &str) {
    let id = p.declare("pkg.use");
    let mut b = FuncBuilder::new(id, "pkg.use");
    let f = read_var(p, &mut b, var);
    feed(p, &mut b, f);
    b.finish(p);
}

/// A constructor that puts each function into the field of a new object.
fn construct(p: &mut Program, field: Content, funcs: &[u32]) {
    let id = p.declare("pkg.new");
    let mut b = FuncBuilder::new(id, "pkg.new");
    let o = b.local(P);
    for &f in funcs {
        let v = b.func_ref(f);
        b.store(v, field, o);
    }
    let r = b.ret(0, P);
    b.copy(o, r);
    b.finish(p);
}

/// `func (s *svc) Handle() { s.field(src.Get()) }`, a method that nothing
/// in the program calls.
fn handler(p: &mut Program, field: Content) {
    let id = p.declare("pkg.handle");
    let mut b = FuncBuilder::new(id, "pkg.handle");
    let recv = b.receiver(P);
    let f = b.local(F);
    b.load(recv, field, f);
    feed(p, &mut b, f);
    b.finish(p);
}

#[test]
fn a_function_in_a_package_variable_is_called() {
    let mut p = Program::new();
    let show = shows(&mut p, "show", "one.Do");
    set_var(&mut p, "pkg.hook", show);
    use_var(&mut p, "pkg.hook");
    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("sql", 1)], "{:#?}", o.findings);
}

#[test]
fn a_function_in_a_field_of_a_receiver_that_nobody_gives_is_called() {
    let mut p = Program::new();
    let show = shows(&mut p, "show", "one.Do");
    let f = p.field("check");
    construct(&mut p, f, &[show]);
    handler(&mut p, f);
    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("sql", 1)], "{:#?}", o.findings);
}

/// The field holds one of the two functions at a time: each is a guess.
#[test]
fn two_functions_in_one_field_are_each_a_guess() {
    let mut p = Program::new();
    let one = shows(&mut p, "one", "one.Do");
    let two = shows(&mut p, "two", "two.Do");
    let f = p.field("check");
    construct(&mut p, f, &[one, two]);
    handler(&mut p, f);
    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("log", 2), ("sql", 2)], "{:#?}", o.findings);
}

/// A list holds all its functions: a loop over it calls each of them.
#[test]
fn each_function_of_a_list_is_sure() {
    let mut p = Program::new();
    let one = shows(&mut p, "one", "one.Do");
    let two = shows(&mut p, "two", "two.Do");

    let id = p.declare("pkg.init list");
    let mut b = FuncBuilder::new(id, "pkg.init list");
    let list = b.local(P);
    for f in [one, two] {
        let v = b.func_ref(f);
        b.store(v, Content::element(), list);
    }
    let g = b.global(&mut p, "pkg.list", P);
    b.store(list, Content::deref(), g);
    b.finish(&mut p);

    let id = p.declare("pkg.use");
    let mut b = FuncBuilder::new(id, "pkg.use");
    let g = b.global(&mut p, "pkg.list", P);
    let l = b.local(P);
    b.load(g, Content::deref(), l);
    let f = b.local(F);
    b.load(l, Content::element(), f);
    feed(&mut p, &mut b, f);
    b.finish(&mut p);

    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("log", 1), ("sql", 1)], "{:#?}", o.findings);
}

/// The field holds a function that calls the variable, and the variable
/// holds a function that calls another field of an object in a variable.
#[test]
fn a_chain_of_a_field_a_variable_and_a_field_is_followed() {
    let mut p = Program::new();
    let last = shows(&mut p, "last", "one.Do");
    let first_field = p.field("g");
    let next_field = p.field("h");

    // var obj = &T{h: last}
    let id = p.declare("pkg.init obj");
    let mut b = FuncBuilder::new(id, "pkg.init obj");
    let o = b.local(P);
    let v = b.func_ref(last);
    b.store(v, next_field, o);
    let g = b.global(&mut p, "pkg.obj", P);
    b.store(o, Content::deref(), g);
    b.finish(&mut p);

    // step = func(x) { obj.h(x) }
    let step = p.declare("pkg.step");
    let mut b = FuncBuilder::new(step, "pkg.step");
    let x = b.param(0, S);
    let g = b.global(&mut p, "pkg.obj", P);
    let o = b.local(P);
    b.load(g, Content::deref(), o);
    let f = b.local(F);
    b.load(o, next_field, f);
    b.call_value(f, &[x], &[]);
    b.finish(&mut p);
    set_var(&mut p, "pkg.step", step);

    // &S{g: func(x) { step(x) }}
    let entry = p.declare("pkg.entry");
    let mut b = FuncBuilder::new(entry, "pkg.entry");
    let x = b.param(0, S);
    let f = read_var(&mut p, &mut b, "pkg.step");
    b.call_value(f, &[x], &[]);
    b.finish(&mut p);
    construct(&mut p, first_field, &[entry]);
    handler(&mut p, first_field);

    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("sql", 1)], "{:#?}", o.findings);
}

/// The second function of the field comes out of a variable. The first
/// function is then not the only one.
#[test]
fn a_function_with_a_neighbour_from_another_place_is_not_sure() {
    let mut p = Program::new();
    let one = shows(&mut p, "one", "one.Do");
    let two = shows(&mut p, "two", "two.Do");
    let field = p.field("f");
    set_var(&mut p, "pkg.other", two);

    // func replace(s) { s.f = other }
    let replace = p.declare("pkg.replace");
    let mut b = FuncBuilder::new(replace, "pkg.replace");
    let s = b.param(0, P);
    let v = read_var(&mut p, &mut b, "pkg.other");
    b.store(v, field, s);
    b.finish(&mut p);

    let id = p.declare("pkg.new");
    let mut b = FuncBuilder::new(id, "pkg.new");
    let o = b.local(P);
    let v = b.func_ref(one);
    b.store(v, field, o);
    b.call(
        Disp::Static,
        static_call(Callee::Func(replace)),
        false,
        &[o],
        &[],
    );
    b.finish(&mut p);
    handler(&mut p, field);

    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("log", 2), ("sql", 2)], "{:#?}", o.findings);
}

/// A field with more functions than the limit says nothing about one of
/// them: none is taken, and the cut is counted. At the limit all are.
#[test]
fn a_field_with_too_many_functions_gives_none_and_counts_the_cut() {
    let build = |n: usize| {
        let mut p = Program::new();
        let funcs: Vec<u32> = (0..n)
            .map(|i| shows(&mut p, &format!("show{i}"), "one.Do"))
            .collect();
        let f = p.field("check");
        construct(&mut p, f, &funcs);
        handler(&mut p, f);
        p
    };
    let at = solve(&build(16), true);
    assert!(!at.findings.is_empty(), "16 functions are within the limit");
    assert_eq!(at.cuts, 0);
    let over = solve(&build(17), true);
    assert!(over.findings.is_empty(), "{:#?}", over.findings);
    assert!(over.cuts > 0);
}

#[test]
fn without_the_option_a_place_gives_no_call() {
    let mut p = Program::new();
    let show = shows(&mut p, "show", "one.Do");
    let f = p.field("check");
    construct(&mut p, f, &[show]);
    handler(&mut p, f);
    set_var(&mut p, "pkg.hook", show);
    use_var(&mut p, "pkg.hook");
    let o = solve(&p, false);
    assert!(o.findings.is_empty(), "{:#?}", o.findings);
    assert_eq!(o.passes, 0);
}

/// The request handler does not call the field itself: it gives its receiver
/// down through two functions. The function is found where it is called, and
/// the summary of the handler has no open call of the field.
#[test]
fn a_field_is_looked_up_where_the_function_is_called() {
    let mut p = Program::new();
    let show = shows(&mut p, "show", "one.Do");
    let f = p.field("check");
    construct(&mut p, f, &[show]);
    let id = p.declare("pkg.inner");
    let mut b = FuncBuilder::new(id, "pkg.inner");
    let recv = b.receiver(P);
    let v = b.local(F);
    b.load(recv, f, v);
    feed(&mut p, &mut b, v);
    b.finish(&mut p);
    let mut below = id;
    for name in ["pkg.middle", "pkg.outer", "pkg.handle"] {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        let recv = b.receiver(P);
        b.call(
            Disp::Static,
            static_call(Callee::Func(below)),
            true,
            &[recv],
            &[],
        );
        b.finish(&mut p);
        below = id;
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.function_places = true;
    s.limits.exact_callbacks = true;
    s.solve_all();
    let found: Vec<(String, u8)> = s
        .findings()
        .iter()
        .map(|f| (f.sink_class.clone(), f.tier))
        .collect();
    assert_eq!(found, vec![("sql".to_string(), 1)]);
    let rows = &s.summaries[below as usize]
        .as_ref()
        .expect("a summary")
        .rows;
    assert!(
        !rows
            .iter()
            .any(|r| matches!(r.in_port, Port::Fn(..)) || matches!(r.out_port, Port::Fn(..))),
        "{rows:#?}"
    );
}

/// `type cache struct { load func(string) }`, `func newCache(load) *cache`,
/// `func (c *cache) get(v) { c.load(v) }` and a service with two caches. The
/// field `load` holds two functions, so the callers of `get` tell which one:
/// each cache of the service is its own field.
fn two_caches(p: &mut Program) {
    let load = p.field("load");
    let (left, right) = (p.field("left"), p.field("right"));
    let make = p.declare("pkg.newCache");
    let mut b = FuncBuilder::new(make, "pkg.newCache");
    let f = b.param(0, F);
    let c = b.local(P);
    b.store(f, load, c);
    let r = b.ret(0, P);
    b.copy(c, r);
    b.finish(p);

    let get = p.declare("pkg.get");
    let mut b = FuncBuilder::new(get, "pkg.get");
    let c = b.receiver(P);
    let v = b.param(0, S);
    let f = b.local(F);
    b.load(c, load, f);
    b.call_value(f, &[v], &[]);
    b.finish(p);

    let one = shows(p, "one", "one.Do");
    let two = shows(p, "two", "two.Do");
    let new = p.declare("pkg.newService");
    let mut b = FuncBuilder::new(new, "pkg.newService");
    let s = b.local(P);
    for (g, at) in [(one, left), (two, right)] {
        let v = b.func_ref(g);
        let c = b
            .call(
                Disp::Static,
                static_call(Callee::Func(make)),
                false,
                &[v],
                &[P],
            )
            .1[0];
        b.store(c, at, s);
    }
    let r = b.ret(0, P);
    b.copy(s, r);
    b.finish(p);

    // func (s *service) Handle() { s.left.get(src.Get()) }
    let id = p.declare("pkg.handle");
    let mut b = FuncBuilder::new(id, "pkg.handle");
    let s = b.receiver(P);
    let c = b.local(P);
    b.load(s, left, c);
    let source = p.extern_callee("src.Get");
    let v = b
        .call(Disp::Static, static_call(source), false, &[], &[S])
        .1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(get)),
        true,
        &[c, v],
        &[],
    );
    b.finish(p);
}

#[test]
fn the_callers_tell_a_function_that_the_field_does_not_tell() {
    let mut p = Program::new();
    two_caches(&mut p);
    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("sql", 1)], "{:#?}", o.findings);
}

/// `func get[T any](c *cache[T], v string) { c.load(v) }` with a copy for each
/// of `n` types, and a service with a cache for each type. Only the first
/// cache shows its value in `one.Do`, and the handler asks this cache.
fn caches_of_types(n: usize, one_function: bool) -> Out {
    let mut p = Program::new();
    let load = p.field("load");
    let (one, two) = (
        shows(&mut p, "one", "one.Do"),
        shows(&mut p, "two", "two.Do"),
    );
    let fields: Vec<Content> = (0..n).map(|i| p.field(&format!("cache{i}"))).collect();
    let mut gets = Vec::new();
    for i in 0..n {
        let name = format!("pkg.get[T{i}]");
        let get = p.declare(&name);
        let mut b = FuncBuilder::new(get, &name);
        let c = b.param(0, P);
        let v = b.param(1, S);
        let f = b.local(F);
        b.load(c, load, f);
        b.call_value(f, &[v], &[]);
        b.finish(&mut p);
        p.funcs[get as usize].file = "get.go".to_string();
        p.funcs[get as usize].line = if one_function { 7 } else { 7 + i as u32 };
        gets.push(get);
    }
    let new = p.declare("pkg.newService");
    let mut b = FuncBuilder::new(new, "pkg.newService");
    let s = b.local(P);
    for (i, at) in fields.iter().enumerate() {
        let c = b.local(P);
        let f = b.func_ref(if i == 0 { one } else { two });
        b.store(f, load, c);
        b.store(c, *at, s);
    }
    let r = b.ret(0, P);
    b.copy(s, r);
    b.finish(&mut p);
    let id = p.declare("pkg.handle");
    let mut b = FuncBuilder::new(id, "pkg.handle");
    let s = b.receiver(P);
    let c = b.local(P);
    b.load(s, fields[0], c);
    let source = p.extern_callee("src.Get");
    let v = b
        .call(Disp::Static, static_call(source), false, &[], &[S])
        .1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(gets[0])),
        false,
        &[c, v],
        &[],
    );
    b.finish(&mut p);
    solve(&p, true)
}

/// Many copies of one function are one function: its callers tell which
/// value runs. When many functions call the place, each call gets all values.
#[test]
fn the_copies_of_a_function_for_each_type_count_as_one() {
    let o = caches_of_types(100, true);
    assert_eq!(hits(&o), vec![("sql", 1)], "{:#?}", o.findings);
    let o = caches_of_types(100, false);
    assert_eq!(hits(&o), vec![("log", 2), ("sql", 2)], "{:#?}", o.findings);
}

/// `func with(hook) { h := &helper{}; h.hook = hook; h.run() }`: the object
/// stays in the function, so no table knows what its field holds.
#[test]
fn a_parameter_in_a_field_of_an_own_object_is_called() {
    let mut p = Program::new();
    let hook = p.field("hook");
    let run = p.declare("pkg.run");
    let mut b = FuncBuilder::new(run, "pkg.run");
    let h = b.receiver(P);
    let v = b.param(0, S);
    let f = b.local(F);
    b.load(h, hook, f);
    b.call_value(f, &[v], &[]);
    b.finish(&mut p);
    let with = p.declare("pkg.with");
    let mut b = FuncBuilder::new(with, "pkg.with");
    let f = b.param(0, F);
    let v = b.param(1, S);
    let h = b.local(P);
    b.store(f, hook, h);
    b.call(
        Disp::Static,
        static_call(Callee::Func(run)),
        true,
        &[h, v],
        &[],
    );
    b.finish(&mut p);
    let (one, two) = (
        shows(&mut p, "one", "one.Do"),
        shows(&mut p, "two", "two.Do"),
    );
    let main = p.declare("pkg.main");
    let mut b = FuncBuilder::new(main, "pkg.main");
    let source = p.extern_callee("src.Get");
    let secret = b
        .call(Disp::Static, static_call(source), false, &[], &[S])
        .1[0];
    let clean = b.local(S);
    for (g, v) in [(one, secret), (two, clean)] {
        let f = b.func_ref(g);
        b.call(
            Disp::Static,
            static_call(Callee::Func(with)),
            false,
            &[f, v],
            &[],
        );
    }
    b.finish(&mut p);
    let o = solve(&p, true);
    assert_eq!(hits(&o), vec![("sql", 1)], "{:#?}", o.findings);
}

/// `func copy(p *in) *out` copies `n` fields, and `func wrap(p *in) *out`
/// returns `copy(p)`. The small function has as many facts as the large one
/// has rows: this does not cross its limit.
#[test]
fn a_small_function_has_room_for_the_rows_of_a_large_callee() {
    let n = 1500;
    let mut p = Program::new();
    let fields: Vec<(Content, Content)> = (0..n)
        .map(|i| (p.field(&format!("in{i}")), p.field(&format!("out{i}"))))
        .collect();
    let copy = p.declare("pkg.copy");
    let mut b = FuncBuilder::new(copy, "pkg.copy");
    let from = b.param(0, P);
    let to = b.local(P);
    for (x, y) in &fields {
        let v = b.local(S);
        b.load(from, *x, v);
        b.store(v, *y, to);
    }
    let r = b.ret(0, P);
    b.copy(to, r);
    b.finish(&mut p);
    let wrap = p.declare("pkg.wrap");
    let mut b = FuncBuilder::new(wrap, "pkg.wrap");
    let from = b.param(0, P);
    let to = b
        .call(
            Disp::Static,
            static_call(Callee::Func(copy)),
            false,
            &[from],
            &[P],
        )
        .1[0];
    let r = b.ret(0, P);
    b.copy(to, r);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    for on in [false, true] {
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.limits.function_places = on;
        s.limits.exact_callbacks = true;
        s.limits.paths_per_node = 9 * n;
        s.limits.paths_per_pair = 9 * n as u32;
        s.limits.rows_per_function = 9 * n;
        s.solve_all();
        let rows = &s.summaries[wrap as usize].as_ref().expect("a summary").rows;
        let exact = rows
            .iter()
            .filter(|r| {
                r.in_port == Port::Param(0) && r.in_path.len() == 1 && r.out_path.len() == 1
            })
            .count();
        assert_eq!(exact, if on { n } else { 0 }, "{on}");
    }
}
