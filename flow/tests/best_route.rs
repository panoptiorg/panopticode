//! Which route does a finding show? The best one that exists: first a route
//! that a view can show (the class takes the value, and each call can run), then
//! the route with the fewest guesses. The marks of the finding are the marks of
//! this route.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::DeriveHow;
use flow::solve::{add_row_only_candidates, Finding, FrameStats, Limits, Solver};

const CAT: &str = r#"
kinds = ["remote", "stored"]

[[class]]
name = "log"
barrier_types = ["text_free"]
accepts = ["remote", "stored"]

[[class]]
name = "log_data"
sinks_of = "log"
accepts = ["remote", "stored"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "src.Both"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "src.Both"
out = "Return(0)"
kind = "stored"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"

[[sink]]
callee = "(app.Store).Put"
arg = 1
class = "log"

[[sink]]
callee = "(*app.Disk).Put"
arg = 1
class = "log"

[[summary]]
callee = "(app.Feed).Next"
from = "Arg(1)"
to = "Return(0)"
flow = "value"
"#;

const S: Class = Class::TypeString;
const I: Class = Class::TypeInterface;
const NEVER: usize = usize::MAX;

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

fn call(b: &mut FuncBuilder, f: u32, args: &[NodeId], results: &[Class]) -> Vec<NodeId> {
    b.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        args,
        results,
    )
    .1
}

/// `func <name>(x string) string { return <body> }`, or no result when the body
/// gives nothing.
fn func(
    p: &mut Program,
    name: &str,
    body: impl Fn(&mut Program, &mut FuncBuilder, NodeId) -> Option<NodeId>,
) -> u32 {
    let f = p.declare(name);
    let mut b = FuncBuilder::new(f, name);
    let x = b.param(0, S);
    if let Some(y) = body(p, &mut b, x) {
        let out = b.ret(0, S);
        b.copy(y, out);
    }
    b.finish(p);
    f
}

/// The ways of a value through one function.
#[derive(Copy, Clone)]
enum Way {
    /// `feed.Next(x)`: no type implements the interface, so it cannot run.
    Dead,
    /// `x.Length`: a type that holds no text.
    Number,
    /// So many functions of a library that nobody knows.
    Guess(usize),
}

fn through(p: &mut Program, way: Way, name: &str) -> u32 {
    let mut dead_site = None;
    let f = p.declare(name);
    let mut b = FuncBuilder::new(f, name);
    let x = b.param(0, S);
    let y = match way {
        Way::Dead => {
            let feed = b.global(p, "app.feed", I);
            let (site, r) = b.call(Disp::Interface, Vec::new(), true, &[feed, x], &[S]);
            b.set_interface_method(site, "(app.Feed).Next");
            dead_site = Some(site as usize);
            r[0]
        }
        Way::Number => {
            let (n, length) = (b.local(Class::TypeStruct), p.type_id("app.Length"));
            b.typed(n, length);
            b.derive(x, n, DeriveHow::DeriveOther);
            (p.has_text_free_types, _) = (true, p.text_free_types.insert(length));
            n
        }
        Way::Guess(count) => (0..count).fold(x, |x, i| {
            lib(p, &mut b, &format!("lib.{name}{i}"), &[x], &[S])[0]
        }),
    };
    let out = b.ret(0, S);
    b.copy(y, out);
    b.finish(p);
    if let Some(site) = dead_site {
        p.funcs[f as usize].sites[site].closed = true;
    }
    f
}

fn run(p: &Program, set: impl Fn(&mut Limits)) -> (Vec<Finding>, FrameStats) {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    add_row_only_candidates(&mut p, &cat);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    set(&mut s.limits);
    s.solve_all();
    let mut found = s.findings();
    found.sort_by(|a, b| (&a.sink_class, a.sink_site).cmp(&(&b.sink_class, b.sink_site)));
    (found, s.frames.get())
}

fn of<'f>(fs: &'f [Finding], class: &str) -> Vec<&'f Finding> {
    fs.iter().filter(|f| f.sink_class == class).collect()
}

