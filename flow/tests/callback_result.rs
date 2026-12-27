//! The `callback_result` mark. A bodyless callee that takes a
//! function value calls it as the bodyless callback default: the rows
//! "argument or capture of the closure -> the caller's result" carry the
//! `CallbackResult` guess and the `callback_result` mark. A record leaves
//! a profile only when EVERY route carries the mark (the
//! any-route-passes rule): `default` drops it, `all` keeps it. A catalog
//! row on the callee still wins: no mark. A flow proven by the closure's
//! real body (a modelled or bodied path) carries no mark.
//!
//! The tests force the default with `opening_depth = 0`: the call of a
//! function value then runs as the bodyless default instead of opening
//! the body (the shape the facts bound forces on large programs).

use flow::algebra::MinSets;
use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;

const CAT: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 0
class = "log"
accepts = ["t"]
"#;

// The same catalog with a summary row on the bodyless callee that
// returns what its function-value argument carries: the row wins, no
// mark.
const CAT_SUMMARY: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 0
class = "log"
accepts = ["t"]

[[summary]]
callee = "x.Run"
from = "Arg(1)"
to = "Return(0)"
flow = "taint"
"#;

// A summary row on the callee that names its `ArgOut(0)` — a row no
// port of the instance is wired for, so it is inert: the finding still
// comes from the bridge, and the row changes nothing.
const CAT_MODEL: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 0
class = "log"
accepts = ["t"]

[[summary]]
callee = "x.Run"
from = "ArgOut(0)"
to = "Return(0)"
flow = "taint"
"#;

/// `main: v = src.Get(); cl = closure(cap 0 = v); x.Run(_, cl); log(v)`
/// with `cl` reading its capture (its body opens only when the opening
/// depth allows). `direct` adds a copy of `v` straight into the log call,
/// so one route crosses the callback default and one does not.
fn build(direct: bool) -> Program {
    let mut p = Program::new();
    // cl: no declared params, capture 0 (parameter 0) is the request data
    let cl = p.declare("cl");
    let mut cb = FuncBuilder::new(cl, "cl");
    let c0 = cb.capture_param(0, 0, S);
    let cret = cb.ret(0, S);
    cb.copy(c0, cret);
    cb.finish(&mut p);

    // main: the source, the closure with the capture, the call of the
    // bodyless x.Run, the sink
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let fv = b.func_ref(cl);
    b.store(v, Content::capture(0), fv);
    let k = b.constant(&mut p, "x", S);
    let run = p.extern_callee("x.Run");
    let (_, res) = b.call(Disp::Static, static_call(run), false, &[k, fv], &[S]);
    let log = p.extern_callee("log.Printf");
    if direct {
        let d = b.local(S);
        b.copy(v, d);
        b.call(Disp::Static, static_call(log), false, &[d], &[]);
    } else {
        b.call(Disp::Static, static_call(log), false, &[res[0]], &[]);
    }
    b.finish(&mut p);
    p.seal();
    p
}

fn findings_of(
    p: &Program,
    cat_src: &str,
    opening_depth: usize,
) -> (Vec<flow::cli::JFinding>, Catalog) {
    let mut p2 = p.clone();
    let cat = Catalog::parse(cat_src, &mut p2).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p2, &cat);
    s.limits.opening_depth = opening_depth;
    s.solve_all();
    (flow::cli::findings_json(&p2, &cat, &s.findings()), cat)
}

fn marks(f: &flow::cli::JFinding) -> Vec<String> {
    f.route_marks.clone()
}

/// A bodyless Run(handler) whose handler captures request data, Run's
/// error logged: the finding carries `callback_result`, is out of the
/// default profile, kept by `all`. The guesses name the callback
/// assumption.
#[test]
fn a_callback_default_marks_the_finding() {
    let p = build(false);
    let (fs, cat) = findings_of(&p, CAT, 0);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert_eq!(marks(f), vec!["callback_result".to_string()], "{f:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, f, "default"),
        "the default profile drops a callback_result-only finding"
    );
    assert!(flow::cli::profile_keeps(&cat, f, "all"), "all keeps it");
    assert!(
        f.guesses
            .iter()
            .any(|g| g.starts_with("callback: the result of")),
        "the guesses name the callback assumption: {f:#?}"
    );
}

/// The same call with a catalog summary row that returns what the
/// function-value argument carries: the row wins, no mark, the default
/// profile keeps the finding.
#[test]
fn a_catalog_row_wins_no_mark() {
    let p = build(false);
    let (fs, cat) = findings_of(&p, CAT_SUMMARY, 0);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "no mark under a catalog row: {f:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("callback:")),
        "no callback guess under a catalog row: {f:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "default"),
        "the row wins, the default profile keeps the finding"
    );
}

/// Two routes to one sink, one through the callback default and one
/// direct: the direct route is cheaper and wins, so the record stays in
/// the default profile and its primary route holds no callback guess.
#[test]
fn one_clean_route_keeps_the_record_in_default() {
    let p = build(true);
    let (fs, cat) = findings_of(&p, CAT, 0);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "one clean route: no mark on the record: {f:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("callback:")),
        "the primary route is the direct one: {f:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "default"),
        "the record stays in the default profile"
    );
}

