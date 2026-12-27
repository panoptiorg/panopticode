//! Three random services A -> B -> C. A remote call is a call in the whole program. In the split programs it is a
//! call to an outside name: the caller has a row to each field of the request, the called handler a row from each
//! field of its request. The join of the rows must give the flows of the whole program that cross a border.
//! A request is a copy in real life, so a handler never writes into its request here.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::{BTreeMap, BTreeSet};

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;
const VARS: usize = 6;
const EACH: usize = 2;
const SERVICES: usize = 3;
/// The object that a handler builds: the only one that code behind a border writes.
const FRESH: usize = 7;

#[derive(Clone, Copy, Debug)]
enum Op {
    Copy(usize, usize),
    Load(usize, usize, usize),
    Store(usize, usize, usize),
    Call(usize, usize, usize),
    Src(usize),
    Sink(usize),
    Remote(usize),
}

fn random(seed: u64) -> Vec<Vec<Op>> {
    let mut r = StdRng::seed_from_u64(seed);
    let n = VARS + 3;
    (0..EACH * SERVICES)
        .map(|f| {
            let service = f / EACH;
            (0..r.gen_range(6..16))
                .map(|_| {
                    let (a, c) = (r.gen_range(0..n), r.gen_range(0..2));
                    let mut b = r.gen_range(0..n);
                    if service > 0 && b == FRESH {
                        b = FRESH + 1;
                    }
                    let object = if service > 0 {
                        FRESH
                    } else {
                        [0, 3, 5, 7][r.gen_range(0..4)]
                    };
                    match r.gen_range(0..13) {
                        0..=2 => Op::Copy(a, b),
                        3 | 4 => Op::Load(a, c, b),
                        5..=7 => Op::Store(a, c, object),
                        8 => Op::Call(r.gen_range(f..EACH * (service + 1)), a, b),
                        9 if service < 2 => Op::Src(b),
                        10 if service > 0 => Op::Sink(a),
                        11 | 12 if service + 1 < SERVICES => {
                            Op::Remote([0, 3, 5, 7][r.gen_range(0..4)])
                        }
                        _ => Op::Load([0, 3, 5, 7][r.gen_range(0..4)], c, b),
                    }
                })
                .collect()
        })
        .collect()
}

const DEPTH: usize = 3;
fn paths() -> Vec<String> {
    let mut all = vec![];
    let mut last = vec![String::new()];
    for _ in 0..DEPTH {
        last = last
            .iter()
            .flat_map(|p| {
                ["A", "B"].map(|f| {
                    if p.is_empty() {
                        f.to_string()
                    } else {
                        format!("{p}.{f}")
                    }
                })
            })
            .collect();
        all.extend(last.clone());
    }
    all
}

/// (source function, input path) -> (sink function) or (path in the request to the next service)
type Rows = BTreeSet<((String, String), (String, String))>;

