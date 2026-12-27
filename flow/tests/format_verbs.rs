//! A format call prints one operand by `%s` and one by `%T`. The data of the
//! second one does not reach the text.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::cli;
use flow::format_verbs::drop_type_only;
use flow::solve::Solver;
use flow::{ir, load, proto};
use prost::Message;
use proto::NodeKind::*;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "log.*"
arg = 1
path = "[]"
class = "log"
accepts = ["remote"]
"#;

/// `log.<name>(text, a, b)`; `a` or `b` is the data of the source.
/// `reuse`: the list of the operands goes to a second call too.
fn arrives(tag: &str, name: &str, text: &str, data_is: usize, reuse: bool) -> (u64, bool) {
    let strings = ["", "src.Get", name, "p.F", "p/f.go", "log.Println"]
        .map(String::from)
        .to_vec();
    let node = |kind: proto::NodeKind, index: u32, site: u32, const_text: u32| proto::Node {
        kind: kind as i32,
        index,
        site,
        const_text,
        ..Default::default()
    };
    let step = |from: u32, to: u32, op: proto::Op| proto::Step {
        from,
        to,
        op: op as i32,
        ..Default::default()
    };
    let element = || {
        Some(proto::Content {
            c: Some(proto::content::C::Element(true)),
        })
    };
    let store = |from: u32| proto::Step {
        content: element(),
        ..step(from, 3, proto::Op::Store)
    };
    // 0 the data, 1 the text, 2 another constant, 3 the list, 4 its slice
    let mut sites = vec![
        proto::Site {
            callee: 1,
            results: vec![0],
            line: 3,
            ..Default::default()
        },
        proto::Site {
            callee: 2,
            args: vec![1, 4],
            line: 4,
            ..Default::default()
        },
    ];
    if reuse {
        sites.push(proto::Site {
            callee: 5,
            args: vec![1, 4],
            line: 5,
            ..Default::default()
        });
    }
    let f = proto::FlowFunction {
        iid: "f".into(),
        symbol: 3,
        file: 4,
        line: 1,
        body: proto::BodyState::BodyAnalysed as i32,
        nodes: vec![
            node(NodeResult, 0, 0, 0),
            node(NodeConst, 0, 0, 1),
            node(NodeConst, 0, 0, 2),
            node(NodeLocal, 0, 0, 0),
            node(NodeLocal, 0, 0, 0),
        ],
        steps: vec![
            store(if data_is == 0 { 0 } else { 2 }),
            store(if data_is == 1 { 0 } else { 2 }),
            proto::Step {
                how: proto::DeriveHow::DeriveSlice as i32,
                ..step(3, 4, proto::Op::Derive)
            },
        ],
        sites,
        ..Default::default()
    };
    use proto::FactKind::*;
    let facts = [
        FactTypes,
        FactResultComponents,
        FactStoreLoad,
        FactSame,
        FactClears,
        FactGuards,
        FactConsts,
        FactFuncRefs,
        FactMapKeys,
        FactGlobals,
        FactFunctions,
        FactCallTargets,
        FactEndpoints,
        FactStructPointers,
        FactImplements,
    ];
    let p = proto::FlowPackage {
        manifest: Some(proto::Manifest {
            language: None,
            schema_version: 1,
            frontend: "test".into(),
            frontend_version: "0".into(),
            facts: facts.iter().map(|f| *f as i32).collect(),
        }),
        package: "p".into(),
        types: vec![String::new()],
        consts: vec![String::new(), text.into(), "plain".into()],
        strings,
        functions: vec![f],
        ..Default::default()
    };
    let d = std::env::temp_dir()
        .join(format!("flow-verbs-{tag}-{}", std::process::id()))
        .join("repo-a");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("p.pb"), p.encode_to_vec()).unwrap();
    let mut prog = load::load(&d).expect("loads");
    let cat = Catalog::parse(CAT, &mut ir::Program::new()).expect("catalog");
    let n = drop_type_only(&mut prog);
    let mut s = Solver::<MinSets>::new(&prog, &cat);
    s.solve_all();
    let js = cli::findings_json(&prog, &cat, &s.findings());
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    (n, !js.is_empty())
}

#[test]
fn an_operand_that_is_printed_by_its_type_brings_no_data() {
    assert_eq!(
        arrives("t", "log.Errorf", "%s type %T", 1, false),
        (1, false)
    );
}

#[test]
fn the_other_operand_still_arrives() {
    assert_eq!(
        arrives("s", "log.Errorf", "%s type %T", 0, false),
        (1, true)
    );
    assert_eq!(
        arrives("v", "log.Errorf", "100%% %+v %-8.3T", 0, false),
        (1, true)
    );
}

#[test]
fn a_call_that_is_not_understood_stays_as_it_is() {
    for (tag, name, text) in [
        ("index", "log.Errorf", "%[2]T %[1]s"),
        ("star", "log.Errorf", "%*d %T"),
        ("few", "log.Errorf", "%T"),
        ("end", "log.Errorf", "%T %T %"),
        ("name", "log.Error", "%s %T"),
    ] {
        assert_eq!(arrives(tag, name, text, 1, false), (0, true), "{tag}");
    }
    assert_eq!(arrives("reuse", "log.Errorf", "%s %T", 1, true).0, 0);
}
