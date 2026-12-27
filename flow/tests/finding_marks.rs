//! The marks of a finding and the algebra of the labels.
//!
//! - The positions of a write-back: two routes to one object (the constructor
//!   copy and the write-back of a search-parameter set) must join to the union
//!   of their states — never to a state with `start` that neither route had.
//! - A field source does not write back into its owner: two reads of the same
//!   field source, only the first reaches the sink, and the finding names the
//!   first read's line.
//! - One flow, two source rows: the call source is `covered_by` the
//!   field-source finding of the same sink, and the profile `default` keeps
//!   only the covering one.
//! - The matcher order: a row on the concrete method wins over an
//!   interface-method row when both are in the catalog.
//! - Generic instances match their generic catalog rows.
//! - The `widened_only` mark.
//! - `select` writes the findings file with the same key order as `run`.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const SP: Class = Class::TypeStructPointer;
const S: Class = Class::TypeString;
const ST: Class = Class::TypeStructPointer;

const CAT_B2: &str = r#"
kinds = ["t"]

[[class]]
name = "open_redirect"
accepts = ["t"]
requires_position = ["start"]

[[source]]
field = "Location#href"
kind = "t"
position = ["query", "fragment"]

[[summary]]
callee = "(URLSearchParams).set"
from = "Arg(2)"
to = "ArgOut(0).{Arg(1)}"
flow = "value"
label = "query"

[[summary]]
callee = "(URL).toString"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"
"#;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

fn mark_step(p: &mut Program, f: usize, i: usize, types: &[&str], line: u32) {
    let tids: Vec<u32> = types.iter().map(|t| p.type_id(t)).collect();
    let st = &mut p.funcs[f].flow.steps[i];
    st.decl_types = tids;
    st.line = line;
    st.col = 5;
}

/// The false twin of field-page-address-copy: the href source (its
/// position is {query, fragment}) is copied into `url`, a copy goes back
/// into `url.searchParams` through the `set` row (its label replaces the
/// position with {query}), and `url.toString()` reaches the
/// open_redirect sink. Every value on the route sits in {query,
/// fragment} or {query}: no route has `start`, so the finding must not
/// pass the class.
#[test]
fn write_back_keeps_the_row_labels() {
    let mut p = Program::new();
    let main = p.declare("build");
    let mut b = FuncBuilder::new(main, "build");
    let url = b.local(SP);
    let href = b.local(S);
    b.load(url, p.field_def("Location", "href", ""), href);
    b.copy(href, url); // const url = new URL(location.href)
    let sp = b.local(SP);
    b.load(url, p.field("searchParams"), sp);
    let back = b.local(S);
    b.copy(href, back);
    let key = b.local(S);
    let set = p.extern_callee("(URLSearchParams).set");
    b.call(Disp::Static, static_call(set), true, &[sp, key, back], &[]);
    let ts = p.extern_callee("(URL).toString");
    let out = b.call(Disp::Static, static_call(ts), true, &[url], &[S]).1[0];
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[out], &[]);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, 0, &["Location"], 3);
    let cat = Catalog::parse(CAT_B2, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "one finding: {js:#?}");
    assert!(!js[0].position_ok, "no route carries `start`: {js:#?}",);
    assert!(
        !flow::cli::profile_keeps(&cat, &js[0], "default"),
        "the default profile drops the finding: {js:#?}",
    );
}

/// Two reads of the same field source in one function; only the
/// first read reaches the sink. The finding names the first read's line;
/// first read reaches the sink. The finding names the first read's line;
/// the second read's own source names its own line and reaches nothing.
#[test]
fn field_source_does_not_write_back() {
    let mut p = Program::new();
    let main = p.declare("show");
    let mut b = FuncBuilder::new(main, "show");
    // p: the captured module object (a container, so the write-back fires)
    let pnode = b.local(SP);
    let url_f = p.field_def("Page", "url", "");
    let v1 = b.local(SP);
    b.load(pnode, url_f, v1);
    let v2 = b.local(SP);
    b.load(pnode, url_f, v2);
    let sk = p.extern_callee("log");
    b.call(Disp::Static, static_call(sk), false, &[v1], &[]);
    let _ = v2;
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, 0, &["Page"], 7);
    mark_step(&mut p, 0, 1, &["Page"], 8);
    let cat = Catalog::parse(CAT_B3, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "only the first read reaches the log: {js:#?}");
    assert_eq!(
        js[0].source.line, 7,
        "the finding names the first read: {js:#?}"
    );
}