/// ```go
/// func get() string { return src.Get() }
/// func A() { out(way0(get())); out(way1(get())) }
/// func out(s string) { log.Line(s) }
/// ```
/// `shared`: A0 and A1 write the two values into one variable, and another
/// function gives the variable to `out`.
fn two_ways(ways: [Way; 2], shared: bool) -> Program {
    let mut p = Program::new();
    let get = p.declare("app.get");
    let mut b = FuncBuilder::new(get, "app.get");
    let (x, r) = (lib(&mut p, &mut b, "src.Get", &[], &[S])[0], b.ret(0, S));
    b.copy(x, r);
    b.finish(&mut p);
    let out = func(&mut p, "app.out", |p, b, s| {
        lib(p, b, "log.Line", &[s], &[]);
        None
    });
    for (i, way) in ways.into_iter().enumerate() {
        let way = through(&mut p, way, &format!("app.way{i}"));
        let name = format!("app.A{i}");
        let f = p.declare(&name);
        let mut b = FuncBuilder::new(f, &name);
        let x = call(&mut b, get, &[], &[S])[0];
        let y = call(&mut b, way, &[x], &[S])[0];
        if shared {
            let g = b.global(&mut p, "app.last", S);
            b.store(y, Content::deref(), g);
        } else {
            call(&mut b, out, &[y], &[]);
        }
        b.finish(&mut p);
    }
    let read = p.declare("app.read");
    let mut b = FuncBuilder::new(read, "app.read");
    let (g, x) = (b.global(&mut p, "app.last", S), b.local(S));
    b.load(g, Content::deref(), x);
    call(&mut b, out, &[x], &[]);
    b.finish(&mut p);
    p
}

#[test]
fn a_route_that_can_run_comes_first() {
    for guesses in 0..3 {
        for ways in [
            [Way::Dead, Way::Guess(guesses)],
            [Way::Guess(guesses), Way::Dead],
        ] {
            for (shared, walks_alone) in [(false, NEVER), (true, NEVER), (true, 0)] {
                let (found, _) = run(&two_ways(ways, shared), |l| l.walks_alone = walks_alone);
                let found: Vec<_> = of(&found, "log")
                    .iter()
                    .map(|f| (f.unreachable_call, f.guesses.len()))
                    .collect();
                assert_eq!(
                    found,
                    [(false, guesses)],
                    "shared {shared}, walks alone {walks_alone}"
                );
            }
        }
    }
}

#[test]
fn a_value_that_the_class_takes_comes_first() {
    for ways in [[Way::Number, Way::Guess(1)], [Way::Guess(1), Way::Number]] {
        for (shared, walks_alone) in [(false, NEVER), (true, NEVER), (true, 0)] {
            let (found, _) = run(&two_ways(ways, shared), |l| l.walks_alone = walks_alone);
            let says = |class| {
                of(&found, class)
                    .iter()
                    .map(|f| (f.plain, f.guesses.len()))
                    .collect::<Vec<_>>()
            };
            assert_eq!(
                says("log"),
                [(true, 1)],
                "shared {shared}, walks alone {walks_alone}"
            );
            assert_eq!(says("log_data"), [(true, 0)], "a number is data too");
        }
    }
}

/// ```go
/// n, text := number(last), guess(last)
/// log0(n); log1(n); log2(n); log3(n); log2(text); log3(text)
/// ```
#[test]
fn the_cap_keeps_the_sinks_that_the_class_takes() {
    let mut p = Program::new();
    let (number, guess) = (
        through(&mut p, Way::Number, "app.number"),
        through(&mut p, Way::Guess(1), "app.guess"),
    );
    let logs: Vec<u32> = (0..4)
        .map(|i| {
            func(&mut p, &format!("app.log{i}"), |p, b, s| {
                lib(p, b, "log.Line", &[s], &[]);
                None
            })
        })
        .collect();
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let (x, g) = (
        lib(&mut p, &mut b, "src.Get", &[], &[S])[0],
        b.global(&mut p, "app.last", S),
    );
    b.store(x, Content::deref(), g);
    b.finish(&mut p);
    let read = p.declare("app.read");
    let mut b = FuncBuilder::new(read, "app.read");
    let (g, x) = (b.global(&mut p, "app.last", S), b.local(S));
    b.load(g, Content::deref(), x);
    let (n, text) = (
        call(&mut b, number, &[x], &[S])[0],
        call(&mut b, guess, &[x], &[S])[0],
    );
    for log in &logs {
        call(&mut b, *log, &[n], &[]);
    }
    for log in &logs[2..] {
        call(&mut b, *log, &[text], &[]);
    }
    b.finish(&mut p);
    for walks_alone in [NEVER, 0] {
        let (found, _) = run(&p, |l| (l.walks_alone, l.finding_cap) = (walks_alone, 2));
        let mut p = p.clone();
        p.seal();
        let sinks: Vec<_> = of(&found, "log")
            .iter()
            .map(|f| (p.site_of_gid(f.sink_site).0, f.plain))
            .collect();
        assert_eq!(
            sinks,
            [(logs[2], true), (logs[3], true)],
            "walks alone {walks_alone}"
        );
    }
}

