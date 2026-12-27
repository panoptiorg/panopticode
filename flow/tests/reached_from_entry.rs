//! The `reached_from_entry` mark of a finding. OUTPUT ONLY: no finding is
//! dropped for it. A function runs without a caller when it has an
//! endpoint or when nothing calls it, directly or through a function
//! value; a closure literal that the program holds as a value has an
//! incoming edge, so only the calls decide.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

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
"#;

const S: Class = Class::TypeString;

fn run(p: &mut Program) -> Vec<flow::cli::JFinding> {
    p.seal();
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    s.solve_all();
    flow::cli::findings_json(p, &cat, &s.findings())
}

/// A flow from the source to the sink inside one function.
fn add_flow(p: &mut Program, id: u32, name: &str) {
    let mut b = FuncBuilder::new(id, name);
    let x = b
        .call(
            Disp::Static,
            static_call(p.extern_callee("src.Get")),
            false,
            &[],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(p);
}

/// An uncalled helper with a lowercase name: the neutral entry rule makes
/// it an entry (nothing calls it), so its finding is marked reached. The
/// finding exists either way: the mark drops nothing.
#[test]
fn an_uncalled_helper_is_reached_and_kept() {
    let mut p = Program::new();
    let helper = p.declare("helper");
    add_flow(&mut p, helper, "helper");
    // main calls nothing; the helper has no caller at all
    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let v = mb.local(S);
    let _ = v;
    mb.finish(&mut p);
    let js = run(&mut p);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert!(js[0].reached_from_entry, "{js:#?}");
    assert_eq!(js[0].tier, 1);
    assert!(js[0].guesses.is_empty());
}

/// A closure literal that the program holds as a function value but never
/// calls: it has an incoming edge of the call graph, so it is no entry,
/// and its finding is marked not reached — but it is kept.
#[test]
fn a_never_run_closure_literal_is_marked_not_reached() {
    let mut p = Program::new();
    let lam = p.declare("main$1");
    add_flow(&mut p, lam, "main$1");
    let main = p.declare("main");
    let mut mb = FuncBuilder::new(main, "main");
    let f = mb.func_ref(lam);
    let keep = mb.local(S);
    mb.copy(f, keep);
    mb.finish(&mut p);
    let js = run(&mut p);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert!(!js[0].reached_from_entry, "{js:#?}");
    assert_eq!(js[0].tier, 1);
}

/// The mark is the only field that differs: the same flow in a called
/// closure gives the same finding in every other field.
#[test]
fn the_mark_changes_no_other_field() {
    let build = |called: bool| -> (Program, Vec<flow::cli::JFinding>) {
        let mut p = Program::new();
        let lam = p.declare("main$1");
        add_flow(&mut p, lam, "main$1");
        let main = p.declare("main");
        let mut mb = FuncBuilder::new(main, "main");
        let f = mb.func_ref(lam);
        if called {
            let x = mb.local(S);
            mb.call_value(f, &[x], &[]);
        } else {
            let keep = mb.local(S);
            mb.copy(f, keep);
        }
        mb.finish(&mut p);
        let js = run(&mut p);
        (p, js)
    };
    let (_, uncalled) = build(false);
    let (_, called) = build(true);
    assert_eq!(uncalled.len(), 1);
    assert_eq!(called.len(), 1);
    let mut a = uncalled[0].clone();
    let b = &called[0];
    assert!(!a.reached_from_entry);
    assert!(b.reached_from_entry);
    a.reached_from_entry = b.reached_from_entry;
    assert_eq!(a, *b, "{a:#?} vs {b:#?}");
}
