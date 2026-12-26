//! The finding of one (source, sink) pair is the JOIN of all the ways to
//! the sink: per kind the plus of the weights, the cheapest set decides the
//! tier, and the guess sets stay minimal. The first
//! way does not block a cheaper way that arrives later.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::Outcome;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote", "stored"]

[[source]]
callee = "src.Both"
out = "Return(0)"
kinds = ["remote", "stored"]

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[guard]]
callee = "validator.OnlyStored"
arg = 0
outcome = "nil"
clears = ["remote"]

[[guard]]
callee = "validator.OnlyRemote"
arg = 0
outcome = "nil"
clears = ["stored"]
"#;

const S: Class = Class::TypeString;

/// The program of the two-ways shape: `g(x) { sink.Do(x) }` and a main that
/// reaches `g` through two call sites. `iface` = the first call site goes
/// through an interface call with two candidates (a dispatch guess), the
/// second is static. `guard` = the first call site passes the guarded copy
/// (the guard cleared the remote kind), the second the raw value.
fn build(two_ways: Ways) -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    let g = p.declare("g");
    let mut gb = FuncBuilder::new(g, "g");
    let x = gb.param(0, S);
    let sk = p.extern_callee("sink.Do");
    gb.call(Disp::Static, static_call(sk), false, &[x], &[]);
    gb.finish(&mut p);
    let other = p.declare("other");
    let mut ob = FuncBuilder::new(other, "other");
    ob.param(0, S);
    ob.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Both");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    match two_ways {
        Ways::InterfaceThenStatic => {
            let ta = p.type_id("A");
            let tb = p.type_id("B");
            let i = b.local(Class::TypeInterface);
            b.call(
                Disp::Interface,
                vec![
                    Candidate {
                        callee: Callee::Func(g),
                        recv_type: ta,
                    },
                    Candidate {
                        callee: Callee::Func(other),
                        recv_type: tb,
                    },
                ],
                false,
                &[i, v],
                &[],
            );
            b.call(Disp::Static, static_call(Callee::Func(g)), false, &[v], &[]);
        }
        Ways::StaticThenInterface => {
            b.call(Disp::Static, static_call(Callee::Func(g)), false, &[v], &[]);
            let ta = p.type_id("A");
            let tb = p.type_id("B");
            let i = b.local(Class::TypeInterface);
            b.call(
                Disp::Interface,
                vec![
                    Candidate {
                        callee: Callee::Func(g),
                        recv_type: ta,
                    },
                    Candidate {
                        callee: Callee::Func(other),
                        recv_type: tb,
                    },
                ],
                false,
                &[i, v],
                &[],
            );
        }
        // Two ways into `g` with disjoint kind masks: the guarded copy of
        // the guard that clears the remote kind carries only `stored`, the
        // guarded copy of the guard that clears the stored kind carries only
        // `remote`. The sink accepts `remote`.
        Ways::GuardedThenRaw => {
            let gs = p.extern_callee("validator.OnlyStored");
            let (s1, _) = b.call(
                Disp::Static,
                static_call(gs),
                false,
                &[v],
                &[Class::TypeError],
            );
            let w = b.local(S);
            b.copy_guarded(v, w, s1, 0, Outcome::Nil, 0);
            let gr = p.extern_callee("validator.OnlyRemote");
            let (s2, _) = b.call(
                Disp::Static,
                static_call(gr),
                false,
                &[v],
                &[Class::TypeError],
            );
            let r = b.local(S);
            b.copy_guarded(v, r, s2, 0, Outcome::Nil, 0);
            b.call(Disp::Static, static_call(Callee::Func(g)), false, &[w], &[]);
            b.call(Disp::Static, static_call(Callee::Func(g)), false, &[r], &[]);
        }
        Ways::RawThenGuarded => {
            let gs = p.extern_callee("validator.OnlyStored");
            let (s1, _) = b.call(
                Disp::Static,
                static_call(gs),
                false,
                &[v],
                &[Class::TypeError],
            );
            let w = b.local(S);
            b.copy_guarded(v, w, s1, 0, Outcome::Nil, 0);
            let gr = p.extern_callee("validator.OnlyRemote");
            let (s2, _) = b.call(
                Disp::Static,
                static_call(gr),
                false,
                &[v],
                &[Class::TypeError],
            );
            let r = b.local(S);
            b.copy_guarded(v, r, s2, 0, Outcome::Nil, 0);
            b.call(Disp::Static, static_call(Callee::Func(g)), false, &[r], &[]);
            b.call(Disp::Static, static_call(Callee::Func(g)), false, &[w], &[]);
        }
    }
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    (
        p.clone(),
        cat.clone(),
        flow::cli::findings_json(&p, &cat, &fs),
    )
}

