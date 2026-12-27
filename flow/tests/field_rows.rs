//! Field (property) source and sink rows: a LOAD step of a declared
//! property whose `decl_types` hold the row's type is a source, a STORE
//! step the same way is a sink. A row has `field` or `callee`, never
//! both. The route shows the field hop (`load T#p` / `store T#q`), and
//! check-routes verifies it against the step.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::check::Report;
use flow::ir::*;
use flow::proto::{self};
use flow::solve::Solver;
use prost::Message as _;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "open_redirect"
accepts = ["t"]
requires_position = ["start"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
field = "Location#href"
kind = "t"
position = ["query", "fragment"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[source]]
field = "Location#pathname"
kind = "t"

[[source]]
field = "Location#search"
kind = "t"

[[sink]]
callee = "log"
arg = 0
class = "log"

[[sink]]
field = "Location#href"
class = "open_redirect"
accepts = ["t"]
"#;

const LOC: &str = "Location";
const HREF: &str = "href";

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// Set the decl types and the position of the step `i` of function 0.
fn mark_step(p: &mut Program, i: usize, types: &[&str], line: u32) {
    let tids: Vec<u32> = types.iter().map(|t| p.type_id(t)).collect();
    let st = &mut p.funcs[0].flow.steps[i];
    st.decl_types = tids;
    st.line = line;
    st.col = 5;
}

/// A field source feeds a call sink: the loaded value is tainted and the
/// route starts with the `load` hop of the row.
#[test]
fn a_field_source_to_call_sink() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, HREF, ""), v);
    let lg = p.extern_callee("log");
    b.call(Disp::Static, static_call(lg), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 7);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "one finding: {js:#?}");
    let first = &js[0].route[0];
    assert_eq!(first.kind, "model");
    assert_eq!(first.rule_kind, "source");
    assert_eq!(first.text, "load Location#href");
    assert_eq!(first.line, 7, "the source position is the step's line");
    assert_eq!(
        js[0].source.line, 7,
        "the finding points at the property read"
    );
    assert_eq!(js[0].source.rule, "Location#href");
}

/// A call source stored into a declared property is checked deep at the
/// field sink.
#[test]
fn call_source_to_field_sink() {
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
            &[Class::TypeString],
        )
        .1[0];
    let loc = b.local(Class::TypeStruct);
    b.store(v, p.field_def(LOC, HREF, ""), loc);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 9);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "one finding: {js:#?}");
    let last = js[0].route.last().unwrap();
    assert_eq!(last.kind, "model");
    assert_eq!(last.rule_kind, "sink");
    assert_eq!(last.text, "store Location#href");
    assert_eq!(last.line, 9);
    assert_eq!(js[0].sink.class, "open_redirect");
    let rep: Report = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "the route passes: {:?}",
        rep.failures
    );
}

/// A field source into a field sink: both hops are field hops.
#[test]
fn field_source_to_field_sink() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, "search", ""), v);
    let loc2 = b.local(Class::TypeStruct);
    b.store(v, p.field_def(LOC, HREF, ""), loc2);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 3);
    mark_step(&mut p, 1, &[LOC], 4);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "one finding: {js:#?}");
    assert_eq!(js[0].route[0].text, "load Location#search");
    assert_eq!(js[0].route.last().unwrap().text, "store Location#href");
    let rep: Report = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "the route passes: {:?}",
        rep.failures
    );
}

/// The same property with another decl type is no source: the row names
/// its declaring type.
#[test]
fn another_decl_type_does_not_match() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, HREF, ""), v);
    let lg = p.extern_callee("log");
    b.call(Disp::Static, static_call(lg), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &["XMLHttpRequest"], 7);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert!(
        findings(&p, &cat).is_empty(),
        "the row names Location, the step reads XMLHttpRequest"
    );
}

/// Empty `decl_types` matches nothing (an untyped read).
#[test]
fn empty_decl_types_does_not_match() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, HREF, ""), v);
    let lg = p.extern_callee("log");
    b.call(Disp::Static, static_call(lg), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[], 7);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert!(findings(&p, &cat).is_empty(), "no decl types, no source");
}

