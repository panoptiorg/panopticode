//! A library function that nobody described gets an error. Such a function
//! mostly wraps the error (`errx.New("x").WithReason(err)`) or makes data of
//! it (`log.Error(err)`), so the text of the error is in the result. This is
//! a guess. A text argument still does not reach an error result.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const E: Class = Class::TypeError;
const S: Class = Class::TypeString;

const ROWS: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Print"
arg = 0
class = "log"
accepts = ["t"]
"#;

/// The tiers of the findings of `log.Print(lib.F(src.Get()))`, where the
/// argument has the class `arg` and the result has the class `result`.
fn tiers(arg: Class, result: Class, on: bool) -> Vec<u8> {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let x = b.call(Disp::Static, static_call(src), false, &[], &[arg]).1[0];
    let lib = p.extern_callee("lib.F");
    let y = b
        .call(Disp::Static, static_call(lib), false, &[x], &[result])
        .1[0];
    let log = p.extern_callee("log.Print");
    b.call(Disp::Static, static_call(log), false, &[y], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(ROWS, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.wrapped_errors = on;
    s.solve_all();
    flow::cli::findings_json(&p, &cat, &s.findings())
        .iter()
        .map(|f| f.tier)
        .collect()
}

#[test]
fn an_error_comes_out_wrapped_or_converted() {
    for result in [E, S, Class::TypeStruct, Class::TypeInterface] {
        assert_eq!(tiers(E, result, true), vec![2], "{result:?}");
        assert_eq!(tiers(E, result, false), Vec::<u8>::new(), "{result:?}");
    }
}

#[test]
fn a_flag_or_a_number_does_not_hold_the_error() {
    // errors.Is(err, target), status.Code(err)
    for result in [Class::TypeBool, Class::TypeNumber, Class::TypeContext] {
        assert_eq!(tiers(E, result, true), Vec::<u8>::new(), "{result:?}");
    }
}

#[test]
fn a_text_does_not_reach_the_error_of_a_call() {
    assert_eq!(tiers(S, E, true), Vec::<u8>::new());
    assert_eq!(tiers(S, S, true), vec![2]);
}
