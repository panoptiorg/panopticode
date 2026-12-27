//! `sinks_of`: a class that takes every sink row of another class as its
//! own, with its own barrier list.
//!
//! - a number into a log sink: the `log` class cuts it by `text_free`
//!   (the default profile drops the finding), the `log_data` class — the
//!   same sink row, no barriers — reports it.
//! - a chain of `sinks_of` is a load error.
//! - an unknown `sinks_of` name is a load error.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const SP: Class = Class::TypeStructPointer;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
barrier_types = ["text_free"]
accepts = ["t"]

[[class]]
name = "log_data"
sinks_of = "log"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;

/// The same sink row serves two classes: `log` cuts the number by
/// `text_free`, `log_data` has no barriers and reports it.
#[test]
fn two_classes_on_one_sink_row() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let newf = p.extern_callee("lib.NewFromString");
    let dec = b
        .call(Disp::Static, static_call(newf), false, &[v], &[SP])
        .1[0];
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[dec], &[]);
    b.finish(&mut p);
    p.seal();
    let t = p.type_id("lib.Dec");
    p.funcs[main as usize].flow.nodes[dec as usize].r#type = t;
    p.has_text_free_types = true;
    p.text_free_types.insert(t);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "one finding per class: {js:#?}");
    let by_class = |name: &str| js.iter().find(|f| f.sink.class == name).unwrap();
    let log = by_class("log");
    let data = by_class("log_data");
    // the same sink row: same sink rule, same argument
    assert_eq!(log.sink.rule, data.sink.rule);
    assert_eq!(log.sink.arg, data.sink.arg);
    // log cuts the text-free number; log_data does not
    assert!(
        log.value_types.contains(&"text_free".to_string()),
        "the log finding carries the text_free mark: {log:#?}"
    );
    assert!(
        !flow::cli::profile_keeps(&cat, log, "default"),
        "the default view drops the cut log finding: {log:#?}"
    );
    assert!(
        data.plain,
        "log_data lists no barriers: the finding is plain: {data:#?}"
    );
    assert!(
        data.value_types.contains(&"text_free".to_string()),
        "the type stamps still say what the routes saw: {data:#?}"
    );
    // the log_data finding is tier 2 (the value comes from the typed
    // default of lib.NewFromString): the default view shows tier 1 only,
    // so it goes to `guessed`
    assert_eq!(data.tier, 2, "the typed default carries a guess: {data:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, data, "default"),
        "a tier-2 finding leaves the default view: {data:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, data, "guessed"),
        "the tier-2 log_data finding goes to `guessed`: {data:#?}"
    );
}

/// `a` takes its sinks from `b`, `b` from `c`: a chain — a load error.
#[test]
fn chain_is_a_load_error() {
    let mut p = Program::new();
    let toml = r#"
kinds = ["t"]

[[class]]
name = "a"
sinks_of = "b"
accepts = ["t"]

[[class]]
name = "b"
sinks_of = "c"
accepts = ["t"]

[[class]]
name = "c"
accepts = ["t"]

[[sink]]
callee = "log.Line"
arg = 0
class = "c"
"#;
    let err = Catalog::parse(toml, &mut p).expect_err("a chain of sinks_of is a load error");
    assert!(err.contains("a chain of sinks_of"), "{err}");
}

/// `sinks_of` names a class that has no sink rows and no definition:
/// a load error.
#[test]
fn unknown_name_is_a_load_error() {
    let mut p = Program::new();
    let toml = r#"
kinds = ["t"]

[[class]]
name = "a"
sinks_of = "nosuch"
accepts = ["t"]

[[sink]]
callee = "log.Line"
arg = 0
class = "a"
"#;
    let err = Catalog::parse(toml, &mut p).expect_err("an unknown sinks_of name is a load error");
    assert!(err.contains("unknown class nosuch"), "{err}");
}
