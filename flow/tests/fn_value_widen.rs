//! A widened function-value fact is dropped, not spread. A function-value
//! fact resolves a call only when its input and output paths are empty and
//! it keeps (`apply_func_value`); a limit widened it, so it can never
//! resolve a call — in this function or in a caller after the export — and
//! it carries nothing: the widening drops it instead of spreading it over
//! every node the object reaches. Taint facts widen.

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
const F: Class = Class::TypeFunction;
const O: Class = Class::TypeOpaque;

/// `x -> sink.Do(x)`
fn add_closure(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let x = b.param(0, S);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(p);
    id
}

/// A factory that returns an object with `n` closures, one field each
/// (`spread = false`), or one closure in `n` fields (`spread = true`: the
/// store node holds more paths than the budget, so the pair of the
/// function-value facts widens and the value dies).
fn add_factory(p: &mut Program, name: &str, n: usize, closures: &[u32], spread: bool) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let o = b.local(O);
    for j in 0..n {
        let g = if spread {
            closures[0]
        } else {
            closures[j % closures.len()]
        };
        let fv = b.func_ref(g);
        let f = p.field(&format!("m{j}"));
        b.store(fv, f, o);
    }
    let r = b.ret(0, O);
    b.copy(o, r);
    b.finish(p);
    id
}

/// The flow builder: source -> factory objects -> `obj.method(src)` (the
/// method loaded from the field `m0`), plus a chain of `filler` copy nodes
/// the facts spread through.
fn add_builder(p: &mut Program, name: &str, factory: u32, calls: usize, filler: usize) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[O]).1[0];
    let f0 = p.field("m0");
    let m = b.local(F);
    let mut first = None;
    for _ in 0..calls {
        let w = b
            .call(
                Disp::Static,
                static_call(Callee::Func(factory)),
                false,
                &[],
                &[O],
            )
            .1[0];
        if first.is_none() {
            first = Some(w);
        }
        if calls == 1 {
            b.load(w, f0, m);
        }
    }
    let s = b.local(S);
    b.copy(v, s);
    let _ = b.call_value(m, &[s], &[]);
    let mut last = first.unwrap();
    for _ in 0..filler {
        let t = b.local(O);
        b.copy(last, t);
        last = t;
    }
    b.finish(p);
    id
}

/// The widened-value builder: the value is loaded from the object, stored
/// into 20 fields of one holder (the node holds more paths than the
/// budget), loaded back into the call holder, and called. Under a small
/// row cap the pair of the value's facts widens before the call reads it.
fn add_widen_builder(p: &mut Program, name: &str, factory: u32) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[O]).1[0];
    let w = b
        .call(
            Disp::Static,
            static_call(Callee::Func(factory)),
            false,
            &[],
            &[O],
        )
        .1[0];
    let f0 = p.field("m0");
    let m = b.local(F);
    b.load(w, f0, m);
    let o2 = b.local(O);
    for k in 0..20 {
        let g = p.field(&format!("g{k}"));
        b.store(m, g, o2);
    }
    let g0 = p.field("g0");
    let m2 = b.local(F);
    b.load(o2, g0, m2);
    let s = b.local(S);
    b.copy(v, s);
    let _ = b.call_value(m2, &[s], &[]);
    b.finish(p);
    id
}

/// A taint-only chain: source -> `n` copies -> sink. No function values
/// anywhere.
fn add_taint_chain(p: &mut Program, name: &str, n: usize) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let src = p.extern_callee("src.Get");
    let sk = p.extern_callee("sink.Do");
    let mut last = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    for _ in 0..n {
        let t = b.local(S);
        b.copy(last, t);
        last = t;
    }
    b.call(Disp::Static, static_call(sk), false, &[last], &[]);
    b.finish(p);
    id
}

