//! The arity and route rules of a call of a closure without arguments. The
//! closure is built by a helper captures the value and calls a nested function with
//! it; the closure is called with no argument.
//!
//! The routes below follow what a frontend emits: the calls of
//! declared functions name their function, and the call of the closure is
//! a call of the function value with no arguments.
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

/// The program of one twin: `say` calls the sink with its sink argument
/// (which of its parameters that is decides the twin), `relay(x)` returns
/// a closure that captures `x` and calls `say` with it, and the entry
/// calls `relay(remote())` and then calls the result with no arguments.
struct Twin {
    prog: Program,
}

fn build(say_params: u32, sink_arg: u32) -> Twin {
    let mut p = Program::new();
    let say = p.declare("say");
    let mut sb = FuncBuilder::new(say, "say");
    let mut params = Vec::new();
    for i in 0..say_params {
        params.push(sb.param(i, S));
    }
    let sk = p.extern_callee("sink.Do");
    sb.call(
        Disp::Static,
        static_call(sk),
        false,
        &[params[sink_arg as usize]],
        &[],
    );
    sb.finish(&mut p);
    // the closure: `function () { say(cap0) }` — one captured variable and
    // no declared parameters; the call of `say` carries one argument
    let lam = p.declare("relay$closure");
    let mut lb = FuncBuilder::new(lam, "relay$closure");
    let cap = lb.capture_param(0, 0, S);
    lb.call(
        Disp::Static,
        static_call(Callee::Func(say)),
        false,
        &[cap],
        &[],
    );
    lb.finish(&mut p);
    // relay(x): a func ref to the closure with x stored into capture 0
    let relay = p.declare("relay");
    let mut rb = FuncBuilder::new(relay, "relay");
    let x = rb.param(0, S);
    let r = rb.ret(0, S);
    let cl = rb.func_ref(lam);
    rb.store(x, Content::capture(0), cl);
    rb.copy(cl, r);
    rb.finish(&mut p);
    // the entry: go = relay(remote()); go() — an empty call
    let main = p.declare("entry");
    let mut b = FuncBuilder::new(main, "entry");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let go = b
        .call(
            Disp::Static,
            static_call(Callee::Func(relay)),
            false,
            &[v],
            &[S],
        )
        .1[0];
    b.call_value(go, &[], &[]);
    b.finish(&mut p);
    p.seal();
    Twin { prog: p }
}

fn run(t: &Twin) -> (Vec<flow::cli::JFinding>, Program, Catalog) {
    let mut p = t.prog.clone();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    (flow::cli::findings_json(&p, &cat, &s.findings()), p, cat)
}

/// The true twin: `say` takes one parameter and sinks it. The finding's
/// route names the helper call, the capture binding, the capture load of
/// the function value, the call of the closure, and the separate call of
/// `say` — and passes the route checker.
#[test]
fn true_twin_flows_and_the_route_names_the_calls() {
    let t = build(1, 0);
    let (js, p, cat) = run(&t);
    assert_eq!(js.len(), 1, "one finding: {js:#?}");
    assert_eq!(js[0].tier, 1, "tier 1: {js:#?}");
    let texts: Vec<&str> = js[0].route.iter().map(|h| h.text.as_str()).collect();
    let joined = texts.join("\n");
    assert!(
        joined.contains("call relay"),
        "the route names the helper call: {joined}"
    );
    assert!(
        texts.iter().any(|s| s.contains("capture load")),
        "the route names the capture binding: {joined}"
    );
    assert!(
        joined.contains("call relay$closure"),
        "the route names the call of the closure: {joined}"
    );
    assert!(
        joined.contains("call say"),
        "the route names the separate call of say: {joined}"
    );
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "the route passes the checker: {:?}",
        rep.failures
    );
}

/// The false twin: `say` takes two parameters and sinks the second, but
/// the closure's call of `say` carries one argument, which binds the
/// first. The row of the parameter that the call carries no argument for
/// does not apply: no finding.
#[test]
fn false_twin_the_unbound_parameter_takes_nothing() {
    let t = build(2, 1);
    let (js, _p, _cat) = run(&t);
    assert_eq!(js.len(), 0, "no finding: {js:#?}");
}

/// A call that carries fewer arguments than the callee declares: a summary
/// row of a parameter past the arguments of the call does not apply, even
/// though the argument the call drops would reach the result.
#[test]
fn a_row_whose_port_has_no_argument_does_not_apply() {
    let mut p = Program::new();
    // f(a, b): copies b into the result
    let f = p.declare("f");
    let mut fb = FuncBuilder::new(f, "f");
    let _a = fb.param(0, S);
    let bp = fb.param(1, S);
    let r = fb.ret(0, S);
    fb.copy(bp, r);
    fb.finish(&mut p);
    // the entry: v = src.Get(); sink(f(v)) — one argument for two params
    let main = p.declare("entry");
    let mut b = FuncBuilder::new(main, "entry");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let r = b
        .call(
            Disp::Static,
            static_call(Callee::Func(f)),
            false,
            &[v],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 0, "no finding: {js:#?}");
}

/// The empty call of the closure takes no parameter row: a closure with a
/// declared parameter called with no argument gives no finding, even
/// though its body sinks the parameter.
#[test]
fn the_empty_call_takes_no_parameter_row() {
    let mut p = Program::new();
    // the closure: `function (q) { sink(q) }` — one declared parameter
    let lam = p.declare("relay$closure");
    let mut lb = FuncBuilder::new(lam, "relay$closure");
    let q = lb.param(0, S);
    let sk0 = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk0), false, &[q], &[]);
    lb.finish(&mut p);
    // relay(): returns the closure
    let relay = p.declare("relay");
    let mut rb = FuncBuilder::new(relay, "relay");
    let r = rb.ret(0, S);
    let cl = rb.func_ref(lam);
    rb.copy(cl, r);
    rb.finish(&mut p);
    // the entry: go = relay(); go() — the empty call
    let main = p.declare("entry");
    let mut b = FuncBuilder::new(main, "entry");
    let go = b
        .call(
            Disp::Static,
            static_call(Callee::Func(relay)),
            false,
            &[],
            &[S],
        )
        .1[0];
    b.call_value(go, &[], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 0, "no finding: {js:#?}");
}
