//! The finding-merge key: the source identity is tagged with the source
//! kind. An endpoint source names its FUNCTION in `source_site`; a call
//! or field source names a gid of the step or site space. The two number
//! spaces overlap: an endpoint of function 0 and the call gid 0 of the
//! first site are the same number. Without the tag, two different
//! findings — one from the endpoint, one from the call — merge into one.
//! With the tag they stand apart.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

const CAT_SHORTCUT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
kind = "remote"

[[source]]
callee = "pass.X"
out = "Return(0)"
kind = "remote"

[[summary]]
callee = "pass.X"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

/// The endpoint is on the first function of the program (index 0); the
/// `pass.X` call of the same function carries the first call gid. The
/// endpoint finding and the call finding are two different findings on
/// one flow — both must stand.
#[test]
fn the_endpoint_function_index_does_not_merge_with_a_call_gid() {
    let mut p = Program::new();
    let handler = p.declare("handler");
    let mut b = FuncBuilder::new(handler, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    let x = b.local(S);
    b.copy(req, x);
    let px = p.extern_callee("pass.X");
    let w = b.call(Disp::Static, static_call(px), false, &[x], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_SHORTCUT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    let rules: Vec<&str> = js.iter().map(|f| f.source.rule.as_str()).collect();
    assert_eq!(
        js.len(),
        2,
        "the endpoint finding and the pass.X finding are two findings: {rules:?} {js:#?}"
    );
    assert!(
        rules.contains(&"endpoint grpc"),
        "the endpoint finding stands: {rules:?}"
    );
    assert!(
        rules.contains(&"pass.X"),
        "the call finding stands: {rules:?}"
    );
}
