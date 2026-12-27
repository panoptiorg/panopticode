//! A note says which of several objects an interface call got. It is no guess:
//! it does not count in `Limits::most_guesses`, and a way with notes is better
//! than a way with a guess. More than `NOTES_BOUND` notes are one guess.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;
const I: Class = Class::TypeInterface;

/// ```go
/// func (s *T) Pass(v string) string { return v }
/// ```
/// One target of an interface call, with the type `T`.
fn passes(p: &mut Program, name: &str) -> Candidate {
    let f = p.declare(&format!("(*app.{name}).Pass"));
    let mut b = FuncBuilder::new(f, name);
    let (_, x) = (b.receiver(P), b.param(0, S));
    let r = b.ret(0, S);
    b.copy(x, r);
    b.finish(p);
    Candidate {
        callee: Callee::Func(f),
        recv_type: p.type_id(&format!("app.{name}")),
    }
}

/// ```go
/// x := src.Get()
/// x = a.Pass(x)       // `calls` times, each object is one of two types
/// log.Do(x)
/// log.Do(lib.Make(x)) // with `guess`: the first line is `log.Do(lib.Make(src.Get()))`
/// ```
fn findings(calls: usize, guess: bool, most: usize, count_notes: bool) -> Vec<Finding> {
    let mut p = Program::new();
    let targets: Vec<Vec<Candidate>> = (0..calls)
        .map(|i| {
            ["A", "B"]
                .iter()
                .map(|t| passes(&mut p, &format!("{t}{i}")))
                .collect()
        })
        .collect();
    let show = p.declare("app.show");
    let mut b = FuncBuilder::new(show, "app.show");
    let x = b.param(0, S);
    let log = p.extern_callee("log.Do");
    b.call(Disp::Static, static_call(log), false, &[x], &[]);
    b.finish(&mut p);
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let get = p.extern_callee("src.Get");
    let start = b.call(Disp::Static, static_call(get), false, &[], &[S]).1[0];
    if guess {
        let make = p.extern_callee("lib.Make");
        let y = b
            .call(Disp::Static, static_call(make), false, &[start], &[S])
            .1[0];
        b.call(
            Disp::Static,
            static_call(Callee::Func(show)),
            false,
            &[y],
            &[],
        );
    }
    let mut x = start;
    for to in targets {
        let object = b.local(I);
        x = b.call(Disp::Interface, to, true, &[object, x], &[S]).1[0];
    }
    b.call(
        Disp::Static,
        static_call(Callee::Func(show)),
        false,
        &[x],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.limits.object_types = true;
    solver.limits.most_guesses = most;
    solver.limits.count_notes = count_notes;
    solver.solve_all();
    solver.findings()
}

fn count(f: &Finding) -> (usize, usize) {
    let guesses = guesses_of(&f.guesses).count();
    (guesses, f.guesses.len() - guesses)
}

#[test]
fn a_way_through_many_objects_is_kept() {
    for calls in 1..=NOTES_BOUND {
        let f = findings(calls, false, 0, false);
        assert_eq!(f.len(), 1, "{calls} calls");
        assert_eq!(count(&f[0]), (0, calls), "one note for each call");
    }
}

#[test]
fn a_way_through_very_many_objects_has_one_guess() {
    for calls in [NOTES_BOUND + 1, NOTES_BOUND + 3] {
        assert!(findings(calls, false, 0, false).is_empty(), "{calls} calls");
        let f = findings(calls, false, 1, false);
        assert_eq!(f.len(), 1);
        assert_eq!(
            f[0].guesses,
            vec![Guess::Types],
            "one guess for all of them"
        );
    }
}

#[test]
fn a_way_with_notes_is_better_than_a_way_with_a_guess() {
    assert_eq!(
        count(&findings(0, true, 9, false)[0]),
        (0, 0),
        "the direct way"
    );
    for calls in [1, 3, NOTES_BOUND] {
        let f = findings(calls, true, 9, false);
        assert_eq!(
            f.iter().map(count).collect::<Vec<_>>(),
            vec![(0, calls)],
            "{calls} calls"
        );
    }
}

/// With `count_notes` the limit ends a way with many objects, and a way with a
/// guess is as good as a way with one note.
#[test]
fn the_notes_count_when_the_run_asks_for_it() {
    for calls in 1..=NOTES_BOUND {
        assert!(
            findings(calls, false, calls - 1, true).is_empty(),
            "{calls} calls"
        );
        let f = findings(calls, false, calls, true);
        assert_eq!(
            f.iter().map(count).collect::<Vec<_>>(),
            vec![(calls, 0)],
            "{calls} calls"
        );
    }
    assert_eq!(
        count(&findings(3, true, 9, true)[0]),
        (1, 0),
        "the way with one guess"
    );
}

/// The value goes to the same place through objects and directly. The order of
/// the calls does not matter.
#[test]
fn a_way_without_notes_is_better_than_a_way_with_notes() {
    for direct_first in [false, true] {
        let mut p = Program::new();
        let to: Vec<Candidate> = ["A", "B"].iter().map(|t| passes(&mut p, t)).collect();
        let keep = p.declare("app.keep");
        let mut b = FuncBuilder::new(keep, "app.keep");
        let (x, state) = (b.param(0, S), b.global(&mut p, "app.state", S));
        b.copy(x, state);
        b.finish(&mut p);
        let show = p.declare("app.show");
        let mut b = FuncBuilder::new(show, "app.show");
        let state = b.global(&mut p, "app.state", S);
        let log = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(log), false, &[state], &[]);
        b.finish(&mut p);
        let main = p.declare("app.main");
        let mut b = FuncBuilder::new(main, "app.main");
        let get = p.extern_callee("src.Get");
        let x = b.call(Disp::Static, static_call(get), false, &[], &[S]).1[0];
        let object = b.local(I);
        let y = b.call(Disp::Interface, to, true, &[object, x], &[S]).1[0];
        for v in if direct_first { [x, y] } else { [y, x] } {
            b.call(
                Disp::Static,
                static_call(Callee::Func(keep)),
                false,
                &[v],
                &[],
            );
        }
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let mut solver = Solver::<MinSets>::new(&p, &cat);
        solver.limits.object_types = true;
        solver.solve_all();
        let f = solver.findings();
        assert_eq!(
            f.iter().map(count).collect::<Vec<_>>(),
            vec![(0, 0)],
            "the direct call first: {direct_first}"
        );
    }
}

