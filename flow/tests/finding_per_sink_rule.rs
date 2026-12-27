//! One finding per (source site, sink site, sink rule). Two hits that share
//! the key differ only in the route or the guess set — here: the same source
//! call feeds the same sink site through two parameters — and one finding,
//! the best, stands for them; the other is counted in `findings_merged`.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
kinds = ["remote"]

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

#[test]
fn two_hits_on_one_sink_site_are_one_finding() {
    let mut p = Program::new();
    // helper: entered by two endpoints, both parameters flow into the one
    // sink site: two hits with the same (source site, sink site, sink rule),
    // different source param
    let helper = p.declare("helper");
    let mut hb = FuncBuilder::new(helper, "helper");
    let h0 = hb.param(0, S);
    let h1 = hb.param(1, S);
    let m = hb.local(S);
    hb.copy(h0, m);
    hb.copy(h1, m);
    hb.call(
        Disp::Static,
        static_call(p.extern_callee("sink.Do")),
        false,
        &[m],
        &[],
    );
    hb.endpoint("grpc", &[0]);
    hb.endpoint("grpc", &[1]);
    hb.finish(&mut p);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    eprintln!("DEDUP FINDINGS: {js:#?}");
    assert_eq!(js.len(), 1, "one finding per sink site: {js:#?}");
    assert!(
        s.findings_merged.get() >= 1,
        "the second hit is counted as merged (got {})",
        s.findings_merged.get()
    );
}
