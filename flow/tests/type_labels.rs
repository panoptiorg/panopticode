//! The type labels: the barrier list of an injection class cuts a value
//! that carries only barrier labels (a type class like `number`, a named
//! type like the uuid, or a `digest` row). A data-flow class without a
//! barrier list keeps the finding: a hash or a number still flows, it
//! only cannot become an injection payload.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::DeriveHow;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]
barrier_types = ["number", "github.com/google/uuid.UUID", "digest"]

[[class]]
name = "egress"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sqlq"
arg = 0
class = "sql"

[[sink]]
callee = "egress"
arg = 0
class = "egress"

[[summary]]
callee = "hash.Sum"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
label = "digest"
"#;

const S: Class = Class::TypeString;
const N: Class = Class::TypeNumber;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// A value copied into a number node is cut at the sql sink (its only
/// label is the barrier class `number`) and flows to the egress sink.
#[test]
fn a_number_cuts_injection_only() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let n = b.local(N);
    b.derive(v, n, DeriveHow::DeriveConvert);
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[n], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].plain, "the number cuts the sql sink: {fs:#?}");
    assert_eq!(fs[0].value_types, vec!["number".to_string()]);
    assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
    // the same shape into the egress sink keeps the finding
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let n = b.local(N);
    b.derive(v, n, DeriveHow::DeriveConvert);
    let sk = p.extern_callee("egress");
    b.call(Disp::Static, static_call(sk), false, &[n], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert_eq!(findings(&p, &cat).len(), 1, "data-flow classes cut nothing");
}

/// The path that `filepath.Clean("/" + name)` gives cannot leave its folder
/// (`DERIVE_LOCAL_PATH`). The mark counts for the path of a file and for no
/// other end, and the checker reads the same mark from the steps.
#[test]
fn a_local_path_is_harmless_for_the_path_of_a_file() {
    const RULES: &str = r#"
[[class]]
name = "file"
barrier_types = ["local_path"]

[[class]]
name = "sql"
barrier_types = ["number"]

[[source]]
callee = "src.Get"
out = "Return(0)"

[[sink]]
callee = "os.Open"
arg = 0
class = "file"

[[sink]]
callee = "sqlq"
arg = 0
class = "sql"
"#;
    let marks = |how: DeriveHow, end: &str| {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let path = b.local(S);
        b.derive(v, path, how);
        // behind another path it is a new text, and the mark stays
        let full = b.local(S);
        b.derive(path, full, DeriveHow::DeriveConcat);
        let sk = p.extern_callee(end);
        b.call(Disp::Static, static_call(sk), false, &[full], &[]);
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(RULES, &mut p).expect("rules");
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        let report = flow::cli::findings_json(&p, &cat, &s.findings());
        let checked = flow::check::check_routes(&p, &cat, &report);
        assert!(checked.failures.is_empty(), "{:?}", checked.failures);
        assert_eq!(report.len(), 1, "{report:#?}");
        (report[0].plain, report[0].value_types.clone())
    };
    let local = vec!["local_path".to_string()];
    assert_eq!(marks(DeriveHow::DeriveLocalPath, "os.Open"), (false, local));
    assert_eq!(marks(DeriveHow::DeriveLocalPath, "sqlq"), (true, vec![]));
    assert_eq!(marks(DeriveHow::DeriveConcat, "os.Open"), (true, vec![]));
}

/// A named type in the barrier list (the uuid): a value of the named type
/// is cut at the sql sink, and the name counts as seen.
#[test]
fn uuid_type_cuts_injection_only() {
    fn build(cat_text: &'static str) -> (Program, Catalog) {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let u = b.local(S);
        let u = b.typed(u, p.type_id("github.com/google/uuid.UUID"));
        b.derive(v, u, DeriveHow::DeriveConvert);
        let sk = p.extern_callee("sqlq");
        b.call(Disp::Static, static_call(sk), false, &[u], &[]);
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
        (p, cat)
    }
    let (p, cat) = build(CAT);
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].plain, "the uuid type cuts the sql sink: {fs:#?}");
    assert_eq!(
        fs[0].value_types,
        vec!["github.com/google/uuid.UUID".to_string()]
    );
    assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
    assert_eq!(
        cat.barrier_types_unseen, 0,
        "the uuid type is in the program"
    );
}

/// A name that is neither a type class nor a type of the program is not
/// an error; the loader counts it under `barrier_types_unseen`.
#[test]
fn unseen_barrier_name_is_counted_not_an_error() {
    const CAT2: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]
barrier_types = ["totally.unknown.Type"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sqlq"
arg = 0
class = "sql"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT2, &mut p).expect("the unknown name is not an error");
    assert_eq!(cat.barrier_types_unseen, 1);
    // the value is plain (no barrier label), so the finding stands
    assert_eq!(findings(&p, &cat).len(), 1);
}

