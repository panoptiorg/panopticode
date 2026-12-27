//! Label-only field rows: `[[field_label]] field = "<Type>#<prop>",
//! label = "<name>"`. At a matching LOAD (the same match as a field
//! source: field content, decl_types holds the type) the loaded value
//! gets the label effect — a position name REPLACES the position set, a
//! type label adds a simple label. No kind is added: the row is not a
//! source. Shape from the TS twin field-url-pathname (read only):
//! `navigate(new URL(location.href).pathname)` — the pathname of a page
//! address labelled {query, fragment} can still start a URL.
//!
//! One more test pins that a callee with a `[[source]]` row AND a
//! `[[summary]]` row labelled `start` applies both at the call.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::check::Report;
use flow::ir::*;
use flow::proto::DeriveHow;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "open_redirect"
accepts = ["t"]
requires_position = ["start"]

[[source]]
field = "Location#href"
kind = "t"
position = ["query", "fragment"]

[[field_label]]
field = "URL#pathname"
label = "start"

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"
"#;

/// The same catalog without the field label row.
const CAT_NO_LABEL: &str = r#"
kinds = ["t"]

[[class]]
name = "open_redirect"
accepts = ["t"]
requires_position = ["start"]

[[source]]
field = "Location#href"
kind = "t"
position = ["query", "fragment"]

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"
"#;

/// The twin: load href (a source, {query, fragment}), build a URL object
/// from it, load `URL#<prop>` declared on `decl`, navigate.
fn build(with_row: bool, prop: &str, decl: &str) -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let href = b.local(Class::TypeString);
    b.load(loc, p.field_def("Location", "href", ""), href);
    // the URL object: a conversion of the page address
    let url = b.local(Class::TypeStruct);
    b.derive(href, url, DeriveHow::DeriveConvert);
    let part = b.local(Class::TypeString);
    b.load(url, p.field_def("URL", prop, ""), part);
    let nv = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(nv), false, &[part], &[]);
    b.finish(&mut p);
    p.seal();
    let loc_id = p.type_id("Location");
    let url_id = p.type_id("URL");
    let decl_id = p.type_id(decl);
    let steps = &mut p.funcs[0].flow.steps;
    steps[0].decl_types = vec![loc_id];
    steps[0].line = 3;
    steps[2].decl_types = vec![decl_id];
    steps[2].line = 5;
    let _ = url_id;
    let cat = Catalog::parse(if with_row { CAT } else { CAT_NO_LABEL }, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The labeled pathname load fixes the start: the open_redirect finding
/// stands, and check-routes accepts the route (a hop through such a load
/// is an ordinary load step).
#[test]
fn a_the_labeled_pathname_gives_the_start() {
    let (p, cat) = build(true, "pathname", "URL");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the pathname can start a URL: {js:#?}");
    let rep: Report = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "the route passes: {:?}",
        rep.failures
    );
}

/// Without the row the object's labels pass the load: no start, the
/// open_redirect cut ends it.
#[test]
fn without_the_row_the_labels_pass_the_load() {
    let (p, cat) = build(false, "pathname", "URL");
    // The value keeps {query, fragment}: the finding stays, marked.
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding is kept, not deleted");
    assert!(js[0].plain);
    assert!(!js[0].position_ok, "the start position never arrives");
    assert!(!flow::cli::profile_keeps(&cat, &js[0], "default"));
}

/// A load of another property: no label, no change.
#[test]
fn another_property_is_unchanged() {
    let (p, cat) = build(true, "search", "URL");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "no row for URL#search, so marked");
    assert!(!js[0].position_ok);
}

/// The row names URL: a load declared on another type does not match.
#[test]
fn another_decl_type_is_unchanged() {
    let (p, cat) = build(true, "pathname", "Location");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the row names URL, not Location: marked");
    assert!(!js[0].position_ok);
}

/// Empty decl_types never matches.
#[test]
fn empty_decl_types_is_unchanged() {
    let (mut p, cat) = build(true, "pathname", "URL");
    p.funcs[0].flow.steps[2].decl_types.clear();
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "no decl types, no label: marked");
    assert!(!js[0].position_ok);
}

