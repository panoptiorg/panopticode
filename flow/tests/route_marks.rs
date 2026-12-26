//! The marks a record claims must be the marks of one route:
//! check-routes recomputes, for the route it checks, the
//! marks that route alone gives (plain, value_types, position_ok, and the
//! tier and widened_only of the route's guesses), and reports a mismatch
//! when the record claims for that route what another route earned.
//! A mismatch is not a route failure: the failures count stays as it was.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::check;
use flow::cli;
use flow::ir;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[class]]
name = "sql"
barrier_types = ["text_free"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[profile]]
name = "default"
"#;

/// main: one source value reaches the sink inside the helper h by two
/// routes: an exact route through a conversion to a text-free number type
/// (the route earns the barrier stamps, so it is not plain), and a guessed
/// route through a bodyless callee (plain). No single route is plain and
/// without a guess.
fn two_route_prog() -> ir::Program {
    let mut p = ir::Program::new();
    let tnum = p.type_id("TNum");
    let h = p.declare("h");
    let mut hb = ir::FuncBuilder::new(h, "h");
    let p0 = hb.param(0, ir::Class::TypeOpaque);
    let sk = p.extern_callee("sink.Do");
    hb.call(ir::Disp::Static, ir::static_call(sk), false, &[p0], &[]);
    hb.finish(&mut p);

    let main = p.declare("main");
    let mut b = ir::FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let x = b
        .call(
            ir::Disp::Static,
            ir::static_call(src),
            false,
            &[],
            &[ir::Class::TypeOpaque],
        )
        .1[0];
    // the exact route: a conversion to a text-free number
    let n0 = b.local(ir::Class::TypeNumber);
    b.derive(x, n0, ir::How::DeriveConvert);
    b.typed(n0, tnum);
    let hc = ir::Callee::Func(h);
    b.call(ir::Disp::Static, ir::static_call(hc), false, &[n0], &[]);
    // the guessed route: the same source value through a bodyless callee
    let leaf = p.extern_callee("leaf.Helper");
    let lv = b
        .call(
            ir::Disp::Static,
            ir::static_call(leaf),
            false,
            &[x],
            &[ir::Class::TypeOpaque],
        )
        .1[0];
    b.call(ir::Disp::Static, ir::static_call(hc), false, &[lv], &[]);
    b.finish(&mut p);
    // the frontend sets these from the declared types that hold no text
    p.has_text_free_types = true;
    p.text_free_types.insert(tnum);
    p.seal();
    p
}

/// The record of the two-route program shows the route that the class takes,
/// with its guess. Its marks are the marks of this route.
#[test]
fn a_record_claims_the_marks_of_its_own_route() {
    let mut p = two_route_prog();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let mut js = cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 1, "one finding: one source, one sink");
    let j = &js[0];
    assert_eq!(
        (j.tier, j.plain),
        (2, true),
        "the plain route needs a guess"
    );
    assert!(j.alternatives.is_empty(), "one record, no merge");
    let r = check::check_routes(&p, &cat, &js);
    assert!(
        r.failures.is_empty() && r.mark_mismatches.is_empty(),
        "{:?} {:?}",
        r.failures,
        r.mark_mismatches
    );

    // the check sees a record that claims the mark of another route
    js[0].plain = false;
    let r = check::check_routes(&p, &cat, &js);
    assert!(
        r.failures.is_empty(),
        "a mismatch is not a route failure: {:?}",
        r.failures
    );
    assert_eq!(r.mark_mismatches.len(), 1, "one mark mismatch");
    let line = &r.mark_mismatches[0];
    for part in [
        "route=primary",
        "mark=plain",
        "claimed=false",
        "recomputed=true",
    ] {
        assert!(line.contains(part), "{line}");
    }
}

/// A program with one route reports no mark mismatch: the record's marks
/// are the marks of its only route.
#[test]
fn a_record_with_one_route_reports_no_mismatch() {
    let mut p = ir::Program::new();
    let g = p.declare("p.F");
    let mut b = ir::FuncBuilder::new(g, "p.F");
    let src = p.extern_callee("src.Get");
    let x = b
        .call(
            ir::Disp::Static,
            ir::static_call(src),
            false,
            &[],
            &[ir::Class::TypeString],
        )
        .1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(ir::Disp::Static, ir::static_call(sink), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();

    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 1, "one finding");

    let r = check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(
        r.mark_mismatches.len(),
        0,
        "one route: the marks are its own: {:?}",
        r.mark_mismatches
    );
}
