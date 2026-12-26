//! Routes that walk a concrete path through a row that a limit widened.
//! Each shape follows the value step by step, so the checker reads every
//! load on the way and a wrong step cannot hide behind a whole-value path.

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
const T: Class = Class::TypeStruct;

/// The callee `g` reads two fields of its parameter into one result node:
/// its summary holds two rows of one input port, `.A.*` and `.B.*`, that
/// both reach `Return(0)`. The caller's value is under `.B`. The route must
/// take the derivation of the `.B` row: its steps read `.B`, not `.A`.
fn build_two_paths() -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    // g(x) { a = x.A; b = x.B; r = merge; sink.Do(r) } — the sink sees both
    // input paths, so the class row holds two members with two derivations
    let g = p.declare("g");
    let mut gb = FuncBuilder::new(g, "g");
    let x = gb.param(0, T);
    let a = gb.local(S);
    gb.load(x, p.field("A"), a);
    let b = gb.local(S);
    gb.load(x, p.field("B"), b);
    let sk = p.extern_callee("sink.Do");
    gb.call(Disp::Static, static_call(sk), false, &[a], &[]);
    gb.call(Disp::Static, static_call(sk), false, &[b], &[]);
    gb.finish(&mut p);

    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = mb.call(Disp::Static, static_call(src), false, &[], &[T]).1[0];
    let t = mb.local(T);
    mb.store(v, p.field("B"), t);
    mb.call(Disp::Static, static_call(Callee::Func(g)), false, &[t], &[]);
    mb.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    (p, cat, js)
}

/// The route of the caller whose value is under `.B` passes the checker.
#[test]
fn the_route_takes_the_derivation_of_the_input_path_that_was_composed() {
    let (p, cat, js) = build_two_paths();
    assert_eq!(js.len(), 1, "{js:#?}");
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// The row budget of `a` runs out: the arrival over the cap widens to its
/// prefix form (`.G.*`) behind a cut hop, and the derivation after the cut
/// walks a typed default (a call of a callee without a body) and a store.
/// The caller then loads `G` — inside the subtree the prefix covers, so the
/// route still stands, with the cut and the default on it. A load of a
/// sibling (`H`) would read nothing: the prefix does not cover it.
fn build_cut_then_default(limit: usize) -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    let a = p.declare("a");
    let mut ab = FuncBuilder::new(a, "a");
    let x = ab.param(0, T);
    let calc = p.extern_callee("calc.Run");
    let w = ab
        .call(Disp::Static, static_call(calc), false, &[x], &[T])
        .1[0];
    let s = ab.local(T);
    ab.store(w, p.field("G"), s);
    let r = ab.ret(0, T);
    ab.copy(s, r);
    ab.finish(&mut p);

    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = mb.call(Disp::Static, static_call(src), false, &[], &[T]).1[0];
    let rr = mb
        .call(
            Disp::Static,
            static_call(Callee::Func(a)),
            false,
            &[v],
            &[T],
        )
        .1[0];
    let z = mb.local(T);
    mb.load(rr, p.field("G"), z);
    let sk = p.extern_callee("sink.Do");
    mb.call(Disp::Static, static_call(sk), false, &[z], &[]);
    mb.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.rows_per_function = limit;
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    (p, cat, js)
}

/// The route through a row-limit cut and a typed default passes the checker.
#[test]
fn the_route_after_a_cut_keeps_no_access_path_through_a_default() {
    let (p, cat, js) = build_cut_then_default(3);
    assert_eq!(js.len(), 1, "{js:#?}");
    let f = &js[0];
    assert_eq!(f.tier, 2, "a limit cut makes the finding a guess");
    assert!(
        f.route.iter().any(|h| h.kind == "cut"),
        "the route has a cut hop"
    );
    assert!(
        f.route.iter().any(|h| h.kind == "default"),
        "the route carries the typed default of the bodyless callee"
    );
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}
