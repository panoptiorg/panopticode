//! The `remote_result` mark. A site the manifest states remote
//! (`Site.remote`, FACT_REMOTE_SITES) is a generated client stub: the
//! callee lives in another service. When no catalog row names the callee,
//! the typed default leaf runs there with its own guess kind
//! (`RemoteResult`), its own hop text (`remote: ...`) and the
//! `remote_result` mark on the route. A record leaves a profile only when
//! EVERY route carries the mark (the any-route-passes rule): `default`
//! drops it, `all` keeps it. An explicit catalog row on the callee still
//! wins: no guess, no mark. Without FACT_REMOTE_SITES nothing changes.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::{self};
use flow::solve::Solver;
use prost::Message as _;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 0
class = "log"
accepts = ["t"]
"#;

// The same catalog with a summary row on the remote callee: the row wins,
// no guess.
const CAT_SUMMARY: &str = r#"
kinds = ["t"]

[[class]]
name = "log"

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 0
class = "log"
accepts = ["t"]

[[summary]]
callee = "grpc.Client.Do"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"
"#;

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flow-remoteresult-{tag}-{}", std::process::id()));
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

/// One function `p.main`: the entry parameter (the graphql source) is the
/// request of a remote client call `grpc.Client.Do` (site 0, `remote`
/// sets `Site.remote`), the result of the call reaches the sink
/// `log.Printf`. With `two_routes` the parameter also reaches the same
/// sink argument directly (a second copy into the same node), so one
/// route crosses the remote call and one does not.
fn package(remote: bool, facts: Vec<i32>, two_routes: bool) -> proto::FlowPackage {
    let strings = vec![
        String::new(),
        "p.main".into(),
        "p/m.go".into(),
        "grpc.Client.Do".into(),
        "log.Printf".into(),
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
    // node 0: the entry parameter (the source, the request of the call);
    // node 1: the result of the remote call; node 2: the local the sink
    // reads; node 3: spare (the direct copy would write it, the sink arg
    // stays node 2 either way)
    f.nodes.push(proto::Node {
        kind: proto::NodeKind::NodeParam as i32,
        index: 0,
        ..Default::default()
    });
    f.nodes.push(proto::Node::default());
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
        callee: 3, // "grpc.Client.Do": bodyless, no catalog row
        args: vec![0],
        results: vec![1],
        remote,
        ..Default::default()
    });
    // the remote result reaches the sink local
    f.steps.push(proto::Step {
        from: 1,
        to: 2,
        op: proto::Op::Copy as i32,
        ..Default::default()
    });
    if two_routes {
        // the parameter reaches the same sink local directly
        f.steps.push(proto::Step {
            from: 0,
            to: 2,
            op: proto::Op::Copy as i32,
            ..Default::default()
        });
    }
    f.sites.push(proto::Site {
        cgf_site: 1,
        kind: proto::SiteKind::SiteCall as i32,
        dispatch: proto::Dispatch::Static as i32,
        callee: 4, // "log.Printf"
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

fn load(tag: &str, pkg: proto::FlowPackage) -> Program {
    let d = temp_dir(tag);
    std::fs::write(d.join("p.pb"), pkg.encode_to_vec()).unwrap();
    let p = flow::load::load(&d).expect("loads");
    let _ = std::fs::remove_dir_all(&d);
    p
}

/// Solve and serialise: the findings, and a catalog parsed against the
/// same program (for the profile view).
fn run(
    tag: &str,
    remote: bool,
    fact: bool,
    two_routes: bool,
    cat_src: &str,
) -> (Vec<flow::cli::JFinding>, Catalog) {
    run_with(tag, remote, fact, two_routes, cat_src, false)
}

fn run_with(
    tag: &str,
    remote: bool,
    fact: bool,
    two_routes: bool,
    cat_src: &str,
    silent: bool,
) -> (Vec<flow::cli::JFinding>, Catalog) {
    let mut facts: Vec<i32> = (1..=15).chain([26]).collect();
    if fact {
        facts.push(proto::FactKind::FactRemoteSites as i32);
    }
    let mut p = load(tag, package(remote, facts, two_routes));
    let cat = Catalog::parse(cat_src, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.silent_services = silent;
    s.solve_all();
    (flow::cli::findings_json(&p, &cat, &s.findings()), cat)
}

fn json(fs: &[flow::cli::JFinding]) -> String {
    serde_json::to_string_pretty(fs).expect("serialises")
}

/// A remote client call whose request carries a source and whose response
/// reaches a log sink: the finding carries `remote_result`, is out of the
/// default profile, kept by `all`. The marked route holds a Default hop
/// that carries both the callee and the site, and its text starts with
/// "remote: ".
#[test]
fn a_remote_default_leaf_marks_the_finding() {
    let (fs, cat) = run("remote-marked", true, true, false, CAT);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert_eq!(f.route_marks, vec!["remote_result".to_string()]);
    assert!(
        !f.value_types.iter().any(|v| v == "remote_result"),
        "value_types holds type labels, not mark names: {f:#?}"
    );
    assert!(
        !flow::cli::profile_keeps(&cat, f, "default"),
        "the default profile drops a remote_result-only finding"
    );
    assert!(flow::cli::profile_keeps(&cat, f, "all"), "all keeps it");
    let hop = f
        .route
        .iter()
        .find(|h| h.text.starts_with("remote: "))
        .expect("the route holds the remote hop");
    assert_eq!(hop.kind, "default", "the remote hop is a Default hop");
    assert_eq!(hop.site, Some(0), "the hop carries the site");
    assert_eq!(hop.callee_name.as_deref(), Some("grpc.Client.Do"));
    assert_eq!(hop.arg, 0);
    assert_eq!(hop.result, 0);
}

/// The same call with a catalog summary row on the callee: the row wins,
/// no guess, no mark, the default profile keeps the finding.
#[test]
fn a_catalog_row_wins_no_guess() {
    let (fs, cat) = run("remote-summary", true, true, false, CAT_SUMMARY);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "no mark under a catalog row: {f:#?}"
    );
    assert!(
        !f.route.iter().any(|h| h.text.starts_with("remote: ")),
        "no remote hop under a catalog row"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "default"),
        "the row wins, the default profile keeps the finding"
    );
}

/// The option `silent_services`: a remote call without a row gives nothing
/// back, also when the call is a sink itself. A summary row still counts,
/// and so does a route that does not cross the call.
#[test]
fn a_silent_service_gives_nothing_back() {
    let is_sink = format!(
        "{CAT}\n[[class]]\nname = \"rpc\"\n\n[[sink]]\ncallee = \"grpc.Client.Do\"\narg = 0\nclass = \"rpc\"\naccepts = [\"t\"]\n"
    );
    let count = |tag: &str, two: bool, cat: &str, silent: bool, class: &str| {
        let (fs, _) = run_with(tag, true, true, two, cat, silent);
        fs.iter().filter(|f| f.sink.class == class).count()
    };
    assert_eq!(count("silent", false, CAT, true, "log"), 0);
    assert_eq!(count("silent-sink-off", false, &is_sink, false, "log"), 1);
    assert_eq!(count("silent-sink", false, &is_sink, true, "log"), 0);
    assert_eq!(count("silent-sink", false, &is_sink, true, "rpc"), 1);
    assert_eq!(count("silent-row", false, CAT_SUMMARY, true, "log"), 1);
    assert_eq!(count("silent-two", true, CAT, true, "log"), 1);
}

/// `client.Get(request)` where the callee is the method of a service and the
/// frontend could not prove that no other code can run there. The sink reads
/// the client (`read_client`) or the answer.
fn call_of_a_client(name: &str, read_client: bool, silent: bool) -> usize {
    let facts = (1..=15)
        .chain([26, proto::FactKind::FactRemoteSites as i32])
        .collect();
    let mut pkg = package(false, facts, false);
    pkg.strings[3] = name.into();
    let f = &mut pkg.functions[0];
    let interface = proto::TypeClass::TypeInterface as i32;
    f.nodes.push(proto::Node {
        type_class: interface,
        ..Default::default()
    });
    f.sites[0].args = vec![4, 0];
    f.sites[0].has_receiver = true;
    if read_client {
        f.sites[1].args = vec![4];
    }
    f.nodes[0].type_class = proto::TypeClass::TypeStructPointer as i32;
    let mut p = load(
        &format!("client-{read_client}-{silent}-{}", name.len()),
        pkg,
    );
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.silent_services = silent;
    s.solve_all();
    s.findings().len()
}

/// The option `silent_services` is about the name of the callee: a method of
/// a service is another service also where the frontend did not mark the call.
/// The client does not keep the request.
#[test]
fn a_client_does_not_keep_a_request() {
    for read_client in [true, false] {
        assert_eq!(call_of_a_client("shop.Orders/Get", read_client, false), 1);
        assert_eq!(call_of_a_client("shop.Orders/Get", read_client, true), 0);
        // a function of a library, not a service
        assert_eq!(
            call_of_a_client("(example.com/shop.Orders).Get", read_client, true),
            1
        );
        assert_eq!(
            call_of_a_client("example.com/shop.Get", read_client, true),
            1
        );
    }
}

/// Two routes to one sink, one through the remote call and one direct:
/// the direct route is cheaper and wins the (state, mask) slot, so the
/// record stays in the default profile and its primary route holds no
/// remote hop.
#[test]
fn one_clean_route_keeps_the_record_in_default() {
    let (fs, cat) = run("remote-two-routes", true, true, true, CAT);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "one clean route: no mark on the record: {f:#?}"
    );
    assert!(
        !f.route.iter().any(|h| h.text.starts_with("remote: ")),
        "the primary route is the direct one"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "default"),
        "the record stays in the default profile"
    );
}

