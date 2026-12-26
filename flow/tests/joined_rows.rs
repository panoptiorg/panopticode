//! A function that reads more fields of an object than the limit for one pair
//! of ports: its joined row reads the object with all of its parts.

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
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;

/// `func text(o) string { return o.f0 + o.f1 + … }`, and
/// `o.f6 = src.Get(); log.Do(text(o))`.
fn program() -> Program {
    let mut p = Program::new();
    let fields: Vec<Content> = (0..8).map(|i| p.field(&format!("f{i}"))).collect();
    let text = p.declare("text");
    let mut b = FuncBuilder::new(text, "text");
    let (o, all) = (b.param(0, P), b.ret(0, S));
    for f in &fields {
        let x = b.local(S);
        b.load(o, *f, x);
        b.copy(x, all);
    }
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(P);
    let get = p.extern_callee("src.Get");
    let s = b.call(Disp::Static, static_call(get), false, &[], &[S]).1[0];
    b.store(s, fields[6], o);
    let x = b
        .call(
            Disp::Static,
            static_call(Callee::Func(text)),
            false,
            &[o],
            &[S],
        )
        .1[0];
    let log = p.extern_callee("log.Do");
    b.call(Disp::Static, static_call(log), false, &[x], &[]);
    b.finish(&mut p);
    p
}

fn findings(set: impl Fn(&mut flow::solve::Limits)) -> usize {
    let mut p = program();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.typed_paths = true;
    set(&mut s.limits);
    s.solve_all();
    s.findings().len()
}

#[test]
fn a_joined_row_reads_each_part() {
    assert_eq!(findings(|_| {}), 1);
    for wide in [1, 2, 8] {
        let found = findings(|l| {
            l.paths_per_pair = 2;
            l.overflow_rows_per_pair = wide;
        });
        assert_eq!(found, 1, "{wide} wide rows");
    }
}