/// The closure's real body runs (the opening depth allows it), but the
/// callee is bodyless: the call of the value is still only a guess of the
/// callee, so the row that gives what the closure returns to the callee's
/// result carries the `CallbackResult` guess that names the callee.
/// The body being real does not make the call proven: the mark
/// stays. (A callee with a body that calls the value is a different case:
/// `dynamic_call_with_a_known_body_is_unmarked`.)
#[test]
fn a_real_body_flow_through_a_bodyless_callee_is_marked() {
    let p = build(false);
    let (fs, cat) = findings_of(&p, CAT_MODEL, 32);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert_eq!(marks(f), vec!["callback_result".to_string()], "{f:#?}");
    assert!(
        f.guesses
            .iter()
            .any(|g| g.starts_with("callback: the result of x.Run")),
        "the callback guess names the bodyless callee: {f:#?}"
    );
    assert!(
        !flow::cli::profile_keeps(&cat, f, "default"),
        "the default profile drops it"
    );
    assert!(flow::cli::profile_keeps(&cat, f, "all"), "all keeps it");
}

/// `run` has a body and calls the function value it gets as its
/// parameter: `main: req = src.Get(); cl = closure(cap 0 = req); err =
/// run(cl); log(err)` and inside `run: return cl()`. The call of the
/// value is a dynamic call (`Dispatch::FuncValue`), so with
/// `opening_depth = 0` it runs as the bodyless callback default of the
/// closure: the capture (the request data) reaches the call's result
/// only by the guess, and the finding carries `callback_result`. With
/// the body opened the same flow is proven by the closure's real body:
/// no mark.
fn build_dynamic() -> Program {
    let mut p = Program::new();
    // cl: no declared params, capture 0 (parameter 0) is the request data
    let cl = p.declare("cl");
    let mut cb = FuncBuilder::new(cl, "cl");
    let c0 = cb.capture_param(0, 0, S);
    let cret = cb.ret(0, S);
    cb.copy(c0, cret);
    cb.finish(&mut p);

    // run: calls the function value from its parameter, returns the result
    let run = p.declare("run");
    let mut rb = FuncBuilder::new(run, "run");
    let h = rb.param(0, Class::TypeFunction);
    let y = rb.call_value(h, &[], &[S]).1[0];
    let rr = rb.ret(0, S);
    rb.copy(y, rr);
    rb.finish(&mut p);

    // main: the source, the closure with the capture, the call of run,
    // the result logged
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let fv = b.func_ref(cl);
    b.store(v, Content::capture(0), fv);
    let res = b
        .call(
            Disp::Static,
            static_call(Callee::Func(run)),
            false,
            &[fv],
            &[S],
        )
        .1[0];
    let log = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(log), false, &[res], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

/// The dynamic call of a function value from a parameter, the closure
/// capturing request data, the result logged: the finding carries
/// `callback_result` and leaves the default profile.
#[test]
fn dynamic_call_of_a_parameter_value_marks_the_finding() {
    let p = build_dynamic();
    let (fs, cat) = findings_of(&p, CAT, 0);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert_eq!(marks(f), vec!["callback_result".to_string()], "{f:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, f, "default"),
        "the default profile drops it"
    );
    assert!(flow::cli::profile_keeps(&cat, f, "all"), "all keeps it");
    assert!(
        f.guesses
            .iter()
            .any(|g| g.starts_with("callback: the result of")),
        "the guesses name the callback assumption: {f:#?}"
    );
}

/// The same dynamic call with the closure's body opened: the flow is
/// proven by the real body, no mark, the default profile keeps the
/// finding.
#[test]
fn dynamic_call_with_a_known_body_is_unmarked() {
    let p = build_dynamic();
    let (fs, cat) = findings_of(&p, CAT, 32);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "the proven flow carries no mark: {f:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("callback:")),
        "no callback guess on a real-body flow: {f:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "default"),
        "the proven flow stays in the default profile"
    );
}

