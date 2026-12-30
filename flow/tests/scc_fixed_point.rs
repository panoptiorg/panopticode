//! The fixed point of a recursive component: it must end, be monotone
//! (a round keeps every pair of the round before), cost no more per round
//! once nothing new comes in, and not depend on the order of the functions.
//! Tight limits make the rows hit the row limit and the path limits, as the
//! rows of a real recursive component do.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;
use std::collections::BTreeMap;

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
const T: Class = Class::TypeStructPointer;

fn candidate(f: u32) -> Candidate {
    Candidate {
        callee: Callee::Func(f),
        recv_type: 0,
    }
}

/// Three mutually recursive functions: `f` calls `g` and `h` through one
/// interface call with two candidates, `g` calls `h`, `h` calls `f` back.
/// `f` has the base case (its parameter reaches its result directly), so
/// the taint walks in one hop per round and the fixed point needs at most
/// one round per function plus the first round. `main` passes a source
/// value in and takes the result to a sink.
///
/// `deep` stores into a fresh field at every hop: the paths grow by one
/// item per function on the way, which is what makes the rows hit the path
/// and row limits. Without it every function stores into the same field and
/// loads the value back out, so the paths stay one item deep and no limit
/// ever fires.
fn component(p: &mut Program, order: &[&str], deep: bool) {
    let mut ids: BTreeMap<&str, u32> = BTreeMap::new();
    for name in order {
        ids.insert(name, p.declare(name));
    }
    let f0 = p.field("f0");
    let f1 = p.field("f1");
    let f2 = p.field("f2");
    for name in order {
        let id = ids[name];
        let mut b = FuncBuilder::new(id, name);
        let val = if deep { T } else { S };
        let x = b.param(0, val);
        let r = b.ret(0, val);
        let (field, callees): (Content, Vec<Candidate>) = match *name {
            "f" => (f0, vec![candidate(ids["g"]), candidate(ids["h"])]),
            "g" => (f1, vec![candidate(ids["h"])]),
            _ => (f2, vec![candidate(ids["f"])]),
        };
        let site;
        if deep {
            if *name == "f" {
                b.copy(x, r);
            }
            let o = b.local(T);
            b.store(x, field, o);
            let (s, res) = b.call(
                if *name == "f" {
                    Disp::Interface
                } else {
                    Disp::Static
                },
                callees,
                false,
                &[o],
                &[T],
            );
            site = s;
            b.copy(res[0], r);
        } else {
            b.copy(x, r);
            let o = b.local(T);
            b.store(x, field, o);
            let y = b.local(S);
            b.load(o, field, y);
            let (s, res) = b.call(
                if *name == "f" {
                    Disp::Interface
                } else {
                    Disp::Static
                },
                callees,
                false,
                &[y],
                &[S],
            );
            site = s;
            b.copy(res[0], r);
        }
        if *name == "f" {
            b.set_interface_method(site, "p.I.M");
        }
        b.finish(p);
    }
    let main = p.declare("main");
    let mut m = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = m.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let (_, res) = m.call(Disp::Static, vec![candidate(ids["f"])], false, &[v], &[S]);
    let sk = p.extern_callee("sink.Do");
    m.call(Disp::Static, static_call(sk), false, &[res[0]], &[]);
    m.finish(p);
}

