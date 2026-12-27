//! The route checker rejects a route that was changed after the solver
//! made it. Each test builds the route of a real finding, changes one hop,
//! and expects the checker to fail.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::cli::{JFinding, JHop};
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

[[summary]]
callee = "ext.Wrap"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "ext.Wrap"
from = "Arg(1)"
to = "Return(0)"
flow = "taint"
"#;

const S: Class = Class::TypeString;

struct Found {
    prog: Program,
    cat: Catalog,
    findings: Vec<JFinding>,
}

/// `main: v = src.Get(); y = callee(c, v); sink.Do(y)`.
fn found(callee: &str) -> Found {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let c = b.constant(&mut p, "c", S);
    let ext = p.extern_callee(callee);
    let y = b
        .call(Disp::Static, static_call(ext), false, &[c, v], &[S])
        .1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[y], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let findings = flow::cli::findings_json(&p, &cat, &fs);
    assert_eq!(findings.len(), 1);
    Found {
        prog: p,
        cat,
        findings,
    }
}

fn failures(f: &Found, js: &[JFinding]) -> Vec<String> {
    flow::check::check_routes(&f.prog, &f.cat, js)
        .failures
        .iter()
        .map(|x| x.reason.clone())
        .collect()
}

fn hop_index(fd: &JFinding, kind: &str, rule_kind: &str) -> usize {
    fd.route
        .iter()
        .position(|h| h.kind == kind && h.rule_kind == rule_kind)
        .unwrap_or_else(|| panic!("no {kind} hop {rule_kind}"))
}

#[test]
fn the_unchanged_route_passes() {
    let f = found("ext.Wrap");
    let r = flow::check::check_routes(&f.prog, &f.cat, &f.findings);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.loose, 0);
    assert_eq!(r.glue, 0);
}

/// The summary hop names the row that reads `Arg(0)`, but the call hop
/// gives it `Param(1)`.
#[test]
fn summary_row_that_reads_another_argument_fails() {
    let f = found("ext.Wrap");
    let mut js = f.findings.clone();
    let at = hop_index(&js[0], "model", "summary");
    let arg0 = f
        .cat
        .summaries
        .iter()
        .position(|s| s.from.slot == flow::catalog::Slot::Arg(0))
        .unwrap();
    assert_ne!(js[0].route[at].rule_index as usize, arg0);
    js[0].route[at].rule_index = arg0 as u32;
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("the row goes from"), "{fails:?}");
}

/// `id(x) = x`; `main: y = id(src.Get()); sink.Do(y)`.
fn found_with_body() -> Found {
    let mut p = Program::new();
    let idf = p.declare("id");
    let mut ib = FuncBuilder::new(idf, "id");
    let x = ib.param(0, S);
    let r = ib.ret(0, S);
    ib.copy(x, r);
    ib.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let y = b
        .call(
            Disp::Static,
            static_call(Callee::Func(idf)),
            false,
            &[v],
            &[S],
        )
        .1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[y], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let findings = flow::cli::findings_json(&p, &cat, &fs);
    assert_eq!(findings.len(), 1);
    Found {
        prog: p,
        cat,
        findings,
    }
}

/// The call hop takes `Return(1)` of a call that has one result.
#[test]
fn output_port_that_the_call_does_not_have_fails() {
    let f = found_with_body();
    assert!(failures(&f, &f.findings).is_empty());
    let mut js = f.findings.clone();
    let at = hop_index(&js[0], "call", "");
    assert_eq!(js[0].route[at].output, "Return(0)");
    js[0].route[at].output = "Return(1)".into();
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("no result 1"), "{fails:?}");
}

/// The same change on a call that a row models: the row no longer matches
/// the call hop.
#[test]
fn row_that_writes_another_port_than_the_call_hop_takes_fails() {
    let f = found("ext.Wrap");
    let mut js = f.findings.clone();
    let at = hop_index(&js[0], "call", "");
    js[0].route[at].output = "Return(1)".into();
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("the row goes from"), "{fails:?}");
}

/// No catalog row names `ext.Plain`: the typed default has a row for each
/// argument. The default hop must be the row that the call hop names.
#[test]
fn default_hop_for_another_argument_fails() {
    let f = found("ext.Plain");
    let at = hop_index(&f.findings[0], "default", "");
    assert_eq!(f.findings[0].route[at].arg, 1);
    assert!(failures(&f, &f.findings).is_empty());
    let mut js = f.findings.clone();
    js[0].route[at].arg = 0;
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("the default goes from"), "{fails:?}");
}

fn glue_hop(like: &JHop, kind: &str) -> JHop {
    JHop {
        kind: kind.into(),
        rule_kind: String::new(),
        text: format!("{kind} hop of a test"),
        ..like.clone()
    }
}

