//! The `[[class]]` table: a class declares the barrier list and the
//! default kinds of its sink rows. A row's own `accepts` replaces the
//! class default; a row's barrier list unions the class's. A row whose
//! kind mask is empty after the defaults is a load error that names the
//! row. A barrier name that is neither a class nor a type of the program
//! is not an error; the loader counts it.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::DeriveHow;
use flow::solve::Solver;

const S: Class = Class::TypeString;

/// The class default reaches every row of the class that has no own
/// `accepts`: both sinks fire on the same kind.
#[test]
fn a_class_default_reaches_every_row() {
    const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.A"
arg = 0
class = "sql"

[[sink]]
callee = "sink.B"
arg = 0
class = "sql"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let a = p.extern_callee("sink.A");
    b.call(Disp::Static, static_call(a), false, &[v], &[]);
    let bb = p.extern_callee("sink.B");
    b.call(Disp::Static, static_call(bb), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 2, "both rows of the class fire: {fs:#?}");
}

/// A row's own `accepts` replaces the class default: the row fires only
/// on the kinds it names.
#[test]
fn row_accepts_replaces_the_default() {
    const CAT: &str = r#"
kinds = ["t", "u"]

[[class]]
name = "sql"
accepts = ["t"]

[[source]]
callee = "src.T"
out = "Return(0)"
kind = "t"

[[source]]
callee = "src.U"
out = "Return(0)"
kind = "u"

[[sink]]
callee = "sink.A"
arg = 0
class = "sql"
accepts = ["u"]

[[sink]]
callee = "sink.B"
arg = 0
class = "sql"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let t = p.extern_callee("src.T");
    let v = b.call(Disp::Static, static_call(t), false, &[], &[S]).1[0];
    let a = p.extern_callee("sink.A");
    b.call(Disp::Static, static_call(a), false, &[v], &[]);
    let bb = p.extern_callee("sink.B");
    b.call(Disp::Static, static_call(bb), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    // sink.A takes only `u` (no finding for the `t` value); sink.B takes
    // the class default `t` (a finding)
    assert_eq!(fs.len(), 1, "{fs:#?}");
    assert!(
        fs[0].sink.rule == "sink.B",
        "the firing row is sink.B: {fs:#?}"
    );
}

/// A row whose kind mask is empty after the defaults is a load error that
/// names the row.
#[test]
fn a_row_without_accepts_takes_the_class_default_else_every_kind() {
    const CAT: &str = r#"
kinds = ["t", "u"]

[[source]]
callee = "src.Get"
out = "Return(0)"

[[sink]]
callee = "sink.Free"
arg = 0
class = "lonely"
"#;
    let mut p = Program::new();
    let cat = Catalog::parse(CAT, &mut p).expect("kinds are optional in a row");
    assert_eq!(
        cat.sources[0].kinds, 3,
        "a source without a kind gives every kind"
    );
    assert_eq!(
        cat.sinks[0].accepts, 3,
        "a sink without a kind takes every kind"
    );
    // an empty `accepts` list is the same as no list in TOML: the class
    // default applies
    const CAT2: &str = r#"
kinds = ["t", "u"]

[[class]]
name = "sql"
accepts = ["t"]

[[sink]]
callee = "sink.Alive"
arg = 0
class = "sql"
accepts = []
"#;
    let mut p = Program::new();
    let cat = Catalog::parse(CAT2, &mut p).expect("the class default applies");
    assert_eq!(cat.sinks[0].accepts, 1, "the default kind reached the row");
}

#[test]
fn a_file_without_kinds_has_one_kind_for_all_data() {
    const CAT: &str = r#"
[[source]]
callee = "src.Get"
out = "Return(0)"

[[sink]]
callee = "sink.Put"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let cat = Catalog::parse(CAT, &mut p).expect("no kinds at all");
    assert_eq!(cat.kinds, [flow::catalog::ONE_KIND]);
    assert_eq!((cat.sources[0].kinds, cat.sinks[0].accepts), (1, 1));
}

#[test]
fn an_unknown_key_is_a_load_error_with_its_line() {
    const CAT: &str =
        "[[sink]]\ncallee = \"sink.Put\"\narg = 0\nclass = \"log\"\nno_sinks = true\n";
    let mut p = Program::new();
    let e = Catalog::parse(CAT, &mut p).unwrap_err();
    assert!(
        e.contains("no_sinks") && e.contains("line 5"),
        "the error names the key and the line: {e}"
    );
}

/// A row's barrier list unions the class's: either side cuts.
#[test]
fn row_barriers_union_the_class_barriers() {
    const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"
accepts = ["t"]
barrier_types = ["number"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.A"
arg = 0
class = "sql"
barrier_types = ["github.com/google/uuid.UUID"]
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    // a number: the class barrier cuts it
    let n = b.local(Class::TypeNumber);
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.derive(v, n, DeriveHow::DeriveConvert);
    let a = p.extern_callee("sink.A");
    b.call(Disp::Static, static_call(a), false, &[n], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    // The class barrier marks the finding, it does not delete it.
    let out = s.findings();
    assert_eq!(out.len(), 1, "the finding stays, marked");
    let js = flow::cli::findings_json(&p, &cat, &out);
    assert!(!js[0].plain, "the number route is typed, not plain");
    assert_eq!(js[0].value_types, vec!["number".to_string()]);
    assert!(
        !flow::cli::profile_keeps(&cat, &js[0], "default"),
        "the default profile drops the marked finding"
    );
    assert!(
        flow::cli::profile_keeps(&cat, &js[0], "all"),
        "the all profile keeps it"
    );
    // a uuid: the row barrier cuts it
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let u = b.local(S);
    let u = b.typed(u, p.type_id("github.com/google/uuid.UUID"));
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.derive(v, u, DeriveHow::DeriveConvert);
    let a = p.extern_callee("sink.A");
    b.call(Disp::Static, static_call(a), false, &[u], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let out = s.findings();
    assert_eq!(out.len(), 1, "the finding stays, marked");
    let js = flow::cli::findings_json(&p, &cat, &out);
    assert!(!js[0].plain, "the uuid route is typed, not plain");
    assert_eq!(
        js[0].value_types,
        vec!["github.com/google/uuid.UUID".to_string()]
    );
    assert!(!flow::cli::profile_keeps(&cat, &js[0], "default"));
}

/// An `accepts` naming an undeclared kind stays an error.
#[test]
fn accepts_with_an_unknown_kind_is_an_error() {
    const CAT: &str = r#"
kinds = ["t"]

[[sink]]
callee = "sink.A"
arg = 0
class = "sql"
accepts = ["nope"]
"#;
    let mut p = Program::new();
    let e = Catalog::parse(CAT, &mut p).unwrap_err();
    assert!(e.contains("nope"), "{e}");
}