/// A non-remote call of the same shape: unchanged, the plain default.
#[test]
fn a_non_remote_call_is_unchanged() {
    let (fs, cat) = run("remote-absent", false, true, false, CAT);
    assert_eq!(fs.len(), 1, "{fs:#?}");
    let f = &fs[0];
    assert!(
        f.route_marks.is_empty(),
        "no mark on a non-remote call: {f:#?}"
    );
    assert!(
        !f.route.iter().any(|h| h.text.starts_with("remote: ")),
        "no remote hop on a non-remote call"
    );
    assert!(f.guesses.iter().all(|g| !g.starts_with("remote:")));
    // the plain typed default is still a guess (tier 2): the default view
    // shows tier 1 only, so the finding goes to `guessed`
    assert_eq!(f.tier, 2, "the typed default carries a guess: {f:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, f, "default"),
        "a tier-2 finding leaves the default profile"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "guessed"),
        "the tier-2 finding goes to the guessed profile"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "all"),
        "the tool view keeps it"
    );
}

/// `Site.remote` set in the proto but the manifest without
/// FACT_REMOTE_SITES: byte-equal to the non-remote run.
#[test]
fn without_the_fact_nothing_changes() {
    // the same temp dir tag: the tag names the package, and the byte
    // equality must not come from a name difference
    let (with_field, _) = run("remote-nofact", true, false, false, CAT);
    let (without_field, _) = run("remote-nofact", false, false, false, CAT);
    assert_eq!(json(&with_field), json(&without_field));
    assert!(
        with_field[0].route_marks.is_empty(),
        "no mark without the fact"
    );
}
