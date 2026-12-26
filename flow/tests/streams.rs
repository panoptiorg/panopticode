//! Streams of messages: a function that serves other programs reads its requests from a stream, and a call sends a
//! message to another service or gives one back.
//!
//! The steps of the function state such a call in full (`SiteInfo::stated`): a message that comes in is read from a
//! field of the stream, a message that goes out is an element of it. The rows of the catalog say the rest.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{add_row_only_candidates, Solver};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kinds = ["remote"]

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;
const I: Class = Class::TypeInterface;

/// `log.Do(o.<field>)`
fn log(p: &mut Program, b: &mut FuncBuilder, o: NodeId, field: Content) {
    let x = b.local(S);
    b.load(o, field, x);
    let c = p.extern_callee("log.Do");
    b.call(Disp::Static, static_call(c), false, &[x], &[]);
}

/// A call of a method of a stream that the steps state in full.
fn stated(b: &mut FuncBuilder, name: &str, args: &[NodeId], results: &[Class]) -> Vec<NodeId> {
    let (site, results) = b.call(Disp::Interface, Vec::new(), true, args, results);
    b.set_interface_method(site, name);
    b.site_stated(site);
    results
}

/// The findings as (source with the path below the request, number of guesses), after the checker took their routes.
fn findings(mut p: Program, rows: &str) -> Vec<(String, usize)> {
    static BY_FIELD: std::sync::Once = std::sync::Once::new();
    BY_FIELD.call_once(|| flow::ports::set(true));
    p.seal();
    let cat = Catalog::parse(&format!("{CAT}{rows}"), &mut p).expect("catalog");
    let _ = add_row_only_candidates(&mut p, &cat);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    s.solve_all();
    let found = flow::cli::findings_json(&p, &cat, &s.findings());
    let checked = flow::check::check_routes(&p, &cat, &found);
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    let show = |f: &flow::cli::JFinding| (f.source.rule.clone(), f.guesses.len());
    found.iter().map(show).collect()
}

/// ```go
/// func (s *server) Import(stream Stream) { m := stream.Recv(); log.Do(m.name) }
/// ```
#[test]
fn a_route_starts_at_the_message_and_not_at_the_stream() {
    let mut p = Program::new();
    let (received, name) = (p.field("stream.Recv"), p.field("name"));
    let import = p.declare("Import");
    let mut b = FuncBuilder::new(import, "Import");
    let stream = b.param(0, I);
    b.endpoint("grpc", &[0]);
    b.request_part(0, &[received]);
    let m = stated(&mut b, "(pkg.Stream).Recv", &[stream], &[P])[0];
    b.load(stream, received, m);
    log(&mut p, &mut b, m, name);
    b.finish(&mut p);
    assert_eq!(
        findings(p, ""),
        [("endpoint grpc @ fname.*".to_string(), 0)]
    );
}

/// ```go
/// func f() {
///     stream := open()
///     stream.Send(&message{name: src.Get()})
///     m := stream.Recv()
///     log.Do(m.<shown>)
/// }
/// ```
fn client(shown: &str, rows: &str) -> usize {
    let mut p = Program::new();
    let received = p.field("stream.Recv");
    let (name, shown) = (p.field("name"), p.field(shown));
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let open = p.extern_callee("pkg.open");
    let stream = b.call(Disp::Static, static_call(open), false, &[], &[I]).1[0];
    let get = p.extern_callee("src.Get");
    let text = b.call(Disp::Static, static_call(get), false, &[], &[S]).1[0];
    let sent = b.local(P);
    b.store(text, name, sent);
    stated(
        &mut b,
        "(pkg.Stream).Send to /pkg.Service/Chat",
        &[stream, sent],
        &[],
    );
    b.store(sent, Content::element(), stream);
    let m = stated(&mut b, "(pkg.Stream).Recv", &[stream], &[P])[0];
    b.load(stream, received, m);
    log(&mut p, &mut b, m, shown);
    b.finish(&mut p);
    let found = findings(p, rows);
    assert!(found.iter().all(|(_, guesses)| *guesses == 0), "{found:?}");
    found.len()
}

#[test]
fn a_row_does_not_write_into_an_argument_before_the_call() {
    let row = "[[summary]]\ncallee = \"f\"\nfrom = \"Arg(1)\"\nto = \"Arg(0)\"\nflow = \"value\"\n";
    let error = Catalog::parse(&format!("{CAT}{row}"), &mut Program::new()).unwrap_err();
    assert!(error.contains("`ArgOut(n)`"), "{error}");
}

#[test]
fn an_answer_comes_back_only_as_the_rows_say() {
    let row = |method: &str| {
        format!(
            r#"
[[summary]]
callee = "(pkg.Stream).Send{method}"
from = "Arg(1).<name>"
to = "ArgOut(0).<stream.Recv>.<title>"
flow = "value"
"#
        )
    };
    assert_eq!(client("title", ""), 0);
    assert_eq!(client("title", &row(" to /pkg.Service/Chat")), 1);
    assert_eq!(client("name", &row(" to /pkg.Service/Chat")), 0);
    // a row for the stream of another method, and one for each stream
    assert_eq!(client("title", &row(" to /pkg.Service/Other")), 0);
    assert_eq!(client("title", &row("")), 1);
}
