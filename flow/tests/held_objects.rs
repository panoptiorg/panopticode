//! A write into an object that another variable holds: through a struct
//! value, a closure, a context, a library call that gives a second name to
//! an object, and a callback of a callback. Each program has a flow that
//! happens (into `t.Do`) and a flow that cannot happen (into `f.Do`).

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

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
callee = "lib.Around"
from = "Arg(0)"
to = "Return(0)"
flow = "same"

[[summary]]
callee = "lib.Clone"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "lib.Write"
from = "Arg(1)"
to = "ArgOut(0)"
flow = "taint"

[[summary]]
callee = "lib.Put"
from = "Arg(1)"
to = "ArgOut(0).[]"
flow = "value"

[[summary]]
callee = "lib.First"
from = "Arg(0).[]"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "lib.With"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "lib.With"
from = "Arg(2)"
to = "Return(0).{Arg(1)}"
flow = "value"

[[summary]]
callee = "lib.Value"
from = "Arg(0).{Arg(1)}"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "lib.Give"
from = "Arg(0)"
to = "Arg(1).Parameter(0)"
flow = "value"

[[summary]]
callee = "(lib.I).Do"
from = "Arg(1)"
to = "Arg(0).Parameter(0)"
flow = "value"
"#;

const S: Class = Class::TypeString;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;
const V: Class = Class::TypeStruct;
const C: Class = Class::TypeContext;
const M: Class = Class::TypeMap;

fn solve_with(p: &Program, set: impl Fn(&mut flow::solve::Limits)) -> Vec<Finding> {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    set(&mut s.limits);
    s.solve_all();
    s.findings()
}

/// One sure finding at the sink of the flow that happens, and none at the
/// other sink.
fn check(p: &Program) {
    let fs = solve_with(p, |_| {});
    let tiers = |class: &str| {
        fs.iter()
            .filter(|f| f.sink_class == class)
            .map(|f| f.tier)
            .collect::<Vec<u8>>()
    };
    assert_eq!(tiers("sql"), vec![1], "{fs:#?}");
    assert!(tiers("log").is_empty(), "{fs:#?}");
}

fn source(p: &mut Program, b: &mut FuncBuilder) -> NodeId {
    lib(p, b, "src.Get", &[], &[S])[0]
}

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

/// `t.Do(a.s); f.Do(c.s)`
fn read_both(p: &mut Program, b: &mut FuncBuilder, a: NodeId, c: NodeId, s: Content) {
    for (name, from) in [("t.Do", a), ("f.Do", c)] {
        let x = b.local(S);
        b.load(from, s, x);
        lib(p, b, name, &[x], &[]);
    }
}

/// `func set(b *box) { b.s = src.Get() }`
fn setter(p: &mut Program) -> u32 {
    let id = p.declare("set");
    let s = p.field("s");
    let mut b = FuncBuilder::new(id, "set");
    let to = b.param(0, P);
    let v = source(p, &mut b);
    b.store(v, s, to);
    b.finish(p);
    id
}

/// `m["k"] = holder{b}; h := m["k"]; h.p.s = src.Get()`: a struct value
/// that comes out of a map holds the pointer that went in.
#[test]
fn a_write_through_a_struct_from_a_map_reaches_the_object() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let (held, s) = (p.field("p"), p.field("s"));
    let (a, c) = (b.local(P), b.local(P));
    let (m, n) = (b.local(M), b.local(M));
    for (obj, map) in [(a, m), (c, n)] {
        let h = b.local(V);
        b.store(obj, held, h);
        b.store(h, Content::map_value(), map);
    }
    let h = b.local(V);
    b.load(m, Content::map_value(), h);
    let t = b.local(P);
    b.load(h, held, t);
    let v = source(&mut p, &mut b);
    b.store(v, s, t);
    read_both(&mut p, &mut b, a, c, s);
    b.finish(&mut p);
    check(&p);
}

