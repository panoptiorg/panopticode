//! The progress line of a function solve names how its openings grow: the
//! per-function counters (openings, instances, defaults, made nodes, the
//! budget, the widened pairs, the in ports, the static nodes) are on the
//! line, and the made nodes plus the static nodes are the nodes of the
//! line. The stats JSON holds the log2 histograms of the made nodes and of
//! the facts over the static size, and the histogram counts sum to the
//! number of solved functions.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Progress, Solver};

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

const P: Class = Class::TypeStructPointer;

/// A callee with `n` rows from its parameter to its result (distinct input
/// paths): each call makes the solve compose the fact with every row.
fn add_big(p: &mut Program, name: &str, n: u32) -> u32 {
    let f = p.declare(name);
    let mut b = FuncBuilder::new(f, name);
    let x = b.param(0, P);
    let r = b.ret(0, P);
    for k in 0..n {
        let fld = p.field(&format!("g{k}"));
        let t = b.local(P);
        b.load(x, fld, t);
        b.copy(t, r);
    }
    b.finish(p);
    f
}

/// A caller whose solve crosses the 4096 applies that one progress line
/// needs: one source value through `ncalls` large callees into the sink.
fn build(nrows: u32, ncalls: usize) -> Program {
    let mut p = Program::new();
    let mut ids = Vec::new();
    for k in 0..ncalls {
        ids.push(add_big(&mut p, &format!("big{k}"), nrows));
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let x = b.call(Disp::Static, static_call(src), false, &[], &[P]).1[0];
    let mut res = Vec::new();
    for (k, _) in ids.iter().enumerate() {
        let c = p.extern_callee(&format!("big{k}"));
        let r = b.call(Disp::Static, static_call(c), false, &[x], &[P]).1[0];
        res.push(r);
    }
    let sk = p.extern_callee("sink.Do");
    for r in &res {
        b.call(Disp::Static, static_call(sk), false, &[*r], &[]);
    }
    b.finish(&mut p);
    p.seal();
    p
}

const FIELDS: [&str; 9] = [
    "fn_openings",
    "fn_openings_reused",
    "fn_instances",
    "fn_defaulted",
    "fn_nodes_made",
    "fn_open_budget",
    "fn_pairs_widened",
    "fn_in_ports",
    "fn_static_nodes",
];

fn num_of(line: &str, name: &str) -> u64 {
    line.split_whitespace()
        .find(|w| w.starts_with(name) && w[name.len()..].starts_with('='))
        .unwrap_or_else(|| panic!("the line has no {name}: {line}"))[name.len() + 1..]
        .parse()
        .unwrap_or_else(|e| panic!("{name} is not a number: {e}"))
}

#[test]
fn a_progress_line_has_the_opening_fields() {
    let mut p = build(512, 16);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    let mut pr = Progress::every_ms(0);
    let sink = pr.capture_on();
    s.progress = Some(pr);
    s.solve_all();
    let lines = sink.lock().expect("capture");
    let line = lines
        .iter()
        .find(|l| l.contains("in_fn="))
        .expect("one progress line of a function solve");
    for f in FIELDS {
        assert!(
            line.split_whitespace()
                .any(|w| w.starts_with(f) && w[f.len()..].starts_with('=')),
            "the line has no {f}: {line}"
        );
    }
    let nodes = num_of(line, "fn_nodes");
    let made = num_of(line, "fn_nodes_made");
    let stat = num_of(line, "fn_static_nodes");
    assert_eq!(
        made + stat,
        nodes,
        "fn_nodes_made + fn_static_nodes must be fn_nodes: {line}"
    );
    assert!(num_of(line, "fn_open_budget") > 0, "the line has a budget");
}

#[test]
fn opening_histograms_sum_to_the_solved_functions() {
    let mut p = build(8, 4);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let names: Vec<String> = p.funcs.iter().map(|f| f.name.clone()).collect();
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let op = flow::solve::opening_progress_names(&names, &s.fn_times);
    assert!(op.solved_functions > 0, "the solve solved functions");
    assert_eq!(
        op.solved_functions as usize,
        s.fn_times.len(),
        "one histogram entry per solved function"
    );
    let nodes_sum: u64 = op.nodes_made_over_static_log2.iter().sum();
    let facts_sum: u64 = op.facts_over_static_log2.iter().sum();
    assert_eq!(
        nodes_sum, op.solved_functions,
        "the nodes histogram counts every solved function"
    );
    assert_eq!(
        facts_sum, op.solved_functions,
        "the facts histogram counts every solved function"
    );
    for e in &op.top_nodes_made_over_static {
        assert!(e.static_size > 0, "every entry names its static size");
    }
    assert!(op.top_nodes_made_over_static.len() <= 20);
    assert!(op.top_facts_over_static.len() <= 20);
}
