//! The capture of a function value in the route. When the closure is not
//! made in the function that calls it, the solver takes the captured
//! variable with a load of the capture content; the route must say that
//! load as its own hop, and the checker must take the capture off the
//! access path at it — or the loads in the closure read a sibling.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
path = "Name"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;

/// A grpc endpoint whose parameter is captured by reference in a closure:
/// the handler stores the value under `^` into a box node, stores the box
/// into the closure under `cap0`, copies the closure node, and calls the
/// function value. The closure loads `^` from the captured variable and
/// sinks the result.
fn build() -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    let lam = p.declare("handler$1");
    let mut lb = FuncBuilder::new(lam, "handler$1");
    let x = lb.capture_param(0, 0, S);
    let out = lb.local(S);
    lb.load(x, Content::deref(), out);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[out], &[]);
    lb.finish(&mut p);

    let h = p.declare("handler");
    let mut b = FuncBuilder::new(h, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    let boxn = b.local(S);
    b.store(req, Content::deref(), boxn);
    let fv = b.func_ref(lam);
    b.store(boxn, Content::capture(0), fv);
    let via = b.local(S);
    b.copy(fv, via);
    b.call_value(via, &[], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    (p, cat, js)
}

/// The capture load is a hop of the route; the checker takes the capture
/// off the access path at it, so the load `^` inside the closure reads the
/// value and not a sibling.
#[test]
fn the_capture_load_is_a_hop_that_takes_the_capture_off_the_path() {
    let (p, cat, js) = build();
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "no guess on this flow: {js:#?}");
    let kinds: Vec<&str> = js[0].route.iter().map(|h| h.kind.as_str()).collect();
    assert!(
        kinds.contains(&"dynamic"),
        "the capture load must be a dynamic hop: {kinds:?}"
    );
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// The hop names another capture index: the checker must fail, on the path
/// (the value is not under cap1) or on the parameter of the capture.
#[test]
fn a_wrong_capture_index_fails_the_checker() {
    let (p, cat, mut js) = build();
    for h in js[0].route.iter_mut() {
        if h.kind == "dynamic" && h.input.starts_with("cap") {
            h.input = "cap1".into();
            h.text = "capture load cap1 of the function value".into();
        }
    }
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(
        !r.failures.is_empty(),
        "a wrong capture index must fail: {:?}",
        r.failures
    );
}

/// A route without the capture load keeps the capture on the access path,
/// and the load `^` in the closure reads a sibling.
#[test]
fn a_route_without_the_capture_load_fails() {
    let (p, cat, mut js) = build();
    js[0]
        .route
        .retain(|h| !(h.kind == "dynamic" && h.input.starts_with("cap")));
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(
        !r.failures.is_empty(),
        "a route without the capture load must fail: {:?}",
        r.failures
    );
    assert!(
        r.failures.iter().any(|f| f.reason.contains("sibling")),
        "the failure is the sibling read: {:?}",
        r.failures
    );
}
