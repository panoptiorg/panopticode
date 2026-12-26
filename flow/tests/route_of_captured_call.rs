//! The route writer at a closure
//! capture called with no argument: `relay(x)` returns a closure that
//! calls its captured `say` with its captured value; the source goes into
//! `relay` and the value reaches the sink only through the chained capture
//! bindings and the inner call through the captured function value. The
//! route must name the call hops where they happen: the empty `go()` call
//! names the closure and its capture binding, and the call of the captured
//! `say` inside the closure body is its own hop — not a hop on the empty
//! call's site with `say`'s `Param(0)` row (the empty call holds no
//! argument for it).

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
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;

/// `say(msg) { sink.Do(msg) }` — the nested function the closure calls.
fn add_say(p: &mut Program) -> u32 {
    let say = p.declare("say");
    let mut b = FuncBuilder::new(say, "say");
    let msg = b.param(0, S);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[msg], &[]);
    b.finish(p);
    say
}

/// `relay$1() { capture 0(capture 1) }` — the returned closure: its
/// capture 0 holds `say` and its capture 1 holds `relay`'s `x`; its body
/// calls the captured function value with the captured value.
fn add_closure(p: &mut Program) -> u32 {
    let lam = p.declare("relay$1");
    let mut lb = FuncBuilder::new(lam, "relay$1");
    let f = lb.capture_param(0, 0, F);
    let v = lb.capture_param(0, 1, S);
    lb.call_value(f, &[v], &[]);
    lb.finish(p);
    lam
}

/// `relay(x)` — the helper: the closure environment arrives as `Param(1)`
/// (the caller stored `say` into the funcref's capture 0 before the call),
/// `x` is `Param(0)`. It builds the inner closure with both captures and
/// returns it.
fn add_relay(p: &mut Program, lam: u32) -> u32 {
    let relay = p.declare("relay");
    let mut b = FuncBuilder::new(relay, "relay");
    let x = b.param(0, S);
    // the closure environment arrives as the capture 0 of the funcref the
    // caller invoked (declared params: 1)
    let env = b.capture_param(1, 0, F);
    let fv = b.func_ref(lam);
    b.store(env, Content::capture(0), fv);
    b.store(x, Content::capture(1), fv);
    let out = b.ret(0, F);
    b.copy(fv, out);
    b.finish(p);
    relay
}

/// The caller stores `say` into the `relay` funcref's
/// capture 0 (the closure environment), then `go = relay(remote()); go()`.
/// The call of `go` holds no argument; the sink argument is the closure's
/// capture, bound inside `relay` and read by the inner call.
#[test]
fn a_call_of_a_closure_with_no_argument_keeps_the_inner_call_hop() {
    let mut p = Program::new();
    let say = add_say(&mut p);
    let lam = add_closure(&mut p);
    let relay = add_relay(&mut p, lam);
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let sayref = b.func_ref(say);
        let relayref = b.func_ref(relay);
        b.store(sayref, Content::capture(0), relayref);
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let go = b.call_value(relayref, &[v], &[F]).1[0];
        b.call_value(go, &[], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    eprintln!(
        "B4S-STATS fvd={} openings={} derivs={} fstats={:?}",
        s.stats.function_value_depth,
        s.stats.openings_defaulted,
        s.stats.local_applies,
        s.stats.largest_made_functions,
    );
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert!(!js.is_empty(), "the finding stands: {js:#?}");
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}
