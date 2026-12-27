//! The catalog format and the policy for a callee without a body.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote", "stored"]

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
callee = "sink.Name"
arg = 0
path = "Name"
class = "sql"
accepts = ["remote"]

[[summary]]
callee = "box.Wrap"
from = "Arg(0)"
to = "Return(0).Inner"
flow = "value"

[[summary]]
callee = "box.Unwrap"
from = "Arg(0).Inner"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "text.Join"
from = "Arg(1)"
to = "Return(0)"
flow = "taint"

[[neutral]]
callee = "text.Len"
"#;

const S: Class = Class::TypeString;
const T: Class = Class::TypeStruct;

fn run(build: impl FnOnce(&mut Program, &mut FuncBuilder)) -> Vec<flow::solve::Finding> {
    let mut p = Program::new();
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    build(&mut p, &mut b);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    s.findings()
}

fn call(
    b: &mut FuncBuilder,
    p: &mut Program,
    name: &str,
    args: &[NodeId],
    res: &[Class],
) -> Vec<NodeId> {
    let c = p.extern_callee(name);
    b.call(Disp::Static, static_call(c), false, args, res).1
}

#[test]
fn whole_object_sink_fires_when_a_part_is_tainted() {
    let f = run(|p, b| {
        let name = p.field("Name");
        let v = call(b, p, "src.Get", &[], &[S])[0];
        let obj = b.local(T);
        b.store(v, name, obj);
        call(b, p, "sink.Do", &[obj], &[]);
    });
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1);
}

#[test]
fn sink_on_a_path_ignores_siblings() {
    let build = |field: &'static str| {
        move |p: &mut Program, b: &mut FuncBuilder| {
            let c = p.field(field);
            let v = call(b, p, "src.Get", &[], &[S])[0];
            let obj = b.local(T);
            b.store(v, c, obj);
            call(b, p, "sink.Name", &[obj], &[]);
        }
    };
    assert_eq!(run(build("Name")).len(), 1);
    assert_eq!(run(build("Other")).len(), 0);
}

#[test]
fn summary_rows_move_a_value_into_a_path_and_back() {
    // box.Wrap puts the argument under Inner; Unwrap takes it back
    let f = run(|p, b| {
        let v = call(b, p, "src.Get", &[], &[S])[0];
        let boxed = call(b, p, "box.Wrap", &[v], &[T])[0];
        let back = call(b, p, "box.Unwrap", &[boxed], &[S])[0];
        call(b, p, "sink.Do", &[back], &[]);
    });
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1, "model rows are not guesses");
    // a read of another field of the wrapped value finds nothing
    let none = run(|p, b| {
        let other = p.field("Other");
        let v = call(b, p, "src.Get", &[], &[S])[0];
        let boxed = call(b, p, "box.Wrap", &[v], &[T])[0];
        let out = b.local(S);
        b.load(boxed, other, out);
        call(b, p, "sink.Do", &[out], &[]);
    });
    assert_eq!(none.len(), 0);
}

#[test]
fn taint_row_reads_the_chosen_argument_only() {
    let build = |tainted: usize| {
        move |p: &mut Program, b: &mut FuncBuilder| {
            let v = call(b, p, "src.Get", &[], &[S])[0];
            let c = b.constant(p, "sep", S);
            let args = if tainted == 0 { [v, c] } else { [c, v] };
            let r = call(b, p, "text.Join", &args, &[S])[0];
            call(b, p, "sink.Do", &[r], &[]);
        }
    };
    assert_eq!(run(build(1)).len(), 1);
    assert_eq!(run(build(0)).len(), 0);
}