/// The applied rows are counted under their spec.
#[test]
fn the_stat_counts_per_row() {
    let (p, cat) = build(true, "pathname", "URL");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    s.findings();
    assert_eq!(
        s.stats.field_labels_applied.get("URL#pathname"),
        Some(&1),
        "the label row applied once: {:#?}",
        s.stats.field_labels_applied
    );
}

/// A type label (not a position name) adds a simple label: a value
/// through the labeled load carries it, like a summary label.
#[test]
fn a_type_label_adds_the_simple_label() {
    const CAT2: &str = r#"
kinds = ["t"]

[[class]]
name = "c"
accepts = ["t"]
barrier_types = ["tagged"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[field_label]]
field = "Box#item"
label = "tagged"

[[sink]]
callee = "sqlq"
arg = 0
class = "c"

[[sink]]
callee = "log"
arg = 0
class = "log"
accepts = ["t"]
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b
        .call(
            Disp::Static,
            static_call(src),
            false,
            &[],
            &[Class::TypeStruct],
        )
        .1[0];
    let w = b.local(Class::TypeString);
    b.load(v, p.field_def("Box", "item", ""), w);
    let lg = p.extern_callee("log");
    b.call(Disp::Static, static_call(lg), false, &[w], &[]);
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    p.funcs[0].flow.steps[0].decl_types = vec![p.type_id("Box")];
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    // the log sink keeps the finding; the sqlq sink is marked by the
    // barrier label `tagged`, not deleted
    assert_eq!(fs.len(), 2, "log stands, sqlq is marked: {fs:#?}");
    let log = fs.iter().find(|f| f.sink.rule == "log").expect("log");
    // the log class has no barrier list: the labelled value still passes it
    assert!(flow::cli::profile_keeps(&cat, log, "default"));
    assert!(log.value_types.is_empty());
    let sql = fs.iter().find(|f| f.sink.rule == "sqlq").expect("sqlq");
    assert!(!sql.plain, "the tagged label marks the sqlq finding");
    assert_eq!(sql.value_types, vec!["tagged".to_string()]);
    assert!(!flow::cli::profile_keeps(&cat, sql, "default"));
}

/// One callee with a source row AND a summary row labelled `start`:
/// both apply at the call — the result carries the source kind, and a
/// tainted argument reaches the result with {start}.
#[test]
fn source_and_summary_apply_together() {
    const CAT2: &str = r#"
kinds = ["t"]

[[class]]
name = "open_redirect"
accepts = ["t"]
requires_position = ["start"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[source]]
callee = "dual.Get"
out = "Return(0)"
kind = "t"

[[summary]]
callee = "dual.Get"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
label = "start"

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"

[[sink]]
callee = "log"
arg = 0
class = "log"
accepts = ["t"]
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let x = b
        .call(
            Disp::Static,
            static_call(src),
            false,
            &[],
            &[Class::TypeString],
        )
        .1[0];
    let dual = p.extern_callee("dual.Get");
    let r = b
        .call(
            Disp::Static,
            static_call(dual),
            false,
            &[x],
            &[Class::TypeString],
        )
        .1[0];
    let nv = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(nv), false, &[r], &[]);
    let lg = p.extern_callee("log");
    b.call(Disp::Static, static_call(lg), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    // Four findings: both source rules (dual.Get is itself a source) x
    // both sinks. The src.Get -> navigate finding is the one that pins
    // the summary's start label: without it the chain from src.Get (no
    // position) would be cut by the open_redirect class.
    assert_eq!(js.len(), 4, "both rows apply at the call: {js:#?}");
    assert!(
        js.iter()
            .any(|f| f.source.rule == "src.Get" && f.sink.rule == "navigate"),
        "the argument's taint reaches the result with {{start}}: {js:#?}"
    );
    assert!(
        js.iter()
            .any(|f| f.source.rule == "src.Get" && f.sink.rule == "log"),
        "the result carries the source kind: {js:#?}"
    );
    let rep: Report = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "all routes pass: {:?}",
        rep.failures
    );
}
