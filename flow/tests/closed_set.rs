//! The closed-set mark. A value that can only hold one of a set of
//! constants or the zero value carries the label `closed_set`; the mark
//! rides the fact and joins like any label, and the classes that list
//! `closed_set` in their barrier types cut the finding (a mark in the raw
//! view, out of the default profile, kept by `all`). Two makers:
//!
//! - a copy under a constant-test guard (EQUALS, MAP_KEYS) whose outcome
//!   says the value holds one of the constants — the copy passes, and the
//!   value is marked from here on;
//! - an endpoint's closed part: a source row whose path starts with the
//!   closed part's path is marked; a flow of a larger part (the whole
//!   input, a parent struct) gets no mark.
//!
//! A closed call site (`Site.closed`, FACT_CLOSED_DISPATCH) states every
//! function the call can reach: with an empty target list it reaches no
//! function, and there is no extern fallback — no candidate, no flow, no
//! default. The checker accepts a route through a marked copy as a normal
//! step.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::{self, Outcome};
use flow::solve::Solver;
use prost::Message as _;

const S: Class = Class::TypeString;

/// The log family: `log` cuts a closed-set value, `log_data` (the same
/// sink rows) does not — the attacker still chooses which value moves.
const MARK_CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
barrier_types = ["closed_set"]

[[class]]
name = "log_data"
sinks_of = "log"
barrier_types = ["content_free"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 1
class = "log"
accepts = ["t"]

[[sink]]
callee = "log.Printf"
arg = 2
class = "log"
accepts = ["t"]
"#;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

fn by<'a>(js: &'a [flow::cli::JFinding], class: &str, arg: u32) -> &'a flow::cli::JFinding {
    js.iter()
        .find(|f| f.sink.class == class && f.sink.arg == arg)
        .unwrap_or_else(|| panic!("no finding for {class} arg {arg}: {js:#?}"))
}

/// One function: the source, two guarded copies into one log call
/// (arg 1 under an EQUALS test, arg 2 under a MAP_KEYS test).
fn build_guards(outcome: Outcome, negated: bool) -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // the EQUALS guard: the value is one of two constants
    let boolean = b.local(Class::TypeBool);
    let c0 = b.constant(&mut p, "A", S);
    let c1 = b.constant(&mut p, "B", S);
    let w1 = b.local(S);
    b.copy_test_guarded(v, w1, boolean, 0, outcome, negated, &[c0, c1]);
    // the MAP_KEYS guard: the value is one of the keys the map can hold
    // (no constants listed; the kind carries the meaning)
    let ok2 = b.local(Class::TypeBool);
    let w2 = b.local(S);
    b.copy_test_kind_guarded(
        v,
        w2,
        ok2,
        outcome,
        negated,
        proto::ConstTestKind::ConstTestMapKeys,
        &[],
    );
    let fmt = b.constant(&mut p, "%s %s", S);
    let logfn = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(logfn), false, &[fmt, w1, w2], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(MARK_CAT, &mut p).expect("catalog");
    (p, cat)
}

/// A copy under an EQUALS guard and one under a MAP_KEYS guard both pass,
/// and their values carry `closed_set`: the log finding is not plain (out
/// of the default view, kept by `all`), the log_data finding is plain (in
/// the default view). The route checker accepts both routes.
#[test]
fn a_guards_mark_the_value_closed_set() {
    let (p, cat) = build_guards(Outcome::True, false);
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 4, "two sink args, two classes: {js:#?}");
    for arg in [1u32, 2] {
        let logf = by(&js, "log", arg);
        assert!(
            logf.value_types.contains(&"closed_set".to_string()),
            "arg {arg} carries closed_set: {logf:#?}"
        );
        assert!(!logf.plain, "arg {arg} is not plain: {logf:#?}");
        assert!(
            !flow::cli::profile_keeps(&cat, logf, "default"),
            "the log class cuts the marked finding: {logf:#?}"
        );
        assert!(
            flow::cli::profile_keeps(&cat, logf, "all"),
            "`all` keeps the marked finding: {logf:#?}"
        );
        let dataf = by(&js, "log_data", arg);
        assert!(dataf.plain, "log_data still reports the value: {dataf:#?}");
        assert!(
            flow::cli::profile_keeps(&cat, dataf, "default"),
            "the log_data finding stays in the default view: {dataf:#?}"
        );
    }
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(rep.failures.is_empty(), "routes: {:?}", rep.failures);
    // the guarded copies carry the closed_set mark on the route itself:
    // the recompute gives the marks the record claims, no mismatch
    assert!(rep.mark_mismatches.is_empty(), "{:#?}", rep.mark_mismatches);
}

