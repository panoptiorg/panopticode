//! A refuted move is not used: the finding that needs it is gone, the finding that has another way stays.
//! A move that converts the value stays, and the finding carries the label `converted`.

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

[[sink]]
callee = "sink.Two"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const MORE: &str = r#"
[[class]]
name = "sql"
barrier_types = ["converted"]

[[sink]]
callee = "sink.Three"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;

/// `one { v = src.Get(); sink.Do(conv(v)) }` needs `conv`.
/// `two { v = src.Get(); w = conv(v) or v; sink.Two(w) }` has a way without `conv`.
fn program() -> (Program, Catalog) {
    let mut p = Program::new();
    let src = p.extern_callee("src.Get");
    let conv = p.extern_callee("conv");
    let sk = p.extern_callee("sink.Do");
    let sk2 = p.extern_callee("sink.Two");
    let one = p.declare("one");
    let mut b = FuncBuilder::new(one, "one");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let w = b.call(Disp::Static, static_call(conv), false, &[v], &[S]).1[0];
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    let two = p.declare("two");
    let mut b = FuncBuilder::new(two, "two");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let w = b.call(Disp::Static, static_call(conv), false, &[v], &[S]).1[0];
    let m = b.local(S);
    b.copy(w, m);
    b.copy(v, m);
    b.call(Disp::Static, static_call(sk2), false, &[m], &[]);
    b.finish(&mut p);
    // `three { sink.Three(idof(src.Get())) }`
    let idof = p.extern_callee("idof");
    let sk3 = p.extern_callee("sink.Three");
    let three = p.declare("three");
    let mut b = FuncBuilder::new(three, "three");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let w = b.call(Disp::Static, static_call(idof), false, &[v], &[S]).1[0];
    b.call(Disp::Static, static_call(sk3), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(&format!("{CAT}{MORE}"), &mut p).expect("catalog");
    (p, cat)
}

fn sinks(p: &Program, cat: &Catalog) -> Vec<String> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    let fs = s.findings();
    let mut out: Vec<String> = flow::cli::findings_json(p, cat, &fs)
        .iter()
        .map(|f| {
            let mark = f.value_types.iter().any(|t| t == "converted");
            assert_eq!(
                f.plain, !mark,
                "a class that lists the label hides the finding by default"
            );
            format!("{}{}", f.sink.rule, if mark { " converted" } else { "" })
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

#[test]
fn a_refuted_move_is_not_used() {
    let (p, cat) = program();
    assert_eq!(sinks(&p, &cat), ["sink.Do", "sink.Three", "sink.Two"]);
    let f = std::env::temp_dir().join(format!("refuted-{}.jsonl", std::process::id()));
    let answers = r#"{"callee":"conv","in":"Param(0)","out":"Return(0)","cause":"wrong-flow"}
{"callee":"idof","in":"Param(0)","out":"Return(0)","cause":"conversion"}
"#;
    std::fs::write(&f, answers).unwrap();
    assert_eq!(flow::refuted::load(f.to_str().unwrap()), Ok(2));
    std::fs::remove_file(&f).unwrap();
    assert_eq!(sinks(&p, &cat), ["sink.Three converted", "sink.Two"]);
}