fn notes(n: u32) -> Vec<Guess> {
    (0..n)
        .map(|ty| Guess::Type { ty, counted: false })
        .collect()
}

fn unknown(n: u32) -> Vec<Guess> {
    (0..n).map(Guess::Untyped).collect()
}

#[test]
fn the_cost_counts_guesses_first() {
    let most = NOTES_BOUND as u32;
    let costs: Vec<usize> = [notes(0), notes(1), notes(most), unknown(1), unknown(2)]
        .iter()
        .map(|s| guess_cost(s))
        .collect();
    assert!(costs.windows(2).all(|w| w[0] < w[1]), "{costs:?}");
    for n in 0..=MANY_GUESS_BOUND as u32 {
        let both: Vec<Guess> = unknown(n).into_iter().chain(notes(most)).collect();
        assert_eq!(guesses_in(guess_cost(&both)), n as usize);
        let both: Vec<Guess> = unknown(n).into_iter().chain([Guess::Types]).collect();
        assert_eq!(guesses_in(guess_cost(&both)), n as usize + 1);
    }
    assert!(guesses_in(guess_cost(&[Guess::Many(1)])) > 1000);
}

/// Two ways lead to one place: one of them needs too many guesses, the other
/// one needs two.
#[test]
fn a_collapsed_way_does_not_hide_a_cheap_one() {
    let w = MinSets::from_sets(vec![
        unknown(MANY_GUESS_BOUND as u32 + 1),
        vec![Guess::Widened, Guess::Untyped(90)],
    ]);
    assert_eq!(guesses_in(w.set_cost()), 2, "{w:?}");
    assert_eq!(w.cheapest().len(), 2);
}

#[test]
fn very_many_notes_become_one_guess() {
    let w = notes(20)
        .into_iter()
        .fold(MinSets::one(), |w, g| w.times(&MinSets::guess(g)));
    assert_eq!(w.all_sets(), vec![vec![Guess::Types]]);
    assert_eq!(
        w.times(&MinSets::guess(Guess::Type {
            ty: 99,
            counted: false
        })),
        w
    );
}
