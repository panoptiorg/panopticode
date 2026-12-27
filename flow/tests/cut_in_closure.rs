//! The route writer at a cut inside a closure capture: the route of a
//! finding through a cut at the closure node must pass the checker — the
//! hop order keeps the node continuity (each step takes the node the
//! previous hop gave), the cut hop states where the limit stopped.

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
const ST: Class = Class::TypeStructPointer;

/// `main$1(x) { sink.Do(x) }` — the closure whose capture 1 is the sink arg.
/// (its capture 0 stays unread)
fn add_lam(p: &mut Program) -> u32 {
    let lam = p.declare("main$1");
    let mut lb = FuncBuilder::new(lam, "main$1");
    let x = lb.capture_param(0, 1, S);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[x], &[]);
    lb.finish(p);
    lam
}

/// The broker shape: two values stored into one closure at two captures —
/// the pair of the stores takes two exact keys, and with one exact slot per
/// pair the second arrival (the source into capture 1) is the one that
/// widens and carries the cut at the closure node. The call runs the
/// closure through the cut row; the route keeps the node continuity.
#[test]
fn the_route_through_a_cut_closure_node_passes_the_checker() {
    let mut p = Program::new();
    let lam = add_lam(&mut p);
    let main = p.declare("main");
    let r = p.declare("R");
    {
        let mut b = FuncBuilder::new(r, "R");
        let px = b.param(0, ST);
        let nx = b.local(ST);
        b.load(px, p.field_def("T", "next", ""), nx);
        let v = b.local(S);
        b.load(nx, p.field_def("T", "val", ""), v);
        b.store(v, p.field_def("T", "val", ""), px);
        let src = p.extern_callee("src.Get");
        let sv = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.store(sv, p.field_def("T", "seed", ""), px);
        // the closure: the source value goes into its capture 1 and the
        // call runs the closure whose capture 1 is the sink argument
        let fv = b.func_ref(lam);
        b.store(sv, Content::capture(1), fv);
        b.call_value(fv, &[], &[]);
        b.finish(&mut p);
    }
    {
        let mut b = FuncBuilder::new(main, "main");
        let t = b.local(ST);
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.store(v, p.field_def("T", "next", ""), t);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(r)),
                false,
                &[t],
                &[ST],
            )
            .1[0];
        let _ = res;
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    // one exact slot per pair: the second arrival of the pair is the one
    // that widens and carries the cut
    s.limits.paths_per_pair = 1;
    s.solve_all();
    eprintln!(
        "B4-STATS rpf={} wbp={} wtd={} cuts={} node_limit={}",
        s.stats.rows_per_function,
        s.stats.widened_by_prefix,
        s.stats.widened_to_deep,
        s.stats.path_cuts,
        s.stats.paths_per_node,
    );
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert!(!js.is_empty(), "the finding stands: {js:#?}");
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}
