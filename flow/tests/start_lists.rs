//! A start holds a function: a captured variable of a closure, or the receiver
//! of a function type. The outside calls the start, so each function that the
//! program gives to such a start can run.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::settings::Settings;

const RULES: &str = r#"
[[class]]
name = "sql"

[[source]]
endpoint = "http"

[[sink]]
callee = "db.Query"
arg = 0
class = "sql"
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const I: Class = Class::TypeInterface;

/// The functions that a finding of the program ends in, with the tier, sorted.
fn found(mut p: Program) -> Vec<(String, u8)> {
    p.seal();
    let mut cat = Catalog::parse(RULES, &mut p).expect("rules");
    let solved = flow::engine::solve(&mut p, &mut cat, &Settings::product(), |_, _| Ok(()))
        .expect("a result");
    let solver = solved.solver;
    let findings = solver.findings();
    let report = flow::cli::findings_json(solver.prog, solver.cat, &findings);
    let checked = flow::check::check_routes(solver.prog, solver.cat, &report);
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    let mut out: Vec<(String, u8)> = findings
        .iter()
        .map(|f| {
            let at = solver.prog.site_of_gid(f.sink_site).0;
            (solver.prog.funcs[at as usize].name.clone(), f.tier)
        })
        .collect();
    out.sort();
    out
}

fn sure(names: &[&str]) -> Vec<(String, u8)> {
    names.iter().map(|n| (n.to_string(), 1)).collect()
}

/// `func(s string) { db.Query(s) }`
fn query(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let s = b.param(0, S);
    let c = p.extern_callee("db.Query");
    b.call(Disp::Static, static_call(c), false, &[s], &[]);
    b.finish(p);
    id
}

/// `func(s string) { f(s) }`, a start that captures `f`.
fn start(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    b.endpoint("http", &[0]);
    let s = b.param(0, S);
    let f = b.capture_param(1, 0, F);
    b.call_value(f, &[s], &[]);
    b.finish(p);
    id
}

/// `func handle(f func(string)) func(string)`: it makes the start. With
/// `register` it gives the start to a library and returns nothing.
fn factory(p: &mut Program, start: u32, register: bool) -> u32 {
    let name = "app.handle";
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let f = b.param(0, F);
    let closure = b.func_ref(start);
    b.store(f, Content::capture(0), closure);
    if register {
        let c = p.extern_callee("http.HandleFunc");
        b.call(Disp::Static, static_call(c), false, &[closure], &[]);
    } else {
        let r = b.ret(0, F);
        b.copy(closure, r);
    }
    b.finish(p);
    id
}

/// `func main() { handle(f); handle(g) }`
fn main(p: &mut Program, handle: u32, functions: &[u32]) {
    let id = p.declare("app.main");
    let mut b = FuncBuilder::new(id, "app.main");
    for f in functions {
        let f = b.func_ref(*f);
        b.call(
            Disp::Static,
            static_call(Callee::Func(handle)),
            false,
            &[f],
            &[F],
        );
    }
    b.finish(p);
}

#[test]
fn each_function_that_a_start_captures_runs() {
    for register in [false, true] {
        for names in [&["app.save"][..], &["app.drop", "app.save"]] {
            let mut p = Program::new();
            let functions: Vec<u32> = names.iter().map(|n| query(&mut p, n)).collect();
            let start = start(&mut p, "app.handle$1");
            let handle = factory(&mut p, start, register);
            main(&mut p, handle, &functions);
            assert_eq!(found(p), sure(names), "register: {register}");
        }
    }
}

/// `handle(wrap(save))`: the captured function is a closure that captures a
/// function.
#[test]
fn a_captured_closure_brings_its_own_function() {
    let mut p = Program::new();
    let save = query(&mut p, "app.save");
    let start = start(&mut p, "app.handle$1");
    let handle = factory(&mut p, start, false);
    let inner = p.declare("app.wrap$1");
    let mut b = FuncBuilder::new(inner, "app.wrap$1");
    let s = b.param(0, S);
    let f = b.capture_param(1, 0, F);
    b.call_value(f, &[s], &[]);
    b.finish(&mut p);
    let wrap = p.declare("app.wrap");
    let mut b = FuncBuilder::new(wrap, "app.wrap");
    let f = b.param(0, F);
    let closure = b.func_ref(inner);
    b.store(f, Content::capture(0), closure);
    let r = b.ret(0, F);
    b.copy(closure, r);
    b.finish(&mut p);
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let f = b.func_ref(save);
    let call = |b: &mut FuncBuilder, to: u32, arg: NodeId| {
        let to = static_call(Callee::Func(to));
        b.call(Disp::Static, to, false, &[arg], &[F]).1[0]
    };
    let wrapped = call(&mut b, wrap, f);
    call(&mut b, handle, wrapped);
    b.finish(&mut p);
    assert_eq!(found(p), sure(&["app.save"]));
}

