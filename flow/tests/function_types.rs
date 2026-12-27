//! A function can be at a place only when the type of the place leads to one.
//! The program tells which types do.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::function_types::FunctionTypes;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;
const V: Class = Class::TypeStruct;
const I: Class = Class::TypeInterface;
const F: Class = Class::TypeFunction;

/// A node with a type.
fn node(p: &mut Program, b: &mut FuncBuilder, (of, class): (&str, Class)) -> u32 {
    let n = b.local(class);
    let of = p.type_id(of);
    b.typed(n, of)
}

/// `_ = x.name`, where `x` is of the type `owner` and the field of the type `of`.
fn read(p: &mut Program, owner: &str, name: &str, of: (&str, Class)) -> Content {
    let c = p.field_def(owner, name, "");
    let id = p.declare(&format!("app.read({owner}.{name}:{})", of.0));
    let mut b = FuncBuilder::new(id, "read");
    let x = node(p, &mut b, (&format!("*{owner}"), P));
    let v = node(p, &mut b, of);
    b.load(x, c, v);
    b.finish(p);
    c
}

/// `var to T2 = from`
fn convert(p: &mut Program, from: (&str, Class), to: (&str, Class)) {
    let id = p.declare(&format!("app.convert({} to {})", from.0, to.0));
    let mut b = FuncBuilder::new(id, "convert");
    let (x, y) = (node(p, &mut b, from), node(p, &mut b, to));
    b.copy(x, y);
    b.finish(p);
}

/// `r := callee(args)`, a function of a library.
fn library(p: &mut Program, callee: &str, args: &[(&str, Class)], result: (&str, Class)) {
    let id = p.declare(&format!("app.call({callee})"));
    let mut b = FuncBuilder::new(id, "call");
    let args: Vec<u32> = args.iter().map(|a| node(p, &mut b, *a)).collect();
    let c = p.extern_callee(callee);
    let r = b
        .call(Disp::Static, static_call(c), false, &args, &[result.1])
        .1[0];
    let of = p.type_id(result.0);
    b.typed(r, of);
    b.finish(p);
}

/// Can a function be somewhere below the field?
fn below(p: &Program, c: Content) -> bool {
    FunctionTypes::new(p).below(&Path::from_items(&[c], true).0, || 0)
}

#[test]
fn a_struct_of_texts_holds_no_function() {
    let mut p = Program::new();
    let settings = read(&mut p, "app.Request", "settings", ("*app.Settings", P));
    let names = read(
        &mut p,
        "app.Settings",
        "names",
        ("[]app.Name", Class::TypeCollection),
    );
    read(&mut p, "app.Name", "text", ("string", S));
    assert!(!below(&p, settings) && !below(&p, names));
}

#[test]
fn a_function_is_found_through_pointers_lists_and_structs() {
    let mut p = Program::new();
    let server = read(&mut p, "app.Request", "server", ("*app.Server", P));
    let options = read(
        &mut p,
        "app.Server",
        "options",
        ("[]*app.Option", Class::TypeCollection),
    );
    let handler = read(&mut p, "app.Option", "handler", ("app.Handler", F));
    assert!(below(&p, server) && below(&p, options) && below(&p, handler));
}

/// What an interface holds is what the program puts there.
#[test]
fn an_interface_holds_the_types_that_are_converted_to_it() {
    let mut p = Program::new();
    let body = read(&mut p, "app.Request", "body", ("app.Body", I));
    convert(&mut p, ("*app.Text", P), ("app.Body", I));
    assert!(!below(&p, body));
    convert(&mut p, ("app.Handler", F), ("app.Body", I));
    assert!(below(&p, body));
}

/// `(*B)(a)` is the same object: its parts are read as parts of `B`.
#[test]
fn two_types_of_one_object_have_the_same_parts() {
    let mut p = Program::new();
    let raw = read(&mut p, "app.Request", "raw", ("*app.Raw", P));
    read(&mut p, "app.Raw", "name", ("string", S));
    read(&mut p, "app.Open", "handler", ("app.Handler", F));
    assert!(!below(&p, raw));
    convert(&mut p, ("*app.Raw", P), ("*app.Open", P));
    assert!(below(&p, raw));
}