fn build_factory_shape(spread: bool) -> (Program, u32) {
    let mut p = Program::new();
    let mut closures = Vec::new();
    for k in 0..40 {
        closures.push(add_closure(&mut p, &format!("closure{k}")));
    }
    let n = if spread { 40 } else { 12 };
    let factory = add_factory(&mut p, "factory", n, &closures, spread);
    let builder = add_builder(&mut p, "builder", factory, 1, 30);
    p.seal();
    (p, builder)
}

/// What one solve gave, as owned data (the solver borrows the program).
struct Run {
    findings: Vec<flow::solve::Finding>,
    defaulted: u64,
    drops: u64,
    rows_cap: u64,
    path_cuts: u64,
    node_collapses: u64,
    builder_facts: usize,
    // (fn_pairs_widened is usize in FnTime; held as u64 below)
    builder_pairs_widened: u64,
    /// Exact rows stored into a pair a limit had touched (the fair-share
    /// and order-freeness swaps).
    kept_exact: u64,
}

/// `add_widen_builder` with `n` g-stores instead of 20.
fn add_widen_builder_n(p: &mut Program, name: &str, factory: u32, n: usize) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[O]).1[0];
    let w = b
        .call(
            Disp::Static,
            static_call(Callee::Func(factory)),
            false,
            &[],
            &[O],
        )
        .1[0];
    let f0 = p.field("m0");
    let m = b.local(F);
    b.load(w, f0, m);
    let o2 = b.local(O);
    for k in 0..n {
        let g = p.field(&format!("g{k}"));
        b.store(m, g, o2);
    }
    let g0 = p.field("g0");
    let m2 = b.local(F);
    b.load(o2, g0, m2);
    let s = b.local(S);
    b.copy(v, s);
    let _ = b.call_value(m2, &[s], &[]);
    b.finish(p);
    id
}

fn solve(p: &mut Program, builder: u32, facts_per_static: u64, rows_per_function: usize) -> Run {
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    s.limits.facts_per_static = facts_per_static;
    s.limits.rows_per_function = rows_per_function;
    s.solve_all();
    let findings = { s.findings() };
    let (builder_facts, builder_pairs_widened) = s
        .fn_times
        .iter()
        .filter(|t| t.func == builder)
        .map(|t| (t.facts, t.fn_pairs_widened as u64))
        .max_by_key(|(facts, _)| *facts)
        .unwrap_or((0, 0));
    Run {
        findings,
        defaulted: s.stats.functions_defaulted_by_bound,
        drops: s.stats.fn_value_facts_dropped_at_widen,
        rows_cap: s.stats.rows_per_function,
        path_cuts: s.stats.path_cuts,
        node_collapses: s.stats.paths_per_node,
        builder_facts,
        builder_pairs_widened,
        kept_exact: s.stats.pair_rows_kept_exact,
    }
}

/// With no limit hit, the value loaded from the object opens
/// its call: source -> obj.method(src) -> sink inside the method is a
/// finding, no pair widened, nothing dropped.
#[test]
fn a_narrow_function_value_still_opens_the_call() {
    let (mut p, builder) = build_factory_shape(false);
    let r = solve(&mut p, builder, 256, 4096);
    assert_eq!(
        r.findings.len(),
        1,
        "the source -> method -> sink pair is found"
    );
    assert_eq!(r.builder_pairs_widened, 0, "no pair widened");
    assert_eq!(r.drops, 0, "nothing was dropped");
    assert_eq!(r.defaulted, 0);
}

/// The same shape under a small row cap: widened function-value
/// facts that spread would cross the facts bound. The dropped facts keep
/// the solve under the bound, and the narrow value that the method call reads
/// still opens it.
#[test]
fn a_widening_factory_stays_under_the_facts_bound() {
    let (mut p, builder) = build_factory_shape(false);
    let r = solve(&mut p, builder, 8, 300);
    assert_eq!(
        r.defaulted, 0,
        "the solve no longer crosses the facts bound"
    );
    assert_eq!(
        r.findings.len(),
        1,
        "the narrow value that the method call reads still opens it"
    );
    assert!(
        r.drops > 0,
        "the widened function-value facts are counted as dropped"
    );
    assert!(
        r.builder_facts <= 340,
        "the facts stay near the row cap: {}",
        r.builder_facts
    );
}