/// The route: source, glue, then the sink, with `between` other glue-free
/// hops of kind `cut` in between (a `cut` hop does not give a value).
fn with_glue(f: &Found, between: usize) -> Vec<JFinding> {
    let mut js = f.findings.clone();
    let first = js[0].route[0].clone();
    let last = js[0].route[js[0].route.len() - 1].clone();
    let mut route = vec![first.clone(), glue_hop(&first, "link")];
    for _ in 0..between {
        route.push(glue_hop(&first, "cut"));
    }
    route.push(last);
    js[0].route = route;
    js
}

#[test]
fn the_hop_right_after_a_glue_hop_may_take_a_value_that_no_hop_gave() {
    let f = found("ext.Wrap");
    let js = with_glue(&f, 0);
    let r = flow::check::check_routes(&f.prog, &f.cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.loose, 1);
}

#[test]
fn a_wrong_hop_three_hops_after_a_glue_hop_fails() {
    let f = found("ext.Wrap");
    // source, link, cut, cut, sink: the sink is the third hop after the glue
    let js = with_glue(&f, 2);
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(
        fails[0].contains("the sink has no value to take"),
        "{fails:?}"
    );
}

/// `main: obj.A = src.Get(); y = obj.A; sink.Do(y)` with a decoy step that
/// loads the sibling `B`. The route names the load of `A`; pointing it at the
/// load of `B` must fail: a route without a cut hop keeps its path strict.
#[test]
fn a_route_without_a_cut_hop_that_loads_a_sibling_field_fails() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let obj = b.local(Class::TypeStruct);
    b.store(v, p.field("A"), obj);
    let out = b.local(S);
    b.load(obj, p.field("A"), out);
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[out], &[]);
    let out2 = b.local(S);
    b.load(obj, p.field("B"), out2);
    b.same(out, out2);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let findings = flow::cli::findings_json(&p, &cat, &s.findings());
    assert!(flow::check::check_routes(&p, &cat, &findings)
        .failures
        .is_empty());
    let mut js = findings.clone();
    let real = js[0]
        .route
        .iter()
        .position(|h| h.kind == "step" && h.text.starts_with("load"))
        .expect("a load hop");
    let decoy = (p.funcs[0].flow.steps.len() - 1) as u32;
    assert_ne!(js[0].route[real].step, Some(decoy));
    js[0].route[real].step = Some(decoy);
    let fails = flow::check::check_routes(&p, &cat, &js).failures;
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(
        fails[0].contains("the load reads a sibling of the content"),
        "{fails:?}"
    );
}

/// The same program. A cut hop put before the load of the sibling `B` would
/// make the checker take the path as unknown. A finding of tier 1 has no
/// guess, so no limit cut its route: the cut hop must fail the route.
#[test]
fn a_cut_hop_in_a_route_of_tier_1_fails() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let obj = b.local(Class::TypeStruct);
    b.store(v, p.field("A"), obj);
    let out = b.local(S);
    b.load(obj, p.field("A"), out);
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[out], &[]);
    let out2 = b.local(S);
    b.load(obj, p.field("B"), out2);
    b.same(out, out2);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let findings = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(findings[0].tier, 1);
    let mut js = findings.clone();
    let real = js[0]
        .route
        .iter()
        .position(|h| h.kind == "step" && h.text.starts_with("load"))
        .expect("a load hop");
    let decoy = (p.funcs[0].flow.steps.len() - 1) as u32;
    js[0].route[real].step = Some(decoy);
    let cut = glue_hop(&js[0].route[real], "cut");
    js[0].route.insert(real, cut);
    let fails = flow::check::check_routes(&p, &cat, &js).failures;
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(
        format!("{fails:?}").contains("a route of tier 1 has a cut hop"),
        "{fails:?}"
    );
}

// ---- the routes of sink class rows ----

const CAT_CLASSES: &str = r#"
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

[[sink]]
callee = "sink.Html"
arg = 0
class = "html"
accepts = ["remote"]
"#;