/// A deep-tainted value taints a read of any of its fields, with no row
/// for that field: the source taints the whole loaded value.
#[test]
fn a_field_of_a_tainted_object_is_tainted() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, HREF, ""), v);
    // a field of the loaded value: no row for it
    let w = b.local(Class::TypeString);
    b.load(v, p.field_def("Page", "body", ""), w);
    let lg = p.extern_callee("log");
    b.call(Disp::Static, static_call(lg), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 7);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the field read carries the taint: {js:#?}");
}

/// `path` names the part of the loaded value that comes from outside, for example
/// the body of a request and not its context. A run that follows only requests
/// keeps the row when it says `request = true`.
#[test]
fn a_part_of_the_loaded_value() {
    let load = |field: &str, request: bool, only_requests: bool| {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let loc = b.local(Class::TypeStruct);
        let page = b.local(Class::TypeStructPointer);
        b.load(loc, p.field_def(LOC, "page", ""), page);
        let part = b.local(Class::TypeString);
        b.load(page, p.field_def("Page", field, ""), part);
        let log = p.extern_callee("log");
        b.call(Disp::Static, static_call(log), false, &[part], &[]);
        b.finish(&mut p);
        p.seal();
        mark_step(&mut p, 0, &[LOC], 7);
        let row = format!(
            "\n[[source]]\nfield = \"Location#page\"\npath = \"<Page#body>\"\nkind = \"t\"\nrequest = {request}\n"
        );
        let mut cat = Catalog::parse(&format!("{CAT}{row}"), &mut p).expect("catalog");
        if only_requests {
            cat.keep_requests();
        }
        findings(&p, &cat).len()
    };
    assert_eq!(load("body", true, false), 1);
    assert_eq!(load("context", true, false), 0);
    assert_eq!(load("body", true, true), 1);
    assert_eq!(load("body", false, true), 0);
}

/// A row with `field` and `callee` together does not load.
#[test]
fn field_and_callee_together_is_a_load_error() {
    let mut p = Program::new();
    p.declare("main");
    p.seal();
    let cat = format!(
        "{}\n[[source]]\nfield = \"Location#href\"\ncallee = \"src.Get\"\nout = \"Return(0)\"\nkind = \"t\"\n",
        CAT
    );
    assert!(Catalog::parse(&cat, &mut p).is_err(), "field and callee");
    let cat = format!(
        "{}\n[[sink]]\nfield = \"Location#href\"\ncallee = \"log\"\narg = 0\nclass = \"log\"\n",
        CAT
    );
    assert!(
        Catalog::parse(&cat, &mut p).is_err(),
        "field and callee on a sink"
    );
}

/// check-routes verifies a field hop against the step: a hop that points
/// at a step of the same property with another decl type fails, and names
/// the reason.
#[test]
fn the_checker_fails_a_field_hop_with_a_wrong_type() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, HREF, ""), v);
    // a second read of the same property, declared on another type
    let loc2 = b.local(Class::TypeStruct);
    let w = b.local(Class::TypeString);
    b.load(loc2, p.field_def(LOC, HREF, ""), w);
    let lg = p.extern_callee("log");
    b.call(Disp::Static, static_call(lg), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 7);
    mark_step(&mut p, 1, &["XMLHttpRequest"], 8);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the Location read is the source: {js:#?}");
    // hand-break the route: the source hop now names the other read
    js[0].route[0].step = Some(1);
    let rep: Report = flow::check::check_routes(&p, &cat, &js);
    assert!(
        !rep.failures.is_empty(),
        "the wrong type must fail: {:?}",
        rep.failures
    );
    assert!(
        rep.failures[0].reason.contains("XMLHttpRequest"),
        "the reason names the type: {:?}",
        rep.failures[0]
    );
}