/// A middleware calls the next handler with the same request. The next handler
/// is a start itself, so the route from the middleware says nothing new.
#[test]
fn a_start_in_a_start_is_one_route() {
    let mut p = Program::new();
    let next = p.declare("app.next");
    let mut b = FuncBuilder::new(next, "app.next");
    b.endpoint("http", &[0]);
    let s = b.param(0, S);
    let c = p.extern_callee("db.Query");
    b.call(Disp::Static, static_call(c), false, &[s], &[]);
    b.finish(&mut p);
    let start = start(&mut p, "app.auth$1");
    let handle = factory(&mut p, start, false);
    main(&mut p, handle, &[next]);
    assert_eq!(found(p), sure(&["app.next"]));
}

/// `func auth(next func(s, user string)) func(string)`, and its closure calls
/// `next(s, s)`: the start of `next` does not cover the user.
#[test]
fn a_start_with_one_more_parameter_gets_it_from_the_start_that_holds_it() {
    let mut p = Program::new();
    let next = p.declare("app.next");
    let mut b = FuncBuilder::new(next, "app.next");
    b.endpoint("http", &[0]);
    b.param(0, S);
    let user = b.param(1, S);
    let c = p.extern_callee("db.Query");
    b.call(Disp::Static, static_call(c), false, &[user], &[]);
    b.finish(&mut p);
    let start = p.declare("app.auth$1");
    let mut b = FuncBuilder::new(start, "app.auth$1");
    b.endpoint("http", &[0]);
    let s = b.param(0, S);
    let f = b.capture_param(1, 0, F);
    b.call_value(f, &[s, s], &[]);
    b.finish(&mut p);
    let handle = factory(&mut p, start, false);
    main(&mut p, handle, &[next]);
    assert_eq!(found(p), sure(&["app.next"]));
}

/// `type action func(string)`, `func (a action) Serve(s string) { a(s) }` and
/// `http.Handle(action(save))`. A value of the type that no interface gets is
/// in no list.
#[test]
fn the_receiver_of_a_function_type_is_the_function() {
    for registered in [true, false] {
        let mut p = Program::new();
        let action = p.type_id("app.action");
        let save = query(&mut p, "app.save");
        let serve = p.declare("(app.action).Serve");
        let mut b = FuncBuilder::new(serve, "(app.action).Serve");
        b.endpoint("http", &[0]);
        let a = b.receiver(F);
        b.typed(a, action);
        let s = b.param(0, S);
        b.call_value(a, &[s], &[]);
        b.finish(&mut p);
        let main = p.declare("app.main");
        let mut b = FuncBuilder::new(main, "app.main");
        let f = b.func_ref(save);
        let a = b.local(F);
        b.typed(a, action);
        b.copy(f, a);
        if registered {
            let handler = b.local(I);
            b.copy(a, handler);
            let c = p.extern_callee("http.Handle");
            b.call(Disp::Static, static_call(c), false, &[handler], &[]);
        }
        b.finish(&mut p);
        let want = if registered { &["app.save"][..] } else { &[] };
        assert_eq!(found(p), sure(want));
    }
}

/// The step that puts the function into the list is in the block of the step
/// that makes the closure, and the calls after it keep their place.
#[test]
fn the_new_step_keeps_the_order_of_the_block() {
    let mut p = Program::new();
    let save = query(&mut p, "app.save");
    let start = start(&mut p, "app.handle$1");
    let id = p.declare("app.main");
    let mut b = FuncBuilder::new(id, "app.main");
    let f = b.func_ref(save);
    let closure = b.func_ref(start);
    b.store(f, Content::capture(0), closure);
    let to = b.local(F);
    b.copy(closure, to);
    b.finish(&mut p);
    let block = |steps, sites| flow::proto::Block {
        steps,
        sites,
        ..Default::default()
    };
    p.funcs[id as usize].flow.blocks = vec![block(1, 0), block(1, 0)];
    p.seal();
    flow::start_lists::add(&mut p);
    let f = &p.funcs[id as usize].flow;
    let counts: Vec<u32> = f.blocks.iter().map(|b| b.steps).collect();
    assert_eq!((f.steps.len(), counts), (3, vec![2, 1]));
    assert_eq!(p.start_lists.len(), 1);
}
