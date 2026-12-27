//! The cost of the open-argument constraints at callees without a body.
//! A callee without a body guesses whether it calls a function value that
//! reaches an argument; only an argument that can carry a function value
//! (class `TypeFunction`) may register a constraint. A data argument must
//! cost nothing: no constraint, no row, no derivation. The counts below
//! are those of the same program without such constraints.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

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

fn build() -> Program {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b
        .call(
            Disp::Static,
            static_call(src),
            false,
            &[],
            &[Class::TypeString],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    for i in 0..50 {
        let c = p.extern_callee(&format!("nobody{i}"));
        let a1 = b.local(Class::TypeString);
        b.copy(v, a1);
        let a2 = b.local(Class::TypeNumber);
        let a3 = b.local(Class::TypeBool);
        b.call(
            Disp::Static,
            static_call(c),
            false,
            &[a1, a2, a3],
            &[Class::TypeString],
        );
    }
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

#[test]
fn data_arguments_of_bodyless_calls_add_nothing() {
    let mut prog = build();
    let cat = Catalog::parse(CAT, &mut prog).expect("catalog");
    let mut s = Solver::<MinSets>::new(&prog, &cat);
    let made0 = flow::probe::count_of(flow::probe::Event::DerivAlloc);
    s.solve_all();
    // The derivations and the rows of the same program with a constraint
    // on every data argument of every callee without a body. The count is
    // of the derivations the solves built: the probe counts the work of
    // the per-function arenas and the copies the export kept, so the copies
    // (the length of the run's arena) come off.
    let built =
        (flow::probe::count_of(flow::probe::Event::DerivAlloc) - made0) - s.arena.len() as u64;
    assert_eq!(
        (153, 1),
        (built as usize, s.row_census().0.values().sum::<u64>()),
        "data arguments of calls without a body must not add derivations or rows"
    );
}