/// The facts do not say what is in a type of a library. The functions of its
/// package can give it back. A function of another package cannot read it.
#[test]
fn a_type_of_a_library_gives_what_its_own_functions_return() {
    let mut p = Program::new();
    let at = read(&mut p, "app.Request", "at", ("time.Time", V));
    let of = read(&mut p, "app.Request", "of", ("*a.b/lib.Registry", P));
    library(
        &mut p,
        "(time.Time).Format",
        &[("time.Time", V), ("string", S)],
        ("string", S),
    );
    library(
        &mut p,
        "other.Find",
        &[("time.Time", V), ("*a.b/lib.Registry", P)],
        ("app.Handler", F),
    );
    assert!(!below(&p, at) && !below(&p, of));
    library(
        &mut p,
        "(*a.b/lib.Registry).Get",
        &[("*a.b/lib.Registry", P), ("string", S)],
        ("app.Handler", F),
    );
    assert!(!below(&p, at) && below(&p, of));
}

/// ```go
/// registry.Each(func(key string, value any) { ... })
/// ```
#[test]
fn a_type_of_a_library_gives_its_values_to_a_callback() {
    let mut p = Program::new();
    let of = read(&mut p, "app.Request", "of", ("*lib.Registry", P));
    convert(&mut p, ("app.Handler", F), ("any", I));
    let callback = ("func(key string, value any)", F);
    library(
        &mut p,
        "(*lib.Registry).Each",
        &[("*lib.Registry", P), callback],
        ("error", Class::TypeError),
    );
    assert!(below(&p, of));
}

/// The name of an instance has the types that are in it. `T` alone can be each
/// type: it says nothing about an instance.
#[test]
fn a_generic_type_holds_its_arguments() {
    let mut p = Program::new();
    let name = read(&mut p, "app.Request", "name", ("app.Box[string]", V));
    let call = read(&mut p, "app.Request", "call", ("app.Box[app.Handler]", V));
    read(&mut p, "app.Box[T]", "v", ("T", I));
    convert(&mut p, ("app.Handler", F), ("T", I));
    p.type_id("app.Handler");
    assert!(!below(&p, name) && below(&p, call));
    let open = p.type_id("T");
    assert!(FunctionTypes::new(&p).below(&Path::DEEP, || open));
}

#[test]
fn without_a_type_nothing_is_known() {
    let mut p = Program::new();
    let never_read = p.field_def("app.Request", "never", "");
    let captured = Content::capture(0);
    assert!(below(&p, never_read) && below(&p, captured));
    assert!(FunctionTypes::new(&p).below(&Path::DEEP, || 0));
}

/// ```go
/// func run(s *Settings) { s.handler() }
/// func Use(r *Request) {
///     for s := r.settings; s != nil; s = s.next {
///         run(s)
///     }
/// }
/// ```
/// The path in the loop grows until it is cut. The facts know the settings with
/// a function, or they know them with texts only. Does `Use` still ask its
/// caller for a function that is somewhere below `r.settings`?
fn asks_the_caller(with_function: bool, on: bool) -> bool {
    let mut p = Program::new();
    let settings = p.field_def("app.Request", "settings", "");
    let next = p.field_def("app.Settings", "next", "");
    let owner = if with_function {
        "app.Settings"
    } else {
        "app.Other"
    };
    let handler = p.field_def(owner, "handler", "");
    let run = p.declare("app.run");
    let mut b = FuncBuilder::new(run, "run");
    let o = b.param(0, P);
    let f = node(&mut p, &mut b, ("func()", F));
    b.load(o, handler, f);
    b.call_value(f, &[], &[]);
    b.finish(&mut p);

    let of = p.declare("app.Use");
    let mut b = FuncBuilder::new(of, "Use");
    let r = b.param(0, P);
    let s = node(&mut p, &mut b, ("*app.Settings", P));
    b.load(r, settings, s);
    b.load(s, next, s);
    b.call(
        Disp::Static,
        static_call(Callee::Func(run)),
        false,
        &[s],
        &[],
    );
    b.finish(&mut p);

    p.seal();
    let cat = Catalog::parse("kinds = [\"remote\"]", &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.function_types = on;
    s.solve_all();
    let rows = &s.summaries[of as usize].as_ref().expect("summary").rows;
    rows.iter()
        .any(|r| matches!(r.in_port, Port::Fn(_, place, _) if place.rest()))
}

#[test]
fn a_call_goes_to_the_callers_only_when_they_can_have_the_function() {
    assert!(asks_the_caller(false, false), "the test needs an open call");
    assert!(!asks_the_caller(false, true));
    assert!(asks_the_caller(true, true));
}
