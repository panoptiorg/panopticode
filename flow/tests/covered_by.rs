//! The cover relation between findings that stand for one flow read twice.
//!
//! - the shortcut shape: an endpoint seed and a nearer, more exact
//!   source meet at one sink on one flow. The tier-1 exact source is the
//!   representative; the tier-2 endpoint finding is covered by it — never
//!   the other way round.
//! - findings at different sinks never cover each other.
//! - two routes that merge at a return are not one flow: no cover.
//! - between equal tiers the source nearest the sink represents the
//!   group, even when the other source's rule comes first in the catalog.
//! - the cover relation never crosses classes.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The shortcut catalog: an endpoint rule, a source row on the pass-through
/// call `pass.X`, and a sink. `text.Upper` has no row: the typed default
/// is a guess, which puts the endpoint finding in tier 2.
const CAT_SHORTCUT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
kind = "remote"

[[source]]
callee = "pass.X"
out = "Return(0)"
kind = "remote"

[[summary]]
callee = "pass.X"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

/// The endpoint value passes through the `pass.X` call whose source
/// row stands beside it: one flow read twice. The exact tier-1 source is
/// the representative; the tier-2 endpoint finding is covered.
#[test]
fn the_exact_tier1_source_represents_the_flow() {
    let mut p = Program::new();
    let handler = p.declare("handler");
    let mut b = FuncBuilder::new(handler, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    let up = p.extern_callee("text.Upper");
    let u = b.call(Disp::Static, static_call(up), false, &[req], &[S]).1[0];
    let px = p.extern_callee("pass.X");
    let w = b.call(Disp::Static, static_call(px), false, &[u], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_SHORTCUT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "one flow, two source rows: {js:#?}");
    let by_rule = |name: &str| js.iter().find(|f| f.source.rule == name).unwrap();
    let ep = by_rule("endpoint grpc");
    let px = by_rule("pass.X");
    assert_eq!(px.tier, 1, "the exact source row is tier 1: {px:#?}");
    assert_eq!(ep.tier, 2, "the endpoint route carries a guess: {ep:#?}");
    assert_eq!(
        ep.covered_by,
        js.iter()
            .position(|f| f.source.rule == "pass.X")
            .map(|i| i as u32),
        "the endpoint finding is covered by the exact source: {ep:#?}"
    );
    assert!(
        px.covered_by.is_none(),
        "the representative is not covered: {px:#?}"
    );
    assert_eq!(
        px.also_sources,
        js.iter()
            .position(|f| f.source.rule == "endpoint grpc")
            .map(|i| vec![i as u32])
            .unwrap(),
        "the representative lists the covered finding: {px:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, px, "default"),
        "the default view keeps the representative: {px:#?}"
    );
    assert!(
        !flow::cli::profile_keeps(&cat, ep, "default"),
        "the default view drops the covered finding: {ep:#?}"
    );
}

/// The same flow into two sinks: the groups stay per sink. A cover
/// never points at a finding of a different sink.
#[test]
fn different_sinks_never_cover() {
    let mut p = Program::new();
    let handler = p.declare("handler");
    let mut b = FuncBuilder::new(handler, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    let up = p.extern_callee("text.Upper");
    let u = b.call(Disp::Static, static_call(up), false, &[req], &[S]).1[0];
    let px = p.extern_callee("pass.X");
    let w = b.call(Disp::Static, static_call(px), false, &[u], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_SHORTCUT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    // the two sink calls share the stable key per source row, so the
    // records merge: one per source row, each with the second sink call
    // as an alternative
    assert_eq!(js.len(), 2, "one record per source row: {js:#?}");
    for f in &js {
        assert_eq!(
            f.alternatives.len(),
            1,
            "the second sink call stands as an alternative: {f:#?}"
        );
    }
    for f in &js {
        if let Some(ci) = f.covered_by {
            let rep = &js[ci as usize];
            assert_eq!(
                (&f.sink.rule, &f.sink.function, f.sink.line, f.sink.arg),
                (
                    &rep.sink.rule,
                    &rep.sink.function,
                    rep.sink.line,
                    rep.sink.arg
                ),
                "a cover points within one sink: {f:#?} -> {rep:#?}"
            );
        }
    }
}

/// Two routes that merge at a return of a function are two flows that
/// touch, not one flow read twice: neither covers the other, both stay.
#[test]
fn routes_that_merge_at_a_return_are_not_one_flow() {
    let cat_s = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
kind = "remote"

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
    let mut p = Program::new();
    let getter = p.declare("getter");
    let mut gb = FuncBuilder::new(getter, "getter");
    let gp = gb.param(0, S);
    let src = p.extern_callee("src.Get");
    let v = gb.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let gr = gb.ret(0, S);
    gb.copy(gp, gr);
    gb.copy(v, gr);
    gb.finish(&mut p);
    let handler = p.declare("handler");
    let mut b = FuncBuilder::new(handler, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    let g = b
        .call(
            Disp::Static,
            static_call(Callee::Func(getter)),
            false,
            &[req],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[g], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_s, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "both source rows report: {js:#?}");
    for f in &js {
        assert!(
            f.covered_by.is_none(),
            "two routes that merge at a return are not one flow: {f:#?}"
        );
    }
}

/// Between equal tiers the more exact source represents the group —
/// the call source row over the whole-endpoint seed, even when the
/// endpoint rule comes first in the catalog (the stable key must not
/// decide first). Within one flow the covered route extends the
/// representative's, so nearness points the same way here.
#[test]
fn the_exact_source_beats_the_stable_key() {
    // the endpoint rule is declared first: it wins the stable key. The
    // dummy function keeps the handler off index 0: an endpoint source
    // names its function, and at index 0 the function index would collide
    // with the first call site's gid in the finding key.
    let mut p = Program::new();
    let aaa = p.declare("aaa");
    let mut ab = FuncBuilder::new(aaa, "aaa");
    let _x = ab.param(0, S);
    ab.finish(&mut p);
    let handler = p.declare("handler");
    let mut b = FuncBuilder::new(handler, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    let x = b.local(S);
    b.copy(req, x);
    let px = p.extern_callee("pass.X");
    let w = b.call(Disp::Static, static_call(px), false, &[x], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_SHORTCUT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "{js:#?}");
    let ep = js
        .iter()
        .find(|f| f.source.rule == "endpoint grpc")
        .unwrap();
    let px = js.iter().find(|f| f.source.rule == "pass.X").unwrap();
    assert_eq!(ep.tier, 1, "no guess on this flow: {ep:#?}");
    assert_eq!(px.tier, 1, "{px:#?}");
    let px_rep = px.covered_by.is_none() && !px.also_sources.is_empty();
    assert!(
        px_rep,
        "the source nearest the sink represents the group, not the first catalog rule: {px:#?} / {ep:#?}"
    );
    assert!(
        ep.covered_by.is_some(),
        "the farther source is covered: {ep:#?}"
    );
}

/// Two classes on one sink set: the cover relation never crosses
/// classes — `log` and `log_data` findings at the same sink stand apart.
#[test]
fn covers_never_cross_classes() {
    let cat_s = r#"
kinds = ["remote"]

[[class]]
name = "log"
accepts = ["remote"]

[[class]]
name = "log_data"
sinks_of = "log"
accepts = ["remote"]

[[source]]
endpoint = "grpc"
kind = "remote"

[[source]]
callee = "pass.X"
out = "Return(0)"
kind = "remote"

[[summary]]
callee = "pass.X"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[sink]]
callee = "sink.Do"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let handler = p.declare("handler");
    let mut b = FuncBuilder::new(handler, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    let up = p.extern_callee("text.Upper");
    let u = b.call(Disp::Static, static_call(up), false, &[req], &[S]).1[0];
    let px = p.extern_callee("pass.X");
    let w = b.call(Disp::Static, static_call(px), false, &[u], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_s, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 4, "two classes, two source rows each: {js:#?}");
    for f in &js {
        if let Some(ci) = f.covered_by {
            assert_eq!(
                f.sink.class, js[ci as usize].sink.class,
                "a cover never crosses classes: {f:#?}"
            );
        }
    }
}
