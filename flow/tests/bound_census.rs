//! The fact census of a function that crosses the facts bound: one stats
//! entry per crossing, computed before the facts of the stopped solve are
//! dropped. A function under the bound writes no census.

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

/// A wide helper: `m` parameters, each copied to `n` returns — `m*n` rows
/// of static facts with a static size far below them.
fn add_big(p: &mut Program, name: &str, m: usize, n: usize) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let mut ps = Vec::new();
    for k in 0..m {
        ps.push(b.param(k as u32, S));
    }
    let mut rs = Vec::new();
    for k in 0..n {
        rs.push(b.ret(k as u32, S));
    }
    for r in &rs {
        for x in &ps {
            b.copy(*x, *r);
        }
    }
    b.finish(p);
    id
}

/// `big(3, 3)` called with constants: its 9 copy facts cross the bound of
/// its 6 static nodes, with no opening and no guess anywhere — every
/// census field is hand-checkable.
fn build_small_wide() -> Program {
    let mut p = Program::new();
    let big = add_big(&mut p, "big", 3, 3);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let c = b.constant(&mut p, "x", S);
    b.call(
        Disp::Static,
        static_call(Callee::Func(big)),
        false,
        &[c, c, c],
        &[S],
    );
    b.finish(&mut p);
    p.seal();
    p
}

#[test]
fn a_function_under_the_bound_writes_no_census() {
    let mut p = build_small_wide();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    assert!(
        s.stats.bound_census.is_empty(),
        "no function crossed, so no census entry"
    );
}

#[test]
fn a_crossing_function_gets_a_hand_checked_census() {
    let mut p = build_small_wide();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.facts_per_static = 1;
    s.solve_all();
    // The without-openings solve also crossed (the facts are static), so
    // the function is defaulted: one census entry per crossing.
    assert_eq!(s.stats.bound_census.len(), 2, "one entry per crossing");
    for (k, e) in s.stats.bound_census.iter().enumerate() {
        assert_eq!(e.function, "big");
        assert_eq!(e.crossing, (k + 1) as u32);
        // S = 3 params + 3 returns = 6 nodes, no sites; the bound is 6 and
        // the 9 copy facts cross it.
        assert_eq!(e.static_size, 6);
        assert_eq!(e.facts, 9);
        // Copies carry no paths: every fact reaches a node (a return node or
        // the argument of the call) at the empty path, both sides of every
        // fact are the empty path, and no fact holds any path content.
        // The 6 nodes (3 parameters, 3 returns) each hold the empty path:
        // the parameters 1 fact each (their own value), the returns 2 each.
        assert_eq!(e.facts_on_ports, 0);
        assert_eq!(e.distinct_nodes, 6);
        assert_eq!(e.distinct_node_paths, 6);
        assert_eq!(e.facts_per_node_path, vec![3, 3, 0, 0, 0, 0, 0, 0]);
        assert_eq!(e.top_nodes.iter().map(|n| n.facts).sum::<u64>(), 9);
        assert!(e.top_nodes.iter().all(|n| n.paths == 1));
        assert_eq!(e.path_length.get("0"), Some(&18));
        assert_eq!(e.path_length.len(), 1);
        assert!(e.path_content.is_empty());
        // The roots are the three parameters; the copies of `param 0` and
        // `param 1` reach the return nodes four times each (3 returns plus
        // the row into the call), `param 2` once.
        assert_eq!(e.top_roots.len(), 3);
        assert!(e.top_roots.iter().all(|(r, _)| r.starts_with("param ")));
        assert_eq!(e.top_roots.iter().map(|(_, n)| n).sum::<u64>(), 9);
        assert_eq!(e.top_roots[0], ("param 0".to_string(), 4));
        // Copies carry no guesses: every fact holds one minimal set, and
        // there are no atoms.
        assert_eq!(e.guess_sets_per_fact, vec![9]);
        assert!(e.top_guess_atoms.is_empty());
        assert_eq!(e.distinct_guess_atoms, 0);
        assert_eq!(e.widened_pairs, 0);
        assert_eq!(e.node_collapses, 0);
        assert_eq!(e.row_caps, 0);
    }
}

/// The openings shape of the facts-bound tests: `main` runs the source
/// through 6 sites of `relay`, each with a fresh function value of the
/// wide `big`. The facts of `main` grow past the bound of its static
/// size, and the census names what they are: they come from the source
/// and the function values, and they carry guess atoms.
#[test]
fn the_census_names_the_roots_and_atoms_of_a_wider_crossing() {
    let mut p = Program::new();
    let big = add_big(&mut p, "big", 2, 20);
    let relay = {
        let id = p.declare("relay");
        let mut b = FuncBuilder::new(id, "relay");
        let cb = b.param(0, Class::TypeFunction);
        let x = b.param(1, S);
        let r = b.ret(0, S);
        let y = b.call_value(cb, &[x], &[S]).1[0];
        b.copy(y, r);
        b.finish(&mut p);
        id
    };
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let mut last = v;
    for _ in 0..6 {
        let f = b.func_ref(big);
        last = b
            .call(
                Disp::Static,
                static_call(Callee::Func(relay)),
                false,
                &[f, last],
                &[S],
            )
            .1[0];
    }
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[last], &[]);
    b.finish(&mut p);
    p.seal();

    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.facts_per_static = 1;
    s.solve_all();
    // `big` crossed twice (its facts are static); `main` crossed once and
    // was solved again without the openings.
    let bigs: Vec<_> = s
        .stats
        .bound_census
        .iter()
        .filter(|e| e.function == "big")
        .collect();
    let mains: Vec<_> = s
        .stats
        .bound_census
        .iter()
        .filter(|e| e.function == "main")
        .collect();
    assert_eq!(bigs.len(), 2, "big crossed twice");
    assert_eq!(bigs[0].crossing, 1);
    assert_eq!(bigs[1].crossing, 2);
    assert_eq!(mains.len(), 1, "main crossed once");
    assert_eq!(mains[0].crossing, 1);
    // The facts of `big` are its copies: every fact sits on a parameter,
    // and no fact carries a guess.
    for e in &bigs {
        assert_eq!(e.facts_on_ports, 0);
        assert!(e.distinct_node_paths > 0);
        assert_eq!(e.guess_sets_per_fact.first(), Some(&e.facts));
        assert_eq!(e.distinct_guess_atoms, 0);
        assert!(e.top_roots.iter().all(|(r, _)| r.starts_with("param ")));
    }
    // The facts of `main` come from the source and the function values,
    // and they carry guess atoms; some of their paths are widened.
    let e = mains[0];
    assert!(e.facts > 0);
    assert_eq!(e.facts_on_ports, 0);
    assert!(e.distinct_node_paths > 0);
    assert_eq!(e.top_roots[0].0, "source");
    assert!(
        e.top_roots
            .iter()
            .any(|(r, _)| r.contains("function value")),
        "the function values are named as roots: {:?}",
        e.top_roots
    );
    assert!(e.distinct_guess_atoms > 0);
    assert!(e.top_guess_atoms.len() <= 20);
    assert!(
        e.path_length.get("widened").copied().unwrap_or(0) > 0,
        "widened paths are a bucket of their own: {:?}",
        e.path_length
    );
    // Every fact holds at least one minimal guess set, so the histogram
    // counts every fact.
    assert_eq!(e.guess_sets_per_fact.iter().sum::<u64>(), e.facts);
}
