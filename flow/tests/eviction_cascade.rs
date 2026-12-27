//! The eviction churn under the row caps: an evicted key re-derives from
//! the rows the solve still holds and re-arrives; the counters name the
//! round trip (eviction, re-arrival, decline before the stamp,
//! re-admission, re-eviction).
//!
//! The shape: every field reaches `n1` by two chains with the same field
//! values (`t0 -> m1 -> n1` and `t0 -> c1 -> n1`), so both chains derive
//! the same keys at `n1`. The `m2` chain fills a second pair. Over the
//! function cap the fair share bounces slots between the pairs and evicts
//! keys of the fatter one; the `c1` chain applies after the `m2` chain
//! (same weight, later push) and re-derives the evicted `n1` keys: the
//! re-arrivals.
//!
//! A re-arrival that wins a slot back (a re-admission) needs the fair
//! share to find a victim pair fatter than the re-arrival's own pair by
//! two, or the rank trade to rank it over its pair's current worst key.
//! Both stay out of reach here — the fair-share drain stops at one over,
//! and an evicted key was its pair's worst, so everything the pair still
//! holds ranks better. The re-admissions show on real corpora (calls,
//! rewidens); there the counters are the measure of the churn.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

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

fn build(passes: u32, arrivals: u32) -> (Program, Catalog) {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let n1 = b.local(SP);
        let n2 = b.local(SP);
        let t0 = b.local(S);
        b.load(v, a_name(0), t0);
        let m1 = b.local(S);
        b.store(t0, Content::field(200), m1);
        let m2 = b.local(S);
        b.store(t0, Content::field(400), m2);
        // The second route to `n1` with the same field values as the `m1`
        // route. Its fact is pushed after the `m2` fact (same weight, a
        // later push), so the solve runs it after the `m2` arrivals have
        // evicted `m1`-route keys over the cap.
        let c1 = b.local(S);
        b.store(t0, Content::field(200), c1);
        for _ in 0..passes {
            for k in 0..arrivals {
                b.store(m1, Content::field(300 + k), n1);
                b.store(m2, Content::field(500 + k), n2);
                b.store(c1, Content::field(300 + k), n1);
            }
        }
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn run(passes: u32, arrivals: u32, pnode: usize, cap: usize) -> (u64, u64, u64, u64, u64) {
    let (p, cat) = build(passes, arrivals);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 64;
    s.limits.paths_per_node = pnode;
    s.limits.rows_per_function = cap;
    s.solve_all();
    eprintln!(
        "shape passes={passes} arrivals={arrivals} pnode={pnode} cap={cap}: \
         evictions={:?} rearrivals={} declined={} readmissions={} reevictions={} facts={} \
         arms={:?} prefix={} deep={} applies={}",
        s.stats.evictions_by_site,
        s.stats.evicted_rearrivals,
        s.stats.evicted_rearrival_derivs,
        s.stats.evicted_readmissions,
        s.stats.evicted_reevictions,
        s.stats.local_facts,
        s.stats.row_limit_cuts_by_arm,
        s.stats.widened_by_prefix,
        s.stats.widened_to_deep,
        s.stats.local_applies,
    );
    (
        s.stats.evictions_by_site.values().sum(),
        s.stats.evicted_rearrivals,
        s.stats.evicted_rearrival_derivs,
        s.stats.evicted_readmissions,
        s.stats.evicted_reevictions,
    )
}

#[test]
fn an_evicted_key_re_arrives_over_the_cap() {
    let (evictions, rearrivals, declined, readmissions, reevictions) = run(1, 9, 256, 16);
    assert!(evictions > 0, "an eviction happened");
    assert!(
        rearrivals + declined > 0,
        "an evicted key re-arrived and was declined"
    );
    // The re-arrivals took no slot back (see the module comment): the
    // churn here is the re-derivation work, not re-admission.
    assert_eq!(readmissions, 0);
    assert_eq!(reevictions, 0);

    // The collapsed-node regime: the arrivals of a node over the node
    // budget widen to base rows, and the fair share bounces base slots.
    let (evictions, rearrivals, declined, readmissions, reevictions) = run(2, 12, 2, 20);
    assert!(evictions > 0, "an eviction happened");
    assert!(
        rearrivals + declined > 0,
        "an evicted key re-arrived and was declined"
    );
    assert_eq!(readmissions, 0);
    assert_eq!(reevictions, 0);
}

/// The pair budget (not the function cap) drives the evictions here, and
/// the keys past the derive step carry `keeps = false`, so the eviction's
/// overflow arrival re-stores a victim under its own key as a wide row.
/// Every pass re-derives the evicted keys: the re-arrivals the stored
/// prefix row covers are declined before the stamp, and none of them
/// takes an exact slot back.
fn build_derive(passes: u32, arrivals: u32) -> (Program, Catalog) {
    // Two routes into one pair whose output paths share nothing but the
    // routes: the pair budget fills, the rank trade evicts, and the
    // eviction's overflow arrival re-stores each victim as a wide row
    // under its own key. The next pass re-derives the evicted keys from
    // the stored rows, so the solve runs the full round trip: eviction,
    // re-derivation, decline.
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let n2 = b.local(SP);
        let t0 = b.local(S);
        b.load(v, a_name(0), t0);
        let m2 = b.local(S);
        b.store(t0, Content::field(400), m2);
        let m3 = b.local(S);
        b.store(t0, Content::field(401), m3);
        for _ in 0..passes {
            for k in 0..arrivals {
                b.store(m2, Content::field(500 + k), n2);
            }
            for k in 0..arrivals {
                b.store(m3, Content::field(500 + k), n2);
            }
        }
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn run_derive(
    passes: u32,
    arrivals: u32,
    cap: usize,
    ppair: u32,
    pnode: usize,
    orp: usize,
) -> (u64, u64, u64, u64, u64) {
    let (p, cat) = build_derive(passes, arrivals);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = ppair;
    s.limits.paths_per_node = pnode;
    s.limits.rows_per_function = cap;
    s.limits.overflow_rows_per_pair = orp;
    s.solve_all();
    eprintln!(
        "derive passes={passes} arrivals={arrivals} cap={cap} ppair={ppair} pnode={pnode} orp={orp}: evictions={:?} rearrivals={} declined={} readmissions={} reevictions={} facts={} arms={:?} prefix={} deep={} applies={}",
        s.stats.evictions_by_site,
        s.stats.evicted_rearrivals,
        s.stats.evicted_rearrival_derivs,
        s.stats.evicted_readmissions,
        s.stats.evicted_reevictions,
        s.stats.local_facts,
        s.stats.row_limit_cuts_by_arm,
        s.stats.widened_by_prefix,
        s.stats.widened_to_deep,
        s.stats.local_applies,
    );
    (
        s.stats.evictions_by_site.values().sum(),
        s.stats.evicted_rearrivals,
        s.stats.evicted_rearrival_derivs,
        s.stats.evicted_readmissions,
        s.stats.evicted_reevictions,
    )
}

#[test]
fn an_evicted_key_re_derivation_stays_declined() {
    let mut declined = 0;
    let mut reevictions = 0;
    for (passes, arrivals, cap, ppair, pnode, orp) in [
        (5u32, 5u32, 100000usize, 6u32, 4usize, 4usize),
        (5, 5, 100000, 6, 4, 5),
        (6, 5, 100000, 6, 4, 4),
        (6, 5, 100000, 6, 4, 5),
        (5, 6, 100000, 6, 4, 4),
        (6, 6, 100000, 6, 4, 5),
        (5, 5, 100000, 8, 4, 4),
        (6, 6, 100000, 8, 4, 5),
        (6, 8, 100000, 6, 4, 5),
        (8, 5, 100000, 6, 4, 4),
        (8, 6, 100000, 6, 4, 5),
        (6, 5, 100000, 6, 5, 4),
    ] {
        let (_, _, de, _, re) = run_derive(passes, arrivals, cap, ppair, pnode, orp);
        declined += de;
        reevictions += re;
    }
    assert!(
        declined > 0,
        "a re-derivation of an evicted key was declined before the stamp: {declined}"
    );
    assert_eq!(reevictions, 0, "an evicted key never took a slot back");
}