/// A guard whose outcome says the value is NONE of the constants passes
/// unlabeled: the finding is plain, in the default view.
#[test]
fn a_failing_guard_marked_nothing() {
    let (p, cat) = build_guards(Outcome::True, true);
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 4, "{js:#?}");
    for f in &js {
        assert!(f.plain, "{f:#?}");
        assert!(f.value_types.is_empty(), "{f:#?}");
        assert!(flow::cli::profile_keeps(&cat, f, "default"), "{f:#?}");
    }
}

/// A closed part of an endpoint parameter: the source rule whose path
/// starts with the closed part is marked; the rule on another part and the
/// whole-parameter rule are not.
#[test]
fn a_closed_endpoint_part_marks_its_source_rows() {
    const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
barrier_types = ["closed_set"]

[[class]]
name = "log_data"
sinks_of = "log"
barrier_types = ["content_free"]

[[source]]
endpoint = "graphql"
path = "Label"
kind = "t"

[[source]]
endpoint = "graphql"
path = "Name"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 1
class = "log"
accepts = ["t"]

[[sink]]
callee = "log.Printf"
arg = 2
class = "log"
accepts = ["t"]
"#;
    let mut p = Program::new();
    let main = p.declare("handler");
    let mut b = FuncBuilder::new(main, "handler");
    let input = b.param(0, Class::TypeStructPointer);
    let label = p.field("Label");
    let name = p.field("Name");
    b.endpoint_with_closed("graphql", &[0], &[(0, &[label])]);
    let l1 = b.local(S);
    b.load(input, label, l1); // the rule on .Label: the closed part
    let n1 = b.local(S);
    b.load(input, name, n1); // the rule on .Name: another part
    let fmt = b.constant(&mut p, "%s %s", S);
    let logfn = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(logfn), false, &[fmt, l1, n1], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    // two source rules on two sink args: Label (marked), Name (plain)
    assert_eq!(js.len(), 4, "2 sources x 2 classes: {js:#?}");
    for (arg, marked) in [(1u32, true), (2, false)] {
        let f = by(&js, "log", arg);
        assert_eq!(
            f.value_types.contains(&"closed_set".to_string()),
            marked,
            "arg {arg}: {f:#?}"
        );
        assert_eq!(!f.plain, marked, "arg {arg}: {f:#?}");
        if marked {
            assert!(
                !flow::cli::profile_keeps(&cat, f, "default"),
                "the log class cuts the marked finding: {f:#?}"
            );
            assert!(
                flow::cli::profile_keeps(&cat, f, "all"),
                "`all` keeps it: {f:#?}"
            );
        } else {
            assert!(
                flow::cli::profile_keeps(&cat, f, "default"),
                "arg {arg} stays in the default view: {f:#?}"
            );
        }
        let d = by(&js, "log_data", arg);
        assert!(d.plain, "log_data reports every part: {d:#?}");
        assert!(flow::cli::profile_keeps(&cat, d, "default"), "{d:#?}");
    }
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(rep.failures.is_empty(), "routes: {:?}", rep.failures);
    // the source rules on a closed part carry the mark at the seed: the
    // recompute gives the marks the record claims, no mismatch
    assert!(rep.mark_mismatches.is_empty(), "{:#?}", rep.mark_mismatches);
}

/// A source rule on the whole parameter (a larger part than the closed
/// leaf) gets no stamp: the finding is plain.
#[test]
fn the_whole_parameter_gets_no_closed_set() {
    const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
barrier_types = ["closed_set"]

[[class]]
name = "log_data"
sinks_of = "log"
barrier_types = ["content_free"]

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 1
class = "log"
accepts = ["t"]
"#;
    let mut p = Program::new();
    let main = p.declare("handler");
    let mut b = FuncBuilder::new(main, "handler");
    let input = b.param(0, Class::TypeStructPointer);
    let label = p.field("Label");
    b.endpoint_with_closed("graphql", &[0], &[(0, &[label])]);
    let w1 = b.local(S);
    b.copy(input, w1);
    let fmt = b.constant(&mut p, "%s", S);
    let logfn = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(logfn), false, &[fmt, w1], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "{js:#?}");
    for f in &js {
        assert!(f.plain, "the whole parameter is a larger part: {f:#?}");
        assert!(flow::cli::profile_keeps(&cat, f, "default"), "{f:#?}");
    }
}

