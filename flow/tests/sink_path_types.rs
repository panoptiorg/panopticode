//! The `path_types` gate of a sink row: a row that carries `path_types`
//! applies its `path` at a call site only when the static type of the
//! argument node names one of the listed types; at any other site the
//! argument is read whole (the split is a claim about the argument's type,
//! so an unlisted type gets the safe wide read, and a node without a type
//! fact gets it too). A row without `path_types` applies the path at every
//! site, exactly as before.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

const CAT_HEAD: &str = r#"
kinds = ["remote"]

[[class]]
name = "sql"
accepts = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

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

// The split row: the sink reads only the query-text part of the argument,
// at the sites whose argument type is listed.
const ROW_GATED: &str = r#"
[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
path = '{"sql_text"}'
path_types = ["pkg.T1"]
"#;

// A row without `path_types`: the path applies at every site, whatever the type.
const ROW_PLAIN: &str = r#"
[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
path = '{"sql_text"}'
"#;

const S: Class = Class::TypeString;

/// The static type of the sink argument.
enum ArgType {
    /// Listed in `path_types`.
    Listed,
    /// Not listed: the gate must give the whole read.
    Other,
    /// An interface conversion wrote the argument node: the node carries
    /// the parameter's type (`any`), the value it holds is a copy from a
    /// node of the listed type. The concrete type wins.
    BoxedListed,
    /// No type fact at all: the gate never filters on unknown — the
    /// whole read.
    Untyped,
}

/// Where the tainted value sits when the argument reaches the sink.
enum Kind {
    /// A builder call wrote the bound value: `{"sql_args"}`.
    SqlArgs,
    /// A builder call wrote the query text: `{"sql_text"}`.
    SqlText,
    /// The value sits in a field of the argument: only a whole read sees it.
    Field,
}

fn run(sink_row: &str, ty: ArgType, kind: Kind) -> Vec<Finding> {
    let mut p = Program::new();
    let listed = p.type_id("pkg.T1");
    let other = p.type_id("pkg.T2");
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // the boxing shape of a builder at an `any` parameter: the value node
    // holds the builder (the listed type), the call argument node is the
    // interface conversion — it carries the parameter's interface type and
    // the copy fixpoint gives it the builder type it holds
    let arg = match ty {
        ArgType::Untyped => b.local(S),
        ArgType::BoxedListed => {
            let arg = b.local(Class::TypeInterface);
            let q = b.local(S);
            b.typed(q, listed);
            b.copy(q, arg);
            let any = p.type_id("any");
            b.typed(arg, any);
            arg
        }
        _ => b.local(S),
    };
    match kind {
        Kind::SqlArgs => {
            let set = p.extern_callee("sq.SetArgs");
            b.call(Disp::Static, static_call(set), false, &[arg, v], &[]);
        }
        Kind::SqlText => {
            let set = p.extern_callee("sq.SetText");
            b.call(Disp::Static, static_call(set), false, &[arg, v], &[]);
        }
        Kind::Field => {
            b.store(v, p.field("f"), arg);
        }
    }
    if !matches!(ty, ArgType::BoxedListed | ArgType::Untyped) {
        let t = match ty {
            ArgType::Listed => listed,
            ArgType::Other => other,
            ArgType::BoxedListed | ArgType::Untyped => unreachable!(),
        };
        b.typed(arg, t);
    }
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[arg], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(&format!("{CAT_HEAD}{sink_row}"), &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    s.findings()
}

/// The argument type is listed, the value is only in `{"sql_args"}`:
/// the split read does not see it — no finding.
#[test]
fn listed_type_value_at_args_stays_quiet() {
    assert!(run(ROW_GATED, ArgType::Listed, Kind::SqlArgs).is_empty());
}

/// The argument type is listed, the value is in `{"sql_text"}`:
/// the split read sees it — the finding fires.
#[test]
fn listed_type_value_at_text_fires() {
    let f = run(ROW_GATED, ArgType::Listed, Kind::SqlText);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// The argument type is not listed, the value sits in a field:
/// the gate gives the whole read, so the field fact reaches the sink.
#[test]
fn unlisted_type_is_read_whole() {
    let f = run(ROW_GATED, ArgType::Other, Kind::Field);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// A row without `path_types` applies the path at every site, as
/// before: the field fact does not reach the `{"sql_text"}` read, the
/// text-part fact does.
#[test]
fn no_path_types_path_applies_everywhere() {
    assert!(run(ROW_PLAIN, ArgType::Other, Kind::Field).is_empty());
    let f = run(ROW_PLAIN, ArgType::Listed, Kind::SqlText);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// The boxing shape of a builder at an `any` parameter: the argument
/// node carries the parameter's interface type, the copy fixpoint gives it
/// the listed type it holds — the split read applies, the value at
/// `{"sql_args"}` stays quiet.
#[test]
fn boxed_argument_takes_the_held_type_quiet() {
    assert!(run(ROW_GATED, ArgType::BoxedListed, Kind::SqlArgs).is_empty());
}

/// The same boxing shape, the value in `{"sql_text"}`: the split read
/// applies, the finding fires.
#[test]
fn boxed_argument_takes_the_held_type_fires() {
    let f = run(ROW_GATED, ArgType::BoxedListed, Kind::SqlText);
    assert_eq!(f.len(), 1, "{f:#?}");
}

/// The argument node has no type fact: the gate never filters on
/// unknown — the whole read, so the field fact reaches the sink.
#[test]
fn untyped_argument_is_read_whole() {
    let f = run(ROW_GATED, ArgType::Untyped, Kind::Field);
    assert_eq!(f.len(), 1, "{f:#?}");
}
