//! A handler reads three fields of its request, two of them go into one sink. The list says one finding;
//! the by-field mode says which fields.
use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
endpoint = "grpc"
kind = "t"

[[source]]
callee = "(*Req).GetFilter"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Print"
arg = 0
class = "log"
"#;

fn rules(by_field: bool) -> Vec<String> {
    flow::ports::set(by_field);
    let mut p = Program::new();
    let (print, get) = (
        p.extern_callee("log.Print"),
        p.extern_callee("(*Req).GetFilter"),
    );
    let (name, filter, person, unused) = (
        p.field("Req#Name"),
        p.field("Req#Filter"),
        p.field("Filter#Person"),
        p.field("Req#Unused"),
    );
    let (state, page) = (p.field("Filter#State"), p.field("Filter#Page"));
    let f = p.declare("Handler");
    let mut b = FuncBuilder::new(f, "Handler");
    let req = b.param(0, Class::TypeStructPointer);
    let (a, x, c, d) = (
        b.local(Class::TypeString),
        b.local(Class::TypeStructPointer),
        b.local(Class::TypeString),
        b.local(Class::TypeString),
    );
    b.load(req, name, a);
    b.load(req, filter, x);
    b.load(x, person, c);
    b.load(req, unused, d);
    let text = b.local(Class::TypeString);
    b.copy(a, text);
    b.copy(c, text);
    b.call(Disp::Static, static_call(print), false, &[text], &[]);
    // the same with a getter: one call gives an object, and two fields of it are read
    let g = b
        .call(
            Disp::Static,
            static_call(get),
            false,
            &[req],
            &[Class::TypeStructPointer],
        )
        .1[0];
    let (s, n, line) = (
        b.local(Class::TypeString),
        b.local(Class::TypeString),
        b.local(Class::TypeString),
    );
    b.load(g, state, s);
    b.load(g, page, n);
    b.copy(s, line);
    b.copy(n, line);
    b.call(Disp::Static, static_call(print), false, &[line], &[]);
    b.endpoint("grpc", &[0]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let mut out: Vec<String> = flow::cli::findings_json(&p, &cat, &fs)
        .into_iter()
        .map(|j| format!("{} -> {}", j.source.rule, j.sink.class))
        .collect();
    out.sort();
    out
}

#[test]
fn one_finding_for_each_field() {
    let whole = rules(false);
    let by_field = rules(true);
    println!("{whole:#?}\n{by_field:#?}");
    assert!(whole.iter().all(|r| !r.contains('@')));
    let has = |a: &str| by_field.iter().any(|r| r.contains(a));
    assert!(has("Name") && has("Person"), "{by_field:#?}");
    assert!(
        has("GetFilter @") && has("State") && has("Page"),
        "{by_field:#?}"
    );
    assert!(!has("Unused"), "{by_field:#?}");
}