/// The fair share keeps the call's read pair exact under the cap: a
/// function one row over its cap starves no new pair, because the arrival
/// trades a slot against the fattest pair. The value the call reads stays
/// exact (tier 1, no guesses), so the call opens and the finding stands.
#[test]
fn the_fair_share_keeps_the_calls_read_pair_exact_under_the_cap() {
    let mut p = Program::new();
    let c0 = add_closure(&mut p, "closure0");
    let factory = add_factory(&mut p, "factory", 1, &[c0], false);
    let builder = add_widen_builder(&mut p, "builder", factory);
    p.seal();
    let r = solve(&mut p, builder, 256, 20);
    assert_eq!(
        r.findings.len(),
        1,
        "the value the call reads stays exact: {:#?}",
        r.findings
    );
    assert_eq!(r.findings[0].tier, 1, "{:#?}", r.findings);
    assert!(r.rows_cap > 0, "the row cap of the builder tripped");
    assert_eq!(
        r.defaulted, 0,
        "the facts bound is not what kills the value here"
    );
    assert!(
        r.drops > 0,
        "the widened function-value facts are counted as dropped"
    );
}

/// A widened function value is not callable — the property, with a
/// shape the fair share cannot save: one store of the value, and a row
/// cap that trips exactly at the value's chain. Every pair of the
/// function holds at most one row, so the fattest pair has no more than
/// `count(P) + 1` rows and no trade is allowed: the arrival that carries
/// the value into the call goes to the overflow (arm B), its widened
/// candidate is a function value, and the widening drops it. The call
/// opens nothing.
#[test]
fn a_widened_function_value_is_not_callable() {
    let mut p = Program::new();
    let c0 = add_closure(&mut p, "closure0");
    let factory = add_factory(&mut p, "factory", 1, &[c0], false);
    let builder = add_widen_builder_n(&mut p, "builder", factory, 1);
    p.seal();
    let r = solve(&mut p, builder, 256, 5);
    assert_eq!(
        r.findings.len(),
        0,
        "the widened value opens no call: {:#?}",
        r.findings
    );
    assert!(r.rows_cap > 0, "the pair of the value's facts went over");
    assert_eq!(
        r.defaulted, 0,
        "the facts bound is not what kills the value here"
    );
    assert_eq!(
        r.kept_exact, 0,
        "no pair holds more than one row: no trade is allowed"
    );
    assert!(
        r.drops > 0,
        "the widened function-value facts are counted as dropped"
    );
}

/// The excess fields of a value do not kill it: a factory that stores
/// one closure in 40 fields of one object holds more paths than the node
/// budget. The excess facts are dropped and the narrow ones survive: the
/// method call still opens, with no guess.
#[test]
fn the_excess_fields_of_a_value_do_not_kill_it() {
    let (mut p, _builder) = build_factory_shape(true);
    let r = solve(&mut p, _builder, 256, 4096);
    assert_eq!(
        r.findings.len(),
        1,
        "the narrow field facts survive the dropped excess"
    );
    assert!(r.drops > 0, "the excess facts are counted as dropped");
    assert_eq!(r.defaulted, 0);
}

/// Taint facts widen: a taint chain that hits the row cap keeps its
/// findings, with these widened counts.
#[test]
fn taint_facts_widen() {
    let mut p = Program::new();
    let chain = add_taint_chain(&mut p, "chain", 400);
    p.seal();
    let r = solve(&mut p, chain, 256, 100);
    assert_eq!(
        r.findings.len(),
        1,
        "the taint reaches the sink through the widened pairs"
    );
    assert_eq!(r.builder_facts, 402);
    assert_eq!(r.builder_pairs_widened, 302);
    assert_eq!(r.rows_cap, 302);
    assert_eq!(r.node_collapses, 0);
    assert_eq!(r.path_cuts, 0);
    assert_eq!(
        r.drops, 0,
        "no function values in the chain, nothing dropped"
    );
}
