//! The way from the package variables to the sinks: many rows read a variable
//! that many sources write.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{add_row_only_candidates, Finding, Limits, Solver};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "t.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[summary]]
callee = "(app.Feed).Next"
from = "Arg(1)"
to = "Return(0)"
flow = "value"
"#;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;

fn lib(
    p: &mut Program,
    b: &mut FuncBuilder,
    name: &str,
    args: &[NodeId],
    results: &[Class],
) -> Vec<NodeId> {
    let c = p.extern_callee(name);
    b.call(Disp::Static, static_call(c), false, args, results).1
}

/// `count` calls of library functions that nobody knows, one behind the other:
/// each one is a guess.
fn guessed(p: &mut Program, b: &mut FuncBuilder, from: NodeId, name: &str, count: usize) -> NodeId {
    (0..count).fold(from, |x, i| {
        lib(p, b, &format!("lib.{name}{i}"), &[x], &[S])[0]
    })
}

fn solve(p: &Program, set: impl Fn(&mut Limits)) -> Vec<Finding> {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    add_row_only_candidates(&mut p, &cat);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    set(&mut s.limits);
    s.solve_all();
    s.findings()
}

/// What a finding says, without its route: with equal costs two walks can take
/// two ways.
fn says(fs: &[Finding]) -> Vec<String> {
    let mut all: Vec<String> = fs
        .iter()
        .map(|f| {
            let (from, to) = (f.source_site, (f.sink_site, f.sink_arg));
            let marks = (
                f.tier,
                f.guesses.len(),
                f.plain,
                f.position_ok,
                f.unreachable_call,
            );
            format!("{from} -> {to:?} {} {} {marks:?}", f.sink_class, f.kinds)
        })
        .collect();
    all.sort();
    all
}

/// Three sources write three fields of one variable, each with another number
/// of guesses. Twelve functions read one of the fields and give it to shared
/// helpers, again with other numbers of guesses.
fn many_readers() -> Program {
    let mut p = Program::new();
    let fields: Vec<Content> = (0..3)
        .map(|i| p.field_def("app.State", &format!("f{i}"), ""))
        .collect();
    let mut line = 0;
    for (i, field) in fields.iter().enumerate() {
        let name = format!("app.write{i}");
        let f = p.declare(&name);
        let mut b = FuncBuilder::new(f, &name);
        for guesses in [i, 2 - i] {
            line += 1;
            let secret = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
            b.line(secret, line);
            let x = guessed(&mut p, &mut b, secret, "in", guesses);
            let state = b.global(&mut p, "app.state", P);
            b.store(x, *field, state);
        }
        b.finish(&mut p);
    }
    let helpers: Vec<u32> = (0..4).map(|i| p.declare(&format!("app.help{i}"))).collect();
    for (i, f) in helpers.iter().enumerate() {
        let mut b = FuncBuilder::new(*f, &format!("app.help{i}"));
        let x = b.param(0, S);
        if i > 0 {
            let y = guessed(&mut p, &mut b, x, "help", i % 2);
            b.call(
                Disp::Static,
                static_call(Callee::Func(helpers[i - 1])),
                false,
                &[y],
                &[],
            );
        }
        let y = guessed(&mut p, &mut b, x, "out", i);
        lib(&mut p, &mut b, "t.Do", &[y], &[]);
        b.finish(&mut p);
    }
    for i in 0..12 {
        let name = format!("app.read{i}");
        let f = p.declare(&name);
        let mut b = FuncBuilder::new(f, &name);
        let (state, x) = (b.global(&mut p, "app.state", P), b.local(S));
        b.load(state, fields[i % 3], x);
        let y = guessed(&mut p, &mut b, x, "read", i % 2);
        b.call(
            Disp::Static,
            static_call(Callee::Func(helpers[i % 4])),
            false,
            &[y],
            &[],
        );
        lib(&mut p, &mut b, "t.Do", &[y], &[]);
        b.finish(&mut p);
    }
    p
}

#[test]
fn starts_that_walk_together_find_the_same() {
    let p = many_readers();
    let alone = says(&solve(&p, |l| l.walks_alone = usize::MAX));
    assert!(alone.len() > 20, "{}", alone.len());
    assert_eq!(alone, says(&solve(&p, |l| l.walks_alone = 0)));
}