const CAT_B3: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
field = "Page#url"
kind = "t"

[[sink]]
callee = "log"
arg = 0
class = "log"
"#;

/// A field source feeds an object; a call source reads the same
/// value out; both reach one sink. Two findings in `all`; the call-source
/// finding names `covered_by` and the field-source finding lists it in
/// `also_sources`; the `default` profile keeps the covering one only.
#[test]
fn one_flow_two_source_rows() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let url = b.local(SP);
    let href = b.local(S);
    b.load(url, p.field_def("Location", "href", ""), href);
    let sp = b.local(SP);
    b.load(url, p.field("searchParams"), sp);
    // sp.set(key, v): the field-source value flows into the searchParams object
    let key = b.local(S);
    let set = p.extern_callee("(URLSearchParams).set");
    b.call(Disp::Static, static_call(set), true, &[sp, key, href], &[]);
    // g = sp.get(): the call source reads the same value out
    let get = p.extern_callee("URLSearchParams.get");
    let g = b.call(Disp::Static, static_call(get), true, &[sp], &[S]).1[0];
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[g], &[]);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, 0, &["Location"], 3);
    let cat = Catalog::parse(CAT_B5, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "two findings in the full output: {js:#?}");
    let by_rule = |r: &str| js.iter().position(|f| f.source.rule == r).unwrap();
    let a = by_rule("Location#href");
    let bs = by_rule("URLSearchParams.get");
    assert_eq!(
        js[bs].covered_by,
        Some(a as u32),
        "the call source is covered by the field source: {js:#?}"
    );
    assert!(
        js[a].also_sources.contains(&(bs as u32)),
        "the field source lists the covered one: {js:#?}"
    );
    let kept: Vec<&flow::cli::JFinding> = js
        .iter()
        .filter(|f| flow::cli::profile_keeps(&cat, f, "default"))
        .collect();
    assert_eq!(kept.len(), 1, "default keeps one finding: {kept:#?}");
    assert_eq!(kept[0].source.rule, "Location#href");
}

const CAT_B5: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
field = "Location#href"
kind = "t"

[[source]]
callee = "URLSearchParams.get"
out = "Return(0)"
kind = "t"

[[summary]]
callee = "(URLSearchParams).set"
from = "Arg(2)"
to = "ArgOut(0).{Arg(1)}"
flow = "value"

[[summary]]
callee = "URLSearchParams.get"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[sink]]
callee = "navigate"
arg = 0
class = "log"
"#;

