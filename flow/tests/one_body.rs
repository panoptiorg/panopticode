//! Copies of one function of the source text: the ones with the same code
//! get one summary (`one_body::join_copies`), and the findings stay as they
//! are. Each program has a flow that happens (into `t.Do`) and a flow that
//! cannot happen (into `f.Do`).

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::one_body::{join_copies, join_fields, Joined};
use flow::solve::Solver;
use std::collections::BTreeSet;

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
const P: Class = Class::TypeStructPointer;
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

/// Put the function at a line of the source text.
fn place(p: &mut Program, f: u32, line: u32) {
    p.funcs[f as usize].file = "a.go".to_string();
    p.funcs[f as usize].line = line;
}

/// The sinks of the findings, with the tiers, and what the pass joined.
fn solve(p: &Program, join: bool) -> (Vec<(String, u8)>, Joined) {
    let mut p = p.clone();
    join_fields(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let joined = if join {
        join_copies(&mut p, &cat.named_types())
    } else {
        Joined::default()
    };
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.exact_callbacks = true;
    s.limits.object_writes = true;
    s.limits.typed_paths = true;
    s.solve_all();
    let mut found: Vec<_> = s
        .findings()
        .iter()
        .map(|f| (f.sink_class.clone(), f.tier))
        .collect();
    found.sort();
    (found, joined)
}

/// The findings are the one flow that happens, before and after the pass.
fn check(p: &Program, joined: Joined) {
    let real = vec![("sql".to_string(), 1)];
    assert_eq!(solve(p, false).0, real);
    assert_eq!(solve(p, true), (real, joined));
}

/// `func name(x) { return below(x) }`, or `return x` without `below`.
fn pass(p: &mut Program, name: &str, line: u32, below: Option<u32>) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let x = b.param(0, S);
    let r = b.ret(0, S);
    match below {
        None => b.copy(x, r),
        Some(g) => {
            let y = call(&mut b, g, &[x], &[S])[0];
            b.copy(y, r);
        }
    }
    b.finish(p);
    place(p, id, line);
    id
}

/// `func drop(x) { return "c" }`
fn drops(p: &mut Program, name: &str, line: u32) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    b.param(0, S);
    let c = b.constant(p, "c", S);
    let r = b.ret(0, S);
    b.copy(c, r);
    b.finish(p);
    place(p, id, line);
    id
}

/// `t.Do(one(src.Get())); f.Do(two("c")); g.Do(two(src.Get()))`, where the
/// last call goes to `f.Do` when `clean`.
fn main_with(p: &mut Program, one: u32, two: u32, clean: bool) {
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let v = lib(p, &mut b, "src.Get", &[], &[S])[0];
    let x = call(&mut b, one, &[v], &[S])[0];
    lib(p, &mut b, "t.Do", &[x], &[]);
    let c = b.constant(p, "c", S);
    let y = call(&mut b, two, &[c], &[S])[0];
    lib(p, &mut b, "f.Do", &[y], &[]);
    if clean {
        let z = call(&mut b, two, &[v], &[S])[0];
        lib(p, &mut b, "f.Do", &[z], &[]);
    }
    b.finish(p);
}

#[test]
fn instances_that_call_equal_instances_get_one_summary() {
    let mut p = Program::new();
    let a = pass(&mut p, "id[A]", 1, None);
    let b = pass(&mut p, "id[B]", 1, None);
    let one = pass(&mut p, "outer[A]", 2, Some(a));
    let two = pass(&mut p, "outer[B]", 2, Some(b));
    main_with(&mut p, one, two, false);
    check(&p, Joined { sets: 2, copies: 2 });
}

#[test]
fn copies_that_call_different_functions_stay_apart() {
    let mut p = Program::new();
    let a = pass(&mut p, "id", 1, None);
    let b = drops(&mut p, "drop", 2);
    let one = pass(&mut p, "outer", 3, Some(a));
    let two = pass(&mut p, "outer", 3, Some(b));
    main_with(&mut p, one, two, true);
    check(&p, Joined::default());
}

/// `func a(x) { b(x); return end(x) }`, `func b(x) { return a(x) }`
fn circle(p: &mut Program, end: u32) -> u32 {
    let a = p.declare("a");
    let b_ = p.declare("b");
    let mut b = FuncBuilder::new(a, "a");
    let x = b.param(0, S);
    let r = b.ret(0, S);
    call(&mut b, b_, &[x], &[S]);
    let y = call(&mut b, end, &[x], &[S])[0];
    b.copy(y, r);
    b.finish(p);
    let mut b = FuncBuilder::new(b_, "b");
    let x = b.param(0, S);
    let r = b.ret(0, S);
    let y = call(&mut b, a, &[x], &[S])[0];
    b.copy(y, r);
    b.finish(p);
    place(p, a, 3);
    place(p, b_, 4);
    b_
}

#[test]
fn copies_that_call_each_other_can_be_equal() {
    let mut p = Program::new();
    let id = pass(&mut p, "id", 1, None);
    let one = circle(&mut p, id);
    let two = circle(&mut p, id);
    main_with(&mut p, one, two, false);
    check(&p, Joined { sets: 2, copies: 2 });
}