#[test]
fn the_limit_on_the_guesses_takes_only_findings_with_more() {
    let p = many_readers();
    let all = solve(&p, |_| {});
    for most in 0..4 {
        let few: Vec<Finding> = all
            .iter()
            .filter(|f| f.guesses.len() <= most)
            .cloned()
            .collect();
        assert!(!few.is_empty() && few.len() < all.len(), "{most}");
        for alone in [0, usize::MAX] {
            let got = solve(&p, |l| (l.most_guesses, l.walks_alone) = (most, alone));
            assert_eq!(
                says(&got),
                says(&few),
                "at most {most}, walks alone {alone}"
            );
        }
    }
}

/// ```go
/// func main() {
///     a = feed.Next(src.Get())  // no type implements the interface: the call cannot run
///     b = src.Get()
/// }
/// func readA() { t.Do(a) }
/// func readB() { t.Do(b) }
/// ```
/// `one`: both values go to the variable `a`.
fn a_call_that_cannot_run(dead_first: bool, one: bool) -> Program {
    let mut p = Program::new();
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let mut dead_site = 0;
    for dead in [dead_first, !dead_first] {
        let mut x = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
        if dead {
            let feed = b.global(&mut p, "app.feed", Class::TypeInterface);
            let (site, r) = b.call(Disp::Interface, Vec::new(), true, &[feed, x], &[S]);
            b.set_interface_method(site, "(app.Feed).Next");
            (dead_site, x) = (site as usize, r[0]);
        }
        let g = b.global(&mut p, if dead || one { "app.a" } else { "app.b" }, S);
        b.store(x, Content::deref(), g);
    }
    b.finish(&mut p);
    p.funcs[main as usize].sites[dead_site].closed = true;
    for name in ["app.a", "app.b"] {
        let reader = format!("{name}.read");
        let f = p.declare(&reader);
        let mut b = FuncBuilder::new(f, &reader);
        let (g, x) = (b.global(&mut p, name, S), b.local(S));
        b.load(g, Content::deref(), x);
        lib(&mut p, &mut b, "t.Do", &[x], &[]);
        b.finish(&mut p);
    }
    p
}

#[test]
fn the_mark_of_a_call_that_cannot_run_stays_at_its_source() {
    for dead_first in [true, false] {
        let marks: Vec<bool> = solve(&a_call_that_cannot_run(dead_first, false), |_| {})
            .iter()
            .map(|f| f.unreachable_call)
            .collect();
        assert_eq!(marks, [true, false]);
        // The two sources have one name here, so there is one finding. One of its routes can run.
        let marks: Vec<bool> = solve(&a_call_that_cannot_run(dead_first, true), |_| {})
            .iter()
            .map(|f| f.unreachable_call)
            .collect();
        assert_eq!(marks, [false]);
    }
}

/// A reader gets what lies on its own way through the variable: above it, at
/// it and below it.
#[test]
fn a_reader_gets_the_facts_on_its_own_way() {
    let mut p = Program::new();
    let part: Vec<Content> = ["a", "b"].iter().map(|n| p.field(n)).collect();
    let ways: [&[usize]; 4] = [&[0], &[0, 0], &[0, 1], &[1]];
    let mut found = Vec::new();
    for write in ways {
        for read in ways {
            let mut p = p.clone();
            let f = p.declare("app.main");
            let mut b = FuncBuilder::new(f, "app.main");
            let secret = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
            let at = |p: &mut Program, b: &mut FuncBuilder, way: &[usize]| {
                let mut n = b.global(p, "app.v", P);
                for i in &way[..way.len() - 1] {
                    let next = b.local(P);
                    b.load(n, part[*i], next);
                    n = next;
                }
                n
            };
            let to = at(&mut p, &mut b, write);
            b.store(secret, part[write[write.len() - 1]], to);
            b.finish(&mut p);
            let f = p.declare("app.read");
            let mut b = FuncBuilder::new(f, "app.read");
            let from = at(&mut p, &mut b, read);
            let x = b.local(S);
            b.load(from, part[read[read.len() - 1]], x);
            lib(&mut p, &mut b, "t.Do", &[x], &[]);
            b.finish(&mut p);
            let is_there = !solve(&p, |l| l.object_writes = true).is_empty();
            found.push((write, read, is_there));
        }
    }
    for (write, read, is_there) in found {
        let on_the_way = write.starts_with(read) || read.starts_with(write);
        assert_eq!(is_there, on_the_way, "write {write:?} read {read:?}");
    }
}
