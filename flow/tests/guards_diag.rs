//! The guard diagnostics. A guard on a step that is not a copy would
//! silently do nothing: the loader counts it (`guards_on_non_copy`, the
//! first sites kept) and prints one stderr line per package — not a load
//! error. A guard by a constant test that clears a copy is recorded in
//! `const_test_clear_sites`: where the guard sat and what it compared
//! (diagnostic only, the first 200).

use flow::algebra::Content;
use flow::ir::*;
use flow::proto::{self, Outcome};
use prost::Message as _;

const CAT: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "s"
accepts = ["t"]
"#;

const S: Class = Class::TypeString;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flow-guardsdiag-{tag}-{}", std::process::id()));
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

fn load_package(tag: &str, pkg: proto::FlowPackage) -> Result<Program, String> {
    let d = temp_dir(tag);
    std::fs::write(d.join("p.pb"), pkg.encode_to_vec()).unwrap();
    let r = flow::load::load(&d).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    r
}

/// A package with one function: source call, a load from a local, a sink
/// call of the loaded value. `guard_on_load` puts a guard on the load.
fn package_with_guarded_load() -> proto::FlowPackage {
    let strings = vec![String::new(), "p.F".into(), "p/f.go".into()];
    let mut f = proto::FlowFunction {
        iid: "0a".into(),
        symbol: 1,
        file: 2,
        line: 7,
        body: proto::BodyState::BodyAnalysed as i32,
        ..Default::default()
    };
    // node 0 = the source result, node 1 = the map (a local), node 2 = the
    // loaded value
    for _ in 0..3 {
        f.nodes.push(proto::Node::default());
    }
    // site 0: the sink call of node 2 (the guard's site refers to it)
    f.sites.push(proto::Site {
        cgf_site: 0,
        kind: proto::SiteKind::SiteCall as i32,
        dispatch: proto::Dispatch::Static as i32,
        args: vec![2],
        ..Default::default()
    });
    // step 0: load from node 1 into node 2, WITH a guard (a site guard)
    f.steps.push(proto::Step {
        from: 1,
        to: 2,
        op: proto::Op::Load as i32,
        content: Some(proto::Content {
            c: Some(proto::content::C::MapValue(true)),
        }),
        guard: Some(proto::Guard {
            site: 0,
            result: 0,
            outcome: proto::Outcome::True as i32,
            arg: 0,
            test: 0,
        }),
        ..Default::default()
    });
    proto::FlowPackage {
        manifest: Some(manifest((1..=15).collect())),
        package: "p".into(),
        types: vec![String::new()],
        consts: vec![String::new()],
        strings,
        functions: vec![f],
        ..Default::default()
    }
}

/// A guard on a LOAD is counted under `guards_on_non_copy` with its site,
/// and the load still passes taint (the guard clears nothing).
#[test]
fn a_guard_on_a_load_is_counted_and_clears_nothing() {
    let pkg = package_with_guarded_load();
    let p = load_package("guarded-load", pkg).expect("not a load error");
    assert_eq!(p.guards_on_non_copy, 1, "the stray guard is counted");
    assert_eq!(
        p.guards_on_non_copy_sites,
        vec![("p.pb:p.F".to_string(), 0)],
        "the site is (function, step index)"
    );
    // the guard clears nothing: a taint into the map (the whole object)
    // still reaches the loaded value, so the flow run gives the finding
    let mut p2 = Program::new();
    let main = p2.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p2.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let m = b.local(Class::TypeMap);
    b.store(v, Content::map_value(), m);
    let loaded = b.local(S);
    b.load(m, Content::map_value(), loaded);
    let sk = p2.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[loaded], &[]);
    b.finish(&mut p2);
    p2.seal();
    let cat = flow::catalog::Catalog::parse(CAT, &mut p2).expect("catalog");
    let mut s = flow::solve::Solver::<flow::algebra::MinSets>::new(&p2, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p2, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "a guard on a load clears nothing: {fs:#?}");
}

/// A marked constant-test copy is recorded in `const_test_mark_sites`
/// with the function, the site, the test index, the outcome and the
/// constant texts.
#[test]
fn a_marked_const_test_is_recorded() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let boolean = b.local(Class::TypeBool);
    let c0 = b.constant(&mut p, "alpha", S);
    let c1 = b.constant(&mut p, "beta", S);
    let w = b.local(S);
    b.copy_test_guarded(v, w, boolean, 1, Outcome::True, false, &[c0, c1]);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = flow::catalog::Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = flow::solve::Solver::<flow::algebra::MinSets>::new(&p, &cat);
    s.solve_all();
    assert_eq!(s.stats.const_test_marks, 1);
    let sites = &s.stats.const_test_mark_sites;
    assert_eq!(sites.len(), 1, "{sites:#?}");
    let site = &sites[0];
    assert_eq!(site.function, "main");
    assert_eq!(site.test, 1);
    assert_eq!(site.outcome, "true");
    assert!(!site.negated);
    assert_eq!(site.consts, vec!["alpha".to_string(), "beta".to_string()]);
}
