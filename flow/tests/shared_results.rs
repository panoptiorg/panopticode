//! `Limits::shared_results`: `service, store := newService()`. Both results
//! lead to one object, so a write through one of them is there for the other.
//!
//! And an object that a function gives to a function value, or gets from it.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;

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

/// `o.<field> = src.Get()`
fn fill(p: &mut Program, b: &mut FuncBuilder, o: NodeId, field: Content) {
    let c = p.extern_callee("src.Get");
    let s = b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0];
    b.store(s, field, o);
}

/// `log.Do(o.<field>)`
fn show(p: &mut Program, b: &mut FuncBuilder, o: NodeId, field: Content) {
    let x = b.local(S);
    b.load(o, field, x);
    let c = p.extern_callee("log.Do");
    b.call(Disp::Static, static_call(c), false, &[x], &[]);
}

/// The number of findings without the option and with it. The checker follows
/// each route.
fn findings(p: &Program) -> (usize, usize) {
    let count = |on: bool| {
        let mut p = p.clone();
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.limits.exact_callbacks = true;
        s.limits.object_writes = true;
        s.limits.typed_paths = true;
        s.limits.shared_results = on;
        s.solve_all();
        let found = s.findings();
        let checked =
            flow::check::check_routes(&p, &cat, &flow::cli::findings_json(&p, &cat, &found));
        assert!(checked.failures.is_empty(), "{:?}", checked.failures);
        found.len()
    };
    (count(false), count(true))
}

/// What `main` does with the two results of a function.
enum Use {
    /// `store.name = secret; log(service.in.name)`
    WriteSecond,
    /// `service.in.name = secret; log(store.name)`
    WriteFirst,
}

/// `func new() (*service, *store) { …; return service, store }`; `one`: the
/// service holds the store that the function returns.
fn two_results(one: bool, how: Use) -> Program {
    let mut p = Program::new();
    let (name, inner) = (p.field("name"), p.field("in"));
    let new = p.declare("new");
    let mut b = FuncBuilder::new(new, "new");
    let (service, store, other) = (b.local(P), b.local(P), b.local(P));
    b.store(if one { store } else { other }, inner, service);
    let (r0, r1) = (b.ret(0, P), b.ret(1, P));
    b.copy(service, r0);
    b.copy(store, r1);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let r = call(&mut b, new, &[], &[P, P]);
    let held = b.local(P);
    b.load(r[0], inner, held);
    let (from, to) = match how {
        Use::WriteSecond => (r[1], held),
        Use::WriteFirst => (held, r[1]),
    };
    fill(&mut p, &mut b, from, name);
    show(&mut p, &mut b, to, name);
    b.finish(&mut p);
    p
}

#[test]
fn a_write_through_one_result_is_there_for_the_other() {
    assert_eq!(findings(&two_results(true, Use::WriteSecond)), (0, 1));
    assert_eq!(findings(&two_results(true, Use::WriteFirst)), (0, 1));
}

#[test]
fn two_results_that_share_nothing() {
    assert_eq!(findings(&two_results(false, Use::WriteSecond)), (0, 0));
    assert_eq!(findings(&two_results(false, Use::WriteFirst)), (0, 0));
}

/// ```go
/// func build(option func(*client)) *client { c := &client{}; option(c); return c }
///
/// var kept client
/// c := build(func(x *client) { kept.in = x })
/// c.name = src.Get()
/// log.Do(kept.in.name)
/// ```
#[test]
fn an_object_that_an_option_keeps() {
    let mut p = Program::new();
    let (name, inner) = (p.field("name"), p.field("in"));
    let lit = p.declare("main$1");
    let mut b = FuncBuilder::new(lit, "main$1");
    let (x, kept) = (b.param(0, P), b.capture_param(1, 0, P));
    b.store(x, inner, kept);
    b.finish(&mut p);

    let build = p.declare("build");
    let mut b = FuncBuilder::new(build, "build");
    let (option, c, r) = (b.param(0, F), b.local(P), b.ret(0, P));
    b.call_value(option, &[c], &[]);
    b.copy(c, r);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let (kept, f) = (b.local(P), b.func_ref(lit));
    b.store(kept, Content::capture(0), f);
    let c = call(&mut b, build, &[f], &[P])[0];
    fill(&mut p, &mut b, c, name);
    let x = b.local(P);
    b.load(kept, inner, x);
    show(&mut p, &mut b, x, name);
    b.finish(&mut p);
    assert_eq!(findings(&p).0, 1);
}

/// `h := hold(func() *client { return mine }); h.in.name = src.Get(); log.Do(mine.name)`
#[test]
fn an_object_that_a_function_value_gives() {
    let mut p = Program::new();
    let (name, inner) = (p.field("name"), p.field("in"));
    let lit = p.declare("main$1");
    let mut b = FuncBuilder::new(lit, "main$1");
    let (mine, r) = (b.capture_param(0, 0, P), b.ret(0, P));
    b.copy(mine, r);
    b.finish(&mut p);

    let hold = p.declare("hold");
    let mut b = FuncBuilder::new(hold, "hold");
    let (make, h, r) = (b.param(0, F), b.local(P), b.ret(0, P));
    let o = b.call_value(make, &[], &[P]).1[0];
    b.store(o, inner, h);
    b.copy(h, r);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let (mine, f) = (b.local(P), b.func_ref(lit));
    b.store(mine, Content::capture(0), f);
    let h = call(&mut b, hold, &[f], &[P])[0];
    let o = b.local(P);
    b.load(h, inner, o);
    fill(&mut p, &mut b, o, name);
    show(&mut p, &mut b, mine, name);
    b.finish(&mut p);
    assert_eq!(findings(&p).0, 1);
}
