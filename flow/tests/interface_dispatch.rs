//! An interface call with no row of its own must dispatch to the
//! implementations in the program and apply THEIR catalog rows or bodies;
//! the bodyless default is the answer only when no candidate carries
//! knowledge.
//!
//! The twin: a local `sqlizer` interface with `ToSql`, filled by a
//! squirrel SelectBuilder whose rows the catalog holds. A tainted bound
//! value (Where) lands under `{"sql_args"}` and must NOT reach the
//! sql-text sink; a tainted column via Columns must.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const SP: Class = Class::TypeStructPointer;
const B: Class = Class::TypeBool;

const CAT: &str = r#"
kinds = ["sqli"]

[[class]]
name = "sql-text"
accepts = ["sqli"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "sqli"

# the builder rows (the shape of github.com/Masterminds/squirrel)
[[summary]]
callee = "(squirrel.SelectBuilder).Where"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(squirrel.SelectBuilder).Where"
from = "Arg(2).[]"
to = 'Return(0).{"sql_args"}'
flow = "value"

[[summary]]
callee = "(squirrel.SelectBuilder).Columns"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(squirrel.SelectBuilder).Columns"
from = "Arg(1).[]"
to = 'Return(0).{"sql_text"}'
flow = "value"

# ToSql renders the builder: {"sql_text"} is the query text (a sink),
# {"sql_args"} the bound parameters.
[[sink]]
callee = "(squirrel.SelectBuilder).ToSql"
arg = 0
class = "sql-text"
accepts = ["sqli"]
path = '{"sql_text"}'

[[summary]]
callee = "(squirrel.SelectBuilder).ToSql"
from = 'Arg(0).{"sql_text"}'
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(squirrel.SelectBuilder).ToSql"
from = 'Arg(0).{"sql_args"}'
to = "Return(1)"
flow = "value"

[[sink]]
callee = "db.Query"
arg = 0
class = "sql-text"
accepts = ["sqli"]
"#;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The program: a builder chain that ends in `stmt, args, err :=
/// sqlizer.ToSql()` — the ToSql call goes through the local interface. The
/// candidates are the SelectBuilder (the catalog holds its rows) and, when
/// `with_other` stands, a builder the catalog knows nothing about. `bound` decides where the tainted
/// value enters: the Where bound argument ({"sql_args"}) or the Columns
/// column ({"sql_text"}).
fn build(with_columns_taint: bool) -> (Program, Catalog) {
    build2(with_columns_taint, false)
}

fn build2(with_columns_taint: bool, with_other: bool) -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sb = b.local(SP);
    let sel_t = p.type_id("squirrel.SelectBuilder");
    let pred = b.constant(&mut p, "id = ?", S);
    let where_c = p.extern_callee("(squirrel.SelectBuilder).Where");
    // Where(pred, args...): receiver, the predicate, the bound value
    let b1 = b
        .call(
            Disp::Static,
            static_call(where_c),
            true,
            &[sb, pred, v],
            &[SP],
        )
        .1[0];
    let cols_c = p.extern_callee("(squirrel.SelectBuilder).Columns");
    // Columns(columns ...string): receiver, the variadic columns
    let cols_args: Vec<NodeId> = if with_columns_taint {
        vec![b1, v]
    } else {
        vec![b1]
    };
    let b2 = b
        .call(Disp::Static, static_call(cols_c), true, &cols_args, &[SP])
        .1[0];
    let tosql = p.extern_callee("(squirrel.SelectBuilder).ToSql");
    let mut cands = vec![Candidate {
        callee: tosql,
        recv_type: sel_t,
    }];
    if with_other {
        let other = p.extern_callee("(other.Builder).ToSql");
        cands.push(Candidate {
            callee: other,
            recv_type: 0,
        });
    }
    let (site, res) = b.call(Disp::Interface, cands, true, &[b2], &[S, S, B]);
    b.set_interface_method(site, "(main.sqlizer).ToSql");
    let q = p.extern_callee("db.Query");
    b.call(Disp::Static, static_call(q), false, &[res[0]], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

/// A tainted bound value via the Where variadic: it lands under
/// `{"sql_args"}`, ToSql sends that to the second result, and the query
/// text stays clean: no sql-text finding.
#[test]
fn bound_value_does_not_reach_sql_text() {
    // the same program, but the Columns call carries no taint: the bound
    // value must stay out of the text on its own
    let (p, cat) = build(false);
    let js = findings(&p, &cat);
    assert!(
        js.is_empty(),
        "the bound value must not reach sql_text: {js:#?}"
    );
}

/// A tainted column via the Columns variadic: it lands under
/// `{"sql_text"}`, the interface call of ToSql dispatches to the
/// SelectBuilder and its rows: the sql-text sink reports it.
#[test]
fn tainted_column_reaches_sql_text() {
    let (p, cat) = build(true);
    let js = findings(&p, &cat);
    assert!(
        !js.is_empty(),
        "the tainted column must reach sql_text: {js:#?}"
    );
    for f in &js {
        assert_eq!(f.sink.class, "sql-text", "{f:#?}");
        assert_eq!(f.tier, 1, "the row is proved, not guessed: {f:#?}");
    }
}

/// A second candidate the catalog knows nothing about must not contribute
/// the bodyless default: the site has a modeled candidate, so the default
/// is not the answer. The unmodeled candidate's assumed default would move
/// the builder's bound value into the query text as a guess.
#[test]
fn an_unmodeled_candidate_adds_no_default() {
    let (p, cat) = build2(false, true);
    let js = findings(&p, &cat);
    for f in &js {
        assert_ne!(
            f.tier, 2,
            "the unmodeled candidate must not add a guessed default: {js:#?}"
        );
    }
    assert!(
        js.is_empty(),
        "the bound value must stay out of the text without a guess: {js:#?}"
    );
}