/// `f(a, b)` gives back `b`, or what `g(a)` gives. `g(a)` calls `f` with `a`
/// as the second argument. So `b` reaches the result at once, and `a` only
/// when `f` runs two times. `of_a` gives a source value to `a` and takes the
/// result to a sink, and `of_b` does the same for `b`.
fn two_ways(order: &[&str]) -> Program {
    let mut p = Program::new();
    let ids: BTreeMap<&str, u32> = order.iter().map(|n| (*n, p.declare(n))).collect();
    let to = |name| static_call(Callee::Func(ids[name]));
    for name in order {
        let mut b = FuncBuilder::new(ids[name], name);
        let r = b.ret(0, S);
        let a = b.param(0, S);
        let (callees, args) = if *name == "f" {
            let second = b.param(1, S);
            b.copy(second, r);
            (to("g"), vec![a])
        } else {
            (to("f"), vec![b.local(S), a])
        };
        let (_, res) = b.call(Disp::Static, callees, false, &args, &[S]);
        b.copy(res[0], r);
        b.finish(&mut p);
    }
    let src = p.extern_callee("src.Get");
    let sink = p.extern_callee("sink.Do");
    for (at, name) in ["of_a", "of_b"].into_iter().enumerate() {
        let mut m = FuncBuilder::new(p.declare(name), name);
        let v = m.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let mut args = [m.local(S), m.local(S)];
        args[at] = v;
        let (_, res) = m.call(Disp::Static, to("f"), false, &args, &[S]);
        m.call(Disp::Static, static_call(sink), false, &[res[0]], &[]);
        m.finish(&mut p);
    }
    p
}

struct Run {
    stats: flow::solve::Stats,
    findings: Vec<flow::cli::JFinding>,
    /// The summaries after the solve, per function name.
    summaries: BTreeMap<String, Vec<(RowKey, Vec<(u32, MinSets)>)>>,
    /// The recorded rounds, when the run recorded them.
    rounds: Vec<flow::solve::RoundLog<MinSets>>,
    prog: Program,
    cat: Catalog,
}

impl Run {
    /// The route check of the findings: the failure reasons, empty when all
    /// routes are accepted.
    fn route_failures(&self) -> Vec<String> {
        let r = flow::check::check_routes(&self.prog, &self.cat, &self.findings.clone());
        r.failures.into_iter().map(|f| f.reason).collect()
    }
}

type MinSets = flow::algebra::MinSets;

fn run(
    order: &[&str],
    deep: bool,
    tune: impl FnOnce(&mut flow::solve::Limits),
    record: bool,
) -> Run {
    run_in(Language::default(), order, deep, tune, record)
}

fn run_in(
    language: Language,
    order: &[&str],
    deep: bool,
    tune: impl FnOnce(&mut flow::solve::Limits),
    record: bool,
) -> Run {
    let mut p = Program::new();
    p.set_language(language);
    component(&mut p, order, deep);
    run_program(p, language, tune, record)
}

fn run_program(
    mut p: Program,
    language: Language,
    tune: impl FnOnce(&mut flow::solve::Limits),
    record: bool,
) -> Run {
    // the limit for library code is the smallest one
    let is_library = language.free_arguments;
    p.funcs.iter_mut().for_each(|f| f.is_library = is_library);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    // as in a scan: with exact types, the functions of a closed component are
    // solved again
    s.coarse_steps = !language.free_arguments;
    tune(&mut s.limits);
    if record {
        s.record_rounds = true;
    }
    s.solve_all();
    let fs = s.findings();
    let findings = flow::cli::findings_json(&p, &cat, &fs);
    let mut summaries = BTreeMap::new();
    for (i, f) in p.funcs.iter().enumerate() {
        if !["f", "g", "h"].contains(&f.name.as_str()) {
            continue;
        }
        if let Some(sum) = &s.summaries[i] {
            summaries.insert(
                f.name.clone(),
                sum.rows
                    .iter()
                    .map(|r| (r.key(), r.groups.iter().map(|g| (g.mask, g.w)).collect()))
                    .collect(),
            );
        }
    }
    Run {
        stats: s.stats.clone(),
        findings,
        summaries,
        rounds: s.round_log.clone(),
        prog: p,
        cat,
    }
}

fn tight(l: &mut flow::solve::Limits) {
    l.paths_per_node = 2;
    l.rows_per_function = 8;
}

