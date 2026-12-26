//! Random programs: to refute a step gives the same findings as the program without this step, and a refuted step never adds a finding.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::BTreeSet;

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
const P: Class = Class::TypeStructPointer;

#[derive(Clone, Copy)]
enum Op {
    Copy(usize, usize),
    Load(usize, usize, usize),
    Store(usize, usize, usize),
    Call(usize, usize, usize),
    Lib(usize, usize),
    Src(usize),
    Sink(usize),
}

const FUNCS: usize = 4;
const VARS: usize = 6;

/// Each function has two parameters, one result and `VARS` locals; an operation names its values by number.
fn random(seed: u64) -> Vec<Vec<Op>> {
    let mut r = StdRng::seed_from_u64(seed);
    let n = VARS + 3;
    (0..FUNCS)
        .map(|f| {
            (0..r.gen_range(6..16))
                .map(|_| {
                    let (a, b, c) = (r.gen_range(0..n), r.gen_range(0..n), r.gen_range(0..2));
                    match r.gen_range(0..12) {
                        0..=2 => Op::Copy(a, b),
                        3 | 4 => Op::Load(a, c, b),
                        5 | 6 => Op::Store(a, c, b),
                        7 | 8 => Op::Call(r.gen_range(f..FUNCS), a, b),
                        9 => Op::Lib(a, b),
                        10 => Op::Src(a),
                        _ => Op::Sink(a),
                    }
                })
                .collect()
        })
        .collect()
}

/// The findings of the program without the steps in `skip`, and the steps that it has (function, step).
fn solve(
    ops: &[Vec<Op>],
    skip: &BTreeSet<(usize, usize)>,
) -> (BTreeSet<(u32, u32)>, Vec<(usize, usize)>) {
    let mut p = Program::new();
    let (src, sink, lib) = (
        p.extern_callee("src.Get"),
        p.extern_callee("sink.Do"),
        p.extern_callee("lib.F"),
    );
    let fields = [p.field("A"), p.field("B")];
    let ids: Vec<u32> = (0..ops.len())
        .map(|f| p.declare(&format!("f{f}")))
        .collect();
    let mut all = Vec::new();
    for (f, body) in ops.iter().enumerate() {
        let mut b = FuncBuilder::new(ids[f], &format!("f{f}"));
        let mut v = vec![b.param(0, P), b.param(1, S), b.ret(0, S)];
        v.extend((0..VARS).map(|i| b.local(if i % 2 == 0 { P } else { S })));
        let mut n = 0;
        let mut step = |all: &mut Vec<(usize, usize)>| {
            n += 1;
            all.push((f, n - 1));
            !skip.contains(&(f, n - 1))
        };
        for op in body {
            match *op {
                Op::Copy(a, c) if a != c => {
                    if step(&mut all) {
                        b.copy(v[a], v[c]);
                    }
                }
                Op::Load(a, x, c) if a != c => {
                    if step(&mut all) {
                        b.load(v[a], fields[x], v[c]);
                    }
                }
                Op::Store(a, x, c) if a != c => {
                    if step(&mut all) {
                        b.store(v[a], fields[x], v[c]);
                    }
                }
                Op::Call(g, a, c) => {
                    let r = b
                        .call(
                            Disp::Static,
                            static_call(Callee::Func(ids[g])),
                            false,
                            &[v[a], v[c]],
                            &[S],
                        )
                        .1[0];
                    if step(&mut all) {
                        b.copy(r, v[c]);
                    }
                }
                Op::Lib(a, c) => {
                    let r = b
                        .call(Disp::Static, static_call(lib), false, &[v[a]], &[S])
                        .1[0];
                    if step(&mut all) {
                        b.copy(r, v[c]);
                    }
                }
                Op::Src(a) => {
                    let r = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
                    if step(&mut all) {
                        b.copy(r, v[a]);
                    }
                }
                Op::Sink(a) => {
                    b.call(Disp::Static, static_call(sink), false, &[v[a]], &[]);
                }
                _ => {}
            }
        }
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    (
        s.findings()
            .iter()
            .map(|f| (f.source_site, f.sink_site))
            .collect(),
        all,
    )
}

/// The function of each call site, in the order of the sites.
fn homes(ops: &[Vec<Op>]) -> Vec<usize> {
    let call = |op: &&Op| matches!(op, Op::Call(..) | Op::Lib(..) | Op::Src(_) | Op::Sink(_));
    ops.iter()
        .enumerate()
        .flat_map(|(f, b)| b.iter().filter(call).map(move |_| f))
        .collect()
}

#[test]
fn a_refuted_step_is_a_removed_step() {
    let none = BTreeSet::new();
    let (mut with, mut fewer, mut findings, mut other_site) = (0, 0, 0, 0);
    let path = std::env::temp_dir().join(format!("refuted-random-{}.jsonl", std::process::id()));
    // The programs can be split over several processes: FROM and TO in the environment.
    let env = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    for seed in env("FROM", 0)..env("TO", 1200) {
        let ops = random(seed);
        flow::refuted::clear();
        let (before, steps) = solve(&ops, &none);
        if before.is_empty() {
            continue;
        }
        let mut r = StdRng::seed_from_u64(seed ^ 0x5eed);
        let cut: BTreeSet<(usize, usize)> =
            steps.iter().filter(|_| r.gen_bool(0.2)).cloned().collect();
        let (removed, _) = solve(&ops, &cut);
        let text: String = cut
            .iter()
            .map(|(f, s)| format!("{{\"iid\":\"{f}\",\"step\":{s}}}\n"))
            .collect();
        std::fs::write(&path, text).unwrap();
        flow::refuted::load(path.to_str().unwrap()).unwrap();
        let (after, _) = solve(&ops, &none);
        // The list names one call site for all sources of one function and all sinks of one function (the stable key of a finding).
        // When an answer closes the named one, another site of the same functions takes its place. Also the order of the work
        // can change the named one. So compare the functions.
        let home = homes(&ops);
        let by_function = |x: &BTreeSet<(u32, u32)>| {
            x.iter()
                .map(|(a, b)| (home[*a as usize], home[*b as usize]))
                .collect::<BTreeSet<_>>()
        };
        assert_eq!(
            by_function(&after),
            by_function(&removed),
            "seed {seed}: refuted and removed steps differ"
        );
        assert!(
            by_function(&after).is_subset(&by_function(&before)),
            "seed {seed}: a refuted step added a finding"
        );
        other_site += usize::from(!after.is_subset(&before));
        with += 1;
        fewer += usize::from(after.len() < before.len());
        findings += before.len();
    }
    std::fs::remove_file(&path).ok();
    println!("programs with findings {with}, findings {findings}, programs where the answer removed one {fewer}, where another site took its place {other_site}");
    assert!(
        with > 0 && fewer > 0,
        "the random programs must test something: {with} {fewer}"
    );
}
