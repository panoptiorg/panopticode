//! The origin allow-list tests (`ConstTest.kind` ORIGIN_IN / SAME_ORIGIN):
//! a COPY guarded by such a test, under the passing outcome, is a read of
//! `subject` on which the start of the URL is fixed. The value loses the
//! `start` position label, so the open_redirect class (cut when no
//! `start`) ends; every other class and label stays, and the copy passes
//! all kinds. A non-passing outcome changes nothing. The shapes follow the
//! TS fixtures `fixtures/origintwins` (cases origin-const-list and
//! origin-same), with neutral names.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::check::Report;
use flow::ir::*;
use flow::proto::{self, DeriveHow, Outcome};
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["url"]

[[class]]
name = "open_redirect"
accepts = ["url"]
requires_position = ["start"]

[[class]]
name = "log"
accepts = ["url"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "url"

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
"#;

const S: Class = Class::TypeString;

/// The program of the origin-const-list shape: the source feeds the URL
/// build (the `subject`), the subject is read once under an origin test
/// guard, and the read value goes to the navigation sink. `with_log` adds
/// a second sink of the log class on the same read. The test record of the
/// guard is rewritten to `kind` with the subject afterwards — the builder
/// writes EQUALS, the twin needs the origin kind.
fn build(
    kind: proto::ConstTestKind,
    outcome: Outcome,
    negated: bool,
    with_log: bool,
) -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // the URL build input: the subject of the origin test
    let subject = b.local(S);
    b.copy(v, subject);
    // the origin string the test compares (the test's `value`)
    let origin = b.local(S);
    b.derive(subject, origin, DeriveHow::DeriveConvert);
    let boolean = b.local(Class::TypeBool);
    let c0 = b.constant(&mut p, "c.example", S);
    let c1 = b.constant(&mut p, ".c.example", S);
    let consts: &[NodeId] = match kind {
        proto::ConstTestKind::ConstTestSameOrigin => &[],
        _ => &[c0, c1],
    };
    let w = b.local(S);
    b.copy_test_guarded(subject, w, boolean, 1, outcome, negated, consts);
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    if with_log {
        let w2 = b.local(S);
        b.copy(w, w2);
        let lg = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(lg), false, &[w2], &[]);
    }
    b.finish(&mut p);
    p.seal();
    // the guard's test becomes an origin test of `kind` on the subject
    let t = p.funcs[0]
        .flow
        .tests
        .last_mut()
        .expect("the guarded copy pushed one test");
    t.kind = kind as i32;
    t.subject = subject;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// ORIGIN_IN, the four (outcome, negated) pairs: the two passing pairs fix
/// the start of the URL — the finding is kept with the `origin_fixed` mark
/// and the lost start (the default profile drops it); the two non-passing
/// pairs change nothing (the finding stands and passes).
#[test]
fn a_origin_in_the_four_outcome_negated_pairs() {
    for (outcome, negated, fixed) in [
        (Outcome::True, false, true),
        (Outcome::True, true, false),
        (Outcome::False, false, false),
        (Outcome::False, true, true),
    ] {
        let (p, cat) = build(
            proto::ConstTestKind::ConstTestOriginIn,
            outcome,
            negated,
            false,
        );
        let fs = findings(&p, &cat);
        assert_eq!(fs.len(), 1, "kept, not deleted: {fs:#?}");
        assert_eq!(
            fs[0].origin_fixed, fixed,
            "outcome {outcome:?} negated {negated}: {fs:#?}"
        );
        assert_eq!(fs[0].position_ok, !fixed, "{fs:#?}");
        assert_eq!(
            flow::cli::profile_keeps(&cat, &fs[0], "default"),
            !fixed,
            "{fs:#?}"
        );
    }
}

/// SAME_ORIGIN with empty consts: the same four pairs. The passing pairs
/// end the class, the non-passing pairs keep the finding.
#[test]
fn same_origin_the_four_outcome_negated_pairs() {
    for (outcome, negated, fixed) in [
        (Outcome::True, false, true),
        (Outcome::True, true, false),
        (Outcome::False, false, false),
        (Outcome::False, true, true),
    ] {
        let (p, cat) = build(
            proto::ConstTestKind::ConstTestSameOrigin,
            outcome,
            negated,
            false,
        );
        let fs = findings(&p, &cat);
        assert_eq!(fs.len(), 1, "kept, not deleted: {fs:#?}");
        assert_eq!(
            fs[0].origin_fixed, fixed,
            "outcome {outcome:?} negated {negated}: {fs:#?}"
        );
        assert_eq!(fs[0].position_ok, !fixed, "{fs:#?}");
    }
}

