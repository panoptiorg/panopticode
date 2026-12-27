//! The loader accepts the format-verb fact: a package whose manifest
//! states FACT_FORMAT_VERBS (23) loads. The enum value 24 and the package
//! field 12 are reserved (they were closed_types, dropped before use), so a
//! manifest cannot name them and the package has no such field.

use flow::proto;
use prost::Message as _;

/// The required fact kinds plus the new one.
fn manifest() -> proto::Manifest {
    let mut facts: Vec<i32> = (1..=20).collect();
    facts.push(proto::FactKind::FactFormatVerbs as i32);
    proto::Manifest {
        language: None,
        schema_version: flow::load::SCHEMA_VERSION,
        frontend: "test".into(),
        frontend_version: "0".into(),
        facts,
    }
}

/// One package with one copy step.
fn package() -> proto::FlowPackage {
    let strings = vec![String::new(), "f.F".to_string(), "f/a.go".to_string()];
    let mut f = proto::FlowFunction {
        iid: "f-0".to_string(),
        symbol: 1,
        file: 2,
        line: 1,
        body: proto::BodyState::BodyAnalysed as i32,
        ..Default::default()
    };
    f.nodes.push(proto::Node::default());
    f.nodes.push(proto::Node::default());
    f.steps.push(proto::Step {
        from: 0,
        to: 1,
        op: proto::Op::Copy as i32,
        ..Default::default()
    });
    proto::FlowPackage {
        manifest: Some(manifest()),
        package: "test".to_string(),
        types: vec![String::new(), "example.T".to_string()],
        consts: vec![String::new()],
        functions: vec![f],
        strings,
        ..Default::default()
    }
}

#[test]
fn a_package_with_the_format_verb_fact_loads() {
    let d = std::env::temp_dir().join(format!("flow-fmt-verbs-load-{}", std::process::id()));
    std::fs::create_dir_all(&d).expect("mkdir");
    let mut buf = Vec::new();
    package().encode(&mut buf).expect("encode");
    std::fs::write(d.join("a.pb"), &buf).expect("write");
    let prog = flow::load::load(&d).expect("the package loads");
    assert_eq!(prog.funcs.len(), 1);
    let _ = std::fs::remove_dir_all(&d);
}
