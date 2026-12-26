//! The position labels of the open_redirect class. A URL value carries a
//! position set over {start, after-safe-prefix, query, fragment}; the
//! sink class can require the start position. A part of a string build
//! after a safe prefix (`?`, `#`, or an exact origin `scheme://host/`)
//! cannot be the start of the URL; an extraction (slice, other) can.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::DeriveHow;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["url"]

[[class]]
name = "open_redirect"
accepts = ["url"]
requires_position = ["start"]

[[class]]
name = "xss"
accepts = ["url"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "url"

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"

[[sink]]
callee = "xss"
arg = 0
class = "xss"
"#;

const S: Class = Class::TypeString;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// A source into the sink through a plain copy: the finding stands (the
/// position is start).
#[test]
fn a_raw_source_gives_a_finding() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert_eq!(findings(&p, &cat).len(), 1);
}

/// A part of a string build after a safe prefix — `?`, `#`, or an exact
/// origin — is not the start of the URL: the finding is kept marked (the
/// default profile drops it).
#[test]
fn safe_prefixes_cut_the_finding() {
    for prefix in ["/list?a=", "/page#top", "https://h/"] {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let u = b.local(S);
        b.concat_part(&mut p, v, u, 1, prefix, true);
        let sk = p.extern_callee("navigate");
        b.call(Disp::Static, static_call(sk), false, &[u], &[]);
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let fs = findings(&p, &cat);
        assert_eq!(fs.len(), 1, "prefix {prefix:?}: kept, not deleted");
        assert!(
            !fs[0].position_ok,
            "prefix {prefix:?} puts the part after the origin: {fs:#?}"
        );
        assert!(fs[0].plain);
        assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
    }
}

/// Prefixes that do not make a safe start keep the finding: a lone `/`,
/// a protocol-relative `//`, an origin without the path slash, and an
/// origin whose prefix is not exact (an unknown part stands before it).
#[test]
fn unsafe_prefixes_keep_the_finding() {
    for (prefix, exact) in [
        ("/", true),
        ("//", true),
        ("https://h", true),
        ("https://h/", false),
    ] {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let u = b.local(S);
        b.concat_part(&mut p, v, u, 1, prefix, exact);
        let sk = p.extern_callee("navigate");
        b.call(Disp::Static, static_call(sk), false, &[u], &[]);
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let fs = findings(&p, &cat);
        assert_eq!(
            fs.len(),
            1,
            "prefix {prefix:?} exact {exact} is not a safe origin: {fs:#?}"
        );
    }
}

/// The safe value still hits a class with no position requirement: the
/// cut is a decision of the open_redirect class only.
#[test]
fn safe_value_into_xss_gives_a_finding() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let u = b.local(S);
    b.concat_part(&mut p, v, u, 1, "https://h/", true);
    let sk = p.extern_callee("xss");
    b.call(Disp::Static, static_call(sk), false, &[u], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    assert_eq!(findings(&p, &cat).len(), 1);
}

/// A summary row carries the labels through: a helper whose row says the
/// return holds a query value cuts at the open_redirect sink.
#[test]
fn summary_row_label_query_cuts() {
    const CAT2: &str = r#"
kinds = ["url"]

[[class]]
name = "open_redirect"
accepts = ["url"]
requires_position = ["start"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "url"

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"

[[summary]]
callee = "helper.Q"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
label = "query"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let h = p.extern_callee("helper.Q");
    let q = b.call(Disp::Static, static_call(h), false, &[v], &[S]).1[0];
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[q], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].position_ok, "the query label lost the start");
    assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
}

/// A source row can name the position: a source that hands out the query
/// part cuts at the open_redirect sink, and a plain source does not.
#[test]
fn source_position_query_cuts() {
    const CAT2: &str = r#"
kinds = ["url"]

[[class]]
name = "open_redirect"
accepts = ["url"]
requires_position = ["start"]

[[source]]
callee = "src.Query"
out = "Return(0)"
kind = "url"
position = ["query"]

[[source]]
callee = "src.All"
out = "Return(0)"
kind = "url"

[[sink]]
callee = "navigate"
arg = 0
class = "open_redirect"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Query");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(
        !fs[0].position_ok,
        "a query source is not the start of a URL"
    );
    assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
    // the same shape with a plain source keeps the finding
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.All");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT2, &mut p).expect("catalog");
    assert_eq!(findings(&p, &cat).len(), 1);
}

/// Two paths to one sink, one safe one not: the join unions the labels
/// (the safe side does not sanitize the other), so the finding stands.
/// Both step orders give the same one finding.
#[test]
fn join_of_safe_and_unsafe_keeps_one_finding() {
    fn build(safe_first: bool) -> (Program, Catalog) {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let safe = b.local(S);
        let unsafe_ = b.local(S);
        let j = b.local(S);
        b.concat_part(&mut p, v, safe, 1, "https://h/", true);
        b.concat_part(&mut p, v, unsafe_, 1, "/x", true);
        if safe_first {
            b.copy(safe, j);
            b.copy(unsafe_, j);
        } else {
            b.copy(unsafe_, j);
            b.copy(safe, j);
        }
        let sk = p.extern_callee("navigate");
        b.call(Disp::Static, static_call(sk), false, &[j], &[]);
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        (p, cat)
    }
    let (p1, c1) = build(true);
    let (p2, c2) = build(false);
    let f1 = findings(&p1, &c1);
    let f2 = findings(&p2, &c2);
    assert_eq!(f1.len(), 1, "{f1:#?}");
    assert_eq!(f2.len(), 1, "{f2:#?}");
}

/// An extraction (slice, other) can begin with attacker text whatever the
/// shape of the source URL: the position falls back to start and the
/// finding stands.
#[test]
fn extraction_falls_back_to_start() {
    for how in [DeriveHow::DeriveSlice, DeriveHow::DeriveOther] {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let s1 = b.local(S);
        b.concat_part(&mut p, v, s1, 1, "https://h/", true);
        let cut = b.local(S);
        b.derive(s1, cut, how);
        let sk = p.extern_callee("navigate");
        b.call(Disp::Static, static_call(sk), false, &[cut], &[]);
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let fs = findings(&p, &cat);
        assert_eq!(
            fs.len(),
            1,
            "{how:?} of a safe URL can start fresh: {fs:#?}"
        );
    }
}

/// A conversion keeps the labels: the safe prefix survives a DERIVE_CONVERT.
#[test]
fn convert_keeps_the_safe_position() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let s1 = b.local(S);
    b.concat_part(&mut p, v, s1, 1, "https://h/", true);
    let conv = b.local(S);
    b.derive(s1, conv, DeriveHow::DeriveConvert);
    let sk = p.extern_callee("navigate");
    b.call(Disp::Static, static_call(sk), false, &[conv], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let fs = findings(&p, &cat);
    assert_eq!(fs.len(), 1, "kept, marked: {fs:#?}");
    assert!(!fs[0].position_ok, "the conversion keeps the labels");
    assert!(!flow::cli::profile_keeps(&cat, &fs[0], "default"));
}
