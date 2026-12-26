//! One flow at one call site is one finding.
//!
//! An interface call site dispatches to 3 candidates; the catalog holds a
//! sink row of each class on every candidate and on the interface method
//! itself. The sink rows of the same call site, argument and class are
//! one finding, and the finding lists every sink callee. A second class
//! on the same rows is a second finding.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const SP: Class = Class::TypeStructPointer;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    let mut js = flow::cli::findings_json(p, cat, &s.findings());
    js.sort_by(|a, b| a.sink.class.cmp(&b.sink.class));
    js
}

const CAT_DISPATCH: &str = r#"
kinds = ["k"]

[[class]]
name = "class-a"
accepts = ["k"]

[[class]]
name = "class-b"
accepts = ["k"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "k"

[[sink]]
callee = "(db.Pool).Get"
arg = 1
class = "class-a"

[[sink]]
callee = "(db.Pool).Get"
arg = 1
class = "class-b"

[[sink]]
callee = "(tx.Tx).Get"
arg = 1
class = "class-a"

[[sink]]
callee = "(tx.Tx).Get"
arg = 1
class = "class-b"

[[sink]]
callee = "(reader.QueryReader).Getx"
arg = 1
class = "class-a"

[[sink]]
callee = "(reader.QueryReader).Getx"
arg = 1
class = "class-b"
"#;

#[test]
fn one_dispatch_site_is_one_finding_per_class_with_every_sink_callee() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let recv = b.local(SP);
    let pool = p.extern_callee("(db.Pool).Get");
    let tx = p.extern_callee("(tx.Tx).Get");
    let getter = p.extern_callee("(reader.QueryReader).Getx");
    let cands = vec![
        Candidate {
            callee: pool,
            recv_type: 0,
        },
        Candidate {
            callee: tx,
            recv_type: 0,
        },
        Candidate {
            callee: getter,
            recv_type: 0,
        },
    ];
    let (site, _res) = b.call(Disp::Interface, cands, true, &[recv, v], &[S]);
    b.set_interface_method(site, "(main.store).Get");
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_DISPATCH, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(
        js.len(),
        2,
        "one finding per class, not one per sink row: {js:#?}"
    );
    let callees = ["(db.Pool).Get", "(reader.QueryReader).Getx", "(tx.Tx).Get"];
    for f in &js {
        assert_eq!(
            f.sink_callees, callees,
            "the finding lists every sink callee of the dispatch: {f:#?}"
        );
    }
    let classes: Vec<&str> = js.iter().map(|f| f.sink.class.as_str()).collect();
    assert_eq!(classes, vec!["class-a", "class-b"], "{js:#?}");
}

/// Never across arguments: the same sink rows on argument 2 give their own
/// finding.
#[test]
fn a_finding_never_merges_across_arguments() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let v2 = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let recv = b.local(SP);
    let pool = p.extern_callee("(db.Pool).Get");
    let getter = p.extern_callee("(reader.QueryReader).Getx");
    let plain = p.extern_callee("(raw.Plain).Get");
    let cands = vec![
        Candidate {
            callee: pool,
            recv_type: 0,
        },
        Candidate {
            callee: getter,
            recv_type: 0,
        },
        Candidate {
            callee: plain,
            recv_type: 0,
        },
    ];
    let (site, _res) = b.call(Disp::Interface, cands, true, &[recv, v, v2], &[S]);
    b.set_interface_method(site, "(main.store).Get");
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(
        r#"
kinds = ["k"]

[[class]]
name = "class-a"
accepts = ["k"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "k"

[[sink]]
callee = "(main.store).Get"
arg = 1
class = "class-a"

[[sink]]
callee = "(db.Pool).Get"
arg = 2
class = "class-a"

[[sink]]
callee = "(reader.QueryReader).Getx"
arg = 2
class = "class-a"
"#,
        &mut p,
    )
    .expect("catalog");
    let js = findings(&p, &cat);
    // arg 1: the interface row only (no candidate row on arg 1); arg 2: the
    // two candidate rows are one finding
    let arg1: Vec<_> = js.iter().filter(|f| f.sink.arg == 1).collect();
    let arg2: Vec<_> = js.iter().filter(|f| f.sink.arg == 2).collect();
    assert_eq!(arg1.len(), 1, "the interface row alone: {arg1:#?}");
    assert_eq!(arg2.len(), 1, "two candidate rows, one finding: {arg2:#?}");
    assert_eq!(
        arg2[0].sink_callees,
        vec!["(db.Pool).Get", "(reader.QueryReader).Getx"],
        "{arg2:#?}"
    );
}