#[test]
fn one_different_call_in_a_circle_keeps_all_of_it_apart() {
    let mut p = Program::new();
    let id = pass(&mut p, "id", 1, None);
    let drop = drops(&mut p, "drop", 2);
    let one = circle(&mut p, id);
    let two = circle(&mut p, drop);
    main_with(&mut p, one, two, true);
    check(&p, Joined::default());
}

/// `func get[T](b *Box[T]) string { return b.v }`: the field `v` has a name
/// for each list of type arguments. The copy that stays reads the field of
/// all callers.
#[test]
fn a_field_of_a_generic_type_is_one_field() {
    let mut p = Program::new();
    let mut gets = Vec::new();
    for arg in ["A", "B"] {
        let owner = format!("pkg.Box[{arg}]");
        let v = p.field_def(&owner, "v", "");
        let ty = p.type_id(&format!("*{owner}"));
        let name = format!("get[{arg}]");
        let id = p.declare(&name);
        let mut b = FuncBuilder::new(id, &name);
        let x = b.param(0, P);
        b.typed(x, ty);
        let r = b.ret(0, S);
        b.load(x, v, r);
        b.finish(&mut p);
        place(&mut p, id, 1);
        gets.push((id, v));
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    // the second instance gets the data, the first one stays
    for ((get, v), read) in gets.into_iter().zip(["f.Do", "t.Do"]) {
        let object = b.local(P);
        let text = match read {
            "t.Do" => lib(&mut p, &mut b, "src.Get", &[], &[S])[0],
            _ => b.constant(&mut p, "c", S),
        };
        b.store(text, v, object);
        let x = call(&mut b, get, &[object], &[S])[0];
        lib(&mut p, &mut b, read, &[x], &[]);
    }
    b.finish(&mut p);
    check(&p, Joined { sets: 1, copies: 1 });
}

/// `func run(r *X) string { var i Getter = r; return i.Get() }`: a copy for
/// each type of `r`. The call reaches the method of this type only.
fn runs(p: &mut Program, types: [&str; 2], methods: [u32; 2]) -> Vec<u32> {
    let known: Vec<Candidate> = types
        .iter()
        .zip(methods)
        .map(|(t, m)| Candidate {
            callee: Callee::Func(m),
            recv_type: p.type_id(t),
        })
        .collect();
    let mut out = Vec::new();
    for t in types {
        let id = p.declare("run");
        let mut b = FuncBuilder::new(id, "run");
        let r = b.param(0, P);
        let ty = p.type_id(t);
        b.typed(r, ty);
        let i = b.local(I);
        b.copy(r, i);
        let x = b.call(Disp::Interface, known.clone(), true, &[i], &[S]).1[0];
        let ret = b.ret(0, S);
        b.copy(x, ret);
        b.finish(p);
        place(p, id, 9);
        out.push(id);
    }
    out
}

/// `func (r) Get() string`, with the source or with a constant.
fn method(p: &mut Program, name: &str, line: u32, real: bool) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    b.receiver(P);
    let x = if real {
        lib(p, &mut b, "src.Get", &[], &[S])[0]
    } else {
        b.constant(p, "c", S)
    };
    let r = b.ret(0, S);
    b.copy(x, r);
    b.finish(p);
    place(p, id, line);
    id
}

#[test]
fn the_type_of_the_receiver_keeps_copies_apart_only_when_it_picks_the_method() {
    for same in [false, true] {
        let mut p = Program::new();
        let real = method(&mut p, "(*A).Get", 1, true);
        let clean = method(&mut p, "(*B).Get", 2, false);
        let runs = runs(
            &mut p,
            ["*A", "*B"],
            if same { [real, real] } else { [real, clean] },
        );
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        for (run, read) in runs.into_iter().zip(["t.Do", "f.Do"]) {
            let object = b.local(P);
            let x = call(&mut b, run, &[object], &[S])[0];
            if !same || read == "t.Do" {
                lib(&mut p, &mut b, read, &[x], &[]);
            }
        }
        b.finish(&mut p);
        check(
            &p,
            if same {
                Joined { sets: 1, copies: 1 }
            } else {
                Joined::default()
            },
        );
    }
}

/// Two literals on one line of the text are not copies of each other, and a
/// copy with a type that the catalog names is not equal to one without it.
#[test]
fn a_named_type_keeps_copies_apart() {
    let mut p = Program::new();
    let mut ids = Vec::new();
    for t in ["pkg.Digest", "pkg.Text"] {
        let ty = p.type_id(t);
        let id = p.declare("id");
        let mut b = FuncBuilder::new(id, "id");
        let x = b.param(0, S);
        b.typed(x, ty);
        let r = b.ret(0, S);
        b.copy(x, r);
        b.finish(&mut p);
        place(&mut p, id, 1);
        ids.push(id);
    }
    p.seal();
    let none = BTreeSet::new();
    let digest: BTreeSet<String> = ["pkg.Digest".to_string()].into();
    assert_eq!(join_copies(&mut p.clone(), &digest), Joined::default());
    assert_eq!(join_copies(&mut p, &none), Joined { sets: 1, copies: 1 });
}
