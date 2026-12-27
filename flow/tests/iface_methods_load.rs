//! FACT_IFACE_METHODS (27): the loader accepts the fact, does not read the
//! iface_methods table, and the findings of a package that states it equal
//! the findings of the same package without the fact and the table.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::proto;
use flow::solve::Solver;
use prost::Message;

const CAT: &str = r#"
kinds = ["t"]

[[source]]
endpoint = "http"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["t"]
"#;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flow-ifacemethods-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn manifest(facts: Vec<i32>) -> proto::Manifest {
    proto::Manifest {
        language: None,
        schema_version: 1,
        frontend: "test".into(),
        frontend_version: "0".into(),
        facts,
    }
}

/// A package with one analysed function: the entry parameter is an http
/// endpoint source and flows into a call of `sink.Do` (no targets, so the
/// extern fallback of its own site stands). `with_fact` states
/// FACT_IFACE_METHODS and carries one iface_methods entry; without it the
/// same package states nothing about method sets.
fn package(with_fact: bool) -> proto::FlowPackage {
    let strings = vec![
        String::new(),
        "p.main".into(),
        "p/m.go".into(),
        "sink.Do".into(),
        "http".into(),
        "p.Iface.ToSql() (string, []any, error)".into(),
    ];
    let mut f = proto::FlowFunction {
        iid: "0a".into(),
        symbol: 1,
        file: 2,
        line: 1,
        body: proto::BodyState::BodyAnalysed as i32,
        ..Default::default()
    };
    // node 0: the entry parameter (the source)
    f.nodes.push(proto::Node {
        kind: proto::NodeKind::NodeParam as i32,
        index: 0,
        ..Default::default()
    });
    f.endpoints.push(proto::Endpoint {
        kind: 4, // "http"
        params: vec![0],
        ..Default::default()
    });
    f.sites.push(proto::Site {
        cgf_site: 0,
        kind: proto::SiteKind::SiteCall as i32,
        dispatch: proto::Dispatch::Static as i32,
        callee: 3, // "sink.Do"
        args: vec![0],
        ..Default::default()
    });
    let mut facts: Vec<i32> = (1..=15).collect();
    let mut iface_methods = Vec::new();
    if with_fact {
        facts.push(proto::FactKind::FactIfaceMethods as i32);
        iface_methods.push(proto::IfaceMethods {
            r#type: 1, // "p.Iface"
            methods: vec![5],
        });
    }
    proto::FlowPackage {
        manifest: Some(manifest(facts)),
        package: "p".into(),
        types: vec![String::new(), "p.Iface".into()],
        consts: vec![String::new()],
        strings,
        iface_methods,
        functions: vec![f],
        ..Default::default()
    }
}

fn run(with_fact: bool) -> Vec<flow::cli::JFinding> {
    // one tag for both runs: the loader takes the repo id from the
    // directory name, and the findings carry it
    let d = temp_dir("fact");
    std::fs::write(d.join("p.pb"), package(with_fact).encode_to_vec()).unwrap();
    let mut p = flow::load::load(&d).expect("loads");
    let _ = std::fs::remove_dir_all(&d);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    flow::cli::findings_json(&p, &cat, &s.findings())
}

/// A package whose manifest names fact 27 and holds an iface_methods entry
/// loads, and its findings equal the same package without the fact and the
/// table: the engine accepts the fact and does not use the table.
#[test]
fn loader_accepts_iface_methods_and_the_findings_do_not_change() {
    let with = run(true);
    let without = run(false);
    assert_eq!(with.len(), 1, "the extern fallback stands: {with:#?}");
    assert_eq!(with, without, "the fact and the table change nothing");
}
