//! `--sources requests`: a run that follows only the data of requests. It finds
//! what the whole run finds from requests, and nothing else.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;
use std::collections::BTreeSet;

const S: Class = Class::TypeString;

const CAT: &str = r#"
kinds = ["t"]

[[source]]
endpoint = "grpc"
kind = "t"

[[source]]
callee = "db.Load"
out = "Return(0)"
kind = "t"

[[source]]
callee = "queue.Receive"
out = "Return(0)"
kind = "t"
request = true

[[sink]]
callee = "log.Print"
arg = 0
class = "log"
accepts = ["t"]
"#;

/// ```go
/// func handler(req string) {
///     log.Print(req)
///     log.Print(db.Load(req))
///     log.Print(queue.Receive())
/// }
/// ```
fn program() -> Program {
    let mut p = Program::new();
    let handler = p.declare("handler");
    let [log, load, receive] =
        ["log.Print", "db.Load", "queue.Receive"].map(|n| p.extern_callee(n));
    let mut b = FuncBuilder::new(handler, "handler");
    b.endpoint("grpc", &[0]);
    let req = b.param(0, S);
    b.call(Disp::Static, static_call(log), false, &[req], &[]);
    let row = b
        .call(Disp::Static, static_call(load), false, &[req], &[S])
        .1[0];
    b.call(Disp::Static, static_call(log), false, &[row], &[]);
    let message = b
        .call(Disp::Static, static_call(receive), false, &[], &[S])
        .1[0];
    b.call(Disp::Static, static_call(log), false, &[message], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

/// The findings as (the source is a request, site of the sink).
fn found(only_requests: bool) -> BTreeSet<(bool, u32)> {
    let mut p = program();
    let mut cat = Catalog::parse(CAT, &mut p).expect("catalog");
    if only_requests {
        cat.keep_requests();
    }
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let request = |rule: u32| cat.sources[rule as usize].is_request;
    s.findings()
        .iter()
        .map(|f| (request(f.source_rule), p.site_of_gid(f.sink_site).1))
        .collect()
}

/// The answer of `db.Load` is a source of its own. Without it the request does
/// not come out of the call: the callee stays known.
#[test]
fn only_the_data_of_requests_is_followed() {
    assert_eq!(
        found(false),
        BTreeSet::from([(true, 0), (false, 2), (true, 4)])
    );
    assert_eq!(
        found(true),
        BTreeSet::from([(true, 0), (true, 4)]),
        "a message is data of a request"
    );
}
