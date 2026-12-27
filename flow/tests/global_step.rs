//! The global step of the findings: a value that a function writes into a
//! global variable reaches the functions that read the variable, through any
//! number of functions that copy one global variable into another. The step
//! is a reachability over facts, so its work does not grow with the number
//! of ways to walk the same variables.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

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
const P: Class = Class::TypePointer;

/// `set` writes the source into the first variable.
fn set(p: &mut Program, var: &str) {
    let f = p.declare("set");
    let mut b = FuncBuilder::new(f, "set");
    let c = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0];
    let g = b.global(p, var, P);
    b.store(v, Content::deref(), g);
    b.finish(p);
}

/// A function that copies the variable `from` into the variable `to`.
fn copy(p: &mut Program, name: &str, from: &str, to: &str) {
    let f = p.declare(name);
    let mut b = FuncBuilder::new(f, name);
    let a = b.global(p, from, P);
    let x = b.local(S);
    b.load(a, Content::deref(), x);
    let t = b.global(p, to, P);
    b.store(x, Content::deref(), t);
    b.finish(p);
}

/// `show` passes the variable to the sink.
fn show(p: &mut Program, var: &str) {
    let f = p.declare("show");
    let mut b = FuncBuilder::new(f, "show");
    let g = b.global(p, var, P);
    let x = b.local(S);
    b.load(g, Content::deref(), x);
    let c = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(c), false, &[x], &[]);
    b.finish(p);
}

struct Out {
    findings: Vec<Finding>,
    facts: u64,
    applies: u64,
}

fn solve(mut prog: Program) -> Out {
    prog.seal();
    let cat = Catalog::parse(CAT, &mut prog).expect("catalog");
    let mut s = Solver::<MinSets>::new(&prog, &cat);
    s.solve_all();
    let findings = s.findings();
    let g = s.global.get();
    Out {
        findings,
        facts: g.facts,
        applies: g.applies,
    }
}

#[test]
fn a_value_passes_six_copies_between_global_variables() {
    let mut p = Program::new();
    set(&mut p, "pkg.g0");
    for i in 0..6 {
        copy(
            &mut p,
            &format!("copy{i}"),
            &format!("pkg.g{i}"),
            &format!("pkg.g{}", i + 1),
        );
    }
    show(&mut p, "pkg.g6");
    let o = solve(p);
    assert_eq!(o.findings.len(), 1, "{:#?}", o.findings);
    assert_eq!(o.findings[0].tier, 1);
    let text = o.findings[0].route_text();
    for i in 0..6 {
        assert!(text.contains(&format!("copy{i}:")), "{text}");
    }
    assert!(text.contains("set:") && text.contains("show:"), "{text}");
}

#[test]
fn a_variable_that_no_copy_reaches_gives_no_finding() {
    let mut p = Program::new();
    set(&mut p, "pkg.g0");
    for i in 0..6 {
        copy(
            &mut p,
            &format!("copy{i}"),
            &format!("pkg.g{i}"),
            &format!("pkg.g{}", i + 1),
        );
    }
    show(&mut p, "pkg.other");
    assert!(solve(p).findings.is_empty());
}

/// Twelve variables, a copy function for each ordered pair. The walks from
/// the first variable to the last are very many; the facts are twelve.
#[test]
fn the_work_follows_the_facts_not_the_walks() {
    const N: usize = 12;
    let mut p = Program::new();
    set(&mut p, "pkg.g0");
    for i in 0..N {
        for j in 0..N {
            if i != j {
                copy(
                    &mut p,
                    &format!("copy_{i}_{j}"),
                    &format!("pkg.g{i}"),
                    &format!("pkg.g{j}"),
                );
            }
        }
    }
    show(&mut p, &format!("pkg.g{}", N - 1));
    let o = solve(p);
    assert_eq!(o.findings.len(), 1, "{:#?}", o.findings.len());
    assert_eq!(o.findings[0].tier, 1);
    assert_eq!(o.facts, N as u64, "one fact for each variable");
    assert!(
        o.applies <= (N * N) as u64,
        "each fact is applied once: {} applies",
        o.applies
    );
    // the route is one of the shortest: set, one copy, show
    let text = o.findings[0].route_text();
    assert!(text.contains(&format!("copy_0_{}:", N - 1)), "{text}");
}

/// A copy cycle between two variables ends.
#[test]
fn a_cycle_of_copies_ends() {
    let mut p = Program::new();
    set(&mut p, "pkg.a");
    copy(&mut p, "ab", "pkg.a", "pkg.b");
    copy(&mut p, "ba", "pkg.b", "pkg.a");
    show(&mut p, "pkg.b");
    let o = solve(p);
    assert_eq!(o.findings.len(), 1);
    assert_eq!(o.facts, 2);
}

/// With a memory limit that the process is already over, the function
/// solves go on (a solve whose work reaches a check is defaulted, the run
/// continues); the finding walk still stops at the limit and gives no
/// findings.
#[test]
fn the_memory_limit_stops_the_run() {
    let mut p = Program::new();
    set(&mut p, "pkg.a");
    show(&mut p, "pkg.a");
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.max_rss_bytes = 1;
    s.solve_all();
    // the function solves do not stop the run
    assert!(!s.memory_stop.get());
    // the finding walk stops and says so
    assert!(s.findings().is_empty());
    assert!(s.memory_stop.get());
}

/// Two functions write the source into the same variable and one function
/// shows it: each source has its own finding.
#[test]
fn each_source_of_a_shared_variable_is_reported() {
    let mut p = Program::new();
    for name in ["first", "second"] {
        let f = p.declare(name);
        let mut b = FuncBuilder::new(f, name);
        let c = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0];
        let g = b.global(&mut p, "pkg.a", P);
        b.store(v, Content::deref(), g);
        b.finish(&mut p);
    }
    show(&mut p, "pkg.a");
    let o = solve(p);
    assert_eq!(o.findings.len(), 2, "{:#?}", o.findings);
    assert_ne!(
        o.findings[0].source_site, o.findings[1].source_site,
        "{:#?}",
        o.findings
    );
}