/// A bodyless library callee that takes a function value: the engine
/// guesses that the callee calls the value (the `calls` guess), the
/// closure's real body runs, and what the closure returns comes back as
/// the callee's result. The row that gives the closure's result to the
/// bodyless callee's return carries the `CallbackResult` guess that
/// names the callee: the callee calls the value only by the
/// guess. The rows of the closure into its other ports (writes to
/// captures, arguments, globals) carry no such guess.
///
/// `lib.Run` is bodyless and has no catalog row (or a catalog row in the
/// `with_row` case). The closure captures the request data; `write_cell`
/// makes the closure write the data into a second captured variable
/// instead of returning it.
fn build_bodyless(with_row: bool, write_cell: bool) -> Vec<flow::cli::JFinding> {
    let mut p = Program::new();
    // cl: no declared params; capture 0 is the request data; with
    // `write_cell` capture 1 is a container variable of the caller that
    // the closure writes the data into (a container, because a write into
    // a captured container is what the engine tracks as a write back to
    // the caller's variable)
    let cl = p.declare("cl");
    let mut cb = FuncBuilder::new(cl, "cl");
    let c0 = cb.capture_param(0, 0, S);
    if write_cell {
        let c1 = cb.capture_param(0, 1, Class::TypeMap);
        cb.copy(c0, c1);
    } else {
        let cret = cb.ret(0, S);
        cb.copy(c0, cret);
    }
    cb.finish(&mut p);

    // main: the source, the closure with the capture, the call of the
    // bodyless lib.Run, the log of the result (or of the written variable)
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let fv = b.func_ref(cl);
    b.store(v, Content::capture(0), fv);
    let cell = b.local(Class::TypeMap);
    if write_cell {
        b.store(cell, Content::capture(1), fv);
    }
    let run = p.extern_callee("lib.Run");
    let res = b.call(Disp::Static, static_call(run), false, &[fv], &[S]).1[0];
    let log = p.extern_callee("log.Printf");
    b.call(
        Disp::Static,
        static_call(log),
        false,
        &[if write_cell { cell } else { res }],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    if with_row {
        // the catalog with a summary row on the bodyless callee that
        // returns what its function-value argument carries: the row wins
        findings_of(&p, CAT_SUMMARY_ARG0, 32).0
    } else {
        findings_of(&p, CAT, 32).0
    }
}

const CAT_SUMMARY_ARG0: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 0
class = "log"
accepts = ["t"]

[[summary]]
callee = "lib.Run"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"
"#;

/// The closure returns the captured request data inside the bodyless
/// callee's result, the caller logs it: the finding carries
/// `callback_result` and leaves the default profile.
#[test]
fn bodyless_callee_result_of_the_value_is_marked() {
    let fs = build_bodyless(false, false);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert_eq!(marks(f), vec!["callback_result".to_string()], "{f:#?}");
    assert!(
        f.guesses
            .iter()
            .any(|g| g.starts_with("callback: the result of lib.Run")),
        "the guess names the bodyless callee: {f:#?}"
    );
    assert!(
        f.guesses
            .iter()
            .any(|g| g.starts_with("calls: lib.Run may call")),
        "the calls guess names the callee and the argument: {f:#?}"
    );
}

/// The same closure writes the data into a captured variable that the
/// caller logs: the route crosses no row that gives the closure's result
/// to the callee's return, so the finding is not marked.
#[test]
fn bodyless_callee_capture_write_is_not_marked() {
    let fs = build_bodyless(false, true);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "a capture write is no callback result: {f:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("callback:")),
        "no callback guess on a capture write: {f:#?}"
    );
}

/// A catalog summary row for the bodyless callee replaces the bridge: the
/// modeled route is clean and wins, no calls guess, no mark.
#[test]
fn bodyless_callee_catalog_row_wins() {
    let fs = build_bodyless(true, false);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "no mark under a catalog row: {f:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("calls:")),
        "no calls guess under a catalog row: {f:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("callback:")),
        "no callback guess under a catalog row: {f:#?}"
    );
}

/// A marked chain and a clean one through one shared node: the shared
/// fact keeps the clean guess set beside the marked one (the weights
/// join, the key does not split), so the record holds a route without
/// the mark and stays in the default profile.
#[test]
fn marked_and_clean_chain_through_one_shared_node_stays_in_default() {
    // v = src.Get(); shared = v; two routes out of `shared`:
    // one straight into the sink, one through the callback default
    // (cl captures the value of `shared`, the bodyless x.Run returns
    // what the handler holds, the result logged).
    let mut p = Program::new();
    let cl = p.declare("cl");
    let mut cb = FuncBuilder::new(cl, "cl");
    let c0 = cb.capture_param(0, 0, S);
    let cret = cb.ret(0, S);
    cb.copy(c0, cret);
    cb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let shared = b.local(S);
    b.copy(v, shared);
    // the clean route: shared straight into the log call
    let log = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(log), false, &[shared], &[]);
    // the marked route: the closure captures `shared`, the bodyless
    // x.Run returns what the handler holds, the result logged
    let fv = b.func_ref(cl);
    b.store(shared, Content::capture(0), fv);
    let k = b.constant(&mut p, "x", S);
    let run = p.extern_callee("x.Run");
    let (_, res) = b.call(Disp::Static, static_call(run), false, &[k, fv], &[S]);
    b.call(Disp::Static, static_call(log), false, &[res[0]], &[]);
    b.finish(&mut p);
    p.seal();

    let (fs, cat) = findings_of(&p, CAT, 0);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "the clean route through the shared node keeps the record in default: {f:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "default"),
        "the record stays in the default profile"
    );
    assert!(
        f.alternatives.iter().any(|a| !a.route_marks.is_empty()),
        "the marked route is still an alternative of the record: {f:#?}"
    );
}
