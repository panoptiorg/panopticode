//! A part of an object is a field of its own struct: with
//! `Limits::struct_paths` a pointer to a struct takes no field of another
//! struct and no captured variable.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::DeriveHow;
use flow::solve::Solver;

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

[[summary]]
callee = "lib.Fill"
from = "Arg(1)"
to = "ArgOut(0).title"
flow = "value"
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;
const L: Class = Class::TypeCollection;
const I: Class = Class::TypeInterface;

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

/// A new object of the type.
fn object(p: &mut Program, b: &mut FuncBuilder, of: &str) -> NodeId {
    let n = b.local(P);
    let t = p.type_id(of);
    b.typed(n, t)
}

/// The findings of the program: of the class "sql" and of the class "log".
fn count(p: &Program, on: bool) -> (usize, usize) {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    s.limits.struct_paths = on;
    s.solve_all();
    let fs = s.findings();
    let of = |class: &str| fs.iter().filter(|f| f.sink_class == class).count();
    (of("sql"), of("log"))
}

/// ```go
/// book, page := &Book{}, &Page{}
/// list := []any{book, page}
/// list[1].(*Page).title = src.Get()
/// t.Do(page)
/// f.Do(book)
/// ```
/// `of`: the type of the book.
fn two_objects_in_a_list(of: &str) -> Program {
    let mut p = Program::new();
    let title = p.field_def("app.Page", "title", "");
    p.field_def("app.Book", "name", "");
    p.field_def("other.Cover", "color", "");
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let (book, page) = (
        object(&mut p, &mut b, of),
        object(&mut p, &mut b, "app.Page"),
    );
    let list = b.local(L);
    b.store(book, Content::element(), list);
    b.store(page, Content::element(), list);
    let one = object(&mut p, &mut b, "app.Page");
    b.load(list, Content::element(), one);
    let secret = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
    b.store(secret, title, one);
    lib(&mut p, &mut b, "t.Do", &[page], &[]);
    lib(&mut p, &mut b, "f.Do", &[book], &[]);
    b.finish(&mut p);
    p
}

#[test]
fn a_struct_takes_no_field_of_another_struct() {
    let p = two_objects_in_a_list("app.Book");
    assert_eq!(
        count(&p, false),
        (1, 1),
        "without the types each object of the list can be the one"
    );
    assert_eq!(count(&p, true), (1, 0));
}

#[test]
fn two_objects_of_one_struct_stay_possible() {
    assert_eq!(count(&two_objects_in_a_list("app.Page"), true), (1, 1));
}

/// ```go
/// secret := src.Get()
/// rules := []any{lib.Required, func() { t.Do(secret) }}
/// rules[1].(func())()
/// f.Do(lib.Required)
/// ```
#[test]
fn a_struct_holds_no_captured_variable() {
    let mut p = Program::new();
    p.field_def("lib.Rule", "message", "");
    let lit = p.declare("app.main$1");
    let mut b = FuncBuilder::new(lit, "app.main$1");
    let v = b.capture_param(0, 0, S);
    lib(&mut p, &mut b, "t.Do", &[v], &[]);
    b.finish(&mut p);

    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let required = b.global(&mut p, "lib.Required", P);
    let t = p.type_id("lib.Rule");
    b.typed(required, t);
    let secret = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
    let (list, f, one) = (b.local(L), b.func_ref(lit), b.local(F));
    b.store(required, Content::element(), list);
    b.store(f, Content::element(), list);
    b.load(list, Content::element(), one);
    b.store(secret, Content::capture(0), one);
    b.call_value(one, &[], &[]);
    lib(&mut p, &mut b, "f.Do", &[required], &[]);
    b.finish(&mut p);
    let (off, on) = (count(&p, false), count(&p, true));
    assert_eq!((off.0, on.0), (1, 1), "the call of the closure is real");
    assert_eq!((off.1, on.1), (1, 0));
}

/// The library writes into an object of the program, and its card names a
/// field that the struct does not have: the value is somewhere in the object.
#[test]
fn a_library_can_write_a_part_that_the_program_does_not_know() {
    let mut p = Program::new();
    p.field_def("app.Book", "name", "");
    p.field_def("lib.Text", "title", "");
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let book = object(&mut p, &mut b, "app.Book");
    let secret = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
    lib(&mut p, &mut b, "lib.Fill", &[book, secret], &[]);
    lib(&mut p, &mut b, "t.Do", &[book], &[]);
    b.finish(&mut p);
    assert_eq!((count(&p, false), count(&p, true)), ((1, 0), (1, 0)));
}