#[test]
fn neutral_row_stops_the_typed_default() {
    let f = run(|p, b| {
        let v = call(b, p, "src.Get", &[], &[S])[0];
        let n = call(b, p, "text.Len", &[v], &[S])[0];
        call(b, p, "sink.Do", &[n], &[]);
    });
    assert_eq!(f.len(), 0);
    let g = run(|p, b| {
        let v = call(b, p, "src.Get", &[], &[S])[0];
        let n = call(b, p, "text.Upper", &[v], &[S])[0];
        call(b, p, "sink.Do", &[n], &[]);
    });
    assert_eq!(g.len(), 1);
    assert_eq!(
        g[0].tier, 2,
        "no row for text.Upper: the typed default is a guess"
    );
}

#[test]
fn catalog_errors_are_reported() {
    let mut p = Program::new();
    assert!(Catalog::parse(
        "kinds = [\"a\"]\n[[sink]]\ncallee=\"x\"\narg=0\nclass=\"c\"\naccepts=[\"zzz\"]\n",
        &mut p
    )
    .is_err());
    assert!(Catalog::parse(
        "[[summary]]\ncallee=\"x\"\nfrom=\"Arg(0)\"\nto=\"Return(0)\"\nflow=\"maybe\"\n",
        &mut p
    )
    .is_err());
}

#[test]
fn catalog_files_are_joined() {
    let a = "kinds = [\"remote\"]\n[[source]]\ncallee = \"src.Get\"\nout = \"Return(0)\"\nkind = \"remote\"\n";
    let b = "[[summary]]\ncallee = \"strings.ToUpper\"\nfrom = \"Arg(0)\"\nto = \"Return(0)\"\nflow = \"taint\"\n";
    let mut prog = Program::new();
    let cat = Catalog::parse_many(&[a, b], &mut prog).expect("join");
    assert_eq!(cat.sources.len(), 1);
    assert_eq!(cat.summaries.len(), 1);
    assert!(cat.models("strings.ToUpper"));
    // two files with other kinds do not join
    let c = "kinds = [\"stored\"]\n";
    assert!(Catalog::parse_many(&[a, c], &mut prog).is_err());
    // equal kinds do
    assert!(Catalog::parse_many(&[a, a], &mut prog).is_ok());
}

#[test]
fn method_names_match_with_or_without_the_receiver_star() {
    use flow::catalog::pattern_matches;
    assert!(pattern_matches(
        "(strings.Builder).WriteString",
        "(*strings.Builder).WriteString"
    ));
    assert!(pattern_matches(
        "(*strings.Builder).WriteString",
        "(strings.Builder).WriteString"
    ));
    assert!(pattern_matches(
        "(strings.Builder).WriteString",
        "(strings.Builder).WriteString"
    ));
    assert!(!pattern_matches(
        "(strings.Builder).WriteString",
        "(*strings.Reader).WriteString"
    ));
    assert!(!pattern_matches(
        "strings.Builder.WriteString",
        "(*strings.Builder).WriteString"
    ));
    assert!(pattern_matches(
        "(*strings.Builder).*",
        "(strings.Builder).String"
    ));
}

/// A program with 200 call sites to one callee without a body, and a catalog
/// of 500 summary rows that name none of it: the setup of the sites must not
/// test the catalog linearly. The count of the tested patterns names the cost
/// (see `catalog::pattern_tests`).
#[test]
fn the_setup_of_200_sites_tests_few_catalog_rows() {
    let cat_text: String = {
        let mut t = String::from("kinds = [\"remote\"]\n");
        for i in 0..500 {
            t.push_str(&format!(
                "[[summary]]\ncallee = \"lib.F{i}\"\nfrom = \"Arg(0)\"\nto = \"Return(0)\"\nflow = \"value\"\n"
            ));
        }
        t
    };
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let callee = p.extern_callee("site.Call");
    let mut nodes = Vec::new();
    for _ in 0..200 {
        let (_, res) = b.call(Disp::Static, static_call(callee), false, &[], &[S]);
        nodes.push(res[0]);
    }
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(&cat_text, &mut p).expect("catalog");
    let before = flow::catalog::pattern_tests();
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let tested = flow::catalog::pattern_tests() - before;
    assert!(
        tested < 5 * 200,
        "the setup of 200 call sites tested {tested} catalog rows; the catalog has {}",
        cat.summaries.len()
    );
}

