//! The answer to "why is there no route": the last function of a chain whose
//! inputs do not reach the sink.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;
use flow::why_not::{answers, questions};

const CAT: &str = r#"
kinds = ["remote"]

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;

/// `func <name>(v string) { <next>(v) }`, or the call with another text. The
/// call stands one line below the function.
fn gives(p: &mut Program, name: &str, line: u32, next: Callee, own: bool) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let v = b.param(0, S);
    let other = b.local(S);
    b.call(
        Disp::Static,
        static_call(next),
        false,
        &[if own { v } else { other }],
        &[],
    );
    b.finish(p);
    let f = &mut p.funcs[id as usize];
    f.file = "dir/a.go".to_string();
    f.line = line;
    f.flow.sites[0].line = line + 1;
    id
}

#[test]
fn the_answer_names_the_function_where_the_value_stops() {
    let mut p = Program::new();
    let log = p.extern_callee("log.Do");
    let inner = gives(&mut p, "inner", 30, log, true);
    let middle = gives(&mut p, "middle", 20, Callee::Func(inner), false);
    gives(&mut p, "outer", 10, Callee::Func(middle), true);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let asked = questions("a.go:31\ta.go:10\ta.go:20\tdir/a.go:30\tb.go:30\n").expect("questions");
    let said = answers(&p, &s.summaries, &asked);
    assert_eq!(
        said,
        [
            "why-not a.go:31",
            "  outer (a.go:10): NOTHING",
            "  middle (a.go:20): NOTHING",
            "  inner (dir/a.go:30): parameter 1 *",
            "  no function (b.go:30): NOTHING",
        ]
    );
}

#[test]
fn a_question_without_a_line_number_is_an_error() {
    assert!(questions("a.go\ta.go:10").is_err());
    assert!(questions("a.go:x").is_err());
}
