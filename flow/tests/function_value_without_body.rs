//! A callee without a body that receives a function value. That the callee
//! calls the value is true only when a catalog row says it; without such a
//! row (no such row form exists) it is a guess: every finding that needs it
//! is tier 2 and names the callee and the argument position. With a body,
//! the body decides.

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

/// One program of the shape:
/// - `lam(x) { sink.Do(x) }` with `x` the captured variable;
/// - `main` makes the closure, stores the source value into it;
/// - `pass_closure`: main hands the closure to `callee`.
/// The callee is an extern (no body) or a function with a body; `call` says
/// whether main calls the closure itself.
fn build(with_body: bool, pass: bool) -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    let lam = p.declare("main$1");
    let mut lb = FuncBuilder::new(lam, "main$1");
    let x = lb.capture_param(0, 0, S);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[x], &[]);
    lb.finish(&mut p);

    if with_body {
        // a callee with a body that never calls its function parameter
        let cb = p.declare("withbody");
        let mut bb = FuncBuilder::new(cb, "withbody");
        let _fn = bb.param(0, Class::TypeFunction);
        bb.finish(&mut p);
    }

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let f = b.func_ref(lam);
    b.store(v, Content::capture(0), f);
    if pass {
        let c = if with_body {
            Callee::Func(p.funcs.iter().position(|g| g.name == "withbody").unwrap() as u32)
        } else {
            p.extern_callee("nobody")
        };
        b.call(Disp::Static, static_call(c), false, &[f], &[]);
    }
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    (p, cat, js)
}

/// A callee without a body and without a catalog row gets the closure: the
/// finding exists (the callee may call the value), it is tier 2 and its
/// guess names the callee and the argument position, and the checker takes
/// the route.
#[test]
fn a_bodyless_callee_that_gets_a_closure_is_a_guess() {
    let (p, cat, js) = build(false, true);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 2, "the call of the value is a guess: {js:#?}");
    assert!(
        !js[0].guesses.is_empty(),
        "the guess names the callee and the argument: {js:#?}"
    );
    assert!(
        js[0].guesses[0].contains("nobody") && js[0].guesses[0].contains("argument 0"),
        "the guess names the callee and the argument: {:#?}",
        js[0].guesses
    );
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// The same closure, never passed to a call and never called: no finding.
#[test]
fn an_unpassed_uncalled_closure_makes_no_finding() {
    let (_p, _cat, js) = build(false, false);
    assert_eq!(js.len(), 0, "{js:#?}");
}

/// A callee with a body that does NOT call its function parameter: no
/// finding.
#[test]
fn a_body_that_never_calls_the_parameter_gives_no_finding() {
    let (_p, _cat, js) = build(true, true);
    assert_eq!(js.len(), 0, "{js:#?}");
}