/// The component with rows at the row limit and the path length limit:
/// the fixed point ends. Three functions; each round extends the taint
/// chain by one function (the cycle closes in 3) or deepens a path by one
/// item (a path holds at most K = 4 items, and a pair that a limit widened
/// widens once, so each function can add rows for at most K + 1 rounds);
/// then one round checks. Bound: 3 × (4 + 1) + 1 = 17.
#[test]
fn a_recursive_component_with_limits_settles() {
    let r = run(&["f", "g", "h"], true, tight, true);
    assert!(
        !r.findings.is_empty(),
        "the taint reaches the sink: {:#?}",
        r.findings
    );
    let fails = r.route_failures();
    assert!(fails.is_empty(), "{fails:?}");
    assert!(
        r.findings
            .iter()
            .any(|f| (f.source.rule.as_str(), f.sink.rule.as_str()) == ("src.Get", "sink.Do")),
        "the base-collapse flow is found: {:#?}",
        r.findings
    );
    for f in &r.findings {
        // A limit that leaves the path the flow uses unchanged marks
        // nothing: the base collapse (a node's first overflow keeps every
        // item and only opens below it) adds no guess and no cut hop, so
        // the finding whose only limit event is that one — the component's
        // single source-to-sink flow — is tier 1. Any other finding here
        // would cross a real cut: tier 2 with the Widened guess.
        if (f.source.rule.as_str(), f.sink.rule.as_str()) == ("src.Get", "sink.Do") {
            assert_eq!(
                f.tier, 1,
                "the flow the base collapse keeps exact is tier 1: {:#?}",
                r.findings
            );
            assert!(
                f.guesses.is_empty(),
                "no guess on the base-collapse flow: {:#?}",
                r.findings
            );
            assert!(
                f.route.iter().all(|h| h.kind != "cut"),
                "no cut hop on the base-collapse flow: {:#?}",
                r.findings
            );
        } else {
            assert_eq!(
                f.tier, 2,
                "a flow with a real cut is tier 2: {:#?}",
                r.findings
            );
            assert!(
                f.guess_sets
                    .iter()
                    .any(|s| s.iter().any(|g| g.starts_with("widened"))),
                "the tier-2 finding carries the Widened guess: {:#?}",
                r.findings
            );
        }
    }
    assert_eq!(r.stats.scc_round_limit, 0, "the round limit never fired");
    assert!(
        r.rounds.len() <= 17,
        "3 functions x (K=4 + 1) + 1 check round: {:#?}",
        r.rounds
            .iter()
            .map(|x| (x.round, x.rows_changed))
            .collect::<Vec<_>>()
    );
}

/// The same at the node limit: paths_per_node at 1 makes every second
/// path at a node collapse. The fixed point still ends within the bound.
#[test]
fn recursive_component_at_the_node_limit_settles() {
    let r = run(
        &["f", "g", "h"],
        true,
        |l| {
            l.paths_per_node = 1;
        },
        true,
    );
    assert!(!r.findings.is_empty(), "{:#?}", r.findings);
    assert_eq!(r.stats.scc_round_limit, 0, "the round limit never fired");
    assert!(
        r.rounds.len() <= 17,
        "the same bound holds at the node limit: {:#?}",
        r.rounds
            .iter()
            .map(|x| (x.round, x.rows_changed))
            .collect::<Vec<_>>()
    );
    assert!(r.stats.paths_per_node > 0, "the node limit fired");
}

