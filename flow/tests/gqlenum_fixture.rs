//! The gqlenum fixture end to end. The Flow IR in `tests/data/gqlenum-fir`
//! is a synthetic gqlgen module (`example.com/gqlenum`): three resolver
//! fields of one mutation type, each logging a part of its input. The
//! frontend stated the closed parts of `model.Input` (the enum members
//! Label, Labels[], Occupation and the pointer Opt; NOT Name, Loose,
//! Notes, and not the input of Parse or Early). The catalog is the real
//! shape: ONE whole-parameter graphql source (no path), so the mark can
//! only come from the closed parts by the input-path rule.
//!
//! Expected (the log class lists `closed_set`; marked = out of the default
//! view, kept by `all`; every other line = a finding without the mark, in
//! the default view):
//! - resolver/resolver.go:21 input.Label            marked
//! - resolver/resolver.go:23 range input.Labels[]   marked
//! - resolver/labels.go:19  l.String() via buildLabels — the mark rides
//!   through the summary and the conversion inside String()   marked
//! - resolver/labels.go:34  the %v of a constant-key map miss on the
//!   closed Occupation   marked
//! - resolver/resolver.go:25 input.Loose and input.Name: both stored into
//!   the one variadic slice of the call, so one finding on argument 1
//!   (the routes join, the cheapest stands)   not marked
//! - resolver/labels.go:48  Notes control   not marked
//! - resolver/resolver.go:39 Parse: the value comes from json.Unmarshal
//!   (a tier-2 leaf_out route), not from the decoder   not marked
//! - resolver/resolver.go:44 Early: the input is `model.EarlyInput`,
//!   whose closed parts the frontend does not state   not marked
//! - the pointer Opt is a closed part of the input, but the fixture never
//!   logs it: no finding names it.
//!
//! The default profile keeps the four unmarked findings; `all` keeps all
//! eight. check-routes accepts every route.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::ir::Program;
use flow::solve::Solver;
use std::path::Path;

const CAT: &str = r#"
kinds = ["remote"]

[[class]]
name = "log"
barrier_types = ["closed_set"]
accepts = ["remote"]

[[source]]
endpoint = "graphql"
kind = "remote"

[[sink]]
callee = "log.Printf"
arg = 1
class = "log"
accepts = ["remote"]

[[sink]]
callee = "log.Printf"
arg = 2
class = "log"
accepts = ["remote"]
"#;

fn run() -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/gqlenum-fir");
    let mut p: Program = flow::load::load(&dir).expect("the fixture Flow IR loads");
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    (p, cat, js)
}

fn by<'a>(js: &'a [flow::cli::JFinding], file: &str, line: u32) -> Vec<&'a flow::cli::JFinding> {
    js.iter()
        .filter(|f| f.sink.file.ends_with(file) && f.sink.line == line)
        .collect()
}

/// The four marked findings and the one unmarked one; the marked ones are
/// out of the default view and kept by `all`; the routes all check.
#[test]
fn the_fixture_findings_carry_the_mark_where_the_input_is_closed() {
    let (p, cat, js) = run();
    for (file, line) in [
        ("resolver/resolver.go", 21),
        ("resolver/resolver.go", 23),
        ("resolver/labels.go", 19),
        ("resolver/labels.go", 34),
    ] {
        let fs = by(&js, file, line);
        assert_eq!(fs.len(), 1, "{file}:{line}: {fs:#?}");
        let f = &fs[0];
        assert_eq!(f.sink.class, "log", "{f:#?}");
        assert!(
            f.value_types.contains(&"closed_set".to_string()),
            "{file}:{line} must carry closed_set: {f:#?}"
        );
        assert!(!f.plain, "{file}:{line}: {f:#?}");
        assert!(
            !flow::cli::profile_keeps(&cat, f, "default"),
            "{file}:{line} is cut from the default view: {f:#?}"
        );
        assert!(
            flow::cli::profile_keeps(&cat, f, "all"),
            "{file}:{line} is kept by `all`: {f:#?}"
        );
    }
    // the unmarked lines: a finding each, plain, no mark, in the default
    // view — except the tier-2 one: the default view shows the tier-1
    // findings only, the tier-2 one goes to `guessed`.
    // resolver.go:25 holds input.Loose and input.Name: both stored
    // into the one variadic slice of the call, so one finding on
    // argument 1 (the routes join, the cheapest stands).
    for (file, line, tier2) in [
        ("resolver/resolver.go", 25, false),
        ("resolver/labels.go", 48, false),
        ("resolver/resolver.go", 39, true),
        ("resolver/resolver.go", 44, false),
    ] {
        let fs = by(&js, file, line);
        assert_eq!(fs.len(), 1, "{file}:{line}: {fs:#?}");
        let f = &fs[0];
        assert_eq!(f.tier, if tier2 { 2 } else { 1 }, "{file}:{line}");
        assert!(f.plain, "{file}:{line} is not closed: {f:#?}");
        assert!(
            f.value_types.is_empty(),
            "{file}:{line} carries no mark: {f:#?}"
        );
        assert_eq!(
            flow::cli::profile_keeps(&cat, f, "default"),
            !tier2,
            "{file}:{line} stays in the default view when it is tier 1: {f:#?}"
        );
        assert_eq!(
            flow::cli::profile_keeps(&cat, f, "guessed"),
            tier2,
            "{file}:{line} goes to `guessed` when it is tier 2: {f:#?}"
        );
    }
    assert_eq!(js.len(), 8, "the eight findings only: {js:#?}");
    // routes
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(rep.failures.is_empty(), "routes: {:?}", rep.failures);
    // the fixture's closed findings carry the mark on their routes: the
    // recompute gives the marks the record claims, no mismatch
    assert!(rep.mark_mismatches.is_empty(), "{:#?}", rep.mark_mismatches);
}
