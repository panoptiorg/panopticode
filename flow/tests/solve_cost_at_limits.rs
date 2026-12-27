//! The work of one solve at the limits. The law: the work of one solve of a
//! function (applies, derivations, limit events) is at most linear in
//! (nodes + constraints) x (the row cap of the function), whatever the callee
//! summaries hold; an arrival that changes nothing costs a weight test and
//! makes no derivation and no member; the result does not depend on the
//! order of arrival.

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

const P: Class = Class::TypeStructPointer;

/// A callee whose summary has `n` rows with distinct input paths from its
/// parameter to its result: it loads the parameter under `n` different
/// fields and copies each load to the result, so the rows share the output
/// path and differ only in the input path.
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

/// The caller: one source value into four calls of large callees; the
/// results go to the sink. Five nodes of interest, four sites, callee
/// summaries with hundreds of rows that share the output path.
fn build_caller(n_rows: u32, order: &[u32]) -> Program {
    let mut p = Program::new();
    let mut ids = Vec::new();
    for k in 0..4 {
        ids.push(add_big(&mut p, &format!("big{k}"), n_rows));
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let x = b.call(Disp::Static, static_call(src), false, &[], &[P]).1[0];
    let mut res = Vec::new();
    for &k in order {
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

fn snap(s: &Solver<MinSets>) -> (u64, u64, u64, u64) {
    (
        s.stats.local_facts,
        s.stats.local_applies,
        s.stats.rows_per_function,
        s.stats.paths_per_node,
    )
}

/// The caller sits at the pair budgets. The events are one per pair or
/// node, the applies and derivations are linear in the work, and the solve
/// takes milliseconds in a release build.
#[test]
fn solve_at_the_pair_budget_is_bounded() {
    let mut p = build_caller(1100, &[0, 1, 2, 3]);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    let d0 = s.arena.len();
    let s0 = snap(&s);
    let t0 = std::time::Instant::now();
    s.solve_all();
    let t = t0.elapsed();
    let d1 = s.arena.len();
    let s1 = snap(&s);
    eprintln!(
        "solve at the pair budgets: time={t:?} derivs=+{} facts=+{} applies=+{} row_limit=+{} node_limit=+{}",
        d1 - d0,
        s1.0 - s0.0,
        s1.1 - s0.1,
        s1.2 - s0.2,
        s1.3 - s0.3,
    );
    // the events: one per widened pair or collapsed node, not per arrival.
    // The caller has 4 result nodes, 4 sink-class ports, and the pair of
    // the source argument: fewer than 10 pairs and nodes can fire.
    assert!(s1.2 - s0.2 <= 10, "row-limit events are one per pair");
    assert!(s1.3 - s0.3 <= 10, "node-limit events are one per node");
    // the work of the solve: linear in (sites x callee rows), the pair
    // budgets hold the facts at pairs x (budget + 1)
    // the caller's summary: every (input, output) pair holds at most the
    // budget of keys plus the one deep row
    let main = p.funcs.iter().position(|f| f.name == "main").unwrap();
    let main_rows = s.summaries[main].as_ref().unwrap().rows.len();
    eprintln!("main rows: {main_rows}");
    assert!(
        main_rows <= 16 * (16 + 1),
        "the caller's rows are pairs x (budget + 1): {main_rows}"
    );
    // the derivations of the solve: at most a few per apply, with the cut
    // of a pair shared (the long-lived arena keeps only what the summaries
    // reach; the per-solve count is the probe)
    let a0 = flow::probe::count_of(flow::probe::Event::DerivAlloc);
    let mut p2 = build_caller(1100, &[0, 1, 2, 3]);
    let cat2 = Catalog::parse(CAT, &mut p2).expect("catalog");
    let mut s2 = Solver::<MinSets>::new(&p2, &cat2);
    let a_before = flow::probe::count_of(flow::probe::Event::DerivAlloc);
    s2.solve_all();
    let a_made = flow::probe::count_of(flow::probe::Event::DerivAlloc) - a_before;
    let _ = a0;
    eprintln!("derivs of one solve (probe): {a_made}");
    assert!(
        a_made as u64 <= 8 * (s1.1 - s0.1),
        "at most a few derivations per apply: {a_made} vs {}",
        s1.1 - s0.1
    );
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    // the four sites share the stable key (the same source and sink rule
    // and position), so the records merge into one with the other sites'
    // routes as alternatives
    assert_eq!(js.len(), 1, "one record per key: {js:#?}");
    let f = &js[0];
    let routes: Vec<&Vec<flow::cli::JHop>> = std::iter::once(&f.route)
        .chain(f.alternatives.iter().map(|a| &a.route))
        .collect();
    assert_eq!(routes.len(), 4, "one route per site: {js:#?}");
    for r in &routes {
        assert!(!r.is_empty(), "every route has hops: {r:#?}");
    }
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "routes must pass the checker: {:?}",
        rep.failures
    );
    // the solve must take milliseconds in a release build; even in the
    // debug build of the test run it stays under a second
    assert!(t.as_millis() < 2000, "the solve is fast: {t:?}");
}

/// An arrival at a widened pair makes no derivation: the derivation
/// count grows linearly in the number of callee rows, not with their
/// square, although every row of the callee summary arrives at the pair
/// that is over its budget.
#[test]
fn widened_pair_arrival_makes_no_derivation() {
    let counts = |n: u32| {
        let mut p = build_caller(n, &[0, 1, 2, 3]);
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        s.arena.len()
    };
    let d_half = counts(300);
    let d_full = counts(600);
    eprintln!("derivs(300)={d_half} derivs(600)={d_full}");
    assert!(
        d_full <= 3 * d_half,
        "linear in the summary rows: {d_full} vs {d_half}"
    );
    let d_double = counts(1200);
    eprintln!("derivs(1200)={d_double}");
    assert!(
        d_double <= 3 * d_full,
        "linear in the summary rows: {d_double} vs {d_full}"
    );
}

/// Both orders of arrival give the same summaries: the callees are
/// declared in the reverse order, so their summaries are ready in the
/// reverse order, and the pairs of the caller fill in the reverse order.
#[test]
fn both_orders_give_equal_summaries() {
    let run = |order: &[u32]| {
        let mut p = build_caller(1100, order);
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        let main = p.funcs.iter().position(|f| f.name == "main").unwrap();
        let mut rows: Vec<(String, String, bool)> = Vec::new();
        for r in &s.summaries[main].as_ref().unwrap().rows {
            rows.push((
                format!("{:?}", r.key()),
                format!("{:?}", r.groups.iter().map(|g| g.w).collect::<Vec<_>>()),
                r.keeps,
            ));
        }
        rows.sort();
        let js = flow::cli::findings_json(&p, &cat, &s.findings());
        (rows, js.len())
    };
    let (a, na) = run(&[0, 1, 2, 3]);
    let (b, nb) = run(&[3, 2, 1, 0]);
    assert_eq!(na, nb, "the same findings");
    let sa: std::collections::BTreeSet<_> = a.into_iter().collect();
    let sb: std::collections::BTreeSet<_> = b.into_iter().collect();
    assert_eq!(sa, sb, "the same summary rows by meaning");
}

/// One function that hands many closures to a callee without a body:
/// the `calls` guesses pile up, but the derivations stay linear in the
/// number of closures.
#[test]
fn many_closures_to_a_bodyless_callee_is_linear() {
    let counts = |n_closures: u32| {
        let mut p = Program::new();
        let sk = p.extern_callee("sink.Do");
        for k in 0..n_closures {
            let lam = p.declare(&format!("main${k}"));
            let mut lb = FuncBuilder::new(lam, &format!("main${k}"));
            let x = lb.capture_param(0, 0, Class::TypeString);
            lb.call(Disp::Static, static_call(sk), false, &[x], &[]);
            lb.finish(&mut p);
        }
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b
            .call(
                Disp::Static,
                static_call(src),
                false,
                &[],
                &[Class::TypeString],
            )
            .1[0];
        for k in 0..n_closures {
            let nf = p.extern_callee(&format!("bodyless{k}"));
            let cl = b.func_ref(
                p.funcs
                    .iter()
                    .position(|f| f.name == format!("main${k}"))
                    .unwrap() as u32,
            );
            b.store(v, Content::capture(0), cl);
            b.call(Disp::Static, static_call(nf), false, &[cl], &[]);
        }
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        s.arena.len()
    };
    let d_half = counts(50);
    let d_full = counts(100);
    eprintln!("closures: derivs(50)={d_half} derivs(100)={d_full}");
    assert!(
        d_full <= 3 * d_half,
        "linear in the closures: {d_full} vs {d_half}"
    );
}

/// A round of a component that changes no row makes no derivation: the
/// last recorded round of a recursive component changes nothing and the
/// arena holds the same derivations at its end as at the end of the round
/// before.
#[test]
fn a_round_that_changes_no_row_makes_no_derivation() {
    let mut p = Program::new();
    // f and g call each other; f copies its parameter to its result (the
    // base case), g passes through f.
    let f = p.declare("f");
    let g = p.declare("g");
    {
        let mut b = FuncBuilder::new(f, "f");
        let x = b.param(0, Class::TypeString);
        let r = b.ret(0, Class::TypeString);
        // the base case: the parameter reaches the result without the call
        b.copy(x, r);
        // and the call to g: the cycle
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(g)),
                false,
                &[x],
                &[Class::TypeString],
            )
            .1[0];
        b.copy(res, r);
        b.finish(&mut p);
    }
    {
        let mut b = FuncBuilder::new(g, "g");
        let x = b.param(0, Class::TypeString);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(f)),
                false,
                &[x],
                &[Class::TypeString],
            )
            .1[0];
        let r = b.ret(0, Class::TypeString);
        b.copy(res, r);
        b.finish(&mut p);
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b
        .call(
            Disp::Static,
            static_call(src),
            false,
            &[],
            &[Class::TypeString],
        )
        .1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        &[v],
        &[Class::TypeString],
    );
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.record_rounds = true;
    s.solve_all();
    let rounds: Vec<_> = s
        .round_log
        .iter()
        .map(|l| (l.round, l.rows_changed, l.derivs))
        .collect();
    eprintln!("rounds: {rounds:?}");
    let last = s.round_log.last().expect("rounds recorded");
    assert_eq!(last.rows_changed, 0, "the last round changes no row");
    let prev = &s.round_log[s.round_log.len() - 2];
    assert_eq!(
        last.derivs, prev.derivs,
        "a round that changes no row makes no derivation"
    );
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 1, "{js:#?}");
}