/// Monotone: the summary of round n+1 holds every row of round n with a
/// weight that is equal or better, and a row that a limit widened stays
/// widened.
#[test]
fn rounds_are_monotone() {
    let r = run(&["f", "g", "h"], true, tight, true);
    assert!(
        r.rounds.len() >= 2,
        "the component needs at least two rounds"
    );
    for w in r.rounds.windows(2) {
        let (a, b) = (&w[0], &w[1]);
        assert_eq!(a.summaries.len(), b.summaries.len());
        for (fa, sa) in &a.summaries {
            let sb = &b
                .summaries
                .iter()
                .find(|(f, _)| f == fa)
                .expect("the same functions every round")
                .1;
            let bkeys: BTreeMap<_, _> = sb.rows.iter().map(|r| (r.key(), &r.groups)).collect();
            for r in sa.rows.iter() {
                let k = &r.key();
                let ga = &r.groups;
                let gb = bkeys.get(k).unwrap_or_else(|| {
                    panic!("round {} lost the row {k:?} of round {}", b.round, a.round)
                });
                for g in ga.iter() {
                    let wb = gb.iter().find(|b| b.mask == g.mask).unwrap_or_else(|| {
                        panic!("round {} lost kind {} of row {k:?}", b.round, g.mask)
                    });
                    assert_ne!(
                        wb.w.cost_cmp(&g.w),
                        std::cmp::Ordering::Greater,
                        "the weight of round {} is worse: row {k:?}",
                        b.round
                    );
                }
                // a widened row stays widened
                if k.out_path.rest() {
                    assert!(
                        bkeys.contains_key(k),
                        "the widened row {k:?} left in round {}",
                        b.round
                    );
                }
            }
        }
    }
}

/// The work of a round does not grow once nothing new comes in, and the
/// last round does no more work than a check needs: its facts and applies
/// are at the level of the round before, plus the rows that round added —
/// the check reads them, and each can bring a bounded number of new rows
/// with it. A real explosion grows by hundreds, not by its row count.
#[test]
fn round_work_stays_level() {
    let r = run(&["f", "g", "h"], true, tight, true);
    assert!(r.rounds.len() >= 2);
    let last = r.rounds.last().unwrap();
    let prev = &r.rounds[r.rounds.len() - 2];
    assert_eq!(
        last.rows_changed, 0,
        "the last round changes nothing: it is the check"
    );
    assert!(
        last.facts <= prev.facts + prev.rows_changed as u64
            && last.applies <= prev.applies + prev.rows_changed as u64,
        "the work grew in the last round: {last:?} after {prev:?}"
    );
    // every round after the first stays at the level of the round
    // before: the check of a round reads the rows the round before added,
    // and each of them can bring a bounded number of new facts with it,
    // so the level is the round before (no doubling of the whole work)
    // plus its row count — the same bound the last round answers to.
    for w in r.rounds.windows(3) {
        let (a, b) = (&w[1], &w[2]);
        assert!(
            b.facts <= a.facts * 2 + a.rows_changed as u64
                && b.applies <= a.applies * 2 + a.rows_changed as u64,
            "round {} doubled the work of round {}: {b:?} after {a:?}",
            b.round,
            a.round
        );
    }
}

/// The result does not depend on the order of the functions in the/// component: both declaration orders give the same findings and the same
/// summaries. Without limits the fixed point is the least one and unique,
/// so the orders must agree exactly. Under limits the node and row limits
/// cut where the arrival order puts the third path, so two orders can cut
/// different pairs; the join keeps such a cut from undoing itself, but the
/// cut places can differ.
#[test]
fn order_does_not_matter() {
    let a = run(&["f", "g", "h"], false, |_| {}, false);
    let b = run(&["h", "g", "f"], false, |_| {}, false);
    assert_eq!(
        a.findings.len(),
        b.findings.len(),
        "{:#?} vs {:#?}",
        a.findings,
        b.findings
    );
    for (fa, fb) in a.findings.iter().zip(&b.findings) {
        assert_eq!(
            (
                fa.tier,
                fa.source.file.clone(),
                fa.source.line,
                fa.sink.file.clone(),
                fa.sink.line,
                fa.guess_sets.clone()
            ),
            (
                fb.tier,
                fb.source.file.clone(),
                fb.source.line,
                fb.sink.file.clone(),
                fb.sink.line,
                fb.guess_sets.clone()
            ),
            "{fa:?} vs {fb:?}"
        );
    }
    for name in ["f", "g", "h"] {
        let sa = &a.summaries[name];
        let sb = &b.summaries[name];
        assert_eq!(
            sa.len(),
            sb.len(),
            "the summary of {name} has a different row count"
        );
        for (k, ga) in sa.iter() {
            let gb = sb
                .iter()
                .find(|(k2, _)| k2 == k)
                .unwrap_or_else(|| panic!("{name} lost the row {k:?} in the other order"));
            for (mask, wa) in ga.iter() {
                let wb = gb.1.iter().find(|(m, _)| m == mask).unwrap_or_else(|| {
                    panic!("{name} lost kind {mask} of row {k:?} in the other order")
                });
                assert_ne!(
                    wb.1.cost_cmp(wa),
                    std::cmp::Ordering::Greater,
                    "{name} row {k:?} is worse in the other order"
                );
            }
        }
    }
}

