//! The row-wins policy: where a summary or neutral row names a callee,
//! the rows model the call even when the callee has a body. The run
//! counts the calls this decided under `rows_over_body`.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "s"
accepts = ["t"]

[[summary]]
callee = "wrap.Wrap"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;

const S: Class = Class::TypeString;

/// A callee with a summary row takes the rows over its body: the row
/// models the call and the run counts it.
#[test]
fn a_summary_row_wins_over_a_body() {
    let mut p = Program::new();
    let wrap = p.declare("wrap.Wrap");
    let mut wb = FuncBuilder::new(wrap, "wrap.Wrap");
    let a0 = wb.param(0, S);
    let r0 = wb.ret(0, S);
    wb.copy(a0, r0);
    wb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let x = b
        .call(
            Disp::Static,
            static_call(Callee::Func(wrap)),
            false,
            &[v],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "the row models the call: {fs:#?}");
    assert_eq!(s.stats.rows_over_body, 1, "the decision is counted");
}

/// A callee without rows keeps its body: no count, the body models the
/// call as before.
#[test]
fn a_body_without_rows_is_unchanged() {
    let mut p = Program::new();
    let wrap = p.declare("wrap.Wrap");
    let mut wb = FuncBuilder::new(wrap, "wrap.Wrap");
    let a0 = wb.param(0, S);
    let r0 = wb.ret(0, S);
    wb.copy(a0, r0);
    wb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let x = b
        .call(
            Disp::Static,
            static_call(Callee::Func(wrap)),
            false,
            &[v],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    // the same catalog WITHOUT the summary row: the callee keeps its body
    const CAT2: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "s"
accepts = ["t"]
"#;
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "the body still passes the taint: {fs:#?}");
    assert_eq!(s.stats.rows_over_body, 0, "no row decision happened");
}

/// A NEUTRAL-only row keeps a body: the body models the call (a router
/// registration calls the handler through its function value — no catalog
/// row says that), and the neutral row keeps guarding the bodyless
/// default. The run counts no row decision.
#[test]
fn a_neutral_row_keeps_a_body() {
    const CAT2: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "s"
accepts = ["t"]

[[neutral]]
callee = "wrap.Wrap"
"#;
    let mut p = Program::new();
    let wrap = p.declare("wrap.Wrap");
    let mut wb = FuncBuilder::new(wrap, "wrap.Wrap");
    let a0 = wb.param(0, S);
    let r0 = wb.ret(0, S);
    wb.copy(a0, r0);
    wb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let x = b
        .call(
            Disp::Static,
            static_call(Callee::Func(wrap)),
            false,
            &[v],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "the body still models the call: {fs:#?}");
    assert_eq!(fs[0].tier, 1, "the body opens for real");
    assert_eq!(s.stats.rows_over_body, 0, "the neutral row kept the body");
}
