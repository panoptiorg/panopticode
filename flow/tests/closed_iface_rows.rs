//! Catalog rows on an interface method under closed dispatch.
//!
//! A closed interface call states every target it can reach; the frontend
//! leaves the interface-method stand-in out of the targets (by design). A
//! catalog row on the interface method still applies at the site: the
//! static callee of the site becomes a row-only candidate (rows apply, no
//! body is entered, no typed default runs). A closed site with no targets
//! cannot run; a row on its static callee still applies and the finding
//! carries the `unreachable_call` mark (the default profile drops it, `all`
//! keeps it). A site whose static callee has no row gets no extra
//! candidate. An open site is untouched: the stand-in sits in the targets
//! and matches the row as before.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::solve::{add_row_only_candidates, Solver};
use flow::{cli, ir, load, proto};
use prost::Message;
use std::path::PathBuf;

/// The sink row on the interface method and a summary row on the concrete
/// method (the concrete row is what suppresses the interface fallback of
/// `row_names` for the concrete candidate).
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

[[sink]]
callee = "(bag.Bagel).Send"
arg = 0
class = "sql"
accepts = ["remote"]

[[summary]]
callee = "(bag.Impl).Send"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;

/// The same catalog without the interface-method sink row.
const CAT_NO_IFACE: &str = r#"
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
callee = "(bag.Impl).Send"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;

struct Tables {
    strings: Vec<String>,
}

impl Tables {
    fn s(&mut self, text: &str) -> u32 {
        if let Some(i) = self.strings.iter().position(|s| s == text) {
            return i as u32;
        }
        self.strings.push(text.to_string());
        (self.strings.len() - 1) as u32
    }
}

/// One package whose `p.F` reads the source and passes the value to an
/// interface call of `(bag.Bagel).Send`. `closed` marks the site closed
/// (only read when the manifest states FACT_CLOSED_DISPATCH); `targets`
/// lists the callees of the site (the stand-in `(bag.Bagel).Send` itself
/// for the open site, the concrete method for the closed one, none for the
/// empty one).
fn pkg(closed: bool, targets: &[&str]) -> proto::FlowPackage {
    let mut t = Tables {
        strings: vec![String::new()],
    };
    let src = t.s("src.Get");
    let iface = t.s("(bag.Bagel).Send");
    let symbol = t.s("p.F");
    let file = t.s("p/f.go");
    let mut callees = vec![proto::Callee::default()];
    let mut target_idx = Vec::new();
    for (k, name) in targets.iter().enumerate() {
        let s = t.s(name);
        callees.push(proto::Callee {
            iid: format!("impl-{k}"),
            symbol: s,
            receiver_type: 0,
        });
        target_idx.push(callees.len() as u32 - 1);
    }
    let mut facts = vec![
        proto::FactKind::FactTypes as i32,
        proto::FactKind::FactResultComponents as i32,
        proto::FactKind::FactStoreLoad as i32,
        proto::FactKind::FactSame as i32,
        proto::FactKind::FactClears as i32,
        proto::FactKind::FactGuards as i32,
        proto::FactKind::FactConsts as i32,
        proto::FactKind::FactFuncRefs as i32,
        proto::FactKind::FactMapKeys as i32,
        proto::FactKind::FactGlobals as i32,
        proto::FactKind::FactFunctions as i32,
        proto::FactKind::FactCallTargets as i32,
        proto::FactKind::FactEndpoints as i32,
        proto::FactKind::FactStructPointers as i32,
        proto::FactKind::FactImplements as i32,
    ];
    if closed {
        facts.push(proto::FactKind::FactClosedDispatch as i32);
    }
    let nodes = vec![proto::Node {
        kind: proto::NodeKind::NodeResult as i32,
        index: 0,
        site: 0,
        type_class: proto::TypeClass::TypeString as i32,
        ..Default::default()
    }];
    let sites = vec![
        proto::Site {
            callee: src,
            results: vec![0],
            line: 3,
            ..Default::default()
        },
        proto::Site {
            dispatch: proto::Dispatch::Interface as i32,
            callee: iface,
            targets: target_idx,
            closed,
            args: vec![0],
            line: 4,
            ..Default::default()
        },
    ];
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
        consts: vec![String::new(), "k".into()],
        strings: t.strings,
        callees,
        functions: vec![proto::FlowFunction {
            iid: "f1".into(),
            symbol,
            file,
            line: 1,
            body: proto::BodyState::BodyAnalysed as i32,
            nodes,
            sites,
            ..Default::default()
        }],
        ..Default::default()
    }
}

