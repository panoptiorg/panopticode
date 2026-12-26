//! The closures of several functions in one place: a call of one closure
//! reads only the variables that this closure captured.

use flow::algebra::*;
use flow::captures;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{content_token, Solver};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "t.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "f.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;
const L: Class = Class::TypeCollection;

fn lib(
    p: &mut Program,
    b: &mut FuncBuilder,
    name: &str,
    args: &[NodeId],
    results: &[Class],
) -> Vec<NodeId> {
    let c = p.extern_callee(name);
    b.call(Disp::Static, static_call(c), false, args, results).1
}

fn call(b: &mut FuncBuilder, f: u32, args: &[NodeId], results: &[Class]) -> Vec<NodeId> {
    b.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        args,
        results,
    )
    .1
}

/// `func <name>(v string) option { return func(c *client) { c.<field> = v } }`
fn option(p: &mut Program, name: &str, field: Content) -> u32 {
    let lit = p.declare(&format!("{name}$1"));
    let mut b = FuncBuilder::new(lit, &format!("{name}$1"));
    let (c, v) = (b.param(0, P), b.capture_param(1, 0, S));
    b.store(v, field, c);
    b.finish(p);

    let with = p.declare(name);
    let mut b = FuncBuilder::new(with, name);
    let v = b.param(0, S);
    let f = b.func_ref(lit);
    b.store(v, Content::capture(0), f);
    let r = b.ret(0, F);
    b.copy(f, r);
    b.finish(p);
    with
}

/// ```go
/// func newClient(opts []option) *client {
///     c := &client{}
///     for _, o := range opts { o(c) }
///     return c
/// }
///
/// c := newClient([]option{withName(src.Get()), withLevel("info")})
/// t.Do(c.name)
/// f.Do(c.level)
/// ```
fn two_options() -> Program {
    let mut p = Program::new();
    let (name, level) = (p.field("name"), p.field("level"));
    let with_name = option(&mut p, "withName", name);
    let with_level = option(&mut p, "withLevel", level);

    let new = p.declare("newClient");
    let mut b = FuncBuilder::new(new, "newClient");
    let opts = b.param(0, L);
    let (c, o, r) = (b.local(P), b.local(F), b.ret(0, P));
    b.load(opts, Content::element(), o);
    b.call_value(o, &[c], &[]);
    b.copy(c, r);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let list = b.local(L);
    let secret = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
    let info = b.constant(&mut p, "info", S);
    for (with, v) in [(with_name, secret), (with_level, info)] {
        let o = call(&mut b, with, &[v], &[F])[0];
        b.store(o, Content::element(), list);
    }
    let c = call(&mut b, new, &[list], &[P])[0];
    for (sink, field) in [("t.Do", name), ("f.Do", level)] {
        let x = b.local(S);
        b.load(c, field, x);
        lib(&mut p, &mut b, sink, &[x], &[]);
    }
    b.finish(&mut p);
    p
}

/// The number of findings of the class.
fn count(p: &Program, own: bool, class: &str) -> usize {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    if own {
        captures::number(&mut p);
    }
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    s.solve_all();
    let found = s.findings();
    let checked = flow::check::check_routes(&p, &cat, &flow::cli::findings_json(&p, &cat, &found));
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    found.iter().filter(|f| f.sink_class == class).count()
}

#[test]
fn an_option_does_not_read_the_variable_of_another_option() {
    let p = two_options();
    assert_eq!(
        (count(&p, false, "sql"), count(&p, false, "log")),
        (1, 1),
        "one place for both"
    );
    assert_eq!(
        (count(&p, true, "sql"), count(&p, true, "log")),
        (1, 0),
        "a place for each"
    );
}

/// `v := ""; f := func() { v = src.Get() }; g := func() {}; run(f, g); t.Do(v)`:
/// the write of a closure reaches the variable that it captured.
#[test]
fn a_write_reaches_the_variable_of_its_own_closure() {
    let mut p = Program::new();
    let mut closures = Vec::new();
    for name in ["writes", "reads"] {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        let v = b.capture_param(0, 0, P);
        if name == "writes" {
            let x = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
            b.store(x, Content::deref(), v);
        }
        b.finish(&mut p);
        closures.push(id);
    }
    let run = p.declare("run");
    let mut b = FuncBuilder::new(run, "run");
    let list = b.param(0, L);
    let f = b.local(F);
    b.load(list, Content::element(), f);
    b.call_value(f, &[], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let list = b.local(L);
    let cells = [b.local(P), b.local(P)];
    for (id, cell) in closures.iter().zip(cells) {
        let f = b.func_ref(*id);
        b.store(cell, Content::capture(0), f);
        b.store(f, Content::element(), list);
    }
    call(&mut b, run, &[list], &[]);
    for (sink, cell) in ["t.Do", "f.Do"].into_iter().zip(cells) {
        let x = b.local(S);
        b.load(cell, Content::deref(), x);
        lib(&mut p, &mut b, sink, &[x], &[]);
    }
    b.finish(&mut p);
    assert_eq!((count(&p, true, "sql"), count(&p, true, "log")), (1, 0));
}

/// The text of a place names the function, and the text gives the place back.
/// Two functions with one name are two functions.
#[test]
fn the_text_of_a_place() {
    let mut p = Program::new();
    for (name, n) in [("a.f$1", 2), ("a.g", 0), ("a.f$1", 1)] {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        (0..n).for_each(|k| {
            b.capture_param(0, k, S);
        });
        b.finish(&mut p);
    }
    p.seal();
    assert_eq!(content_token(&p, &p.captures.place(2, 0)), "cap0");
    captures::number(&mut p);
    let texts = [(0, 1, "cap1@a.f$1"), (2, 0, "cap0~1@a.f$1")];
    for (g, k, text) in texts {
        let c = p.captures.place(g, k);
        assert_eq!(p.captures.token(&p, c, str::to_string), text);
        assert_eq!(p.captures.parse(&p, &text[3..]), Some(c));
        assert_eq!(p.captures.variable(c), (Some(g), k));
        assert!(
            !content_token(&p, &c).contains('.'),
            "a point parts the places of a path"
        );
    }
    // a function that is not there, or a variable that it does not have
    for text in ["0@a.h", "2@a.f$1", "0@a.g", "0~2@a.f$1"] {
        assert_eq!(p.captures.parse(&p, text), None, "{text}");
    }
    // a closure of a function without a body
    let c = p.captures.parse(&p, "4").unwrap();
    assert_eq!(p.captures.variable(c), (None, 4));
}