/// One whole-parameter source (the real catalog shape), one parameter
/// with a closed part `.A` and an open part `.B`. Both parts logged in one
/// call (both stored into the one variadic slice of one sink argument):
/// the finding is not marked — the open part joins, and one plain route
/// keeps the finding plain. `.A` alone (another call) is marked. The whole
/// parameter logged (a third call) is a larger part: plain.
#[test]
fn an_open_part_joins_a_closed_one_and_keeps_the_finding_plain() {
    const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
barrier_types = ["closed_set"]

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 1
class = "log"
accepts = ["t"]
"#;
    let mut p = Program::new();
    let main = p.declare("handler");
    let mut b = FuncBuilder::new(main, "handler");
    let input = b.param(0, Class::TypeStructPointer);
    let a = p.field("A");
    let c = p.field("B");
    b.endpoint_with_closed("graphql", &[0], &[(0, &[a])]);
    let l1 = b.local(S);
    b.load(input, a, l1); // the closed part
    let n1 = b.local(S);
    b.load(input, c, n1); // the open part
                          // both parts into the one variadic slice, like
                          // `log.Printf("%s %s", in.A, in.B)`: one sink argument gets both
    let slice = b.local(S);
    b.store(l1, Content::element(), slice);
    b.store(n1, Content::element(), slice);
    let both = b.local(S);
    b.derive(slice, both, How::DeriveSlice);
    let whole = b.local(S);
    b.copy(input, whole); // the whole parameter: a larger part
    let fmt = b.constant(&mut p, "%s", S);
    let logfn = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(logfn), false, &[fmt, both], &[]);
    b.call(Disp::Static, static_call(logfn), false, &[fmt, l1], &[]);
    b.call(Disp::Static, static_call(logfn), false, &[fmt, whole], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    // The three calls share the stable key (the same source rule, sink
    // rule, class, argument, file, line and function): the records merge
    // into one, every route kept — the best as the primary, the others as
    // alternatives.
    assert_eq!(js.len(), 1, "{js:#?}");
    let f = &js[0];
    // A plain route is the primary, so the finding is in the default view.
    assert!(f.plain && f.value_types.is_empty(), "{f:#?}");
    assert!(
        flow::cli::profile_keeps(&cat, f, "default"),
        "the open part keeps the view: {f:#?}"
    );
    assert!(flow::cli::profile_keeps(&cat, f, "all"), "{f:#?}");
    // The routes: the joined slice and the whole parameter are plain, .A
    // alone has the mark.
    assert_eq!(f.alternatives.len(), 2, "{f:#?}");
    let marks: Vec<_> = f
        .alternatives
        .iter()
        .map(|a| (a.plain, a.value_types.join(",")))
        .collect();
    assert_eq!(
        marks,
        [(true, String::new()), (false, "closed_set".to_string())],
        "{f:#?}"
    );
    let texts =
        |route: &[flow::cli::JHop]| route.iter().map(|h| h.text.clone()).collect::<String>();
    let plain = [texts(&f.route), texts(&f.alternatives[0].route)];
    assert!(
        plain.iter().any(|t| t.contains("DeriveSlice")) && plain.iter().any(|t| t.contains("copy")),
        "{plain:?}"
    );
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(rep.failures.is_empty(), "routes: {:?}", rep.failures);
    assert!(
        rep.mark_mismatches.is_empty(),
        "each route has its own marks: {:#?}",
        rep.mark_mismatches
    );
}

// ---- closed dispatch: the loader resolves the candidates ----

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flow-closedset-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn manifest(facts: Vec<i32>) -> proto::Manifest {
    proto::Manifest {
        language: None,
        schema_version: 1,
        frontend: "test".into(),
        frontend_version: "0".into(),
        facts,
    }
}

