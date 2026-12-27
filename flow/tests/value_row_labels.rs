//! A number rendered by a value row keeps its labels.
//!
//! The shape: a number node whose declared type is text-free, a `flow = "value"` summary row with no label
//! (`Arg(0) -> Return(0)`, the strconv.Itoa row), and a sink of a class
//! that lists `text_free`. The value row keeps the input labels
//! (`Labels::none()`), so the text-free stamp of the number reaches the
//! sink and the class cuts the finding: `plain` is false.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const N: Class = Class::TypeNumber;
const S: Class = Class::TypeString;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

fn set_type(p: &mut Program, f: u32, n: u32, ty: &str) {
    let t = p.type_id(ty);
    p.funcs[f as usize].flow.nodes[n as usize].r#type = t;
}

const CAT_ITOA: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
barrier_types = ["text_free"]
accepts = ["t"]

[[summary]]
callee = "lib.Itoa"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;

/// The rendered number is text-free: the value row carries the stamp to
/// the string result, and the log class cuts the finding.
#[test]
fn the_value_row_keeps_the_text_free_stamp_of_the_number() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[N]).1[0];
    let itoa = p.extern_callee("lib.Itoa");
    let w = b.call(Disp::Static, static_call(itoa), false, &[v], &[S]).1[0];
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    // fact 21: the number node is declared text-free
    set_type(&mut p, main, v, "lib.Uint64");
    let t = p.type_id("lib.Uint64");
    p.has_text_free_types = true;
    p.text_free_types.insert(t);
    let cat = Catalog::parse(CAT_ITOA, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands in the raw: {js:#?}");
    assert!(
        !js[0].plain,
        "the log class lists text_free: the rendered number is cut: {js:#?}"
    );
    assert!(
        js[0].value_types.contains(&"text_free".to_string()),
        "the text-free stamp rides through the value row: {js:#?}"
    );
}
