//! Random services that call each other in any order, also in a circle. In the whole program a remote call is a call of
//! the handler. In the split programs each service is solved alone. Its table has the rows
//!     (field of the request | field of an answer | own source) -> (field of a request to a service | field of the own answer | sink).
//! The engine gets the rows "request -> own answer" of the neighbours in place of the remote call. So it keeps two callers of
//! one helper apart, as it does for each other function. The first round has no such rows. Each next round uses the rows of
//! the round before, until no row is new.
//! Data that starts inside a neighbour comes in through an answer: this part is joined outside of the engine. The search goes
//! first up, through answers to the callers, then down, through requests.
//! The result must be the flows of one run over the whole program.
//! A request and an answer are copied at the border, as a real call does.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{path_token, Solver};
use rand::rngs::StdRng;
use rand::{Rng, SeedableRng};
use std::collections::BTreeSet;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;
/// Function 0 of a service is its handler, the others are helpers. A helper may call the handler, as a generated HTTP gateway does.
const EACH: usize = 3;
const SERVICES: usize = 3;
/// The variables of a function: 0 the request, 1 a text parameter, 2 the result, then three objects and three texts.
const OBJECTS: [usize; 4] = [0, 3, 4, 5];
const TEXTS: [usize; 4] = [1, 6, 7, 8];

#[derive(Clone, Copy, Debug)]
enum Op {
    CopyText(usize, usize),
    CopyObject(usize, usize),
    Load(usize, usize, usize),
    Store(usize, usize, usize),
    Return(usize),
    Call(usize, usize, usize, usize),
    Remote(usize, usize, usize),
    Src(usize),
    Sink(usize),
}