/// `h.f = func() { set(x) }; g := h.f; g()`: the closure that comes out of a
/// field writes into the object that it captured.
#[test]
fn a_write_through_a_closure_from_a_field_reaches_the_object() {
    let mut p = Program::new();
    let set = setter(&mut p);
    let lit = p.declare("lit");
    let mut b = FuncBuilder::new(lit, "lit");
    let x = b.capture_param(0, 0, P);
    call(&mut b, set, &[x], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let (f, s) = (p.field("f"), p.field("s"));
    let (a, c, h) = (b.local(P), b.local(P), b.local(P));
    let fv = b.func_ref(lit);
    b.store(a, Content::capture(0), fv);
    b.store(fv, f, h);
    let g = b.local(F);
    b.load(h, f, g);
    b.call_value(g, &[], &[]);
    read_both(&mut p, &mut b, a, c, s);
    b.finish(&mut p);
    check(&p);
}

/// `func put(h holder) { h.p.s = src.Get(); h.s = src.Get() }`: the function
/// has its own copy of the struct. The caller sees the write behind the
/// pointer and not the write into the copy.
#[test]
fn a_struct_parameter_is_a_copy_and_the_object_behind_it_is_not() {
    let mut p = Program::new();
    let (held, s) = (p.field("p"), p.field("s"));
    let put = p.declare("put");
    let mut b = FuncBuilder::new(put, "put");
    let h = b.param(0, V);
    let t = b.local(P);
    b.load(h, held, t);
    let v = source(&mut p, &mut b);
    b.store(v, s, t);
    let w = source(&mut p, &mut b);
    b.store(w, s, h);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let (a, h) = (b.local(P), b.local(V));
    b.store(a, held, h);
    call(&mut b, put, &[h], &[]);
    read_both(&mut p, &mut b, a, h, s);
    b.finish(&mut p);
    check(&p);
}

/// `w := lib.Around(buf); lib.Write(w, src.Get())`: the row says that the
/// two are one object, so the text is in `buf`. A clone is another object.
#[test]
fn a_row_can_say_that_the_result_is_the_argument_itself() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    for (wrap, read) in [("lib.Around", "t.Do"), ("lib.Clone", "f.Do")] {
        let buf = b.local(P);
        let w = lib(&mut p, &mut b, wrap, &[buf], &[P])[0];
        let v = source(&mut p, &mut b);
        lib(&mut p, &mut b, "lib.Write", &[w, v], &[]);
        lib(&mut p, &mut b, read, &[buf], &[]);
    }
    b.finish(&mut p);
    check(&p);
}

/// `lib.Put(list, b); x := lib.First(list); x.s = src.Get()`: a library
/// container holds the object itself.
#[test]
fn a_library_container_holds_the_object_itself() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let s = p.field("s");
    let (a, c, l, k) = (b.local(P), b.local(P), b.local(P), b.local(P));
    lib(&mut p, &mut b, "lib.Put", &[l, a], &[]);
    lib(&mut p, &mut b, "lib.Put", &[k, c], &[]);
    let x = lib(&mut p, &mut b, "lib.First", &[l], &[P])[0];
    let v = source(&mut p, &mut b);
    b.store(v, s, x);
    read_both(&mut p, &mut b, a, c, s);
    b.finish(&mut p);
    check(&p);
}