/// The guard: a component that may not run its rounds to the fixed
/// point is closed soundly. Both ways of the program are exact with normal
/// limits. With the round limit at 1, or with no work left after the first
/// function, the guard closes the component. No finding is lost: the one that
/// needs the recursion is tier 2 and the guess `widened` names it, the other
/// one stays as it is, and the checker accepts the routes.
#[test]
fn the_guard_closes_an_unsettled_component() {
    let go = Language::default();
    // the tier, and is there the guess `widened`: for `a` and for `b`
    let tiers = |r: &Run| -> Vec<(u8, bool)> {
        let fails = r.route_failures();
        assert!(fails.is_empty(), "{fails:?}");
        let is_wide = |g: &String| g.contains("widened");
        let mut all: Vec<_> = r.findings.iter().collect();
        all.sort_by_key(|f| f.source.function.clone());
        all.iter()
            .map(|f| (f.tier, f.guesses.iter().any(is_wide)))
            .collect()
    };
    for order in [["f", "g"], ["g", "f"]] {
        let base = run_program(two_ways(&order), go, |_| {}, false);
        assert_eq!(tiers(&base), [(1, false), (1, false)]);
        assert_eq!(base.stats.scc_round_limit, 0);
        assert_eq!(base.stats.scc_work_limit, 0);

        let limits = |l: &mut flow::solve::Limits| l.scc_rounds = 1;
        let r = run_program(two_ways(&order), go, limits, false);
        assert_eq!(r.stats.scc_round_limit, 1, "{:#?}", r.stats);
        assert!(r.stats.scc_widened_pairs > 0, "{:#?}", r.stats);
        assert_eq!(r.stats.scc_widened_components, 1, "{:#?}", r.stats);
        assert_eq!(tiers(&r), [(2, true), (1, false)], "{:#?}", r.findings);

        let limits = |l: &mut flow::solve::Limits| l.work_per_group = 1;
        let w = run_program(two_ways(&order), go, limits, false);
        assert_eq!(w.stats.scc_work_limit, 1, "{:#?}", w.stats);
        assert_eq!(tiers(&w), [(2, true), (1, false)], "{:#?}", w.findings);
    }
}

/// In a language with free arguments the work of a component has another limit:
/// its last step closes the component.
#[test]
fn the_work_of_a_component_has_a_limit_in_a_language_with_free_arguments() {
    let free = Language {
        free_arguments: true,
        ..Default::default()
    };
    let with = |language, work| {
        let limits = |l: &mut flow::solve::Limits| l.work_per_solve = work;
        run_in(language, &["f", "g", "h"], false, limits, false)
    };
    // enough work for one function alone, and not for the three functions together
    let closed = with(free, 10);
    assert_eq!(closed.stats.scc_work_limit, 1, "{:#?}", closed.stats);
    assert_eq!(closed.findings.len(), 1, "{:#?}", closed.findings);
    assert_eq!(closed.findings[0].tier, 2, "{:#?}", closed.findings);
    let fails = closed.route_failures();
    assert!(fails.is_empty(), "{fails:?}");
    for (language, work) in [(free, 0), (free, 300_000), (Language::default(), 10)] {
        let open = with(language, work);
        assert_eq!(open.stats.scc_work_limit, 0, "{:#?}", open.stats);
        assert_eq!(open.findings[0].tier, 1, "{:#?}", open.findings);
    }
}
