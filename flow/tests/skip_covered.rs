//! A fact with an open path stands for each place below the path. The solver
//! does not follow a guess that such a fact covers: the findings stay, and
//! there is less work.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};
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
const F: Class = Class::TypeFunction;

struct Out {
    findings: Vec<Finding>,
    facts: u64,
    skipped: u64,
    /// A function ran over the limit of its facts, and lost a part of them.
    limited: bool,
}

fn solve(p: &Program, on: bool) -> Out {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.skip_covered = on;
    s.solve_all();
    let skipped = s.stats.covered_arrivals + s.stats.covered_facts;
    let limited = s.stats.functions_resolved_without_openings > 0;
    Out {
        findings: s.findings(),
        facts: s.stats.local_facts,
        skipped,
        limited,
    }
}

/// `for { x = &T{next: x}; x = x.next }`: the text is at each depth of `x`,
/// and the cut path of the deep ones is open at each depth above.
#[test]
fn a_chain_that_grows_in_a_loop_keeps_its_findings_with_fewer_facts() {
    let mut p = Program::new();
    let (src, sink) = (p.extern_callee("src.Get"), p.extern_callee("sink.Do"));
    let (next, text) = (p.field("next"), p.field("text"));
    let id = p.declare("grow");
    let mut b = FuncBuilder::new(id, "grow");
    let (x, y) = (b.local(P), b.local(P));
    let secret = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.store(secret, text, x);
    b.store(x, next, y);
    b.copy(y, x);
    b.load(x, next, x);
    let t = b.local(S);
    b.load(x, text, t);
    b.call(Disp::Static, static_call(sink), false, &[t], &[]);
    b.finish(&mut p);

    let (off, on) = (solve(&p, false), solve(&p, true));
    assert_eq!(
        (off.findings.len(), off.findings[0].tier, off.skipped),
        (1, 1, 0)
    );
    assert_eq!((on.findings.len(), on.findings[0].tier), (1, 1));
    assert!(
        on.skipped > 0 && on.facts <= off.facts,
        "{} {} {}",
        on.skipped,
        on.facts,
        off.facts
    );
}

const FUNCS: usize = 3;
const VARS: usize = 6;

/// The values of a function by number: an object, a text and a function by
/// turns. The first three are the parameters.
#[derive(Clone, Copy, Debug)]
enum Op {
    Copy(usize, usize),
    Load(usize, usize, usize),
    Store(usize, usize, usize),
    Call(usize, [usize; 3], usize),
    CallValue(usize, [usize; 3], usize),
    Func(usize, usize),
    Src(usize),
    Lib(usize, usize),
    Sink(usize),
}

fn random(seed: u64) -> Vec<Vec<Op>> {
    let mut r = StdRng::seed_from_u64(seed);
    let turns = (VARS + 3) / 3;
    let step = |r: &mut StdRng| {
        let [object, text, func, to] = [0, 1, 2, 0].map(|kind| 3 * r.gen_range(0..turns) + kind);
        let (from, any, part) = (
            r.gen_range(0..VARS + 3),
            r.gen_range(0..VARS + 3),
            r.gen_range(0..3),
        );
        match r.gen_range(0..20) {
            0 | 1 => Op::Copy(from, 3 * r.gen_range(0..turns) + from % 3),
            2..=5 => Op::Load(object, part, any),
            6..=9 => Op::Store(from, part, object),
            10 | 11 => Op::Call(r.gen_range(0..FUNCS), [object, text, func], to),
            12 => Op::CallValue(func, [object, text, 3 * r.gen_range(0..turns) + 2], to),
            13 => Op::Func(r.gen_range(0..FUNCS), func),
            14 => Op::Lib(from, text),
            15 | 16 => Op::Src(text),
            _ => Op::Sink(from),
        }
    };
    (0..FUNCS)
        .map(|_| (0..r.gen_range(4..13)).map(|_| step(&mut r)).collect())
        .collect()
}