/// `func put(ctx) { set(lib.Value(ctx, "k")) }`: no function changes a
/// context, but an object that the context holds is the caller's object.
#[test]
fn a_write_into_an_object_of_the_context_reaches_the_caller() {
    let mut p = Program::new();
    let set = setter(&mut p);
    let s = p.field("s");
    let put = p.declare("put");
    let mut b = FuncBuilder::new(put, "put");
    let ctx = b.param(0, C);
    let k = b.constant(&mut p, "k", S);
    let x = lib(&mut p, &mut b, "lib.Value", &[ctx, k], &[P])[0];
    call(&mut b, set, &[x], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let (a, c, empty) = (b.local(P), b.local(P), b.local(C));
    let k = b.constant(&mut p, "k", S);
    let other = b.constant(&mut p, "other", S);
    let one = lib(&mut p, &mut b, "lib.With", &[empty, k, a], &[C])[0];
    let two = lib(&mut p, &mut b, "lib.With", &[one, other, c], &[C])[0];
    call(&mut b, put, &[two], &[]);
    read_both(&mut p, &mut b, a, c, s);
    b.finish(&mut p);
    check(&p);
}

/// `func last(seq) string { var x string; seq(func(v string) { x = v });
/// return x }`: the function that the caller gives runs the literal, and
/// the literal writes into the variable of `last`.
#[test]
fn a_callback_of_a_callback_writes_into_the_variable_of_its_maker() {
    let mut p = Program::new();
    let lit = p.declare("lit");
    let mut b = FuncBuilder::new(lit, "lit");
    let v = b.param(0, S);
    let x = b.capture_param(1, 0, P);
    b.store(v, Content::deref(), x);
    b.finish(&mut p);

    let last = p.declare("last");
    let mut b = FuncBuilder::new(last, "last");
    let seq = b.param(0, F);
    let x = b.local(P);
    let fv = b.func_ref(lit);
    b.store(x, Content::capture(0), fv);
    b.call_value(seq, &[fv], &[]);
    let r = b.ret(0, S);
    b.load(x, Content::deref(), r);
    b.finish(&mut p);

    // func dirty(yield) { yield(src.Get()) }, func clean(yield) { yield("c") }
    let mut seqs = Vec::new();
    for name in ["dirty", "clean"] {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        let yield_ = b.param(0, F);
        let v = if name == "dirty" {
            source(&mut p, &mut b)
        } else {
            b.constant(&mut p, "c", S)
        };
        b.call_value(yield_, &[v], &[]);
        b.finish(&mut p);
        seqs.push(id);
    }

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    for (seq, read) in seqs.into_iter().zip(["t.Do", "f.Do"]) {
        let fv = b.func_ref(seq);
        let r = call(&mut b, last, &[fv], &[S])[0];
        lib(&mut p, &mut b, read, &[r], &[]);
    }
    b.finish(&mut p);
    check(&p);
}

/// `func(v) { t.Do(v) }`
fn logger(p: &mut Program) -> u32 {
    let id = p.declare("logger");
    let mut b = FuncBuilder::new(id, "logger");
    let v = b.param(0, S);
    lib(p, &mut b, "t.Do", &[v], &[]);
    b.finish(p);
    id
}

/// A function type with a method: the interface call `i.Do(v)` runs the
/// function in `i`. The row on the interface method is about the call and
/// does not replace the body of that function.
#[test]
fn a_row_on_an_interface_method_can_call_the_function_in_the_interface() {
    let mut p = Program::new();
    let logger = logger(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let fv = b.func_ref(logger);
    let v = source(&mut p, &mut b);
    let c = p.extern_callee("(lib.I).Do");
    let (site, _) = b.call(Disp::Interface, static_call(c), true, &[fv, v], &[]);
    b.set_interface_method(site, "(lib.I).Do");
    b.finish(&mut p);
    check(&p);
}

/// `func wrap(f) { lib.Give(src.Get(), f) }`: the row gives data to the
/// function and says nothing about its result. The caller of `wrap` still
/// learns that the function is called.
#[test]
fn a_wrapper_of_a_library_call_runs_the_function_of_its_caller() {
    let mut p = Program::new();
    let logger = logger(&mut p);
    let wrap = p.declare("wrap");
    let mut b = FuncBuilder::new(wrap, "wrap");
    let f = b.param(0, F);
    let v = source(&mut p, &mut b);
    lib(&mut p, &mut b, "lib.Give", &[v, f], &[]);
    b.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let fv = b.func_ref(logger);
    call(&mut b, wrap, &[fv], &[]);
    b.finish(&mut p);
    check(&p);
}

/// A route that has its source and its sink stays in the summary of the
/// function where it arises. The findings are the same.
#[test]
fn a_complete_route_does_not_need_the_callers() {
    let mut p = Program::new();
    let logger = logger(&mut p);
    let mut below = logger;
    for name in ["leak", "mid", "top"] {
        let id = p.declare(name);
        let mut b = FuncBuilder::new(id, name);
        if name == "leak" {
            let v = source(&mut p, &mut b);
            call(&mut b, below, &[v], &[]);
        } else {
            call(&mut b, below, &[], &[]);
        }
        b.finish(&mut p);
        below = id;
    }
    let of = |on: bool| {
        let fs = solve_with(&p, |l| l.complete_rows_once = on);
        fs.iter()
            .map(|f| (f.source_site, f.sink_site, f.tier))
            .collect::<Vec<_>>()
    };
    assert_eq!(of(true).len(), 1);
    assert_eq!(of(true), of(false));
}
