//! A guard by a constant test (`Guard.test` set, an index into
//! `FlowFunction.tests`) is a check against constants. When the test says
//! the value holds one of the constants — the outcome TRUE of a plain
//! test, or the outcome FALSE of a negated one — the guarded copy passes,
//! and the value carries the `closed_set` mark (it can only hold one of a
//! set of constants or the zero value): the classes that list
//! `closed_set` cut the finding, the others keep it. In the other two
//! cases the copy passes all kinds unlabeled. The checker accepts a route
//! through the guarded copy as a normal step. The loader checks every
//! node reference of a ConstTest record and that its `consts` are CONST
//! nodes; a bad record is a load error that names the function and the
//! test index. An origin test (ORIGIN_IN, SAME_ORIGIN) loads:
//! under the passing outcome its guarded copy is a read of `subject`
//! whose URL start is fixed — the open_redirect class ends, nothing else
//! is cleared. Only SAME_ORIGIN may carry empty consts.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::check::Report;
use flow::ir::*;
use flow::proto::{self, Outcome};
use flow::solve::Solver;
use prost::Message as _;

const CAT: &str = r#"
kinds = ["remote"]

[[class]]
name = "sql"
barrier_types = ["closed_set"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[guard]]
callee = "validator.Check"
arg = 0
outcome = "true"
clears = ["remote"]
"#;

const S: Class = Class::TypeString;

/// The program: `main` takes the source, computes a membership test of it
/// against three constants, and passes a copy guarded by that test into
/// the sink. The outcome of the guard and the sense of the test are the
/// two knobs of the rule.
fn build(outcome: Outcome, negated: bool) -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // the bool node of the test and three CONST nodes
    let boolean = b.local(Class::TypeBool);
    let c0 = b.constant(&mut p, "a", S);
    let c1 = b.constant(&mut p, "b", S);
    let c2 = b.constant(&mut p, "c", S);
    let w = b.local(S);
    b.copy_test_guarded(v, w, boolean, 1, outcome, negated, &[c0, c1, c2]);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The four (outcome, negated) pairs: the copy passes in every case. In
/// the two where the test says the value holds one of the constants the
/// finding carries the closed_set mark (out of the default view, kept by
/// `all`); in the other two it is plain.
#[test]
fn a_the_four_outcome_negated_pairs() {
    for (outcome, negated, marked) in [
        (Outcome::True, false, true),
        (Outcome::True, true, false),
        (Outcome::False, false, false),
        (Outcome::False, true, true),
    ] {
        let (p, cat) = build(outcome, negated);
        let fs = findings(&p, &cat);
        assert_eq!(
            fs.len(),
            1,
            "outcome {outcome:?} negated {negated}: {fs:#?}"
        );
        let f = &fs[0];
        assert_eq!(
            f.plain, !marked,
            "outcome {outcome:?} negated {negated}: {f:#?}"
        );
        if marked {
            assert!(
                f.value_types.contains(&"closed_set".to_string()),
                "the marked finding names closed_set: {f:#?}"
            );
            assert!(
                !flow::cli::profile_keeps(&cat, f, "default"),
                "the class cuts the marked finding: {f:#?}"
            );
            assert!(
                flow::cli::profile_keeps(&cat, f, "all"),
                "`all` keeps the marked finding: {f:#?}"
            );
        } else {
            assert!(
                flow::cli::profile_keeps(&cat, f, "default"),
                "the plain finding stays in the default view: {f:#?}"
            );
        }
    }
}

/// A membership test against three constants: the guarded copy passes and
/// is marked when the outcome says the value is one of them (the solver
/// stat counts it).
#[test]
fn membership_test_with_three_consts_marks() {
    let (p, cat) = build(Outcome::True, false);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    assert_eq!(
        s.stats.const_test_marks, 1,
        "the guarded copy was marked once"
    );
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "the copy passes: {fs:#?}");
    assert!(!fs[0].plain, "{fs:#?}");
}

