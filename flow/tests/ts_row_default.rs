//! The typed default of a callee whose catalog rows are only source or
//! sink rows. ONE rule for the solver and the
//! route checker (`Catalog::default_parts`): such a callee gets the RESULT
//! part of the typed default (its inputs reach its results) and NOT the
//! leaf_out part (no write into the receiver or a pointer argument); a
//! summary or a neutral row replaces the default.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "ext.SinkOnly"
arg = 0
class = "sql"
accepts = ["remote"]

[[source]]
callee = "ext.SrcOnly"
out = "Return(0)"
kind = "remote"
"#;

/// `v := src.Get(); y := ext.SinkOnly(v); sink.Do(y); z := ext.SrcOnly(); sink.Do(z)`.
/// `ext.SinkOnly` and `ext.SrcOnly` have no body and only a sink (and a
/// source) row. The finding through `ext.SinkOnly` rides the typed
/// default (its input reaches its result); the checker must accept it.
#[test]
fn a_default_through_a_row_only_callee_passes_check_routes() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let row = p.extern_callee("ext.SinkOnly");
    let y = b.call(Disp::Static, static_call(row), false, &[v], &[S]).1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[y], &[]);
    let src2 = p.extern_callee("ext.SrcOnly");
    let z = b.call(Disp::Static, static_call(src2), false, &[], &[S]).1[0];
    b.call(Disp::Static, static_call(sink), false, &[z], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let findings = flow::cli::findings_json(&p, &cat, &s.findings());
    assert!(
        findings
            .iter()
            .any(|f: &JFinding| f.route.iter().any(|h| h.kind == "default")),
        "no finding rides the typed default: {:?}",
        findings
            .iter()
            .map(|f| f.route.iter().map(|h| h.kind.clone()).collect::<Vec<_>>())
            .collect::<Vec<_>>()
    );
    let r = flow::check::check_routes(&p, &cat, &findings);
    assert!(
        r.failures.is_empty(),
        "check-routes failures: {:?}",
        r.failures
    );
}

const HANDLE_CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "(lib.Handle).Exec"
arg = 1
class = "sql"
accepts = ["remote"]
"#;

/// `h.Exec(ctx, v); x := h.Query(); sink.Do(x)`: a value passed to a
/// sink-row method of a handle must not write itself into the handle (the
/// default has no leaf_out part for a callee with a sink row), so the
/// later clean call on the same handle makes no finding. The TRUE twin —
/// the value passed to the second call itself — still fires.
#[test]
fn a_sink_row_call_does_not_write_into_its_receiver() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let h = b.local(Class::TypeStructPointer);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let exec = p.extern_callee("(lib.Handle).Exec");
    b.call(Disp::Static, static_call(exec), true, &[h, v], &[]);
    let query = p.extern_callee("(lib.Handle).Query");
    let x = b.call(Disp::Static, static_call(query), true, &[h], &[S]).1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(HANDLE_CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let findings = flow::cli::findings_json(&p, &cat, &s.findings());
    // the only finding is the sink row of Exec itself; the Query call is
    // clean, because Exec's typed default has no leaf_out part
    assert!(
        findings
            .iter()
            .any(|f| f.route.iter().any(|h| h.kind == "model"
                && h.rule_kind == "sink"
                && h.text.contains("(lib.Handle).Exec"))),
        "the sink row of Exec did not fire: {findings:?}"
    );
    for f in &findings {
        let sink_hop = f
            .route
            .iter()
            .find(|h| h.kind == "model" && h.rule_kind == "sink")
            .expect("every finding ends at a sink");
        assert!(
            !sink_hop.text.contains("sink.Do"),
            "a finding left Exec through the receiver: {:?}",
            f.route
        );
    }
}