enum Ways {
    InterfaceThenStatic,
    StaticThenInterface,
    GuardedThenRaw,
    RawThenGuarded,
}

/// One callee reached by two call sites with the same frame key: the first
/// way through an interface call (a dispatch guess), the second static. The
/// finding is tier 1: the plain way joins the dispatch way, and the cheapest
/// set decides the tier.
#[test]
fn two_call_sites_join_and_the_cheapest_way_decides_the_tier() {
    let (_p, _cat, js) = build(Ways::InterfaceThenStatic);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(
        js[0].tier, 1,
        "the plain way must join the dispatch way: {:#?}",
        js[0].guesses
    );
    assert!(
        js[0].guesses.is_empty(),
        "no guess survives the join: {:#?}",
        js[0].guesses
    );
    // the guess sets are minimal: the empty set subsumes the dispatch set,
    // so the joined weight holds only the empty set
    assert_eq!(
        js[0].guess_sets,
        vec![Vec::<String>::new()],
        "the guess sets stay minimal: {:#?}",
        js[0].guess_sets
    );
}

/// The same program with the call sites swapped: the same finding.
#[test]
fn the_two_orders_give_the_same_finding() {
    let (_p, _cat, a) = build(Ways::InterfaceThenStatic);
    let (_p2, _cat2, b) = build(Ways::StaticThenInterface);
    assert_eq!(a.len(), 1);
    assert_eq!(b.len(), 1);
    assert_eq!(
        a[0].tier, b[0].tier,
        "{:#?} vs {:#?}",
        a[0].guesses, b[0].guesses
    );
    assert_eq!(a[0].guesses, b[0].guesses);
    assert_eq!(a[0].guess_sets, b[0].guess_sets);
}

/// Two ways to one sink with disjoint kind masks, the first without a kind
/// the sink accepts (the guard cleared it): the finding still exists,
/// because the second way joins the first.
#[test]
fn a_way_without_an_accepted_kind_does_not_block_the_finding() {
    let (_p, _cat, js) = build(Ways::GuardedThenRaw);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "{:#?}", js[0].guesses);
    assert!(js[0].guesses.is_empty(), "{:#?}", js[0].guesses);
}

/// The same program with the call sites swapped: the same finding.
#[test]
fn the_guarded_orders_give_the_same_finding() {
    let (_p, _cat, a) = build(Ways::GuardedThenRaw);
    let (_p2, _cat2, b) = build(Ways::RawThenGuarded);
    assert_eq!(a.len(), 1);
    assert_eq!(b.len(), 1);
    assert_eq!(a[0].tier, b[0].tier);
    assert_eq!(a[0].guesses, b[0].guesses);
}

const CAT3: &str = r#"
kinds = ["remote", "stored"]

[[source]]
callee = "src.Both"
out = "Return(0)"
kinds = ["remote", "stored"]

[[sink]]
callee = "sink1.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "sink2.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "sink3.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

/// One source value is written to one global; three functions read the
/// global and each sinks it. The global step gives each reader its own seed
/// of the same (source site, sink class), so the group holds three seeds.
/// The cap of 2 must keep the two cheapest hits over ALL the seeds of the
/// source and count one drop.
#[test]
fn the_finding_cap_is_per_source_site_and_class() {
    let mut p = Program::new();
    for name in ["g1", "g2", "g3"] {
        let f = p.declare(name);
        let mut fb = FuncBuilder::new(f, name);
        let gnode = fb.global(&mut p, "G", S);
        let x = fb.local(S);
        fb.copy(gnode, x);
        let callee = format!("sink{}.Do", &name[1..]);
        let sk = p.extern_callee(&callee);
        fb.call(Disp::Static, static_call(sk), false, &[x], &[]);
        fb.finish(&mut p);
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Both");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let gnode = b.global(&mut p, "G", S);
    b.copy(v, gnode);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT3, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.finding_cap = 2;
    s.solve_all();
    let fs = s.findings();
    assert_eq!(
        fs.len(),
        2,
        "the cap of 2 holds over all seeds: {}",
        fs.len()
    );
    let fr = s.frames.get();
    assert_eq!(fr.cap, 1, "one drop counted, got {}", fr.cap);
}