/// The contrast with the call guard is unchanged: a catalog guard row for
/// this callee, outcome and argument clears the kind as before.
#[test]
fn the_call_guard_path_is_unchanged() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let chk = p.extern_callee("validator.Check");
    let (site, _) = b.call(
        Disp::Static,
        static_call(chk),
        false,
        &[v],
        &[Class::TypeError],
    );
    let w = b.local(S);
    b.copy_guarded(v, w, site, 0, Outcome::True, 0);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert!(fs.is_empty(), "the call guard clears the kind: {fs:?}");
}

/// A route through a test-guarded copy is a normal step, whichever sense
/// the test has: the checker accepts it, marked or not.
#[test]
fn check_routes_accepts_a_test_guarded_copy() {
    // outcome TRUE, negated: the copy passes all kinds, the finding stands
    // and its route goes through the guarded copy.
    let (mut p, cat) = build(Outcome::True, true);
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "{js:#?}");
    let rep: Report = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "the route through the passing copy is a normal step: {:?}",
        rep.failures
    );
    // flip the sense of the test: the copy is now marked, the finding is
    // cut from the default view, and the route still passes
    let f = &mut p.funcs[0];
    for t in f.flow.tests.iter_mut() {
        t.negated = false;
    }
    let js2 = findings(&p, &cat);
    assert_eq!(js2.len(), 1, "{js2:#?}");
    assert!(!js2[0].plain, "the marked finding: {js2:#?}");
    let rep = flow::check::check_routes(&p, &cat, &js2);
    assert!(
        rep.failures.is_empty(),
        "the route through the marked copy passes: {:?}",
        rep.failures
    );
}

// ---- the loader ----

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flow-consttest-{tag}-{}", std::process::id()));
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