/// ```go
/// func A() { x := src.Get(); out(k(x)); out(h(x)) }
/// func out(s string) { log.Line(h(s)) }
/// ```
/// `h` and `k` need a guess each. The way through `h` needs the same guess
/// twice, so it needs one guess.
#[test]
fn a_guess_that_is_made_twice_counts_once() {
    for first in [0, 1] {
        for shared in [false, true] {
            let mut p = Program::new();
            let ways = [0, 1].map(|i| through(&mut p, Way::Guess(1), &format!("app.way{i}")));
            let out = func(&mut p, "app.out", |p, b, s| {
                let y = call(b, ways[0], &[s], &[S])[0];
                lib(p, b, "log.Line", &[y], &[]);
                None
            });
            let main = p.declare("app.main");
            let mut b = FuncBuilder::new(main, "app.main");
            let x = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
            for way in [first, 1 - first] {
                let y = call(&mut b, ways[way], &[x], &[S])[0];
                match shared {
                    false => drop(call(&mut b, out, &[y], &[])),
                    true => {
                        let g = b.global(&mut p, &format!("app.last{way}"), S);
                        b.store(y, Content::deref(), g);
                    }
                }
            }
            b.finish(&mut p);
            for way in [first, 1 - first] {
                let name = format!("app.read{way}");
                let f = p.declare(&name);
                let mut b = FuncBuilder::new(f, &name);
                let (g, x) = (b.global(&mut p, &format!("app.last{way}"), S), b.local(S));
                b.load(g, Content::deref(), x);
                call(&mut b, out, &[x], &[]);
                b.finish(&mut p);
            }
            for walks_alone in [NEVER, 0] {
                let (found, _) = run(&p, |l| l.walks_alone = walks_alone);
                let guesses: Vec<_> = of(&found, "log").iter().map(|f| f.guesses.len()).collect();
                assert_eq!(guesses, [1], "shared {shared}, walks alone {walks_alone}");
            }
        }
    }
}

/// ```go
/// func A() { x := src.Get(); out(guess(guess(x))); out(dead(x)) }
/// func out(s string) { log.Line(dead(s)) }
/// ```
/// No route can run, so the one with the fewest guesses counts, also when the
/// other one can still run at the place where the two meet.
#[test]
fn a_fault_that_comes_later_makes_two_routes_equal() {
    for shared in [false, true] {
        let mut p = Program::new();
        let dead = through(&mut p, Way::Dead, "app.dead");
        let ways = [through(&mut p, Way::Guess(2), "app.guess"), dead];
        let out = func(&mut p, "app.out", |p, b, s| {
            let y = call(b, dead, &[s], &[S])[0];
            lib(p, b, "log.Line", &[y], &[]);
            None
        });
        for order in [[0, 1], [1, 0]] {
            let mut p = p.clone();
            let main = p.declare("app.main");
            let mut b = FuncBuilder::new(main, "app.main");
            let x = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
            for way in order {
                let y = call(&mut b, ways[way], &[x], &[S])[0];
                if shared {
                    let g = b.global(&mut p, &format!("app.last{way}"), S);
                    b.store(y, Content::deref(), g);
                } else {
                    call(&mut b, out, &[y], &[]);
                }
            }
            b.finish(&mut p);
            for way in order {
                let name = format!("app.read{way}");
                let f = p.declare(&name);
                let mut b = FuncBuilder::new(f, &name);
                let (g, x) = (b.global(&mut p, &format!("app.last{way}"), S), b.local(S));
                b.load(g, Content::deref(), x);
                call(&mut b, out, &[x], &[]);
                b.finish(&mut p);
            }
            for walks_alone in [NEVER, 0] {
                let (found, _) = run(&p, |l| l.walks_alone = walks_alone);
                let found: Vec<_> = of(&found, "log")
                    .iter()
                    .map(|f| (f.unreachable_call, f.guesses.len()))
                    .collect();
                assert_eq!(
                    found,
                    [(true, 0)],
                    "shared {shared}, order {order:?}, walks alone {walks_alone}"
                );
            }
        }
    }
}

