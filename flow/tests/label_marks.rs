//! The label marks: a label cut in the findings walk is a MARK on the
//! finding, not a deletion. The walk keeps the best state per (kind, label
//! state), so a dearer plain route to a frame survives next to a cheap
//! typed one, and a finding joins all its routes: `plain` is the OR over
//! the routes, `value_types` the barrier names of the typed routes,
//! `position_ok` whether some route has a position the class requires.
//! Profile `default` keeps a finding that passes its class; profile `all`
//! keeps every finding.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::ir::*;
use flow::solve::Solver;

// The Go-shaped walk-bug shape: one source, one log sink, two routes —
// a cheap one through a conversion that labels the value `time.Time`
// (a barrier type of the log class) and a dearer plain one through two
// plain wrappers into the same callee. The cheap typed route reaches the
// sink frame first, and the plain route must still give the finding.
const CAT_TYPE: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]
barrier_types = ["time.Time"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"

[[summary]]
callee = "conv.Parse"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
label = "time.Time"

[[summary]]
callee = "wrap1"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "wrap2"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;

// The TS-shaped walk-bug shape (the twin `redirect-two-routes` with
// neutral names): one source, one navigation sink, two routes — a cheap
// one after `?` (the value sits in the query, so it cannot be the start
// of the URL) and a dearer one at the start. The open_redirect class
// requires `start`.
const CAT_POS: &str = r#"
kinds = ["url"]

[[class]]
name = "open_redirect"
accepts = ["url"]
requires_position = ["start"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "url"

[[sink]]
callee = "go"
arg = 0
class = "open_redirect"

[[summary]]
callee = "concat_q"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
label = "query"

[[summary]]
callee = "trim1"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "trim2"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;

const S: Class = Class::TypeString;

fn solve(cat_text: &str) -> (Program, Catalog, Vec<JFinding>) {
    let mut p = Program::new();
    let src = p.extern_callee("src.Get");
    // the one callee that holds the sink: both routes enter its frame,
    // so the walk keeps one state per kind for the frame
    let enter = p.declare("enter");
    let mut eb = FuncBuilder::new(enter, "enter");
    let x = eb.param(0, S);
    let lsk = p.extern_callee("log.Do");
    eb.call(Disp::Static, static_call(lsk), false, &[x], &[]);
    eb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // the cheap typed route: one hop into the shared frame
    let conv = p.extern_callee("conv.Parse");
    let a = b.call(Disp::Static, static_call(conv), false, &[v], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(enter)),
        false,
        &[a],
        &[],
    );
    // the dearer plain route: two hops into the same frame
    let w2 = p.extern_callee("wrap2");
    let w1 = p.extern_callee("wrap1");
    let p2 = b.call(Disp::Static, static_call(w2), false, &[v], &[S]).1[0];
    let p1 = b.call(Disp::Static, static_call(w1), false, &[p2], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(enter)),
        false,
        &[p1],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let out = s.findings();
    let fs = flow::cli::findings_json(&p, &cat, &out);
    (p, cat, fs)
}

#[test]
fn a_plain_route_survives_a_cheap_typed_one() {
    let (_p, _cat, fs) = solve(CAT_TYPE);
    assert!(
        !fs.is_empty(),
        "the plain route must survive the cheap typed one: {fs:#?}"
    );
}

#[test]
fn cheap_query_route_survives_along_a_dearer_start_route() {
    let mut p = Program::new();
    let src = p.extern_callee("src.Get");
    // the one callee that holds the navigation sink
    let goer = p.declare("goer");
    let mut eb = FuncBuilder::new(goer, "goer");
    let x = eb.param(0, S);
    let go = p.extern_callee("go");
    eb.call(Disp::Static, static_call(go), false, &[x], &[]);
    eb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // the cheap route: the value sits after `?` (position query)
    let cq = p.extern_callee("concat_q");
    let a = b.call(Disp::Static, static_call(cq), false, &[v], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(goer)),
        false,
        &[a],
        &[],
    );
    // the dearer plain route: the value sits at the start
    let t1 = p.extern_callee("trim1");
    let t2 = p.extern_callee("trim2");
    let p2 = b.call(Disp::Static, static_call(t2), false, &[v], &[S]).1[0];
    let p1 = b.call(Disp::Static, static_call(t1), false, &[p2], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(goer)),
        false,
        &[p1],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_POS, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let out = s.findings();
    let fs = flow::cli::findings_json(&p, &cat, &out);
    assert!(
        !fs.is_empty(),
        "the dearer start route must survive the cheap query one: {fs:#?}"
    );
}