/// One function with a body, `n_steps` copy steps, and a guard on the last
/// one whose `test` is `test` (0 = a site guard). `tests` are the
/// ConstTest records the guards refer to.
fn package_with_test_guard(test: u32, tests: Vec<proto::ConstTest>) -> proto::FlowPackage {
    let strings = vec![String::new(), "p.F".into(), "p/f.go".into()];
    let (sym, file) = (1u32, 2u32);
    let mut f = proto::FlowFunction {
        iid: "0a".into(),
        symbol: sym,
        file,
        line: 1,
        body: proto::BodyState::BodyAnalysed as i32,
        tests,
        ..Default::default()
    };
    // node 0 = the entry value, nodes 1..=3 the copy targets,
    // node 4 = a CONST node, node 5 = a plain local
    for _ in 0..4 {
        f.nodes.push(proto::Node::default());
    }
    f.nodes.push(proto::Node {
        kind: proto::NodeKind::NodeConst as i32,
        ..Default::default()
    });
    f.nodes.push(proto::Node {
        kind: proto::NodeKind::NodeLocal as i32,
        ..Default::default()
    });
    for i in 0..3 {
        f.steps.push(proto::Step {
            from: 0,
            to: i as u32 + 1,
            op: proto::Op::Copy as i32,
            guard: Some(proto::Guard {
                site: 0,
                result: 0,
                outcome: proto::Outcome::True as i32,
                arg: 0,
                test,
            }),
            ..Default::default()
        });
    }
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

fn load_package(tag: &str, pkg: proto::FlowPackage) -> Result<Program, String> {
    let d = temp_dir(tag);
    std::fs::write(d.join("p.pb"), pkg.encode_to_vec()).unwrap();
    let r = flow::load::load(&d).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    r
}

#[test]
fn a_test_index_out_of_range_is_a_load_error_that_names_the_step() {
    // test = 1 with one ConstTest record: the index 0 is inside.
    let mut pkg = package_with_test_guard(
        1,
        vec![proto::ConstTest {
            result: 0,
            value: 0,
            consts: vec![4],
            negated: false,
            ..Default::default()
        }],
    );
    pkg.functions[0].steps[0].guard.as_mut().unwrap().test = 1;
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let ok = load_package("in-range", pkg);
    assert!(ok.is_ok(), "the in-range test index loads: {:?}", ok.err());
    // test = 2 with one ConstTest record: the index 1 is outside.
    let mut pkg = package_with_test_guard(
        2,
        vec![proto::ConstTest {
            result: 0,
            value: 0,
            consts: vec![4],
            negated: false,
            ..Default::default()
        }],
    );
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let e = load_package("out-of-range", pkg).unwrap_err();
    assert!(
        e.contains("step 0 guard test") && e.contains("refers to 1"),
        "the error names the step: {e}"
    );
}

/// A ConstTest whose `consts` holds a node that is not a CONST node is a
/// load error that names the function and the test index.
#[test]
fn a_const_test_with_a_non_const_node_is_a_load_error() {
    let mut pkg = package_with_test_guard(
        1,
        vec![proto::ConstTest {
            result: 0,
            value: 0,
            consts: vec![5], // node 5 is a plain local
            negated: false,
            ..Default::default()
        }],
    );
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let e = load_package("non-const", pkg).unwrap_err();
    assert!(
        e.contains("function 0a") && e.contains("test 0") && e.contains("not a CONST node"),
        "the error names the function and the test: {e}"
    );
}

/// A ConstTest whose `result` or `value` is not a node of the function is
/// a load error, and an empty `consts` is one.
#[test]
fn a_const_test_with_bad_node_refs_is_a_load_error() {
    let mut pkg = package_with_test_guard(
        1,
        vec![proto::ConstTest {
            result: 99,
            value: 0,
            consts: vec![4],
            negated: false,
            ..Default::default()
        }],
    );
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let e = load_package("bad-result", pkg).unwrap_err();
    assert!(
        e.contains("function 0a") && e.contains("test 0 result"),
        "the error names the function and the test: {e}"
    );
    let mut pkg = package_with_test_guard(
        1,
        vec![proto::ConstTest {
            result: 0,
            value: 0,
            consts: vec![],
            negated: false,
            ..Default::default()
        }],
    );
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let e = load_package("empty-consts", pkg).unwrap_err();
    assert!(
        e.contains("function 0a") && e.contains("test 0 has no constants"),
        "the error names the function and the test: {e}"
    );
}

// An origin test (kind ORIGIN_IN or SAME_ORIGIN) loads: the
// guarded copy under the passing outcome is a read of `subject` whose URL
// start is fixed. SAME_ORIGIN is
// the only kind that may carry empty consts; an ORIGIN_IN with empty
// consts is a load error.
#[test]
fn an_origin_test_loads() {
    let mut pkg = package_with_test_guard(
        1,
        vec![proto::ConstTest {
            result: 0,
            value: 0,
            consts: vec![4],
            negated: false,
            kind: proto::ConstTestKind::ConstTestOriginIn as i32,
            subject: 5,
        }],
    );
    pkg.functions[0].steps[0].guard.as_mut().unwrap().test = 1;
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let ok = load_package("origin-loads", pkg);
    assert!(ok.is_ok(), "an origin test loads: {:?}", ok.err());
    // the same for SAME_ORIGIN, whose consts may be empty
    let mut pkg = package_with_test_guard(
        1,
        vec![proto::ConstTest {
            result: 0,
            value: 0,
            consts: vec![],
            negated: false,
            kind: proto::ConstTestKind::ConstTestSameOrigin as i32,
            subject: 5,
        }],
    );
    pkg.functions[0].steps[0].guard.as_mut().unwrap().test = 1;
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let ok = load_package("same-origin-loads", pkg);
    assert!(
        ok.is_ok(),
        "a SAME_ORIGIN test with empty consts loads: {:?}",
        ok.err()
    );
}

/// An ORIGIN_IN test with empty consts is a load error: only SAME_ORIGIN
/// may carry no constants (its comparison target is the page's own origin,
/// not a list).
#[test]
fn an_origin_in_with_empty_consts_is_a_load_error() {
    let mut pkg = package_with_test_guard(
        1,
        vec![proto::ConstTest {
            result: 0,
            value: 0,
            consts: vec![],
            negated: false,
            kind: proto::ConstTestKind::ConstTestOriginIn as i32,
            subject: 5,
        }],
    );
    pkg.functions[0].steps[0].guard.as_mut().unwrap().test = 1;
    pkg.functions[0].steps[1].guard = None;
    pkg.functions[0].steps[2].guard = None;
    let e = load_package("origin-empty-consts", pkg).unwrap_err();
    assert!(
        e.contains("function 0a") && e.contains("test 0") && e.contains("no constants"),
        "the error names the function and the test: {e}"
    );
}
