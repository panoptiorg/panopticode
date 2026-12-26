//! A summary row with `guessed = true` rests on an assumption, so each route
//! that uses it has a guess. This holds for a row into a result and for a row
//! that writes into an argument.

use flow::algebra::{Content, Guess, MinSets};
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const P: Class = Class::TypePointer;

fn catalog(to: &str, guessed: bool) -> String {
    format!(
        r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[summary]]
callee = "lib.Move"
from = "Arg(0)"
to = "{to}"
flow = "value"
guessed = {guessed}

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#
    )
}

/// ```go
/// r := lib.Move(src.Get(), &out)
/// log.Do(out)
/// log.Do(r)
/// ```
/// The guesses of the route to the first line, or else to the second.
fn guesses(to: &str, guessed: bool) -> Vec<Vec<Guess>> {
    let mut p = Program::new();
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let (get, mv, log) = (
        p.extern_callee("src.Get"),
        p.extern_callee("lib.Move"),
        p.extern_callee("log.Do"),
    );
    let x = b.call(Disp::Static, static_call(get), false, &[], &[S]).1[0];
    let out = b.local(P);
    let r = b
        .call(Disp::Static, static_call(mv), false, &[x, out], &[S])
        .1[0];
    let y = b.local(S);
    b.load(out, Content::deref(), y);
    b.call(Disp::Static, static_call(log), false, &[y], &[]);
    b.call(Disp::Static, static_call(log), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(&catalog(to, guessed), &mut p).expect("catalog");
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.solve_all();
    solver.findings().into_iter().map(|f| f.guesses).collect()
}

#[test]
fn a_row_into_an_argument_has_a_guess() {
    let found = guesses("ArgOut(1).^", true);
    assert_eq!(found.len(), 1, "one line prints the value: {found:?}");
    assert!(
        matches!(
            found[0][..],
            [Guess::LeafOut {
                arg: 0,
                target: 1,
                ..
            }]
        ),
        "{found:?}"
    );
}

#[test]
fn a_row_into_a_result_has_a_guess() {
    let found = guesses("Return(0)", true);
    assert_eq!(found.len(), 1, "one line prints the value: {found:?}");
    assert!(
        matches!(found[0][..], [Guess::RemoteResult { i: 0, j: 0, .. }]),
        "{found:?}"
    );
}

#[test]
fn a_row_without_the_mark_has_no_guess() {
    for to in ["ArgOut(1).^", "Return(0)"] {
        assert_eq!(guesses(to, false), vec![Vec::<Guess>::new()], "{to}");
    }
}