/// ```go
/// func open() any { return &Page{title: src.Get()} }
/// ```
fn open_page(p: &mut Program) -> u32 {
    let title = p.field_def("app.Page", "title", "");
    let open = p.declare("app.open");
    let mut b = FuncBuilder::new(open, "app.open");
    let (page, out) = (object(p, &mut b, "app.Page"), b.ret(0, I));
    let secret = lib(p, &mut b, "src.Get", &[], &[S])[0];
    b.store(secret, title, page);
    b.copy(page, out);
    b.finish(p);
    open
}

/// ```go
/// x := open()
/// book, ok := x.(*Book)
/// if ok { f.Do(book) } else { t.Do(x) }
/// ```
#[test]
fn a_failed_type_test_keeps_the_object() {
    let mut p = Program::new();
    p.field_def("app.Book", "name", "");
    let open = open_page(&mut p);
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let x = b
        .call(
            Disp::Static,
            static_call(Callee::Func(open)),
            false,
            &[],
            &[I],
        )
        .1[0];
    let book = object(&mut p, &mut b, "app.Book");
    b.copy(x, book);
    b.same(x, book);
    lib(&mut p, &mut b, "f.Do", &[book], &[]);
    lib(&mut p, &mut b, "t.Do", &[x], &[]);
    b.finish(&mut p);
    assert_eq!(count(&p, false).0, 1);
    assert_eq!(count(&p, true).0, 1, "the object of x is no Book");
}

/// ```go
/// func cover(p *Page) *Cover { return (*Cover)(p) }
/// c := cover(&Page{title: src.Get()})
/// t.Do(c)
/// f.Do(*c)
/// ```
/// `is_named`: the program names a field of `Cover`. `is_unsafe`: the pointer
/// goes through an `unsafe.Pointer`. `many`: the pointers lead to lists.
fn converted(is_named: bool, is_unsafe: bool, many: bool) -> Program {
    let mut p = Program::new();
    let title = p.field_def("app.Page", "title", "");
    if is_named {
        p.field_def("app.Cover", "color", "");
    }
    let [page_type, cover_type] = ["app.Page", "app.Cover"].map(|t| p.type_id(t));
    let [pages_type, covers_type] = ["[]app.Page", "[]app.Cover"].map(|t| p.type_id(t));
    let (class, from, to) = if many {
        (Class::TypePointer, pages_type, covers_type)
    } else {
        (P, page_type, cover_type)
    };
    let cover = p.declare("app.cover");
    let mut b = FuncBuilder::new(cover, "app.cover");
    let (page, new, out) = (b.param(0, class), b.local(class), b.ret(0, class));
    b.typed(page, from);
    b.typed(new, to);
    b.typed(out, to);
    if is_unsafe {
        let raw = b.local(Class::TypeOpaque);
        let of = p.type_id("unsafe.Pointer");
        b.typed(raw, of);
        b.derive(page, raw, DeriveHow::DeriveConvert);
        b.derive(raw, new, DeriveHow::DeriveConvert);
    } else {
        b.copy(page, new);
    }
    b.copy(new, out);
    b.finish(&mut p);

    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let page = object(&mut p, &mut b, "app.Page");
    let secret = lib(&mut p, &mut b, "src.Get", &[], &[S])[0];
    b.store(secret, title, page);
    let pages = b.local(class);
    b.typed(pages, from);
    if many {
        let (value, list) = (b.local(Class::TypeStruct), b.local(L));
        b.typed(value, page_type);
        b.copy(page, value);
        b.store(value, Content::element(), list);
        b.store(list, Content::deref(), pages);
    } else {
        b.copy(page, pages);
    }
    let c = b
        .call(
            Disp::Static,
            static_call(Callee::Func(cover)),
            false,
            &[pages],
            &[class],
        )
        .1[0];
    b.typed(c, to);
    lib(&mut p, &mut b, "t.Do", &[c], &[]);
    let value = b.local(Class::TypeStruct);
    b.typed(value, cover_type);
    if many {
        let list = b.local(L);
        b.load(c, Content::deref(), list);
        b.load(list, Content::element(), value);
    } else {
        b.copy(c, value);
    }
    lib(&mut p, &mut b, "f.Do", &[value], &[]);
    b.finish(&mut p);
    p
}

#[test]
fn a_converted_pointer_leads_to_the_same_object() {
    for is_named in [true, false] {
        for (is_unsafe, many) in [(false, false), (true, false), (true, true)] {
            let p = converted(is_named, is_unsafe, many);
            assert_eq!(
                count(&p, true),
                (1, 1),
                "a named field {is_named}, unsafe {is_unsafe}, lists {many}"
            );
        }
    }
}