/// `mid(x, y) { sink.Do(x) }` with `main { v = src.Get(); mid(v, c) }`: the
/// finding's route has a call hop into the class row of `mid`.
fn found_behind_a_call() -> Found {
    let mut p = Program::new();
    let mid = p.declare("mid");
    let mut mb = FuncBuilder::new(mid, "mid");
    let x = mb.param(0, S);
    let _y = mb.param(1, S);
    let sink = p.extern_callee("sink.Do");
    mb.call(Disp::Static, static_call(sink), false, &[x], &[]);
    mb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let c = b.constant(&mut p, "c", S);
    b.call(
        Disp::Static,
        static_call(Callee::Func(mid)),
        false,
        &[v, c],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_CLASSES, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let findings = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(findings.len(), 1);
    Found {
        prog: p,
        cat,
        findings,
    }
}

/// The unchanged frame route passes the checker.
#[test]
fn the_frame_route_passes() {
    let f = found_behind_a_call();
    let r = flow::check::check_routes(&f.prog, &f.cat, &f.findings);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// The call hop names a callee that the call site does not call.
#[test]
fn a_frame_call_for_another_callee_fails() {
    let f = found_behind_a_call();
    let mut js = f.findings.clone();
    let at = js[0]
        .route
        .iter()
        .position(|h| h.output.starts_with("SinkClass"))
        .expect("a call hop");
    // the hop names its callee by name (the stable form): the mutation
    // changes the name, and the checker resolves it against the site's
    // candidates
    assert_ne!(js[0].route[at].callee_name.as_deref(), Some("src.Get"));
    js[0].route[at].callee_name = Some("src.Get".into());
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(
        fails[0].contains("the callee is not a candidate"),
        "{fails:?}"
    );
}

/// The call hop says the row starts at `Param(1)`, but the value goes into
/// `Param(0)`.
#[test]
fn a_frame_call_for_another_row_key_fails() {
    let f = found_behind_a_call();
    let mut js = f.findings.clone();
    let at = js[0]
        .route
        .iter()
        .position(|h| h.output.starts_with("SinkClass"))
        .expect("a call hop");
    assert_eq!(js[0].route[at].input, "Param(0)");
    js[0].route[at].input = "Param(1)".to_string();
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("the call takes"), "{fails:?}");
}

/// The call hop names another class than the class of the sink inside the
/// callee.
#[test]
fn a_frame_sink_of_another_class_fails() {
    let f = found_behind_a_call();
    let mut js = f.findings.clone();
    let at = js[0]
        .route
        .iter()
        .position(|h| h.output.starts_with("SinkClass"))
        .expect("a call hop");
    assert_eq!(js[0].route[at].output, "SinkClass(0)");
    js[0].route[at].output = "SinkClass(1)".to_string(); // class "html"
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("class"), "{fails:?}");
}

/// The call hop between the frames is gone: the hops of the callee hang in
/// the air.
#[test]
fn a_frame_route_without_the_call_hop_fails() {
    let f = found_behind_a_call();
    let mut js = f.findings.clone();
    let at = js[0]
        .route
        .iter()
        .position(|h| h.output.starts_with("SinkClass"))
        .expect("a call hop");
    js[0].route.remove(at);
    let fails = failures(&f, &js);
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(fails[0].contains("deeper than its call"), "{fails:?}");
}

// ---- a constructor that wraps an object ----

/// The source value sits
/// under `.S` of the caller's object, a constructor with a body stores the
/// whole object under `.A` of its result, and the caller loads `.A` and
/// sinks it. The route must compose the re-hosted path: the epilogue of a
/// call keeps what the callee's inner derivation left, so the load of `.A`
/// strips it and the sink reads the value under `.S`.
///
/// Pointing the load at the sibling `.B` must fail: the value is not there.
#[test]
fn a_load_that_reads_a_sibling_after_a_constructor_call_fails() {
    let mut p = Program::new();
    let fa = p.field("A");
    let fb = p.field("B");
    let fs = p.field("S");
    // wrap(x) { r = local; r.A = x; return r } — the constructor re-hosts
    let wrap = p.declare("wrap");
    let mut wb = FuncBuilder::new(wrap, "wrap");
    let x = wb.param(0, Class::TypeStruct);
    let r = wb.ret(0, Class::TypeStruct);
    wb.store(x, fa, r);
    wb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let o = b.local(Class::TypeStruct);
    b.store(v, fs, o);
    let (_, res) = b.call(
        Disp::Static,
        static_call(Callee::Func(wrap)),
        false,
        &[o],
        &[Class::TypeStruct],
    );
    let out = b.local(S);
    b.load(res[0], fa, out);
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[out], &[]);
    let out2 = b.local(S);
    b.load(res[0], fb, out2);
    b.same(out, out2);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let findings = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(findings.len(), 1);
    assert!(flow::check::check_routes(&p, &cat, &findings)
        .failures
        .is_empty());
    let mut js = findings.clone();
    let real = js[0]
        .route
        .iter()
        .position(|h| h.kind == "step" && h.text.starts_with("load"))
        .expect("a load hop");
    let maini = p.funcs.iter().position(|f| f.name == "main").unwrap();
    let decoy = (p.funcs[maini].flow.steps.len() - 1) as u32;
    assert_ne!(js[0].route[real].step, Some(decoy));
    js[0].route[real].step = Some(decoy);
    let fails = flow::check::check_routes(&p, &cat, &js).failures;
    assert_eq!(fails.len(), 1, "{fails:?}");
    assert!(
        fails[0].contains("the load reads a sibling of the content"),
        "{fails:?}"
    );
}