fn build(ops: &[Vec<Op>]) -> Program {
    let mut p = Program::new();
    let (src, sink, lib) = (
        p.extern_callee("src.Get"),
        p.extern_callee("sink.Do"),
        p.extern_callee("lib.F"),
    );
    let parts = [p.field("A"), p.field("B"), Content::element()];
    let ids: Vec<u32> = (0..FUNCS).map(|f| p.declare(&format!("f{f}"))).collect();
    for (body, &id) in ops.iter().zip(&ids) {
        let mut b = FuncBuilder::new(id, &p.funcs[id as usize].name.clone());
        let result = b.ret(0, P);
        let mut v = vec![b.param(0, P), b.param(1, S), b.param(2, F)];
        v.extend((0..VARS).map(|i| b.local([P, S, F][i % 3])));
        let call = |b: &mut FuncBuilder, callee, args: &[NodeId], class| {
            b.call(Disp::Static, static_call(callee), false, args, class)
                .1
        };
        for op in body {
            match *op {
                Op::Copy(from, to) if from != to => b.copy(v[from], v[to]),
                Op::Copy(..) => {}
                Op::Load(object, part, to) => b.load(v[object], parts[part], v[to]),
                Op::Store(from, part, object) => b.store(v[from], parts[part], v[object]),
                Op::Call(g, args, to) => {
                    let given = call(&mut b, Callee::Func(ids[g]), &args.map(|a| v[a]), &[P])[0];
                    b.copy(given, v[to]);
                }
                Op::CallValue(f, args, to) => {
                    let given = b.call_value(v[f], &args.map(|a| v[a]), &[P]).1[0];
                    b.copy(given, v[to]);
                }
                Op::Func(g, to) => {
                    let given = b.func_ref(ids[g]);
                    b.copy(given, v[to]);
                }
                Op::Src(to) => {
                    let given = call(&mut b, src, &[], &[S])[0];
                    b.copy(given, v[to]);
                }
                Op::Lib(from, to) => {
                    let given = call(&mut b, lib, &[v[from]], &[S])[0];
                    b.copy(given, v[to]);
                }
                Op::Sink(from) => {
                    call(&mut b, sink, &[v[from]], &[]);
                }
            }
        }
        b.copy(v[0], result);
        b.finish(&mut p);
    }
    p
}

/// A finding names one call site for all sites of a function, and the order
/// of the work selects it. So the comparison is by function.
fn pairs(p: &Program, o: &Out) -> BTreeSet<(u32, u32, bool)> {
    let mut p = p.clone();
    p.seal();
    let home = |site: u32| p.site_of_gid(site).0;
    o.findings
        .iter()
        .map(|f| (home(f.source_site), home(f.sink_site), f.tier == 1))
        .collect()
}

fn differs(ops: &[Vec<Op>]) -> bool {
    let p = build(ops);
    pairs(&p, &solve(&p, true)) != pairs(&p, &solve(&p, false))
}

/// A smaller program with the same error.
fn shrink(mut ops: Vec<Vec<Op>>) -> Vec<Vec<Op>> {
    let mut again = true;
    while std::mem::take(&mut again) {
        for f in 0..ops.len() {
            for i in (0..ops[f].len()).rev() {
                let mut less = ops.clone();
                less[f].remove(i);
                if differs(&less) {
                    (ops, again) = (less, true);
                }
            }
        }
    }
    ops
}

#[test]
fn random_programs_keep_their_findings() {
    let env = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let (mut skipped, mut found, mut facts) = (0, 0, (0, 0));
    for seed in env("FROM", 20)..env("TO", 220) {
        let ops = random(seed);
        let p = build(&ops);
        let (off, on) = (solve(&p, false), solve(&p, true));
        if off.limited || on.limited {
            continue;
        }
        if pairs(&p, &on) != pairs(&p, &off) {
            let ops = shrink(ops);
            let p = build(&ops);
            let [on, off] = [true, false].map(|on| pairs(&p, &solve(&p, on)));
            panic!("seed {seed}: {on:?} and without the option {off:?}\n{ops:#?}");
        }
        skipped += on.skipped;
        found += off.findings.len();
        facts = (facts.0 + off.facts, facts.1 + on.facts);
    }
    println!(
        "findings {found}, facts {} -> {}, not followed {skipped}",
        facts.0, facts.1
    );
    assert!(skipped > 0 && found > 0);
}
