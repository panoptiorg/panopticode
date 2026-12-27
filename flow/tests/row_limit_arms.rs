//! The `row limit` cut hops, attributed to the arm that wrote them. One
//! synthetic program per arm; each stamps through that arm only (the
//! re-widen arm always has the arrival that triggered it stamping once
//! itself, so its test bounds the other arms instead), and the stats
//! name it.
//!
//! The arms, in the order of the census line:
//!
//! - A `PairBudget`: the exact-key budget of the pair refused the
//!   arrival, with no better-ranked key to trade.
//! - B `FunctionCap`: the row cap of the whole function was over.
//! - C `BaseBound`: the base rows of the pair (the node-collapse forms)
//!   ran over their pair bound.
//! - D `Deep`: the arrival reached the DEEP -> DEEP state.
//! - E `Eviction`: a better-ranked arrival took the exact slot, and the
//!   evicted key went to the overflow.
//! - F `Rewiden`: the stored wide rows moved to a shorter prefix.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

type MinSets = flow::algebra::MinSets;
const S: Class = Class::TypeString;
const SP: Class = Class::TypeStructPointer;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
"#;

fn a_name(i: u32) -> Content {
    Content::field(100 + i)
}

/// One function `F`: one source value `v`; each arrival `k` loads the
/// field `a_k` of `v` and writes it to the node `n` through `nest(k)`
/// stores. The one source port stays the input port of every arrival,
/// so all arrivals share the pair `(Src -> n)` with distinct keys;
/// `nest(k)` grows the output path by one item per extra store.
fn build(arrivals: u32, nest: impl Fn(u32) -> u32) -> (Program, Catalog) {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let n = b.local(SP);
        for k in 0..arrivals {
            let t0 = b.local(S);
            b.load(v, a_name(k), t0);
            let mut cur = t0;
            for j in 0..nest(k) {
                let nxt = b.local(S);
                b.store(cur, Content::field(300 + j), nxt);
                cur = nxt;
            }
            b.store(cur, Content::field(200 + k), n);
        }
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

/// A: the pair budget refuses. Six arrivals with growing paths at one
/// pair, `paths_per_pair` 4: the first four take the exact slots, the
/// last two rank worse than every stored key, so no trade is possible —
/// the plain refusal of the pair budget, twice. The node budget and the
/// function cap stay far above, so no other arm can stamp.
#[test]
fn arm_a_pair_budget_refusal() {
    let (p, cat) = build(6, |k| k);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 4;
    s.limits.paths_per_node = 256;
    s.limits.rows_per_function = 4096;
    s.solve_all();
    let mut arms = s.stats.row_limit_cuts_by_arm.clone();
    arms.remove("A");
    assert!(
        arms.is_empty(),
        "only the pair budget stamps: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    assert_eq!(
        s.stats.row_limit_cuts_by_arm.get("A"),
        Some(&2),
        "one stamp per refused arrival: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    assert_eq!(s.stats.row_limit_cut_sites.len(), 1, "one pair, one site");
    // the first cut found the pair full (4 of 4 exact slots) — the size
    // names the pair budget, not the function cap
    let site = s.stats.row_limit_cut_sites.values().next().expect("a site");
    assert_eq!(site.pair_exact, 4, "the pair was full: {site:#?}");
}

/// B: the function cap. Three arrivals, `rows_per_function` 2: an
/// arrival runs over the function cap while its pair holds few keys of
/// the budget 64 — the cap, not the pair, is over.
#[test]
fn arm_b_function_cap() {
    let (p, cat) = build(3, |_| 0);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 64;
    s.limits.paths_per_node = 256;
    s.limits.rows_per_function = 2;
    s.solve_all();
    let mut arms = s.stats.row_limit_cuts_by_arm.clone();
    arms.remove("B");
    assert!(
        arms.is_empty(),
        "only the function cap stamps: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    assert!(
        s.stats.row_limit_cuts_by_arm.get("B").copied().unwrap_or(0) >= 1,
        "the cap stamps: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    // every cut found the function cap over while the pair budget was
    // not — the sizes name the cap
    for site in s.stats.row_limit_cut_sites.values() {
        assert!(
            site.facts >= site.limit_rows_per_function,
            "the function cap was over at the cut: {site:#?}"
        );
        assert!(
            site.pair_exact < site.limit_paths_per_pair,
            "the pair budget was not over at the cut: {site:#?}"
        );
    }
}

/// C: the base-row bound. Six arrivals at one node of budget 2: the
/// first two take the exact slots of the node and the pair, the rest
/// base-collapse; `paths_per_pair` 2 lets two base rows in, and the
/// third base arrival runs over the pair's base bound with the function
/// cap far away.
#[test]
fn arm_c_base_row_bound() {
    let (p, cat) = build(6, |_| 0);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 2;
    s.limits.paths_per_node = 2;
    s.limits.rows_per_function = 4096;
    s.solve_all();
    let mut arms = s.stats.row_limit_cuts_by_arm.clone();
    arms.remove("C");
    assert!(
        arms.is_empty(),
        "only the base bound stamps: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    assert!(
        s.stats.row_limit_cuts_by_arm.get("C").copied().unwrap_or(0) >= 1,
        "the base bound stamps: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    // the first cut found the base rows of the pair over the bound
    let site = s.stats.row_limit_cut_sites.values().next().expect("a site");
    assert!(
        site.pair_base >= site.limit_paths_per_pair,
        "the base rows ran over the pair bound: {site:#?}"
    );
    assert!(
        site.facts < site.limit_rows_per_function,
        "the function cap was not over at the cut: {site:#?}"
    );
}

/// D: the deep form. One exact slot (`paths_per_pair` 1) and no overflow
/// budget (`overflow_rows_per_pair` 0): the second arrival cannot hold
/// even the one-item head, so the pair goes DEEP -> DEEP in one arrival.
#[test]
fn arm_d_deep_form() {
    let (p, cat) = build(2, |_| 0);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 1;
    s.limits.paths_per_node = 256;
    s.limits.rows_per_function = 4096;
    s.limits.overflow_rows_per_pair = 0;
    s.solve_all();
    assert_eq!(
        s.stats.row_limit_cuts_by_arm.get("D"),
        Some(&1),
        "only the deep arm stamps, once: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
}

/// E: the eviction. Two arrivals at one pair of budget 1, both one hop
/// from the source: the first loads `a_1` into `f201`, the second loads
/// `a_0` into `f200` — the same path lengths, but the second key sorts
/// before the first, so the second ranks better and takes the exact
/// slot; the evicted key goes to the overflow forms.
#[test]
fn arm_e_eviction_of_a_traded_key() {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let n = b.local(SP);
        // the first arrival: the key that ranks worse
        let t = b.local(S);
        b.load(v, a_name(1), t);
        b.store(t, Content::field(201), n);
        // the second arrival: the same lengths, the smaller key
        let t = b.local(S);
        b.load(v, a_name(0), t);
        b.store(t, Content::field(200), n);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 1;
    s.limits.paths_per_node = 256;
    s.limits.rows_per_function = 4096;
    s.solve_all();
    assert_eq!(
        s.stats.row_limit_cuts_by_arm.get("E"),
        Some(&1),
        "only the eviction stamps, once: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
}

/// F: the re-widen. One exact slot, one overflow row per pair: the
/// second arrival stores a prefix row, the third runs over the overflow
/// budget, and the stored wide rows re-widen to a shorter prefix — each
/// re-stamp counts under F. The arrival that triggered the re-widen
/// stamps once itself (under A or D), so the test bounds the other arms
/// instead of excluding them.
#[test]
fn arm_f_rewiden_of_the_wide_rows() {
    let (p, cat) = build(3, |_| 1);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 1;
    s.limits.paths_per_node = 256;
    s.limits.rows_per_function = 4096;
    s.limits.overflow_rows_per_pair = 1;
    s.solve_all();
    let f = s.stats.row_limit_cuts_by_arm.get("F").copied().unwrap_or(0);
    assert!(
        f >= 2,
        "the re-widen re-stamps: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    let others: u64 = s
        .stats
        .row_limit_cuts_by_arm
        .iter()
        .filter(|(k, _)| *k != &"F")
        .map(|(_, v)| v)
        .sum();
    assert!(
        others <= 2,
        "the other stamps are the ladder's own arrivals: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
    // the site record names the arms too
    let site = s.stats.row_limit_cut_sites.values().next().expect("a site");
    assert!(
        site.arms.get("F").copied().unwrap_or(0) >= 2,
        "the site names the re-widen: {site:#?}"
    );
}

/// The cut sites that a written finding names: one finding's route
/// crosses a big pair (16 cuts) and then a small pair (1 cut) in series.
/// Both sites are listed, the small one next to the big one, each with
/// its arms, its findings count, and the first- and last-cut sizes.
#[test]
fn cuts_on_findings_list_the_small_site_next_to_the_big_one() {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        // the big pair: 20 arrivals at (Src -> n1), budget 4
        let n1 = b.local(SP);
        for k in 0..20 {
            let t = b.local(S);
            b.load(v, a_name(k), t);
            b.store(t, Content::field(200 + k), n1);
        }
        // the small pair: 5 arrivals at (Src -> n3), budget 4 — one cut.
        // The chain reads the fields whose rows the big pair CUT (k = 4
        // .. 9; the exact slots keep k = 0 .. 4), so the finding's route
        // carries the big cut; the sink reads only the one field whose
        // row the small pair cut, so it carries that cut too.
        let n3 = b.local(SP);
        for k in 4..9 {
            let t = b.local(S);
            b.load(n1, Content::field(200 + k), t);
            b.store(t, Content::field(300 + k), n3);
        }
        // the sink reads n3, so the finding's route crosses both pairs
        let lg = p.extern_callee("log.Do");
        let s = b.local(S);
        b.load(n3, Content::field(308), s);
        b.call(Disp::Static, static_call(lg), false, &[s], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.limits.paths_per_pair = 4;
    solver.limits.paths_per_node = 256;
    solver.limits.rows_per_function = 4096;
    solver.solve_all();
    let fs = solver.findings();
    assert!(
        fs.iter().any(|fd| fd
            .route
            .iter()
            .any(|h| h.cut == Some(flow::solve::CutKind::RowLimit))),
        "a finding names a row-limit cut: {fs:#?}"
    );
    let sites = solver.row_limit_cuts_on_findings(&fs);
    let small = sites
        .iter()
        .find(|x| x.arms.get("A") == Some(&1))
        .expect("the small site is listed");
    assert!(
        sites
            .iter()
            .any(|x| x.arms.get("A").copied().unwrap_or(0) > 1),
        "the big site is listed too: {sites:#?}"
    );
    assert_eq!(small.findings, 1, "one finding names it: {small:#?}");
    // the snapshots: the small pair ran over the pair budget of 4 with
    // the function cap far away, at the first and the last cut
    assert_eq!(small.first_pair_exact, 4, "{small:#?}");
    assert_eq!(small.last_pair_exact, 4, "{small:#?}");
    assert_eq!(small.limit_paths_per_pair, 4, "{small:#?}");
    assert!(
        small.first_facts < small.limit_rows_per_function,
        "the function cap was not over: {small:#?}"
    );
}

/// The fair share under the function cap. A hot pair of 25 keys
/// fills the function (cap 38), and a deeper chain arrives after the cap
/// is over. Without the fair share the chain's pairs starve (arm B, the
/// finding tier 2 with a cut hop); with it the chain's pairs take their
/// slots from the hot pair (arm E) and the finding stands tier 1.
#[test]
fn fair_share_feeds_the_new_pair_from_the_hot_one() {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        // the hot pair: 25 arrivals, all cheap
        let n1 = b.local(SP);
        for k in 0..25 {
            let t = b.local(S);
            b.load(v, a_name(k), t);
            b.store(t, Content::field(200 + k), n1);
        }
        // the new pair: a deeper chain, so it arrives after the cap is
        // over and after the hot pair holds rows
        let t = b.local(S);
        b.load(v, a_name(100), t);
        let t2 = b.local(S);
        b.store(t, Content::field(600), t2);
        let t3 = b.local(S);
        b.store(t2, Content::field(601), t3);
        let n2 = b.local(SP);
        b.store(t3, Content::field(602), n2);
        // the sink reads the new pair's node
        let lg = p.extern_callee("log.Do");
        let s = b.local(S);
        b.load(n2, Content::field(602), s);
        b.call(Disp::Static, static_call(lg), false, &[s], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.limits.paths_per_pair = 64;
    solver.limits.paths_per_node = 256;
    solver.limits.rows_per_function = 38;
    solver.solve_all();
    // the finding through the new pair stands tier 1 without a cut hop
    let fs = solver.findings();
    assert!(!fs.is_empty(), "the flow stands: {fs:#?}");
    for fd in &fs {
        assert_eq!(
            fd.tier, 1,
            "the finding through the new pair is tier 1: {fd:#?}"
        );
        assert!(
            !fd.route.iter().any(|h| h.text.contains("row limit cut")),
            "no cut hop on the route: {:#?}",
            fd.route
        );
    }
    // the hot pair paid: the eviction arm stamped
    let e = solver
        .stats
        .row_limit_cuts_by_arm
        .get("E")
        .copied()
        .unwrap_or(0);
    assert!(
        e >= 1,
        "the hot pair was evicted from: {:#?}",
        solver.stats.row_limit_cuts_by_arm
    );
}

/// The rank is a strict total order: two keys that differ only in
/// `keeps` compare by `keeps`, so no two distinct keys tie and the
/// victim of a trade does not depend on any iteration order.
#[test]
fn the_rank_orders_keys_that_differ_only_in_keeps() {
    use flow::solve::rank_key;
    let base = RowKey {
        in_port: Port::Param(0),
        in_path: Path::EMPTY,
        out_port: Port::Return(0),
        out_path: Path::EMPTY,
        keeps: false,
    };
    let keeps = RowKey {
        keeps: true,
        ..base
    };
    assert_ne!(base, keeps);
    assert!(rank_key(&base) < rank_key(&keeps));
    assert!(rank_key(&keeps) > rank_key(&base));
}

/// The stored rows of two hot pairs and the stamped overflow rows do not
/// depend on the order of the arrivals: the same rows in two program
/// orders give the same summary rows (the same keys with the same
/// widened marks), the same arm counts, and the same records of the
/// return pairs. The two hot pairs tie as the largest, so the victim
/// choice also exercises the pair-key tie-break.
fn build_two_hot_pairs(order: u32) -> (Program, Catalog) {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let ret = b.ret(0, SP);
        let hot = |b: &mut FuncBuilder, v, fld: u32, ret| {
            for k in 0..8 {
                let t = b.local(S);
                b.load(v, a_name(k), t);
                b.store(t, Content::field(fld + k), ret);
            }
        };
        let starved = |b: &mut FuncBuilder, v, fld: u32| {
            let t = b.local(S);
            b.load(v, a_name(fld), t);
            let n = b.local(SP);
            b.store(t, Content::field(fld + 50), n);
        };
        let v1 = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let v2 = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let mut starved_vals = Vec::new();
        for _ in 0..8 {
            starved_vals.push(b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0]);
        }
        if order == 0 {
            hot(&mut b, v1, 100, ret);
            hot(&mut b, v2, 300, ret);
            for (k, v) in starved_vals.iter().enumerate() {
                starved(&mut b, *v, 10 + k as u32);
            }
        } else {
            hot(&mut b, v2, 300, ret);
            hot(&mut b, v1, 100, ret);
            for (k, v) in starved_vals.iter().enumerate() {
                starved(&mut b, *v, 10 + k as u32);
            }
        }
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

/// The stored rows of a solve: the summary rows of `F` as (key, widened)
/// pairs, sorted. A pair at the return port exports its exact rows and
/// its stamped overflow rows, so this is the stored state.
fn stored_rows(s: &Solver<MinSets>) -> Vec<(RowKey, bool)> {
    let mut v: Vec<_> = s
        .summaries
        .iter()
        .flatten()
        .flat_map(|sm| sm.rows.iter())
        .map(|r| {
            (
                r.key(),
                r.groups
                    .iter()
                    .any(|g| g.w.cheapest().iter().any(|&g| matches!(g, Guess::Widened))),
            )
        })
        .collect();
    v.sort();
    v
}

#[test]
fn fair_share_is_order_free() {
    let run = |order| {
        let (p, cat) = build_two_hot_pairs(order);
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.limits.paths_per_pair = 64;
        s.limits.paths_per_node = 256;
        // above the whole hot fill (2 source rows + 32 hot rows), so the
        // hot pairs hold 8 exact rows each when the starved wave arrives
        s.limits.rows_per_function = 40;
        s.solve_all();
        let ret_sites: std::collections::BTreeMap<_, _> = s
            .stats
            .row_limit_cut_sites
            .iter()
            .filter(|((_, _, out), _)| matches!(out, Port::Return(0)))
            .map(|(k, v)| (*k, v.clone()))
            .collect();
        (
            stored_rows(&s),
            s.stats.row_limit_cuts_by_arm.clone(),
            ret_sites,
        )
    };
    let (r0, a0, s0) = run(0);
    let (r1, a1, s1) = run(1);
    assert!(!r0.is_empty(), "the pairs hold rows");
    assert_eq!(r0, r1, "the same stored rows in both orders");
    assert_eq!(
        a0, a1,
        "the same arm counts in both orders: {a0:#?} vs {a1:#?}"
    );
    assert_eq!(s0, s1, "the same return-pair records in both orders");
    // the starved pairs were fed from the hot ones: the eviction stamped
    assert!(a0.get("E").copied().unwrap_or(0) >= 1, "{a0:#?}");
}

/// No churn at the boundary of the fair share: when no pair is fatter
/// than `count(P) + 1` (here every pair holds one row and the arriving
/// pair is empty), the arrival does not trade — it goes to the overflow
/// with arm B, and the eviction arm never stamps.
#[test]
fn fair_share_does_not_trade_at_count_plus_one() {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        // every arrival its own pair of one key: no pair is ever fatter
        // than one row
        for k in 0..6 {
            let t = b.local(S);
            b.load(v, a_name(k), t);
            let n = b.local(SP);
            b.store(t, Content::field(200 + k), n);
        }
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 64;
    s.limits.paths_per_node = 256;
    s.limits.rows_per_function = 5;
    s.solve_all();
    let arms = &s.stats.row_limit_cuts_by_arm;
    assert!(
        arms.get("B").copied().unwrap_or(0) >= 1,
        "the cap stamps: {arms:#?}"
    );
    assert_eq!(
        arms.get("E").copied().unwrap_or(0),
        0,
        "no pair trades at the boundary: {arms:#?}"
    );
}

/// A function under the cap stamps nothing: the fair share changes no
/// row when the cap never fires.
#[test]
fn under_the_cap_nothing_stamps() {
    let (p, cat) = build(6, |k| k);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 64;
    s.limits.paths_per_node = 256;
    s.limits.rows_per_function = 4096;
    s.solve_all();
    assert!(
        s.stats.row_limit_cuts_by_arm.is_empty(),
        "no stamps under the cap: {:#?}",
        s.stats.row_limit_cuts_by_arm
    );
}

/// The cost of a hot pair: one pair (Param(0) -> n)
/// that takes ~10-15k deep-form cuts, a few thousand facts at the node,
/// in a function over its row cap. A
/// dominated deep arrival costs one facts lookup, and the victim is one
/// index lookup: the run stays linear in the arrivals, and the scan
/// counters stay flat.
#[test]
fn a_hot_deep_pair_over_the_cap_stays_cheap() {
    let arrivals = 6_000u32;
    let feeders = 5_000u32;
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let par = b.param(0, S);
        // the hot pair: 6k arrivals at one (Param(0) -> n) pair, one
        // distinct key per field; past the pair budget every arrival
        // takes the deep form, and the body re-derives it; the
        // repeated arrivals are dominated and cost one lookup
        let n = b.local(SP);
        for k in 0..arrivals {
            b.store(par, Content::field(200 + k), n);
        }
        // a few thousand facts at the same node from distinct pairs, so
        // the function runs over its row cap and the fair share scans
        // per cap-over arrival
        for j in 0..feeders {
            let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
            b.store(v, Content::field(300 + j), n);
        }
        let lg = p.extern_callee("log.Do");
        let s = b.local(S);
        b.load(n, Content::field(200), s);
        b.call(Disp::Static, static_call(lg), false, &[s], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let t0 = std::time::Instant::now();
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.limits.paths_per_pair = 64;
    solver.limits.paths_per_node = 1_000_000;
    solver.limits.rows_per_function = 4096;
    solver.limits.facts_per_static = 1_000_000;
    solver.solve_all();
    let wall = t0.elapsed();
    // the shape: the repeated deep arrivals of the hot pair are
    // dominated — thousands of them, one lookup each
    let dominated = solver.stats.overflow_dominated;
    assert!(
        (10_000..=15_000).contains(&dominated),
        "the hot pair re-derives its deep row per apply: {dominated}"
    );
    // the function runs over the cap: the fair share scanned per
    // cap-over arrival on a pair under the pair budget, and each scan
    // is one index lookup, not a walk over the pairs of the function
    let calls = solver.stats.fair_share_calls;
    assert!(calls > 0, "the cap fired: {calls}");
    assert!(
        solver.stats.fair_share_pairs <= calls * 4,
        "the victim scan is an index lookup, not a walk: calls={calls}          pairs={}",
        solver.stats.fair_share_pairs
    );
    assert!(
        wall.as_secs() < 30,
        "the hot deep pair solves in seconds, not minutes: {wall:?}"
    )
}
