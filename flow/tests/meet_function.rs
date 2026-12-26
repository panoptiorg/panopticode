//! The meet function of a finding: the function whose frame walk made it —
//! the function of the depth-0 hops of the route. Not the first function of
//! the program, and not always the handler.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[source]]
endpoint = "grpc"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;

/// The getter call sits below its caller; the result comes up and goes down
/// to the sink in `mid`. The meet function is `mid`, not the first function
/// of the program.
#[test]
fn the_meet_function_is_the_caller_where_the_parts_meet() {
    let mut p = Program::new();
    // function 0 of the program has no flow
    let first = p.declare("aaa");
    let mut ab = FuncBuilder::new(first, "aaa");
    let _x = ab.param(0, S);
    ab.finish(&mut p);

    let low = p.declare("low");
    let mut lb = FuncBuilder::new(low, "low");
    let src = p.extern_callee("src.Get");
    let v = lb.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let r = lb.ret(0, S);
    lb.copy(v, r);
    lb.finish(&mut p);

    let mid = p.declare("mid");
    let mut mb = FuncBuilder::new(mid, "mid");
    let x = mb
        .call(
            Disp::Static,
            static_call(Callee::Func(low)),
            false,
            &[],
            &[S],
        )
        .1[0];
    let _lw = p.extern_callee("low");
    let sk = p.extern_callee("sink.Do");
    mb.call(Disp::Static, static_call(sk), false, &[x], &[]);
    mb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    b.call(
        Disp::Static,
        static_call(Callee::Func(mid)),
        false,
        &[],
        &[],
    );
    b.finish(&mut p);
    let _ = main;
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(
        js[0].meet_function, "mid",
        "the caller where the source result and the sink meet: {js:#?}"
    );
    // the meet function is the function of the depth-0 hops
    for h in js[0].route.iter().filter(|h| h.depth == 0) {
        assert_eq!(h.function, js[0].meet_function, "{:#?}", js[0].route);
    }
    // it is not the first function of the program
    assert_ne!(js[0].meet_function, p.funcs[0].name);
}

/// An endpoint source: the meet function is the handler, even when the
/// handler is not the first function of the program.
#[test]
fn the_meet_function_of_an_endpoint_source_is_the_handler() {
    let mut p = Program::new();
    let first = p.declare("aaa");
    let mut ab = FuncBuilder::new(first, "aaa");
    let _x = ab.param(0, S);
    ab.finish(&mut p);

    let callee = p.declare("down");
    let mut db = FuncBuilder::new(callee, "down");
    let y = db.param(0, S);
    let sk = p.extern_callee("sink.Do");
    db.call(Disp::Static, static_call(sk), false, &[y], &[]);
    db.finish(&mut p);

    let handler = p.declare("handler");
    let mut b = FuncBuilder::new(handler, "handler");
    let req = b.param(0, S);
    b.endpoint("grpc", &[0]);
    b.call(
        Disp::Static,
        static_call(Callee::Func(callee)),
        false,
        &[req],
        &[],
    );
    b.finish(&mut p);
    let _ = handler;
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(
        js[0].meet_function, "handler",
        "the handler is where the endpoint parameter is read: {js:#?}"
    );
    for h in js[0].route.iter().filter(|h| h.depth == 0) {
        assert_eq!(h.function, js[0].meet_function, "{:#?}", js[0].route);
    }
    assert_ne!(js[0].meet_function, p.funcs[0].name);
}