fn solve(ops: &[Vec<Op>], only: Option<usize>) -> Rows {
    flow::ports::set(only.is_some());
    flow::ports::set_outside(std::env::var("INSIDE").is_err());
    let mut p = Program::new();
    let (src, sink, remote) = (
        p.extern_callee("src.Get"),
        p.extern_callee("sink.Do"),
        p.extern_callee("svc.S/M"),
    );
    let fields = [p.field("A"), p.field("B")];
    let mine = |f: usize| only.is_none_or(|s| f / EACH == s);
    let ids: Vec<u32> = (0..ops.len())
        .map(|f| {
            if mine(f) {
                p.declare(&format!("f{f}"))
            } else {
                0
            }
        })
        .collect();
    for (f, body) in ops.iter().enumerate().filter(|(f, _)| mine(*f)) {
        let mut b = FuncBuilder::new(ids[f], &format!("f{f}"));
        let mut v = vec![b.param(0, P), b.param(1, S), b.ret(0, S)];
        v.extend((0..VARS).map(|i| b.local(if i % 2 == 0 { P } else { S })));
        for op in body {
            match *op {
                Op::Copy(a, c) if a != c => b.copy(v[a], v[c]),
                Op::Load(a, x, c) if a != c => b.load(v[a], fields[x], v[c]),
                Op::Store(a, x, c) if a != c => b.store(v[a], fields[x], v[c]),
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
                    b.copy(r, v[c]);
                }
                Op::Src(a) => {
                    let r = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
                    b.copy(r, v[a]);
                }
                Op::Sink(a) => {
                    b.call(Disp::Static, static_call(sink), false, &[v[a]], &[]);
                }
                Op::Remote(a) => {
                    let handler = EACH * (f / EACH + 1);
                    let to = if only.is_some() {
                        remote
                    } else {
                        Callee::Func(ids[handler])
                    };
                    b.call(Disp::Static, static_call(to), false, &[v[a]], &[S]);
                }
                _ => {}
            }
        }
        if only.is_some_and(|s| s > 0) && f % EACH == 0 {
            b.endpoint("grpc", &[0]);
        }
        b.finish(&mut p);
    }
    p.seal();
    let mut cat = String::from("kinds = [\"remote\"]\n[[class]]\nname = \"sink\"\naccepts = [\"remote\"]\n[[source]]\ncallee = \"src.Get\"\nout = \"Return(0)\"\nkind = \"remote\"\n[[sink]]\ncallee = \"sink.Do\"\narg = 0\nclass = \"sink\"\n");
    if only.is_some() {
        cat += "[[source]]\nendpoint = \"grpc\"\nkind = \"remote\"\n";
        for q in paths() {
            let path = q
                .split('.')
                .map(|x| format!("<{x}>"))
                .collect::<Vec<_>>()
                .join(".");
            cat += &format!("[[class]]\nname = \"to {q}\"\naccepts = [\"remote\"]\n[[sink]]\ncallee = \"svc.S/M\"\narg = 0\npath = \"{path}\"\nclass = \"to {q}\"\n");
        }
    }
    let cat = Catalog::parse(&cat, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let mut out = Rows::new();
    for (f, j) in fs.iter().zip(flow::cli::findings_json(&p, &cat, &fs)) {
        let path = flow::ports::path_of(f.source_param)
            .split('.')
            .filter(|x| x.starts_with('f'))
            .map(|x| x[1..].to_string())
            .collect::<Vec<_>>()
            .join(".");
        let from = if j.source.rule.starts_with("endpoint") {
            "request".to_string()
        } else {
            j.source.function.clone()
        };
        let to = match j.sink.class.strip_prefix("to ") {
            Some(q) => ("request".to_string(), q.to_string()),
            None => (j.sink.function.clone(), String::new()),
        };
        out.insert(((from, path), to));
    }
    out
}

fn under(a: &str, b: &str) -> bool {
    b.is_empty() || a == b || a.starts_with(&format!("{b}."))
}

/// The flows over a border: (source function, sink function). The rule is the one of the join of the tables.
fn join(t: &[Rows]) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for s in 0..t.len() {
        for ((from, _), first) in t[s]
            .iter()
            .filter(|((f, _), to)| f != "request" && to.0 == "request")
        {
            let own: Vec<&String> = t[s]
                .iter()
                .filter(|(a, to)| a.0 == *from && to.0 == "request")
                .map(|(_, to)| &to.1)
                .collect();
            let mut work = vec![(
                s + 1,
                first.1.clone(),
                own.iter().any(|x| **x != first.1 && under(x, &first.1)),
            )];
            let mut seen = BTreeSet::new();
            while let Some((n, path, wide)) = work.pop() {
                if n >= t.len() || !seen.insert((n, path.clone(), wide)) {
                    continue;
                }
                for ((_, reads), to) in t[n].iter().filter(|((f, _), _)| f == "request") {
                    if !(under(&path, reads) || under(reads, &path) && !wide) {
                        continue;
                    }
                    if to.0 == "request" {
                        let inner = t[n].iter().any(|((f, r), o)| {
                            f == "request"
                                && r == reads
                                && o.0 == "request"
                                && o.1 != to.1
                                && under(&o.1, &to.1)
                        });
                        work.push((n + 1, to.1.clone(), inner));
                    } else {
                        out.insert((from.clone(), to.0.clone()));
                    }
                }
            }
        }
    }
    out
}

