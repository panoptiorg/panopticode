//! Who gets what an entry gives back? The framework outside, and a function
//! around the entry, which calls it for the framework. A function that calls the
//! entry by its name does not: it gives its own request.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "http"
kinds = ["remote"]

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;

/// ```ts
/// export const load = (id) => id;            // an entry
/// const around = (f) => log(f("x"));
/// ```
/// `main` runs `around(load)`, or `log(load("x"))`.
fn lines(in_wrapper: bool) -> usize {
    let mut p = Program::new();
    let load = p.declare("load");
    let mut b = FuncBuilder::new(load, "load");
    let id = b.param(0, S);
    b.endpoint("http", &[0]);
    let back = b.ret(0, S);
    b.copy(id, back);
    b.finish(&mut p);

    let log = p.extern_callee("log.Do");
    let around = p.declare("around");
    let mut b = FuncBuilder::new(around, "around");
    let f = b.param(0, Class::TypeFunction);
    let own = b.constant(&mut p, "x", S);
    let got = b.call_value(f, &[own], &[S]).1[0];
    b.call(Disp::Static, static_call(log), false, &[got], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    if in_wrapper {
        let f = b.func_ref(load);
        b.call(
            Disp::Static,
            static_call(Callee::Func(around)),
            false,
            &[f],
            &[],
        );
    } else {
        let own = b.constant(&mut p, "x", S);
        let got = b
            .call(
                Disp::Static,
                static_call(Callee::Func(load)),
                false,
                &[own],
                &[S],
            )
            .1[0];
        b.call(Disp::Static, static_call(log), false, &[got], &[]);
    }
    b.finish(&mut p);
    p.seal();

    flow::ports::set_outside(true);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.solve_all();
    let found = s.findings();
    let checked = flow::check::check_routes(&p, &cat, &flow::cli::findings_json(&p, &cat, &found));
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    found.len()
}

#[test]
fn a_function_around_an_entry_gets_what_it_gives() {
    assert_eq!(lines(true), 1);
}

#[test]
fn a_caller_that_names_the_entry_does_not() {
    assert_eq!(lines(false), 0);
}