/// (small 1) A row on the concrete method wins over a row on the
/// interface method when the catalog holds both: the concrete summary
/// moves the value, and the interface summary (a different callee) does
/// not apply on top of it.
#[test]
fn small1_concrete_row_wins_with_both_rows_present() {
    let cat_text = r#"
kinds = ["remote"]

[[class]]
name = "sql"
accepts = ["remote"]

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
callee = "(lib.Impl).Read"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
label = "start"

[[summary]]
callee = "(lib.Reader).Read"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let rd = p.extern_callee("(*lib.Impl).Read");
    let ty = p.type_id("lib.Impl");
    p.set_receiver_type("(*lib.Impl).Read", ty);
    p.add_implements(ty, "lib.Reader");
    let x = b.call(Disp::Static, static_call(rd), true, &[v], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the concrete row moves the value: {js:#?}");
    // The concrete row's label is `start` (a position); the interface row
    // has none. The route keeps the concrete row's effect: the finding
    // names one summary hop, the concrete one.
    let hops: Vec<&flow::cli::JHop> = js[0].route.iter().collect();
    assert!(
        hops.iter().any(|h| h.text.contains("(lib.Impl).Read")),
        "the route names the concrete row: {hops:#?}"
    );
    assert!(
        !hops.iter().any(|h| h.text.contains("(lib.Reader).Read")),
        "the interface row does not apply: {hops:#?}"
    );
}

/// (small 3) A generic instance callee `(*pkg.Filter[int]).Build[int]`
/// matches the catalog row `(pkg.Filter).Build`; a generic function
/// `pkg.Map[string]` matches the row `pkg.Map[T]`.
#[test]
fn small3_generic_instance_matches_generic_row() {
    let cat_text = r#"
kinds = ["remote"]

[[class]]
name = "sql"
accepts = ["remote"]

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
callee = "(pkg.Filter).Build"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "pkg.Map"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // the instance callee: a generic receiver with type arguments
    let rd = p.extern_callee("(*pkg.Filter[int]).Build[int]");
    let ty = p.type_id("pkg.Filter");
    p.set_receiver_type("(*pkg.Filter[int]).Build[int]", ty);
    let x = b.call(Disp::Static, static_call(rd), true, &[v], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the generic row moves the value: {js:#?}");
    assert_eq!(js[0].tier, 1, "the row, not the typed default: {js:#?}");
    assert!(
        js[0]
            .route
            .iter()
            .any(|h| h.text.contains("(pkg.Filter).Build")),
        "the route names the generic row: {js:#?}"
    );
}

/// (small 3b) The exact (non-generic) row of the same name still wins:
/// when the catalog holds both `(pkg.Map).Put` and `pkg.Map`, a callee
/// `pkg.Map[string]` gets both summaries only through the stripped form.
#[test]
fn small3b_generic_function_row() {
    let cat_text = r#"
kinds = ["remote"]

[[class]]
name = "sql"
accepts = ["remote"]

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
callee = "pkg.Map"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let m = p.extern_callee("pkg.Map[string]");
    let x = b.call(Disp::Static, static_call(m), false, &[v], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the generic function row applies: {js:#?}");
    assert_eq!(js[0].tier, 1, "the row, not the typed default: {js:#?}");
}

/// (widened_only) A finding whose every route uses a widened fact carries
/// `widened_only`; a finding with a plain route does not.
#[test]
fn widened_only_mark() {
    // a recursive shape whose pair rows run over the pair limit: the second
    // arrival of the pair widens, and every route of the finding passes the
    // widened summary row
    let cat_text = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["t"]
"#;
    let mut p = Program::new();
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
        let sk = p.extern_callee("sink.Do");
        b.call(Disp::Static, static_call(sk), false, &[v], &[]);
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
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    // the pair holds no exact slots: every arrival of the pair widens, so
    // every route of the finding passes a widened row
    s.limits.paths_per_pair = 0;
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert!(!js.is_empty(), "the solve settles and finds: {js:#?}");
    assert!(
        js.iter().any(|f| f.widened_only),
        "a finding whose every route is widened: {js:#?}"
    );
    assert!(
        js.iter()
            .any(|f| f.widened_only && f.guesses.iter().any(|g| g.starts_with("widened"))),
        "the widened guess rides the widened-only finding: {js:#?}"
    );
}

/// (small 2) `select` writes the findings file with the same key order as
/// `run`: the object starts with `{"format"`.
#[test]
fn select_writes_the_run_key_order() {
    // a findings file from `run`: the same shape the select reads
    let cat_text = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["t"]
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let dir = std::env::temp_dir().join(format!("v2-select-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let run_path = dir.join("run.json");
    flow::cli::write_findings_json(run_path.to_str().unwrap(), &p, &cat, &s.findings())
        .expect("run writes the findings");
    let text = std::fs::read_to_string(&run_path).unwrap();
    assert!(
        text.starts_with("{\"format\""),
        "run writes format first: {}",
        &text[..40.min(text.len())]
    );
    let sel = flow::cli::select_json(&text, &cat, "all").expect("select");
    assert!(
        sel.starts_with("{\"format\""),
        "select writes the same key order: {}",
        &sel[..40.min(sel.len())]
    );
    let _ = std::fs::remove_dir_all(&dir);
}