/// An origin fix is not a clear: the guarded copy passes all kinds, so a
/// log sink on the same read keeps its finding, and the open_redirect
/// finding is kept marked (`origin_fixed`, the start lost). The solver
/// counts one origin fix (not a const-test clear).
#[test]
fn a_log_sink_on_the_same_read_keeps_its_finding() {
    let (p, cat) = build(
        proto::ConstTestKind::ConstTestOriginIn,
        Outcome::True,
        false,
        true,
    );
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    assert_eq!(s.stats.origin_test_fixes, 1, "one origin fix");
    assert_eq!(s.stats.const_test_marks, 0, "an origin test marks nothing");
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 2, "both findings stand: {fs:#?}");
    let rd = fs
        .iter()
        .find(|f| f.sink.class == "open_redirect")
        .expect("redirect");
    assert!(rd.origin_fixed, "the redirect route passed the origin test");
    assert!(!rd.position_ok);
    assert!(!flow::cli::profile_keeps(&cat, rd, "default"));
    let lg = fs.iter().find(|f| f.sink.class == "log").expect("log");
    assert!(lg.position_ok);
}

/// The same shape with a non-passing outcome: no origin fix is counted and
/// both findings stand.
#[test]
fn a_non_passing_outcome_changes_nothing() {
    let (p, cat) = build(
        proto::ConstTestKind::ConstTestOriginIn,
        Outcome::True,
        true,
        true,
    );
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    assert_eq!(s.stats.origin_test_fixes, 0, "no fix on a non-passing edge");
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 2, "both findings stand: {fs:#?}");
    assert!(fs.iter().all(|f| !f.origin_fixed));
}

/// The checker accepts a route through an origin-fixed copy: the log
/// finding's route crosses the guarded copy, and no failure is reported.
#[test]
fn the_checker_accepts_the_route_through_an_origin_fixed_copy() {
    let (p, cat) = build(
        proto::ConstTestKind::ConstTestSameOrigin,
        Outcome::True,
        false,
        true,
    );
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "both findings stand: {js:#?}");
    let rep: Report = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "the route through an origin-fixed copy passes: {:?}",
        rep.failures
    );
}

/// The first 200 origin fixes are recorded as sites, like the const-test
/// clears: the record names the function, the test, the outcome and the
/// kind.
#[test]
fn the_fix_site_is_recorded() {
    let (p, cat) = build(
        proto::ConstTestKind::ConstTestOriginIn,
        Outcome::False,
        true,
        false,
    );
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    assert_eq!(s.stats.origin_test_fixes, 1);
    assert_eq!(s.stats.origin_test_fix_sites.len(), 1);
    let site = &s.stats.origin_test_fix_sites[0];
    assert_eq!(site.function, "main");
    assert_eq!(site.test, 1);
    assert_eq!(site.kind, "origin_in");
    assert_eq!(site.outcome, "false");
    assert!(site.negated);
    assert_eq!(site.consts, vec!["c.example", ".c.example"]);
}

/// A slice after the fix re-opens the start: the cut-out part can begin
/// with attacker text, so the open_redirect finding stands again. The fix
/// is the position the edge gives the value, not a sticky clear.
#[test]
fn a_slice_after_the_fix_re_opens_the_start() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let subject = b.local(S);
    b.copy(v, subject);
    let origin = b.local(S);
    b.derive(subject, origin, DeriveHow::DeriveConvert);
    let boolean = b.local(Class::TypeBool);
    let c0 = b.constant(&mut p, "c.example", S);
    let w = b.local(S);
    b.copy_test_guarded(subject, w, boolean, 1, Outcome::True, false, &[c0]);
    // the checked value, cut into pieces: a piece can be the URL start
    let part = b.local(S);
    b.derive(w, part, DeriveHow::DeriveSlice);
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[part], &[]);
    b.finish(&mut p);
    p.seal();
    let t = p.funcs[0]
        .flow
        .tests
        .last_mut()
        .expect("the guarded copy pushed one test");
    t.kind = proto::ConstTestKind::ConstTestOriginIn as i32;
    t.subject = subject;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the slice can start the URL: {fs:#?}");
}