fn repo(tag: &str, name: &str, p: proto::FlowPackage) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("flow-ciface-{tag}-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("p.pb"), p.encode_to_vec()).unwrap();
    d
}

fn write_cat(tag: &str, text: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flow-ciface-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("cat.toml");
    std::fs::write(&p, text).unwrap();
    p
}

/// Load the package, run the row-only fixup, solve. Returns the findings
/// and the program (the test reads the site's candidates from it).
fn run(tag: &str, cat_text: &str, p: proto::FlowPackage) -> (ir::Program, Vec<JFinding>) {
    let dir = repo(tag, "repo-a", p);
    let prog = load::load(&dir).expect("loads");
    let cat_path = write_cat(tag, cat_text);
    let cat_input = std::fs::read_to_string(&cat_path).unwrap();
    let mut empty = ir::Program::new();
    let cat = Catalog::parse(&cat_input, &mut empty).expect("catalog");
    let mut prog = prog;
    let _ = add_row_only_candidates(&mut prog, &cat);
    let mut s = Solver::<MinSets>::new(&prog, &cat);
    s.solve_all();
    let js = cli::findings_json(&prog, &cat, &s.findings());
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::remove_dir_all(cat_path.parent().unwrap());
    (prog, js)
}

/// A closed site with the one concrete target and a sink row on the
/// interface method: the row applies through the row-only candidate, the
/// finding stands at the tier the open site gives, and the call can run,
/// so no `unreachable_call` mark.
#[test]
fn a_closed_site_with_a_concrete_target_takes_the_interface_row() {
    let open_cat = pkg(false, &["(bag.Bagel).Send", "(bag.Impl).Send"]);
    let (_prog_o, js_o) = run("a-open", CAT, open_cat);
    assert_eq!(js_o.len(), 1, "{js_o:#?}");
    assert!(!js_o[0].unreachable_call, "{:#?}", js_o[0]);

    let (prog_c, js_c) = run("a-closed", CAT, pkg(true, &["(bag.Impl).Send"]));
    assert_eq!(js_c.len(), 1, "{js_c:#?}");
    assert_eq!(js_c[0].tier, js_o[0].tier, "{js_c:#?} vs {js_o:#?}");
    assert!(!js_c[0].unreachable_call, "{:#?}", js_c[0]);
    assert!(
        js_c[0].sink_callees.iter().any(|c| c.contains("bag.Bagel")),
        "the interface method's row fired: {:#?}",
        js_c[0].sink_callees
    );
    // the row-only candidate sits at the site
    let site = &prog_c.funcs[0].sites[1];
    assert!(site.row_only && !site.unreachable, "{site:#?}");
    assert_eq!(site.candidates.len(), 2, "{site:#?}");
}

/// A closed site whose static callee has no row: no extra candidate,
/// and the concrete candidate keeps its own behaviour (no default).
#[test]
fn a_closed_site_without_a_row_on_the_interface_gets_no_candidate() {
    let (prog, js) = run("b", CAT_NO_IFACE, pkg(true, &["(bag.Impl).Send"]));
    assert_eq!(js.len(), 0, "{js:#?}");
    let site = &prog.funcs[0].sites[1];
    assert!(!site.row_only, "{site:#?}");
    assert_eq!(site.candidates.len(), 1, "{site:#?}");
}

/// A closed site with empty targets and a row on the interface method:
/// the finding exists, carries `unreachable_call`, the default profile
/// drops it and `all` keeps it.
#[test]
fn a_closed_site_with_no_targets_marks_the_finding_unreachable() {
    let (prog, js) = run("c", CAT, pkg(true, &[]));
    assert_eq!(js.len(), 1, "{js:#?}");
    assert!(js[0].unreachable_call, "{:#?}", js[0]);
    assert!(
        !cli::profile_keeps(&make_cat(), &js[0], "default"),
        "{:#?}",
        js[0]
    );
    assert!(cli::profile_keeps(&make_cat(), &js[0], "all"));
    let site = &prog.funcs[0].sites[1];
    assert!(site.row_only && site.unreachable, "{site:#?}");
}

/// The open site is unchanged: the stand-in sits in the targets, the
/// row matches it, no mark.
#[test]
fn an_open_site_keeps_the_stand_in_row() {
    let (_prog, js) = run(
        "d",
        CAT,
        pkg(false, &["(bag.Bagel).Send", "(bag.Impl).Send"]),
    );
    assert_eq!(js.len(), 1, "{js:#?}");
    assert!(!js[0].unreachable_call, "{:#?}", js[0]);
}

fn make_cat() -> Catalog {
    let mut empty = ir::Program::new();
    Catalog::parse(CAT, &mut empty).expect("catalog")
}