fn random(seed: u64) -> Vec<Vec<Op>> {
    let mut r = StdRng::seed_from_u64(seed);
    (0..EACH * SERVICES)
        .map(|f| {
            let service = f / EACH;
            let mut body: Vec<Op> = (0..r.gen_range(6..15))
                .map(|_| {
                    let (o, o2, t, t2, x) = (
                        OBJECTS[r.gen_range(0..4)],
                        OBJECTS[r.gen_range(0..4)],
                        TEXTS[r.gen_range(0..4)],
                        TEXTS[r.gen_range(0..4)],
                        r.gen_range(0..2),
                    );
                    match r.gen_range(0..14) {
                        0 => Op::CopyText(t, t2),
                        1 => Op::CopyObject(o, o2),
                        2..=4 => Op::Load(o, x, t),
                        5..=7 => Op::Store(t, x, o),
                        8 => Op::Call(r.gen_range(service * EACH..(service + 1) * EACH), o, t, o2),
                        9 | 10 => {
                            Op::Remote((service + r.gen_range(1..SERVICES)) % SERVICES, o, o2)
                        }
                        11 => Op::Src(t),
                        12 => Op::Sink(t),
                        _ => Op::Return(o),
                    }
                })
                .collect();
            body.push(Op::Return(OBJECTS[r.gen_range(0..4)]));
            body
        })
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum In {
    Request(String),
    Answer(usize, String),
    Own(String),
}
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum Out {
    Call(usize, String),
    Reply(String),
    Sink(String),
}
type Table = BTreeSet<(In, Out)>;
/// What comes back: (field of the request, field of the answer), for each service.
type Back = Vec<BTreeSet<(String, String)>>;

fn names(token: &str) -> String {
    token
        .split('.')
        .filter(|x| x.starts_with('f'))
        .map(|x| x[1..].to_string())
        .collect::<Vec<_>>()
        .join(".")
}

/// One service (`only`) or the whole program.
fn solve(ops: &[Vec<Op>], only: Option<usize>, back: &Back) -> Table {
    flow::ports::set(only.is_some());
    flow::ports::set_outside(std::env::var("INSIDE").is_err());
    let mut p = Program::new();
    let (src, sink) = (p.extern_callee("src.Get"), p.extern_callee("sink.Do"));
    let remote: Vec<Callee> = (0..SERVICES)
        .map(|s| p.extern_callee(&format!("svc.S{s}/M")))
        .collect();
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
        let mut v = vec![b.param(0, P), b.param(1, S), b.ret(0, P)];
        v.extend((0..3).map(|_| b.local(P)));
        v.extend((0..3).map(|_| b.local(S)));
        for op in body {
            match *op {
                Op::CopyText(a, c) | Op::CopyObject(a, c) if a != c => b.copy(v[a], v[c]),
                Op::Load(o, x, t) => b.load(v[o], fields[x], v[t]),
                Op::Store(t, x, o) => b.store(v[t], fields[x], v[o]),
                Op::Return(o) => b.copy(v[o], v[2]),
                Op::Call(g, o, t, o2) => {
                    let r = b
                        .call(
                            Disp::Static,
                            static_call(Callee::Func(ids[g])),
                            false,
                            &[v[o], v[t]],
                            &[P],
                        )
                        .1[0];
                    b.copy(r, v[o2]);
                }
                Op::Remote(s, o, o2) => {
                    let copy = |b: &mut FuncBuilder, from: u32| {
                        let to = b.local(P);
                        for x in fields {
                            let t = b.local(S);
                            b.load(from, x, t);
                            b.store(t, x, to);
                        }
                        to
                    };
                    let request = copy(&mut b, v[o]);
                    let to = if only.is_some() {
                        remote[s]
                    } else {
                        Callee::Func(ids[s * EACH])
                    };
                    let args: Vec<u32> = if only.is_some() {
                        vec![request]
                    } else {
                        vec![request, b.local(S)]
                    };
                    let r = b.call(Disp::Static, static_call(to), false, &args, &[P]).1[0];
                    let answer = copy(&mut b, r);
                    b.copy(answer, v[o2]);
                }
                Op::Src(t) => {
                    let r = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
                    b.copy(r, v[t]);
                }
                Op::Sink(t) => {
                    b.call(Disp::Static, static_call(sink), false, &[v[t]], &[]);
                }
                _ => {}
            }
        }
        if only.is_some() && f % EACH == 0 {
            b.endpoint("grpc", &[0]);
        }
        b.finish(&mut p);
    }
    p.seal();
    let mut cat = String::from(
        "kinds = [\"remote\"]\n[[class]]\nname = \"sink\"\naccepts = [\"remote\"]\n[[source]]\ncallee = \"src.Get\"\nout = \"Return(0)\"\nkind = \"remote\"\n[[sink]]\ncallee = \"sink.Do\"\narg = 0\nclass = \"sink\"\n",
    );
    if let Some(me) = only {
        cat += "[[source]]\nendpoint = \"grpc\"\nkind = \"remote\"\n";
        for s in (0..SERVICES).filter(|s| *s != me) {
            // the answer is an entry; what comes back of the request is known from the table of the other service
            cat += &format!(
                "[[source]]\ncallee = \"svc.S{s}/M\"\nout = \"Return(0)\"\nkind = \"remote\"\n"
            );
            if back[s].is_empty() {
                cat += &format!("[[neutral]]\ncallee = \"svc.S{s}/M\"\n");
            }
            for (i, o) in &back[s] {
                cat += &format!("[[summary]]\ncallee = \"svc.S{s}/M\"\nfrom = \"Arg(0).<{i}>\"\nto = \"Return(0).<{o}>\"\nflow = \"value\"\n");
            }
            for x in ["A", "B"] {
                cat += &format!("[[class]]\nname = \"to {s} {x}\"\naccepts = [\"remote\"]\n[[sink]]\ncallee = \"svc.S{s}/M\"\narg = 0\npath = \"<{x}>\"\nclass = \"to {s} {x}\"\n");
            }
        }
    }
    let cat = Catalog::parse(&cat, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let called = |gsite: u32| -> Option<usize> {
        let (f, i) = p.site_of_gid(gsite);
        let c = p.funcs[f as usize].sites[i as usize]
            .candidates
            .first()?
            .callee;
        remote.iter().position(|r| *r == c)
    };
    let owner = |gsite: u32| p.funcs[p.site_of_gid(gsite).0 as usize].name.clone();
    let mut out = Table::new();
    if let Some(me) = only {
        // the own answer: the rows of the handler that end in its result
        for r in &s.summaries[ids[me * EACH] as usize].as_ref().unwrap().rows {
            if r.out_port != Port::Return(0) {
                continue;
            }
            let (i, o) = (
                names(&path_token(&p, &r.in_path)),
                names(&path_token(&p, &r.out_path)),
            );
            // an object that is passed on as a whole keeps its parts apart: one row for each part
            let parts: Vec<(String, String)> = if r.keeps && o.is_empty() && i.is_empty() {
                ["A", "B"].map(|x| (x.to_string(), x.to_string())).to_vec()
            } else {
                vec![(i, o)]
            };
            for (i, o) in parts {
                let from = match r.in_port {
                    Port::Param(0) => In::Request(i),
                    Port::Src(_, site) => match called(site) {
                        Some(t) => In::Answer(t, i),
                        None => In::Own(owner(site)),
                    },
                    _ => continue,
                };
                out.insert((from, Out::Reply(o)));
            }
        }
    }
    let fs = s.findings();
    for (f, j) in fs.iter().zip(flow::cli::findings_json(&p, &cat, &fs)) {
        let part = names(&flow::ports::path_of(f.source_param));
        let from = if j.source.rule.starts_with("endpoint") {
            In::Request(part)
        } else {
            match called(f.source_site) {
                Some(t) if only.is_some() => In::Answer(t, part),
                _ => In::Own(j.source.function.clone()),
            }
        };
        let to = match j
            .sink
            .class
            .strip_prefix("to ")
            .and_then(|q| q.split_once(' '))
        {
            Some((s, q)) => Out::Call(s.parse().unwrap(), q.to_string()),
            None => Out::Sink(j.sink.function.clone()),
        };
        out.insert((from, to));
    }
    out
}

/// Does a writer of the path `a` meet a reader of the path `b`? The empty path is the whole object.
fn meet(a: &str, b: &str) -> bool {
    a == b || a.is_empty() || b.is_empty()
}

/// All flows (source function, sink function), from the tables only.
fn join(t: &[Table]) -> BTreeSet<(String, String)> {
    let mut out = BTreeSet::new();
    for (s, x) in t.iter().enumerate() {
        for from in x
            .iter()
            .map(|(i, _)| i)
            .filter(|i| matches!(i, In::Own(_)))
            .collect::<BTreeSet<_>>()
        {
            let In::Own(name) = from else { unreachable!() };
            // (service, entry, may still go up)
            let (mut work, mut seen) = (vec![(s, from.clone(), true)], BTreeSet::new());
            while let Some((s, i, up)) = work.pop() {
                if !seen.insert((s, i.clone(), up)) {
                    continue;
                }
                for (_, o) in t[s].iter().filter(|(a, _)| *a == i) {
                    match o {
                        Out::Sink(f) => {
                            out.insert((name.clone(), f.clone()));
                        }
                        Out::Call(to, g) => work.extend(
                            t[*to]
                                .iter()
                                .filter(|(a, _)| matches!(a, In::Request(r) if meet(g, r)))
                                .map(|(a, _)| (*to, a.clone(), false)),
                        ),
                        Out::Reply(h) if up => {
                            for (q, y) in t.iter().enumerate() {
                                work.extend(y.iter().filter(|(a, _)| matches!(a, In::Answer(of, r) if *of == s && meet(h, r))).map(|(a, _)| (q, a.clone(), true)));
                            }
                        }
                        Out::Reply(_) => {}
                    }
                }
            }
        }
    }
    out
}

fn both(
    ops: &[Vec<Op>],
) -> (
    BTreeSet<(String, String)>,
    BTreeSet<(String, String)>,
    Vec<Table>,
) {
    let flat = |t: Table| {
        t.into_iter()
            .filter_map(|x| match x {
                (In::Own(a), Out::Sink(b)) => Some((a, b)),
                _ => None,
            })
            .collect()
    };
    let mut back: Back = vec![BTreeSet::new(); SERVICES];
    loop {
        let tables: Vec<Table> = (0..SERVICES).map(|s| solve(ops, Some(s), &back)).collect();
        let next: Back = tables
            .iter()
            .map(|x| {
                x.iter()
                    .filter_map(|(i, o)| match (i, o) {
                        (In::Request(g), Out::Reply(h)) => Some((g.clone(), h.clone())),
                        _ => None,
                    })
                    .collect()
            })
            .collect();
        if next == back {
            return (flat(solve(ops, None, &back)), join(&tables), tables);
        }
        back = next;
    }
}

#[test]
fn one_table_for_each_service_is_one_run() {
    let env = |k: &str, d: u64| {
        std::env::var(k)
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(d)
    };
    let (mut flows, mut inside, mut programs) = (0, 0, 0);
    let (mut lost, mut extra): (Vec<String>, Vec<String>) = (vec![], vec![]);
    for seed in env("FROM", 0)..env("TO", 200) {
        let ops = random(seed);
        let (whole, joined, tables) = both(&ops);
        flows += whole.len();
        programs += 1;
        // flows that no table has alone: they need another service
        inside += whole
            .iter()
            .filter(|(a, b)| {
                tables
                    .iter()
                    .any(|t| t.contains(&(In::Own(a.clone()), Out::Sink(b.clone()))))
            })
            .count();
        lost.extend(
            whole
                .difference(&joined)
                .map(|x| format!("seed {seed}: lost {x:?}")),
        );
        extra.extend(
            joined
                .difference(&whole)
                .map(|x| format!("seed {seed}: extra {x:?}")),
        );
    }
    println!("programs {programs}, flows of one run {flows}, of them {} need another service; lost {}, extra {}", flows - inside, lost.len(), extra.len());
    println!(
        "{}",
        lost.iter()
            .take(6)
            .chain(extra.iter().take(6))
            .cloned()
            .collect::<Vec<_>>()
            .join("\n")
    );
    assert!(flows > 0 && lost.is_empty(), "the tables lose a flow");
}

/// Prints the smallest program in which the tables and one run differ: SEED in the environment.
#[test]
#[ignore]
fn shrink_answers() {
    let mut ops = random(std::env::var("SEED").unwrap().parse().unwrap());
    let bad = |o: &[Vec<Op>]| {
        let (w, j, _) = both(o);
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
                    ops = less
                } else {
                    n += 1
                }
            }
        }
        if before == ops.iter().map(Vec::len).sum::<usize>() {
            break;
        }
    }
    let (w, j, t) = both(&ops);
    println!("one run {w:?}\njoin {j:?}");
    let name = |i: usize| {
        [
            "request", "p1", "answer", "o3", "o4", "o5", "t6", "t7", "t8",
        ][i]
    };
    for (f, body) in ops.iter().enumerate().filter(|(_, b)| !b.is_empty()) {
        for op in body {
            println!(
                "   s{} f{f}: {}",
                f / EACH,
                match *op {
                    Op::CopyText(a, c) | Op::CopyObject(a, c) =>
                        format!("{} = {}", name(c), name(a)),
                    Op::Load(a, i, c) => format!("{} = {}.{}", name(c), name(a), ["A", "B"][i]),
                    Op::Store(a, i, c) => format!("{}.{} = {}", name(c), ["A", "B"][i], name(a)),
                    Op::Return(o) => format!("answer = {}", name(o)),
                    Op::Call(g, o, t, r) => format!("{} = f{g}({}, {})", name(r), name(o), name(t)),
                    Op::Remote(s, o, r) => format!("{} = remote s{s}({})", name(r), name(o)),
                    Op::Src(a) => format!("{} = source()", name(a)),
                    Op::Sink(a) => format!("sink({})", name(a)),
                }
            );
        }
    }
    for (s, t) in t.iter().enumerate() {
        println!("table s{s}: {t:?}");
    }
}