/// A digest row flows but sanitizes the injection classes: no finding at
/// the sql sink, a finding at the egress sink.
#[test]
fn digest_cuts_injection_only() {
    fn build(sink: &str) -> (Program, Catalog) {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let h = p.extern_callee("hash.Sum");
        let d = b.call(Disp::Static, static_call(h), false, &[v], &[N]).1[0];
        let sk = p.extern_callee(sink);
        b.call(Disp::Static, static_call(sk), false, &[d], &[]);
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        (p, cat)
    }
    let (p, cat) = build("sqlq");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].plain, "the digest label cuts the sql sink: {fs:#?}");
    // the digest result is also a number: both names mark the finding
    assert_eq!(
        fs[0].value_types,
        vec!["digest".to_string(), "number".to_string()]
    );
    assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
    let (p, cat) = build("egress");
    assert_eq!(
        findings(&p, &cat).len(),
        1,
        "the digest still flows to egress"
    );
}

/// A plain value keeps its `plain` label and is cut by nothing: a barrier
/// list cuts only values that carry only barrier labels.
#[test]
fn plain_value_is_cut_by_nothing() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert_eq!(findings(&p, &cat).len(), 1, "plain values are not cut");
}

/// The Exec twin: one call with a tainted query and a tainted uint8
/// argument gives ONE finding — the query (a class without a barrier
/// list) fires; the uint8 argument (barrier `number`) is cut and counted
/// under `barrier_cut_by_class`.
#[test]
fn exec_query_and_uint8_argument_gives_one_finding() {
    const CAT2: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]

[[class]]
name = "sql_arg"
accepts = ["t"]
barrier_types = ["number"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "db.Exec"
arg = 0
class = "sql"

[[sink]]
callee = "db.Exec"
arg = 1
class = "sql_arg"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let q = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let n = b.call(Disp::Static, static_call(src), false, &[], &[N]).1[0];
    let sk = p.extern_callee("db.Exec");
    b.call(Disp::Static, static_call(sk), false, &[q, n], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 2, "the uint8 argument is kept, marked: {fs:#?}");
    let q = fs.iter().find(|f| f.sink.arg == 0).expect("query");
    assert!(q.plain);
    let a = fs.iter().find(|f| f.sink.arg == 1).expect("uint8");
    assert!(!a.plain, "the uint8 argument is marked");
    assert_eq!(a.value_types, vec!["number".to_string()]);
    assert_eq!(
        s.barrier_cuts.borrow().get("sql_arg"),
        Some(&1),
        "the marked finding is counted per class"
    );
}

/// A mixed value keeps the finding: the value reaches the sink by two
/// routes that join at one node — one plain (a string copied in) and one
/// through a number-typed derivation (a byte of it). The join keeps
/// `plain` when one route is plain, so the string route still makes the
/// finding; a value that only went through the number loses it.
#[test]
fn mixed_routes_keep_the_plain_finding() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // route A: the string copied into the holder
    let holder = b.local(S);
    // the elements go in as stores under the element content, the shape of
    // a composite literal in Flow IR
    b.store(v, Content::element(), holder);
    // route B: a number derived from the same source, stored into the
    // holder too (a byte of the request read out of it)
    let num = b.local(N);
    b.derive(v, num, DeriveHow::DeriveConvert);
    b.store(num, Content::element(), holder);
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[holder], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "the plain route keeps the finding: {fs:#?}");
}

/// The same shape with only the number route: the finding is cut.
#[test]
fn number_only_route_is_cut() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let num = b.local(N);
    b.derive(v, num, DeriveHow::DeriveConvert);
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[num], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].plain, "the number-only route is marked");
    assert_eq!(fs[0].value_types, vec!["number".to_string()]);
    assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
}

/// The barrier cuts are counted under their names: a number cut under
/// `number`, a uuid cut under the type string, next to the total per
/// class.
#[test]
fn barrier_cuts_are_counted_under_their_names() {
    // the number cut
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let num = b.local(N);
    b.derive(v, num, DeriveHow::DeriveConvert);
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[num], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].plain);
    let by_name = s.barrier_cuts_by_name.borrow().clone();
    assert_eq!(
        by_name.get("sql").and_then(|m| m.get("number")),
        Some(&1),
        "the number cut is counted under its name: {:#?}",
        by_name
    );

    // the uuid cut
    const UUID: &str = "github.com/google/uuid.UUID";
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let u = b.local(S);
    let u = b.typed(u, p.type_id(UUID));
    b.derive(v, u, DeriveHow::DeriveConvert);
    let sk = p.extern_callee("sqlq");
    b.call(Disp::Static, static_call(sk), false, &[u], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].plain);
    let by_name = s.barrier_cuts_by_name.borrow().clone();
    assert_eq!(
        by_name.get("sql").and_then(|m| m.get(UUID)),
        Some(&1),
        "the uuid cut is counted under the type name: {:#?}",
        by_name
    );
    assert_eq!(s.barrier_cuts.borrow().get("sql"), Some(&1));
}
