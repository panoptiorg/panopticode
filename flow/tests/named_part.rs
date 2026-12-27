//! The named part of a modeled value: a catalog content key `{"name"}` (the
//! text and the bound args of a SQL builder) is its own content kind. No Go
//! map key can address it, so
//! - a map value under an unknown key (`{}` — the fact of
//!   `squirrel.Eq{field: v}`, a map literal with a variable key) does not
//!   reach a row that reads `{"sql_text"}`;
//! - a value written at `{"sql_text"}` reaches it (the same tier as when
//!   the part was a map value at a constant key);
//! - a row that reads `{}` still reads a fact at a real map key `{"k"}`;
//! - a whole (deep) fact still reaches a `{"sql_text"}` row;
//! - a fact at `{"sql_args"}` does not pass a row that reads `{}`: the
//!   catalog must name the part (before, `{}` matched every named part,
//!   and a bound argument became query text).

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

const CAT: &str = r#"
kinds = ["remote"]

[[class]]
name = "sql"
accepts = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[summary]]
callee = "sq.ToSql"
from = "Arg(0).{\"sql_text\"}"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "sq.ToSqlAny"
from = "Arg(0).{}"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "sq.SetText"
from = "Arg(1)"
to = "ArgOut(0).{\"sql_text\"}"
flow = "value"

[[summary]]
callee = "sq.SetArgs"
from = "Arg(1)"
to = "ArgOut(0).{\"sql_args\"}"
flow = "value"
"#;

const S: Class = Class::TypeString;
const M: Class = Class::TypeMap;

/// One function per scenario: the source value, the shape `shape` gives it
/// (a map value under an unknown key, a copy of the whole value, or a
/// builder call that writes a named part), then the read of it.
fn run(shape: Shape, read: &str) -> Vec<Finding> {
    let mut p = Program::new();
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let eq = b.local(M);
    match shape {
        // `squirrel.Eq{field: v}`: a map literal — the value is stored at a
        // key the frontend does not know: a map value under an unknown key
        Shape::MapValue => b.store(v, Content::map_value(), eq),
        // the whole value is the data: `q := v`
        Shape::Whole => b.copy(v, eq),
        // a builder writes the value at a named part of the query
        Shape::Part(part) => {
            let set = p.extern_callee(part);
            b.call(Disp::Static, static_call(set), false, &[eq, v], &[]);
        }
    }
    let to = p.extern_callee(read);
    let r = b.call(Disp::Static, static_call(to), false, &[eq], &[S]).1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    s.findings()
}

enum Shape {
    MapValue,
    Whole,
    Part(&'static str),
}

/// A map value under a variable key does not reach a row that reads
/// the named part `{"sql_text"}`: the part is not a map key.
#[test]
fn a_map_value_under_a_variable_key_does_not_read_the_part() {
    assert!(run(Shape::MapValue, "sq.ToSql").is_empty());
}

/// A value written at `{"sql_text"}` reaches the row that reads it,
/// at the same tier as when the part was a map value at a constant key.
#[test]
fn a_value_at_the_named_part_reaches_the_part_row() {
    let f = run(Shape::Part("sq.SetText"), "sq.ToSql");
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0].tier, 1);
}

/// A row that reads the whole map value `{}` still reads a fact at a
/// real map key `{"k"}`: the frontend map semantics do not change.
#[test]
fn a_map_value_row_still_reads_a_constant_key() {
    // the store of the scenario names a real key: build it inline
    let mut p = Program::new();
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let eq = b.local(M);
    let _ = b.constant(&mut p, "k", S);
    b.store(v, Content::map_value_at(p.constant("k")), eq);
    let to = p.extern_callee("sq.ToSqlAny");
    let r = b.call(Disp::Static, static_call(to), false, &[eq], &[S]).1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    let f = s.findings();
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0].tier, 1);
}

/// A whole (deep) fact still reaches a `{"sql_text"}` row: the part of
/// a tainted whole is tainted.
#[test]
fn a_whole_fact_still_reaches_the_part_row() {
    let f = run(Shape::Whole, "sq.ToSql");
    assert_eq!(f.len(), 1, "{f:#?}");
    assert_eq!(f[0].tier, 1);
}

/// A fact at the named part `{"sql_args"}` does not pass a row that
/// reads `{}`: the catalog must name the part, or a bound argument
/// becomes query text.
#[test]
fn a_fact_at_another_part_does_not_read_as_the_map_value() {
    assert!(run(Shape::Part("sq.SetArgs"), "sq.ToSqlAny").is_empty());
}