#[test]
fn the_join_is_one_run() {
    let env = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let (mut flows, mut same, mut two) = (0, 0, 0);
    let mut lost: Vec<String> = vec![];
    let mut more: BTreeMap<usize, usize> = BTreeMap::new();
    for seed in env("FROM", 0)..env("TO", 400) {
        let ops = random(seed);
        let service = |f: &str| f[1..].parse::<usize>().unwrap() / EACH;
        let whole: BTreeSet<(String, String)> = solve(&ops, None)
            .into_iter()
            .map(|((a, _), b)| (a, b.0))
            .filter(|(a, b)| service(a) < service(b))
            .collect();
        let tables: Vec<Rows> = (0..SERVICES).map(|s| solve(&ops, Some(s))).collect();
        let joined = join(&tables);
        flows += whole.len();
        two += whole
            .iter()
            .filter(|(a, b)| service(b) - service(a) == 2)
            .count();
        same += whole.intersection(&joined).count();
        for x in whole.difference(&joined) {
            lost.push(format!("seed {seed}: {x:?}"));
        }
        *more.entry(joined.difference(&whole).count()).or_default() += 1;
    }
    println!("flows over a border {flows} (over two borders {two}), also in the join {same}, lost {}, programs by number of extra flows in the join {more:?}", lost.len());
    println!(
        "{}",
        lost.iter().take(6).cloned().collect::<Vec<_>>().join("\n")
    );
    assert!(flows > 0 && lost.is_empty(), "the join loses flows");
}

fn both(ops: &[Vec<Op>]) -> (BTreeSet<(String, String)>, BTreeSet<(String, String)>) {
    let service = |f: &str| f[1..].parse::<usize>().unwrap() / EACH;
    let whole = solve(ops, None)
        .into_iter()
        .map(|((a, _), b)| (a, b.0))
        .filter(|(a, b)| service(a) < service(b))
        .collect();
    let tables: Vec<Rows> = (0..SERVICES).map(|s| solve(ops, Some(s))).collect();
    (whole, join(&tables))
}

/// Prints the smallest program in which the join differs from one run: SEED in the environment.
#[test]
#[ignore]
fn shrink_join() {
    let mut ops = random(std::env::var("SEED").unwrap().parse().unwrap());
    let bad = |o: &[Vec<Op>]| {
        let (w, j) = both(o);
        w != j
    };
    println!("differs at the start: {}", bad(&ops));
    loop {
        let before: usize = ops.iter().map(Vec::len).sum();
        for f in 0..ops.len() {
            let mut n = 0;
            while n < ops[f].len() {
                let mut less = ops.clone();
                less[f].remove(n);
                if bad(&less) {
                    ops = less;
                } else {
                    n += 1;
                }
            }
        }
        if before == ops.iter().map(Vec::len).sum::<usize>() {
            break;
        }
    }
    let (w, j) = both(&ops);
    println!("one run {w:?}\njoin {j:?}");
    let name = |i: usize| ["p0", "p1", "ret", "v0", "v1", "v2", "v3", "v4", "v5"][i];
    for (f, body) in ops.iter().enumerate().filter(|(_, b)| !b.is_empty()) {
        for op in body {
            println!(
                "   f{f}: {}",
                match *op {
                    Op::Copy(a, c) => format!("{} = {}", name(c), name(a)),
                    Op::Load(a, i, c) => format!("{} = {}.{}", name(c), name(a), ["A", "B"][i]),
                    Op::Store(a, i, c) => format!("{}.{} = {}", name(c), ["A", "B"][i], name(a)),
                    Op::Call(g, a, c) => format!("{} = f{g}({}, {})", name(c), name(a), name(c)),
                    Op::Src(a) => format!("{} = source()", name(a)),
                    Op::Sink(a) => format!("sink({})", name(a)),
                    Op::Remote(a) => format!("call the next service with {}", name(a)),
                }
            );
        }
    }
    for s in 0..SERVICES {
        println!("table {s}: {:?}", solve(&ops, Some(s)));
    }
}