#[test]
fn the_marks_of_the_go_shaped_finding() {
    let (_p, cat, fs) = solve(CAT_TYPE);
    assert_eq!(fs.len(), 1, "one finding, from the plain route: {fs:#?}");
    let f = &fs[0];
    assert!(f.plain, "the dearer route is plain");
    assert!(f.position_ok, "the log class requires no position");
    assert!(
        f.value_types.is_empty(),
        "the name of the barrier belongs to the typed route"
    );
    assert!(!f.origin_fixed);
    // the route of the finding is the cheapest route that passes: through
    // the plain wrappers, not through conv.Parse
    let texts: Vec<String> = f
        .route
        .iter()
        .map(|h| format!("{} {} {}", h.function, h.kind, h.text))
        .collect();
    let joined = texts.join("\n");
    assert!(
        texts.iter().any(|t| t.contains("wrap1")),
        "the route follows the plain route (through wrap1): {joined}"
    );
    assert!(
        !texts.iter().any(|t| t.contains("conv.Parse")),
        "the typed route is not the route of the finding: {joined}"
    );
    // the profile view: default keeps the finding (it passes), all keeps it
    assert!(flow::cli::profile_keeps(&cat, f, "default"));
    assert!(flow::cli::profile_keeps(&cat, f, "all"));
}

#[test]
fn the_marks_of_the_position_finding() {
    let mut p = Program::new();
    let src = p.extern_callee("src.Get");
    let goer = p.declare("goer");
    let mut eb = FuncBuilder::new(goer, "goer");
    let x = eb.param(0, S);
    let go = p.extern_callee("go");
    eb.call(Disp::Static, static_call(go), false, &[x], &[]);
    eb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let cq = p.extern_callee("concat_q");
    let a = b.call(Disp::Static, static_call(cq), false, &[v], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(goer)),
        false,
        &[a],
        &[],
    );
    let t1 = p.extern_callee("trim1");
    let t2 = p.extern_callee("trim2");
    let p2 = b.call(Disp::Static, static_call(t2), false, &[v], &[S]).1[0];
    let p1 = b.call(Disp::Static, static_call(t1), false, &[p2], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(goer)),
        false,
        &[p1],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_POS, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let out = s.findings();
    let fs = flow::cli::findings_json(&p, &cat, &out);
    assert_eq!(fs.len(), 1, "one finding: {fs:#?}");
    let f = &fs[0];
    assert!(f.plain);
    assert!(f.position_ok, "the plain route sits at the start");
    assert!(f.value_types.is_empty());
    assert!(flow::cli::profile_keeps(&cat, f, "default"));
}

#[test]
fn fragment_only_route_is_marked_not_deleted() {
    // the FALSE twin: the only route sits after `#` (position fragment).
    // The finding exists (raw), is marked, and the default profile drops
    // it; the `all` profile keeps it.
    let mut p = Program::new();
    let src = p.extern_callee("src.Get");
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let cq = p.extern_callee("concat_q");
    let a = b.call(Disp::Static, static_call(cq), false, &[v], &[S]).1[0];
    let go = p.extern_callee("go");
    b.call(Disp::Static, static_call(go), false, &[a], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_POS, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let out = s.findings();
    let all = flow::cli::findings_json(&p, &cat, &out);
    assert_eq!(
        all.len(),
        1,
        "the raw output keeps the marked finding: {all:#?}"
    );
    let f = &all[0];
    assert!(f.plain, "no barrier type on the route");
    assert!(!f.position_ok, "no route of the finding sits at the start");
    assert!(flow::cli::profile_keeps(&cat, f, "all"));
    assert!(
        !flow::cli::profile_keeps(&cat, f, "default"),
        "the default profile drops a finding that passes no route"
    );
}

#[test]
fn profile_keep_typed_keeps_a_marked_class() {
    // the fragment-only shape with a catalog profile that names the
    // class: the profile keeps the marked finding, `default` drops it
    let mut p = Program::new();
    let src = p.extern_callee("src.Get");
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let cq = p.extern_callee("concat_q");
    let a = b.call(Disp::Static, static_call(cq), false, &[v], &[S]).1[0];
    let go = p.extern_callee("go");
    b.call(Disp::Static, static_call(go), false, &[a], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(
        r#"
kinds = ["url"]

[[class]]
name = "open_redirect"
accepts = ["url"]
requires_position = ["start"]

[[profile]]
name = "redirects"
keep_typed = ["open_redirect"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "url"

[[sink]]
callee = "go"
arg = 0
class = "open_redirect"

[[summary]]
callee = "concat_q"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
label = "fragment"
"#,
        &mut p,
    )
    .expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let out = s.findings();
    let fs = flow::cli::findings_json(&p, &cat, &out);
    assert_eq!(fs.len(), 1);
    let f = &fs[0];
    assert!(!flow::cli::profile_keeps(&cat, f, "default"));
    assert!(flow::cli::profile_keeps(&cat, f, "all"));
    assert!(flow::cli::profile_keeps(&cat, f, "redirects"));
}
