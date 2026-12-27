//! The request of an entry point is outside data for the entry point. A
//! function of the program that calls it gives its own object.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
kinds = ["remote"]

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;

/// `log.Do(o.<field>)`
fn show(p: &mut Program, b: &mut FuncBuilder, o: NodeId, field: Content) {
    let x = b.local(S);
    b.load(o, field, x);
    let c = p.extern_callee("log.Do");
    b.call(Disp::Static, static_call(c), false, &[x], &[]);
}

/// ```go
/// func (s *server) Get(req *request) { req.title = req.name }
///
/// func main() { r := &request{}; get(r); log.Do(r.<shown>) }
/// ```
fn lines(shown: &str) -> usize {
    let mut p = Program::new();
    let (name, title) = (p.field("name"), p.field("title"));
    let get = p.declare("get");
    let mut b = FuncBuilder::new(get, "get");
    let req = b.param(0, P);
    b.endpoint("grpc", &[0]);
    let x = b.local(S);
    b.load(req, name, x);
    b.store(x, title, req);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let r = b.local(P);
    b.call(
        Disp::Static,
        static_call(Callee::Func(get)),
        false,
        &[r],
        &[],
    );
    let field = p.field(shown);
    show(&mut p, &mut b, r, field);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    s.solve_all();
    let found = s.findings();
    let checked = flow::check::check_routes(&p, &cat, &flow::cli::findings_json(&p, &cat, &found));
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    found.len()
}

#[test]
fn the_request_does_not_go_back_to_the_caller() {
    assert_eq!(lines("name"), 0);
}

#[test]
fn what_the_entry_point_writes_does() {
    assert_eq!(lines("title"), 1);
}