#[test]
fn each_kind_of_the_value_is_named() {
    let mut p = Program::new();
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let x = lib(&mut p, &mut b, "src.Both", &[], &[S])[0];
    lib(&mut p, &mut b, "log.Line", &[x], &[]);
    b.finish(&mut p);
    let kinds: Vec<u32> = run(&p, |_| {})
        .0
        .iter()
        .map(|f| f.kinds.count_ones())
        .collect();
    assert_eq!(kinds, [2, 2]);
}

/// ```go
/// store.Put(src.Get())  // a Disk or a Memory
/// ```
/// The method of `Disk` has a sink row of its own. The row of the interface
/// method stands for the one of `Memory`.
#[test]
fn each_class_of_a_sink_names_each_callee() {
    let mut p = Program::new();
    let puts = ["(*app.Disk).Put", "(*app.Memory).Put"].map(|name| {
        let put = p.declare(name);
        let mut b = FuncBuilder::new(put, name);
        b.param(0, Class::TypeStructPointer);
        b.param(1, S);
        b.finish(&mut p);
        Callee::Func(put)
    });
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let (x, store) = (
        lib(&mut p, &mut b, "src.Get", &[], &[S])[0],
        b.global(&mut p, "app.store", I),
    );
    let site = b
        .call(
            Disp::Interface,
            puts.map(|callee| Candidate {
                callee,
                recv_type: 0,
            })
            .into(),
            true,
            &[store, x],
            &[],
        )
        .0;
    b.set_interface_method(site, "(app.Store).Put");
    b.finish(&mut p);
    let (found, _) = run(&p, |_| {});
    for class in ["log", "log_data"] {
        let callees: Vec<_> = of(&found, class)
            .iter()
            .map(|f| f.sink_callees.clone())
            .collect();
        assert_eq!(callees, [["(*app.Disk).Put", "(app.Store).Put"]], "{class}");
    }
}

/// Five functions write the source into one variable, and three functions read
/// it. Each value goes the same ways. The second source shows that a walk is
/// used again, so the other ones take it.
#[test]
fn sources_with_the_same_starts_have_one_walk() {
    let mut p = Program::new();
    for i in 0..5 {
        let name = format!("app.write{i}");
        let f = p.declare(&name);
        let mut b = FuncBuilder::new(f, &name);
        let (x, g) = (
            lib(&mut p, &mut b, "src.Get", &[], &[S])[0],
            b.global(&mut p, "app.last", S),
        );
        b.line(x, i + 1);
        b.store(x, Content::deref(), g);
        b.finish(&mut p);
    }
    for i in 0..3 {
        let name = format!("app.read{i}");
        let f = p.declare(&name);
        let mut b = FuncBuilder::new(f, &name);
        let (g, x) = (b.global(&mut p, "app.last", S), b.local(S));
        b.load(g, Content::deref(), x);
        lib(&mut p, &mut b, "log.Line", &[x], &[]);
        b.finish(&mut p);
    }
    let (found, walks) = run(&p, |l| l.walks_alone = 0);
    assert_eq!(of(&found, "log").len(), 15);
    assert_eq!((walks.walks_run, walks.walk_cache_hits), (2, 3));
    let (alone, _) = run(&p, |l| l.walks_alone = NEVER);
    let ends = |fs: &[Finding]| {
        fs.iter()
            .map(|f| (f.source_site, f.sink_site, f.route.len()))
            .collect::<Vec<_>>()
    };
    let (mut a, mut b) = (ends(&found), ends(&alone));
    a.sort();
    b.sort();
    assert_eq!(a, b);
}
