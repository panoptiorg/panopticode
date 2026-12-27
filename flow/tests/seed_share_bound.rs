//! The memory bound of the findings phase.
//!
//! Two stores hold the memory of the findings phase: the seeds and the
//! cache of the walks. Their bounds:
//!
//! - a seed keeps only its link hop; the chain parts (prefix hops,
//!   weight, labels) live once per distinct chain behind an `Rc` — seed
//!   bytes do not grow with the frame depth of the other seeds of the
//!   group;
//! - the walk cache has a limit in bytes: the walks that no seed used for
//!   the longest time go first, and run again when a seed needs them.
//!
//! Rules pinned here:
//! - no-dedup program (each parameter its own global, one reader per
//!   global): `seeds_deduped == 0`, one walk per seed, zero cache hits;
//! - deep-chain program (parameter i passes through i copy globals; two
//!   readers read every chain): the per-seed byte share stays constant
//!   as the depth grows, and the chains are held once (`seeds_shared`
//!   == D, not 2*D seeds).

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 1
class = "sql"
accepts = ["t"]
"#;

const S: Class = Class::TypeString;

/// `handler`: an endpoint with K parameters; parameter i is stored into
/// its own global `w{i}` (no guard, no shared variable). `reader{i}`:
/// loads `w{i}` into the sink. K groups of one seed each, K distinct
/// walk identities, no dedup, no sharing across groups.
fn build_noshare(k: usize) -> Program {
    let mut p = Program::new();
    let f = p.declare("handler");
    let mut b = FuncBuilder::new(f, "handler");
    let mut params = Vec::new();
    for i in 0..k {
        params.push(b.param(i as u32, S));
    }
    let eps: Vec<u32> = (0..k as u32).collect();
    b.endpoint("graphql", &eps);
    for (i, pr) in params.iter().enumerate() {
        let g = b.global(&mut p, &format!("w{i}"), S);
        b.store(*pr, Content::deref(), g);
    }
    b.finish(&mut p);
    for i in 0..k {
        let name = format!("reader{i}");
        let f = p.declare(&name);
        let mut b = FuncBuilder::new(f, &name);
        let g = b.global(&mut p, &format!("w{i}"), S);
        let x = b.local(S);
        b.load(g, Content::deref(), x);
        let fmt = b.constant(&mut p, "%s", S);
        let logfn = p.extern_callee("log.Printf");
        b.call(Disp::Static, static_call(logfn), false, &[fmt, x], &[]);
        b.finish(&mut p);
    }
    p.seal();
    p
}

/// `handler`: an endpoint with D parameters; parameter i passes through
/// i+1 copy globals (`c{i}_0` .. `c{i}_{i}`) into `w{i}` — a delivery
/// chain of depth i+2. Two readers read EVERY `w{i}` into the sink:
/// D facts x 2 readers = 2D seeds in D groups; the chain parts of one
/// fact are shared by its two seeds.
fn build_deep(d: usize) -> Program {
    let mut p = Program::new();
    let f = p.declare("handler");
    let mut b = FuncBuilder::new(f, "handler");
    let mut params = Vec::new();
    for i in 0..d {
        params.push(b.param(i as u32, S));
    }
    let eps: Vec<u32> = (0..d as u32).collect();
    b.endpoint("graphql", &eps);
    for (i, pr) in params.iter().enumerate() {
        let mut cur = *pr;
        for j in 0..=i {
            let g = b.global(&mut p, &format!("c{i}_{j}"), S);
            let x = b.local(S);
            b.load(cur, Content::deref(), x);
            b.store(x, Content::deref(), g);
            cur = x;
        }
        let w = b.global(&mut p, &format!("w{i}"), S);
        let x = b.local(S);
        b.load(cur, Content::deref(), x);
        b.store(x, Content::deref(), w);
    }
    b.finish(&mut p);
    for rn in ["reader_a", "reader_b"] {
        let f = p.declare(rn);
        let mut b = FuncBuilder::new(f, rn);
        let fmt = b.constant(&mut p, "%s", S);
        let logfn = p.extern_callee("log.Printf");
        for i in 0..d {
            let g = b.global(&mut p, &format!("w{i}"), S);
            let x = b.local(S);
            b.load(g, Content::deref(), x);
            b.call(Disp::Static, static_call(logfn), false, &[fmt, x], &[]);
        }
        b.finish(&mut p);
    }
    p.seal();
    p
}