/// A package with one function: the entry parameter flows into a call of
/// `mid.Step` (no targets), the result into a copy, and the copy into a
/// call of `sink.Do` (the extern fallback of its own site). `closed` sets
/// `Site.closed` of the mid.Step call; `facts` decides which fact kinds
/// the manifest states.
fn dispatch_package(closed: bool, facts: Vec<i32>) -> proto::FlowPackage {
    let strings = vec![
        String::new(),
        "p.main".into(),
        "p/m.go".into(),
        "mid.Step".into(),
        "sink.Do".into(),
        "graphql".into(),
    ];
    let mut f = proto::FlowFunction {
        iid: "0a".into(),
        symbol: 1,
        file: 2,
        line: 1,
        body: proto::BodyState::BodyAnalysed as i32,
        ..Default::default()
    };
    // node 0: the entry parameter (the source), node 1: the result of the
    // mid.Step call, node 2: the local the sink reads
    f.nodes.push(proto::Node {
        kind: proto::NodeKind::NodeParam as i32,
        index: 0,
        ..Default::default()
    });
    f.nodes.push(proto::Node::default());
    f.nodes.push(proto::Node::default());
    f.endpoints.push(proto::Endpoint {
        kind: 5, // "graphql"
        params: vec![0],
        ..Default::default()
    });
    f.sites.push(proto::Site {
        cgf_site: 0,
        kind: proto::SiteKind::SiteCall as i32,
        dispatch: proto::Dispatch::Static as i32,
        callee: 3, // "mid.Step": the extern fallback of an open site
        args: vec![0],
        results: vec![1],
        closed,
        ..Default::default()
    });
    f.steps.push(proto::Step {
        from: 1,
        to: 2,
        op: proto::Op::Copy as i32,
        ..Default::default()
    });
    f.sites.push(proto::Site {
        cgf_site: 1,
        kind: proto::SiteKind::SiteCall as i32,
        dispatch: proto::Dispatch::Static as i32,
        callee: 4, // "sink.Do"
        args: vec![2],
        ..Default::default()
    });
    proto::FlowPackage {
        manifest: Some(manifest(facts)),
        package: "p".into(),
        types: vec![String::new()],
        consts: vec![String::new()],
        strings,
        functions: vec![f],
        ..Default::default()
    }
}

const DISPATCH_CAT: &str = r#"
kinds = ["t"]

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["t"]
"#;

fn load_dispatch(tag: &str, pkg: proto::FlowPackage) -> Program {
    let d = temp_dir(tag);
    std::fs::write(d.join("p.pb"), pkg.encode_to_vec()).unwrap();
    let p = flow::load::load(&d).expect("loads");
    let _ = std::fs::remove_dir_all(&d);
    p
}

fn run_dispatch(tag: &str, closed: bool, facts: Vec<i32>) -> Vec<flow::cli::JFinding> {
    let mut p = load_dispatch(tag, dispatch_package(closed, facts));
    let cat = Catalog::parse(DISPATCH_CAT, &mut p).expect("catalog");
    findings(&p, &cat)
}

/// A closed site with no targets reaches no function: no candidate, no
/// flow, no finding. The same site not closed keeps the extern fallback
/// and the finding (tier 2, the bodyless default).
#[test]
fn a_closed_site_with_no_targets_makes_no_finding() {
    let all: Vec<i32> = (1..=15).chain([26]).collect();
    let open = run_dispatch("open-no-targets", false, all.clone());
    assert_eq!(open.len(), 1, "the extern fallback stands: {open:#?}");
    let closed = run_dispatch("closed-no-targets", true, all.clone());
    assert!(closed.is_empty(), "no candidate, no finding: {closed:#?}");
}