/// The page-address sources sit after the URL start ({query, fragment}):
/// a fragment concat cannot open_redirect, while a pathname or a search
/// keeps the start and does.
#[test]
fn page_address_positions() {
    // href + '#x' -> redirect sink: no finding (the value lost the start)
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, HREF, ""), v);
    let x = b.local(Class::TypeString);
    b.concat_part(&mut p, v, x, 1, "#", true);
    let loc2 = b.local(Class::TypeStruct);
    b.store(x, p.field_def(LOC, HREF, ""), loc2);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 7);
    mark_step(&mut p, 2, &[LOC], 9);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    // the finding is kept, marked: a fragment of the page address is not
    // the start
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "kept, not deleted: {js:#?}");
    assert!(js[0].plain);
    assert!(!js[0].position_ok);
    assert!(!flow::cli::profile_keeps(&cat, &js[0], "default"));

    // pathname -> redirect sink: a finding (the value holds the start)
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, "pathname", ""), v);
    let loc2 = b.local(Class::TypeStruct);
    b.store(v, p.field_def(LOC, HREF, ""), loc2);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 7);
    mark_step(&mut p, 1, &[LOC], 8);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert_eq!(
        findings(&p, &cat).len(),
        1,
        "a pathname is attacker text at the start"
    );

    // search -> redirect sink: a finding too
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, "search", ""), v);
    let loc2 = b.local(Class::TypeStruct);
    b.store(v, p.field_def(LOC, HREF, ""), loc2);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 7);
    mark_step(&mut p, 1, &[LOC], 8);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert_eq!(
        findings(&p, &cat).len(),
        1,
        "a search is attacker text at the start"
    );
}

/// A package whose manifest lacks FACT_DECL_TYPES cannot match a field
/// row: the loader counts it under `packages_without_decl_types`.
#[test]
fn a_package_without_decl_types_is_counted() {
    fn pkg(facts: Vec<i32>) -> proto::FlowPackage {
        let mut f = proto::FlowFunction {
            iid: "0a".into(),
            symbol: 1,
            file: 2,
            line: 1,
            body: proto::BodyState::BodyAnalysed as i32,
            ..Default::default()
        };
        f.nodes.push(proto::Node::default());
        f.nodes.push(proto::Node {
            kind: proto::NodeKind::NodeLocal as i32,
            ..Default::default()
        });
        f.steps.push(proto::Step {
            from: 0,
            to: 1,
            op: proto::Op::Load as i32,
            content: Some(flow::ir::proto_content(Content::field(1))),
            decl_types: vec![],
            ..Default::default()
        });
        proto::FlowPackage {
            manifest: Some(proto::Manifest {
                language: None,
                schema_version: 1,
                frontend: "test".into(),
                frontend_version: "0".into(),
                facts,
            }),
            package: "p".into(),
            types: vec![String::new()],
            fields: vec![
                proto::FieldDef {
                    owner_type: 0,
                    r#type: 0,
                    name: String::new(),
                    wire: String::new(),
                    loops: false,
                },
                proto::FieldDef {
                    owner_type: 0,
                    r#type: 0,
                    name: "href".into(),
                    wire: String::new(),
                    loops: false,
                },
            ],
            consts: vec![String::new()],
            strings: vec![String::new(), "p.F".into(), "p/f.go".into()],
            functions: vec![f],
            ..Default::default()
        }
    }
    let with = pkg((1..=17).collect());
    let without = pkg((1..=15).collect());
    for (tag, p_, want) in [("pf-with", with, 0), ("pf-without", without, 1)] {
        let d = std::env::temp_dir().join(format!("flow-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        std::fs::write(d.join("p.pb"), p_.encode_to_vec()).unwrap();
        let prog = flow::load::load(&d).expect("the package loads");
        let _ = std::fs::remove_dir_all(&d);
        assert_eq!(
            prog.packages_without_decl_types, want,
            "{tag}: the count of packages without FACT_DECL_TYPES"
        );
    }
}

/// The row counts: a matched row is counted under its spec, the made
/// sources and the sink hits too.
#[test]
fn the_field_stats_are_counted() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let loc = b.local(Class::TypeStruct);
    let v = b.local(Class::TypeString);
    b.load(loc, p.field_def(LOC, HREF, ""), v);
    let loc2 = b.local(Class::TypeStruct);
    b.store(v, p.field_def(LOC, HREF, ""), loc2);
    b.finish(&mut p);
    p.seal();
    mark_step(&mut p, 0, &[LOC], 7);
    mark_step(&mut p, 1, &[LOC], 8);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    assert_eq!(
        s.stats.field_rows_matched.get("source Location#href"),
        Some(&1),
        "the source row matched once"
    );
    assert_eq!(
        s.stats.field_rows_matched.get("sink Location#href"),
        Some(&1),
        "the sink row matched once"
    );
    assert_eq!(s.stats.field_sources_made, 1);
    assert!(s.stats.field_sink_hits >= 1, "the field sink fired");
}