#[derive(Debug)]
struct Out {
    findings: usize,
    seeds: u64,
    deduped: u64,
    walks: u64,
    hits: u64,
    peak_bytes: usize,
    created_bytes: usize,
    seeds_bytes: usize,
    shared: u64,
}

fn run_noshare(k: usize) -> Out {
    let mut p = build_noshare(k);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let fr = s.frames.get();
    Out {
        findings: fs.len(),
        seeds: fr.seeds,
        deduped: fr.seeds_deduped,
        walks: fr.walks_run,
        hits: fr.walk_cache_hits,
        peak_bytes: fr.walk_states_peak_bytes,
        created_bytes: fr.walk_states_created_bytes,
        seeds_bytes: fr.seeds_bytes,
        shared: fr.seeds_shared,
    }
}

fn run_deep(d: usize) -> Out {
    let mut p = build_deep(d);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let fr = s.frames.get();
    Out {
        findings: fs.len(),
        seeds: fr.seeds,
        deduped: fr.seeds_deduped,
        walks: fr.walks_run,
        hits: fr.walk_cache_hits,
        peak_bytes: fr.walk_states_peak_bytes,
        created_bytes: fr.walk_states_created_bytes,
        seeds_bytes: fr.seeds_bytes,
        shared: fr.seeds_shared,
    }
}

/// A program where no seed dedups and no walk identity is shared: each
/// seed has its own walk, and the live bytes are never more than the bytes
/// of the walks that ran.
#[test]
fn no_dedup_means_one_walk_for_each_seed() {
    let a = run_noshare(4);
    assert_eq!(a.seeds, 4, "one seed per group: {a:#?}");
    assert_eq!(a.deduped, 0, "nothing dedups: {a:#?}");
    assert_eq!(a.findings, 4, "one finding per reader: {a:#?}");
    assert_eq!(a.walks, 4, "one walk per seed: {a:#?}");
    assert_eq!(a.hits, 0, "no identity is shared, no cache hits: {a:#?}");
    assert!(
        a.peak_bytes * 100 <= a.created_bytes * 101,
        "peak live bytes stay within one group's walk ({} x 4 <= {}): {a:#?}",
        a.peak_bytes,
        a.created_bytes
    );
    let b = run_noshare(8);
    assert!(
        b.peak_bytes * 100 <= b.created_bytes * 101,
        "peak stays within one group's walk at K=8: {b:#?}"
    );
}

/// The seed bytes do not grow with the frame depth of the other seeds of
/// the group: parameter i's delivery chain is i+2 hops deep, and the
/// per-seed byte share stays constant as the depth grows — the chains
/// live once per fact (`seeds_shared` == D), not once per seed.
#[test]
fn seed_bytes_do_not_grow_with_other_seeds_frame_depth() {
    let a = run_deep(8);
    assert_eq!(a.seeds, 16, "D facts x 2 readers: {a:#?}");
    assert_eq!(
        a.deduped, 0,
        "distinct readers and globals: nothing dedups: {a:#?}"
    );
    assert_eq!(
        a.shared, 8,
        "the chain parts live once per fact, not once per seed: {a:#?}"
    );
    let b = run_deep(32);
    assert_eq!(b.seeds, 64, "D facts x 2 readers: {b:#?}");
    assert_eq!(b.shared, 32, "one shared chain per fact: {b:#?}");
    // The deepest chain at D=32 is 34 hops; at D=8 it is 10. If the
    // prefix were cloned per seed, the per-seed bytes would grow with
    // the depth; shared, they stay at the inline seed plus its link hop.
    let per_a = a.seeds_bytes as f64 / a.seeds as f64;
    let per_b = b.seeds_bytes as f64 / b.seeds as f64;
    assert!(
        per_b < per_a * 1.25,
        "per-seed bytes stay constant as the chains deepen: {per_a:.0} B/seed at D=8, {per_b:.0} B/seed at D=32: {a:#?} {b:#?}"
    );
}