/// The same site closed, but with a target: the candidates are the
/// targets (the target is a function outside the Flow IR, so it
/// keeps the extern policy by symbol).
#[test]
fn a_closed_site_with_targets_is_unchanged() {
    let mut pkg = dispatch_package(true, (1..=15).chain([26]).collect());
    pkg.callees.push(proto::Callee::default()); // index 0 = no callee
    pkg.callees.push(proto::Callee {
        iid: String::new(),
        symbol: 3, // "mid.Step"
        receiver_type: 0,
    });
    pkg.functions[0].sites[0].targets.push(1);
    let mut p = load_dispatch("closed-with-targets", pkg);
    assert_eq!(p.funcs[0].sites[0].candidates.len(), 1, "one candidate");
    let cat = Catalog::parse(DISPATCH_CAT, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the target is the fallback: {js:#?}");
}

/// A manifest that states no FACT_CLOSED_DISPATCH keeps every site open,
/// even one whose `closed` is set: absent means "not stated".
#[test]
fn the_closed_dispatch_fact_gates_the_reading() {
    let no_fact = run_dispatch("fact-gate", true, (1..=15).collect());
    assert_eq!(no_fact.len(), 1, "the site stays open: {no_fact:#?}");
}

// ---- the closed-sources loader ----

/// A package whose manifest states FACT_CLOSED_SOURCES and whose endpoint
/// carries a closed part loads; the part comes through with its field
/// remapped into the program's table. A closed part for a parameter the
/// endpoint does not enter, and a path content outside the package's
/// tables, are load errors.
#[test]
fn a_closed_sources_package_loads() {
    let all: Vec<i32> = (1..=15).chain([25]).collect();
    let mut pkg = dispatch_package(false, all);
    let mut f = proto::FlowFunction {
        iid: "0b".into(),
        symbol: 1,
        file: 2,
        line: 2,
        body: proto::BodyState::BodyAnalysed as i32,
        ..Default::default()
    };
    f.nodes.push(proto::Node::default()); // 0: a CONST-less local
    f.endpoints.push(proto::Endpoint {
        kind: 5, // "graphql"
        params: vec![0],
        ..Default::default()
    });
    pkg.functions.push(f);
    // a field for the closed path: one field in the package's table
    pkg.fields.push(proto::FieldDef {
        owner_type: 0,
        r#type: 0,
        name: "Label".into(),
        wire: String::new(),
        loops: false,
    });
    let ep = pkg.functions.last_mut().unwrap();
    ep.endpoints[0].closed.push(proto::ClosedPath {
        param: 0,
        path: vec![proto::Content {
            c: Some(proto::content::C::Field(0)),
        }],
    });
    let p = load_dispatch("closed-sources-load", pkg.clone());
    let e = &p.funcs[1].endpoints[0];
    assert_eq!(e.closed.len(), 1, "{e:#?}");
    assert_eq!(e.closed[0].param, 0);
    assert_eq!(
        e.closed[0].path,
        vec![Content::field(0)],
        "the field is remapped"
    );

    // a closed part for a parameter the endpoint does not enter
    {
        let mut pkg = pkg.clone();
        pkg.functions.last_mut().unwrap().endpoints[0].closed[0].param = 3;
        let d = temp_dir("closed-bad-param");
        std::fs::write(d.join("p.pb"), pkg.encode_to_vec()).unwrap();
        let e = flow::load::load(&d).unwrap_err().to_string();
        let _ = std::fs::remove_dir_all(&d);
        assert!(
            e.contains("closed 0 names parameter 3") && e.contains("does not enter"),
            "{e}"
        );
    }

    // a closed path whose field is outside the package's field table
    {
        let mut pkg = pkg.clone();
        pkg.functions.last_mut().unwrap().endpoints[0].closed[0].path[0] = proto::Content {
            c: Some(proto::content::C::Field(9)),
        };
        let d = temp_dir("closed-bad-field");
        std::fs::write(d.join("p.pb"), pkg.encode_to_vec()).unwrap();
        let e = flow::load::load(&d).unwrap_err().to_string();
        let _ = std::fs::remove_dir_all(&d);
        assert!(e.contains("closed 0 path 0"), "{e}");
    }
}

/// A manifest without FACT_CLOSED_SOURCES states no closed parts, even
/// when the endpoint carries some.
#[test]
fn the_closed_sources_fact_gates_the_reading() {
    let mut pkg = dispatch_package(false, (1..=15).collect());
    let mut f = proto::FlowFunction {
        iid: "0b".into(),
        symbol: 1,
        file: 2,
        line: 2,
        body: proto::BodyState::BodyAnalysed as i32,
        ..Default::default()
    };
    f.endpoints.push(proto::Endpoint {
        kind: 5,
        params: vec![0],
        ..Default::default()
    });
    pkg.functions.push(f);
    pkg.functions.last_mut().unwrap().endpoints[0]
        .closed
        .push(proto::ClosedPath {
            param: 0,
            path: vec![],
        });
    let p = load_dispatch("closed-sources-gate", pkg);
    assert!(
        p.funcs[1].endpoints[0].closed.is_empty(),
        "the fact is absent: nothing is stated"
    );
}