/// The index lookup returns exactly the list of the linear scan over the
/// rule list, in the same order: for exact names, prefix patterns, method
/// names with and without the receiver star, and names that match several
/// rules.
#[test]
fn the_index_lookup_equals_the_linear_scan() {
    use flow::catalog::{pattern_matches, RuleKind};
    let cat_text = r#"
kinds = ["remote"]

[[source]]
callee = "pkg.One"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "pkg.Pre*"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "(*pkg.T).M"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "pkg.Prefix"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "pkg.One"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "pkg.Pre*"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "(pkg.T).M"
arg = 0
class = "sql"
accepts = ["remote"]

[[summary]]
callee = "pkg.Pre*"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "pkg.One"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[neutral]]
callee = "pkg.Pre*"

[[barrier]]
callee = "pkg.One"
out = "Return(0)"
clears = ["remote"]

[[guard]]
callee = "pkg.Pre*"
arg = 0
outcome = "nil"
clears = ["remote"]

[[guard]]
callee = "(pkg.T).M"
arg = 0
outcome = "nil"
clears = ["remote"]
"#;
    let mut p = Program::new();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let names = [
        "pkg.One",
        "pkg.Pre",
        "pkg.Prefix",
        "(*pkg.T).M",
        "(pkg.T).M",
        "(*pkg.T).Other",
        "pkg.Something",
        "other.None",
    ];
    let kinds = [
        (
            RuleKind::Source,
            cat.sources
                .iter()
                .map(|s| s.callee.clone())
                .collect::<Vec<_>>(),
        ),
        (
            RuleKind::Sink,
            cat.sinks.iter().map(|s| s.callee.clone()).collect(),
        ),
        (
            RuleKind::Summary,
            cat.summaries.iter().map(|s| s.callee.clone()).collect(),
        ),
        (
            RuleKind::Neutral,
            cat.neutrals.iter().map(|n| n.callee.clone()).collect(),
        ),
        (
            RuleKind::Barrier,
            cat.barriers.iter().map(|b| b.callee.clone()).collect(),
        ),
        (
            RuleKind::Guard,
            cat.guards.iter().map(|g| g.callee.clone()).collect(),
        ),
    ];
    for (kind, rules) in &kinds {
        for name in names {
            // the linear scan: ascending rule index, like the solver used to do
            let mut want = Vec::new();
            for (i, callee) in rules.iter().enumerate() {
                if pattern_matches(callee, name) {
                    want.push(i as u32);
                }
            }
            let got = cat.rule_named(*kind, name);
            assert_eq!(got, want, "{kind:?} for {name}");
            assert_eq!(
                cat.any_named(*kind, name),
                !want.is_empty(),
                "any_named {kind:?} for {name}"
            );
        }
    }
    // several rules match one name, exact and prefix merged in index order
    assert_eq!(cat.rule_named(RuleKind::Source, "pkg.Prefix"), vec![1, 3]);
    assert_eq!(cat.rule_named(RuleKind::Sink, "pkg.Prefix"), vec![1]);
    // a method name matches with and without the star
    assert_eq!(cat.rule_named(RuleKind::Source, "(*pkg.T).M"), vec![2]);
    assert_eq!(cat.rule_named(RuleKind::Sink, "(pkg.T).M"), vec![2]);
    assert_eq!(cat.rule_named(RuleKind::Guard, "(*pkg.T).M"), vec![1]);
    // a package-level prefix pattern does not reach a method name: the name
    // starts with the receiver parenthesis. The linear scan says the same.
    assert_eq!(
        cat.rule_named(RuleKind::Sink, "(*pkg.Prefix).M"),
        Vec::<u32>::new()
    );
    assert_eq!(
        cat.rule_named(RuleKind::Sink, "(*pkg.T).Other"),
        Vec::<u32>::new()
    );
}
