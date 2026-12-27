//! The facts bound of one function solve (`Limits::facts_per_static`): a
//! solve whose facts cross `facts_per_static * S` stops, its facts are
//! dropped, and the function is solved again from the start with the
//! openings off — every call of a function value runs as the bodyless
//! default with the `calls` guess. The crossing is a state of the
//! function, reached once, and the decision is order-free: the facts only
//! grow, so the same program in another order of sites gives the same
//! summaries and findings. A function whose without-openings solve also
//! crosses is defaulted to its bodyless default with the `SolveBound`
//! guess — never a silent drop. A function under the bound is not touched.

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

/// `relay(cb, x) { return cb(x) }` — it calls the function value it got.
fn add_relay(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let cb = b.param(0, F);
    let x = b.param(1, S);
    let r = b.ret(0, S);
    let y = b.call_value(cb, &[x], &[S]).1[0];
    b.copy(y, r);
    b.finish(p);
    id
}

/// The program of test (a): `main` takes the source and runs it through
/// `k` call sites of `relay`, each with a fresh function value of the wide
/// `big`. Every site opens its own instance of `big` in the solve of
/// `main`, so the facts of `main` grow over the bound while its static
/// size stays small.
fn build_openings(k: usize, m: usize, n: usize) -> Program {
    let mut p = Program::new();
    let big = add_big(&mut p, "big", m, n);
    let relay = add_relay(&mut p, "relay");
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let mut last = v;
    for _ in 0..k {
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
    p
}

/// The program of test (d): one static call of the wide `big`. Its static
/// facts are over the bound with no opening at all, so the
/// without-openings solve crosses too and the function is defaulted.
fn build_wide(m: usize, n: usize) -> Program {
    let mut p = Program::new();
    let big = add_big(&mut p, "big", m, n);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let w = b
        .call(
            Disp::Static,
            static_call(Callee::Func(big)),
            false,
            &[v, v],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

/// The wide `big` with a source and a sink of its own inside the body:
/// `iv = src.Get(); iw = iv; sink.Do(iw)` among the wide copies, with the
/// source and the sink site in the order `flow_first` gives. The internal
/// source-sink pair of a defaulted function is lost with its frames.
fn build_wide_with_flow(m: usize, n: usize, flow_first: bool) -> Program {
    let mut p = Program::new();
    let big = p.declare("big");
    {
        let mut b = FuncBuilder::new(big, "big");
        let src = p.extern_callee("src.Get");
        let sk = p.extern_callee("sink.Do");
        let mut ps = Vec::new();
        for k in 0..m {
            ps.push(b.param(k as u32, S));
        }
        let mut rs = Vec::new();
        for k in 0..n {
            rs.push(b.ret(k as u32, S));
        }
        if flow_first {
            let iv = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
            for r in &rs {
                for x in &ps {
                    b.copy(*x, *r);
                }
            }
            let iw = b.local(S);
            b.copy(iv, iw);
            b.call(Disp::Static, static_call(sk), false, &[iw], &[]);
        } else {
            for r in &rs {
                for x in &ps {
                    b.copy(*x, *r);
                }
            }
            let iv = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
            let iw = b.local(S);
            b.copy(iv, iw);
            b.call(Disp::Static, static_call(sk), false, &[iw], &[]);
        }
        b.finish(&mut p);
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let w = b
        .call(
            Disp::Static,
            static_call(Callee::Func(big)),
            false,
            &[v, v],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

fn solve(p: &mut Program, facts_per_static: u64) -> Vec<flow::cli::JFinding> {
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    s.limits.facts_per_static = facts_per_static;
    s.solve_all();
    flow::cli::findings_json(p, &cat, &s.findings())
}

/// With the bound forced low, the solve of `main` crosses it — the
/// openings made the facts grow past `bound * S` — ends, and runs again
/// with the openings off: the finding through the calls of the values
/// carries the `calls` guess.
#[test]
fn a_crossing_function_is_solved_again_without_openings() {
    let mut p = build_openings(6, 2, 20);
    let main_idx = p.funcs.iter().position(|f| f.name == "main").unwrap() as u32;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.facts_per_static = 1;
    s.solve_all();
    // `main` crossed the bound and was re-solved without the openings.
    let ft = s
        .fn_times
        .iter()
        .filter(|t| t.func == main_idx)
        .max_by_key(|t| t.facts)
        .expect("main was solved");
    assert!(
        ft.fn_facts_crossing > 0,
        "the solve of main crossed the bound: {ft:#?}"
    );
    assert!(
        s.stats.functions_resolved_without_openings >= 1,
        "a function was re-solved without the openings: {}",
        s.stats.functions_resolved_without_openings
    );
    let findings = s.findings();
    let fs = flow::cli::findings_json(&p, &cat, &findings);
    assert_eq!(fs.len(), 1, "one finding: {fs:#?}");
    assert!(
        fs[0].guesses.iter().any(|g| g.contains("calls:")),
        "the finding carries the calls guess: {fs:#?}"
    );
}

/// The same program with the call sites of `main` in another order:
/// the crossing decision is order-free, so the summaries and the findings
/// are the same in meaning.
#[test]
fn the_crossing_decision_is_order_free() {
    // site order 1: source, the relay calls in order, sink
    let mut a = build_openings(4, 2, 20);
    let fa = solve(&mut a, 1);
    // site order 2: the relay calls in reverse order
    let mut p = Program::new();
    let big = add_big(&mut p, "big", 2, 20);
    let relay = add_relay(&mut p, "relay");
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v0 = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sk = p.extern_callee("sink.Do");
    let mut results = Vec::new();
    let mut v = v0;
    for _ in 0..4 {
        let f = b.func_ref(big);
        v = b
            .call(
                Disp::Static,
                static_call(Callee::Func(relay)),
                false,
                &[f, v],
                &[S],
            )
            .1[0];
        results.push(v);
    }
    b.call(Disp::Static, static_call(sk), false, &[results[0]], &[]);
    b.finish(&mut p);
    p.seal();
    let fb = solve(&mut p, 1);
    assert_eq!(fa.len(), fb.len(), "the same findings: {fa:#?} {fb:#?}");
    let key = |f: &flow::cli::JFinding| {
        (
            f.source.function.clone(),
            f.sink.function.clone(),
            f.sink.line,
            f.tier,
            f.guesses.clone(),
        )
    };
    let mut ka: Vec<_> = fa.iter().map(key).collect();
    let mut kb: Vec<_> = fb.iter().map(key).collect();
    ka.sort();
    kb.sort();
    assert_eq!(ka, kb, "the findings are the same in meaning");
}

/// A function under the bound is not touched: the same program with
/// the default bound and with no bound gives byte-equal findings.
#[test]
fn a_function_under_the_bound_is_not_touched() {
    let mut a = build_openings(2, 2, 20);
    let fa = solve(&mut a, 256);
    let mut b = build_openings(2, 2, 20);
    let fb = solve(&mut b, u64::MAX);
    assert_eq!(
        serde_json::to_string(&fa).unwrap(),
        serde_json::to_string(&fb).unwrap(),
        "the bound never engaged"
    );
}

/// The second-solve bound path: the static facts of `big` are over the
/// bound with no opening at all, so the without-openings solve crosses
/// too and the function is defaulted: its summary is the bodyless default
/// with the `SolveBound` guess, and a finding through it names the bound.
#[test]
fn a_double_crossing_defaults_the_function() {
    let mut p = build_wide(2, 40);
    let big_idx = p.funcs.iter().position(|f| f.name == "big").unwrap();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.facts_per_static = 1;
    s.solve_all();
    assert_eq!(s.stats.functions_defaulted_by_bound, 1, "big was defaulted");
    assert_eq!(s.bound_state[big_idx], 2, "big is in the defaulted state");
    let findings = s.findings();
    let fs = flow::cli::findings_json(&p, &cat, &findings);
    assert!(
        fs.iter()
            .any(|f| f.guesses.iter().any(|g| g.contains("solve-bound"))),
        "a finding names the solve bound: {fs:#?}"
    );
}

/// A function defaulted by the facts bound keeps no frames from the
/// stopped solve: its internal source-sink finding is lost whatever the
/// order of the sites in the body, and the loss is stated — the sink site
/// (file:line, callee, class) is listed in `sinks_unsolved_by_bound`.
/// The frames of the stopped solve depend on the work order up to the stop,
/// so the two orders of sites below would differ.
#[test]
fn a_defaulted_function_keeps_no_frames_and_states_its_sinks() {
    let mut lists = Vec::new();
    for flow_first in [true, false] {
        let mut p = build_wide_with_flow(2, 40, flow_first);
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let (sinks, fs) = {
            let mut s = Solver::<MinSets>::new(&p, &cat);
            s.limits.facts_per_static = 1;
            s.solve_all();
            assert_eq!(
                s.stats.functions_defaulted_by_bound, 1,
                "big was defaulted (flow_first={flow_first})"
            );
            let findings = s.findings();
            let sinks = s.stats.sinks_unsolved_by_bound.clone();
            (sinks, flow::cli::findings_json(&p, &cat, &findings))
        };
        // no internal finding: both the source and the sink sit in `big`
        assert!(
            fs.iter().all(|f| f.meet_function != "big"),
            "the defaulted function keeps no internal finding: {fs:#?}"
        );
        // the external finding through the default stands and names the bound
        assert!(
            fs.iter()
                .any(|f| f.guesses.iter().any(|g| g.contains("solve-bound"))),
            "the finding through the default names the bound: {fs:#?}"
        );
        // the loss is stated: the internal sink site is listed, with its
        // callee and class, and the same list for both site orders
        assert_eq!(sinks.len(), 1, "one sink site stated: {:?}", sinks);
        let entry = &sinks[0];
        assert!(
            entry.contains("sink.Do") && entry.contains("class sql"),
            "the entry names the callee and the class: {entry}"
        );
        lists.push(entry.clone());
    }
    assert_eq!(lists[0], lists[1], "the stated loss is order-free");
}

/// The stated sink sites of a defaulted function are read from its own
/// call sites: the sink row names an interface method, and the first
/// function of the program has no call at all.
#[test]
fn the_stated_sinks_are_those_of_the_defaulted_function() {
    let mut p = Program::new();
    add_big(&mut p, "no_calls", 1, 1);
    let big = p.declare("big");
    let mut b = FuncBuilder::new(big, "big");
    let method = p.extern_callee("(db.store).Do");
    let x = b.param(0, S);
    let y = b.param(1, S);
    for k in 0..40 {
        let r = b.ret(k, S);
        b.copy(x, r);
        b.copy(y, r);
    }
    let (site, _) = b.call(Disp::Interface, static_call(method), false, &[x], &[]);
    b.set_interface_method(site, "sink.Do");
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.facts_per_static = 1;
    s.solve_all();
    assert_eq!(s.stats.functions_defaulted_by_bound, 1, "big was defaulted");
    let sinks = &s.stats.sinks_unsolved_by_bound;
    assert!(
        matches!(sinks.as_slice(), [one] if one.contains("(db.store).Do") && one.contains("class sql")),
        "the sink site of big is stated: {sinks:?}"
    );
}
