//! A call of a function value runs only a function that takes the arguments
//! of the call and gives its results. A field or a list can hold functions of
//! other types too.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

const TYPESCRIPT: Language = Language {
    free_arguments: true,
    types_by_shape: true,
    named_interface_is_object: true,
};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "one.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "two.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const N: Class = Class::TypeNumber;
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;
const ANY: Class = Class::TypeOpaque;

/// One value of a signature: its class, and the struct behind a pointer.
#[derive(Clone, Copy)]
struct Of(Class, &'static str);

const TEXT: Of = Of(S, "");
const COUNT: Of = Of(N, "");
const OPEN: Of = Of(ANY, "");
const FIRST: Of = Of(P, "api.First");
const SECOND: Of = Of(P, "api.Second");

struct Out {
    findings: Vec<Finding>,
    others: u64,
}

fn solve(p: &Program, on: bool) -> Out {
    let mut p = p.clone();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.function_places = true;
    s.limits.exact_callbacks = true;
    s.limits.exact_signatures = on;
    s.solve_all();
    Out {
        findings: s.findings(),
        others: s.stats.values_of_other_signature,
    }
}

/// The sink classes and tiers of the findings, sorted.
fn hits(o: &Out) -> Vec<(&str, u8)> {
    let mut v: Vec<(&str, u8)> = o
        .findings
        .iter()
        .map(|f| (f.sink_class.as_str(), f.tier))
        .collect();
    v.sort();
    v
}

fn typed(p: &mut Program, b: &mut FuncBuilder, n: NodeId, of: Of) -> NodeId {
    if !of.1.is_empty() {
        p.field_def(of.1, "text", "");
        let t = p.type_id(of.1);
        b.typed(n, t);
    }
    n
}

/// `func(x, …) (…) { <sink>(x) }`: the first parameter is a text or an object
/// that holds a text.
fn shows(p: &mut Program, name: &str, to: &str, takes: &[Of], gives: &[Of]) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let params: Vec<NodeId> = takes
        .iter()
        .zip(0..)
        .map(|(of, i)| {
            let n = b.param(i, of.0);
            typed(p, &mut b, n, *of)
        })
        .collect();
    for (of, i) in gives.iter().zip(0..) {
        let r = b.ret(i, of.0);
        typed(p, &mut b, r, *of);
    }
    let c = p.extern_callee(to);
    b.call(Disp::Static, static_call(c), false, &[params[0]], &[]);
    b.finish(p);
    id
}

/// Calls the value `f` with data of the source in the first argument.
fn call(p: &mut Program, b: &mut FuncBuilder, f: NodeId, takes: &[Of], gives: &[Of]) {
    let c = p.extern_callee("src.Get");
    let data = b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0];
    let mut args = Vec::new();
    for (i, of) in takes.iter().enumerate() {
        let x = match (i, of.1) {
            (0, "") => data,
            _ => b.local(of.0),
        };
        typed(p, b, x, *of);
        if i == 0 && !of.1.is_empty() {
            let field = p.field_def(of.1, "text", "");
            b.store(data, field, x);
        }
        args.push(x);
    }
    let classes: Vec<Class> = gives.iter().map(|of| of.0).collect();
    let results = b.call_value(f, &args, &classes).1;
    for (r, of) in results.into_iter().zip(gives) {
        typed(p, b, r, *of);
    }
}

/// `&T{run: one}`, `&T{run: two}`: each object holds one of the functions.
fn objects(p: &mut Program, field: Content, funcs: &[u32]) {
    for f in funcs {
        let name = format!("pkg.new{f}");
        let id = p.declare(&name);
        let mut b = FuncBuilder::new(id, &name);
        let o = b.local(P);
        let v = b.func_ref(*f);
        b.store(v, field, o);
        let r = b.ret(0, P);
        b.copy(o, r);
        b.finish(p);
    }
}

/// `func (t *T) Handle() { t.run(…) }`
fn handler(p: &mut Program, field: Content, takes: &[Of], gives: &[Of]) {
    let id = p.declare("pkg.handle");
    let mut b = FuncBuilder::new(id, "pkg.handle");
    let recv = b.receiver(P);
    let f = b.local(F);
    b.load(recv, field, f);
    call(p, &mut b, f, takes, gives);
    b.finish(p);
}

/// One field with two functions, `one.Do` in the first and `two.Do` in the
/// second, and a call of the field.
fn field_of(first: (&[Of], &[Of]), second: (&[Of], &[Of]), called: (&[Of], &[Of])) -> Program {
    let mut p = Program::new();
    let one = shows(&mut p, "one", "one.Do", first.0, first.1);
    let two = shows(&mut p, "two", "two.Do", second.0, second.1);
    let f = p.field("run");
    objects(&mut p, f, &[one, two]);
    handler(&mut p, f, called.0, called.1);
    p
}

const BOTH: [(&str, u8); 2] = [("log", 2), ("sql", 2)];
const ONE: [(&str, u8); 1] = [("sql", 1)];

#[test]
fn the_type_of_the_argument_selects_the_function_of_a_field() {
    let p = field_of((&[FIRST], &[]), (&[SECOND], &[]), (&[FIRST], &[]));
    let (off, on) = (solve(&p, false), solve(&p, true));
    assert_eq!(hits(&off), BOTH, "{:#?}", off.findings);
    assert_eq!(off.others, 0);
    assert_eq!(hits(&on), ONE, "{:#?}", on.findings);
}

#[test]
fn the_number_and_the_class_of_the_values_select_too() {
    for second in [
        (&[TEXT, TEXT][..], &[][..]),
        (&[COUNT], &[]),
        (&[TEXT], &[TEXT]),
    ] {
        let p = field_of((&[TEXT], &[COUNT]), second, (&[TEXT], &[COUNT]));
        let more = second.0.len() + second.1.len() > 1;
        // a function without a stated result never returns: it fits
        let want: &[(&str, u8)] = if more || second.0[0].0 == N {
            &ONE
        } else {
            &BOTH
        };
        let on = solve(&p, true);
        assert_eq!(hits(&on), want, "{:#?}", on.findings);
    }
}

#[test]
fn two_functions_of_the_type_are_each_a_guess() {
    let p = field_of((&[FIRST], &[]), (&[FIRST], &[]), (&[FIRST], &[]));
    let on = solve(&p, true);
    assert_eq!(hits(&on), BOTH, "{:#?}", on.findings);
}

/// A part of a type that is not known excludes nothing: a type parameter, an
/// interface, the name of the same struct in another package (an alias), and
/// one more result, which is the value of a panic.
#[test]
fn what_is_not_known_excludes_no_function() {
    const ALIAS: Of = Of(P, "other/models.First");
    let cases: [((&[Of], &[Of]), (&[Of], &[Of])); 5] = [
        ((&[OPEN], &[]), (&[TEXT], &[])),
        ((&[TEXT], &[OPEN]), (&[TEXT], &[FIRST])),
        ((&[TEXT], &[TEXT, OPEN]), (&[TEXT], &[TEXT])),
        ((&[TEXT], &[TEXT]), (&[TEXT], &[TEXT, OPEN])),
        ((&[ALIAS], &[]), (&[FIRST], &[])),
    ];
    for (of_function, of_call) in cases {
        let on = solve(&field_of(of_function, of_function, of_call), true);
        assert_eq!(on.others, 0, "a function was excluded");
        assert_eq!(hits(&on), BOTH, "{:#?}", on.findings);
    }
}

/// `onClick((text, index) => {…})`, and the caller gives only the text. Two
/// objects with other type names can have the same parts, and `string | number`
/// takes both. But a text is no list.
#[test]
fn a_typescript_call_runs_each_function_that_can_take_its_values() {
    const LIST: Of = Of(Class::TypeCollection, "");
    let cases: [(&[Of], &[Of], &[(&str, u8)]); 5] = [
        (&[TEXT, TEXT], &[TEXT], &BOTH),
        (&[TEXT], &[TEXT, COUNT], &BOTH),
        (&[SECOND], &[FIRST], &BOTH),
        (&[TEXT], &[COUNT], &BOTH),
        (&[LIST], &[TEXT], &ONE),
    ];
    for (second, called, want) in cases {
        let mut p = field_of((called, &[]), (second, &[]), (called, &[]));
        p.set_language(TYPESCRIPT);
        let on = solve(&p, true);
        assert_eq!(hits(&on), want, "{:#?}", on.findings);
    }
}

/// `const f = (a, b) => show(kept)` and `f()`: the captured variable stands
/// after the two parameters, also when the call gives no argument.
#[test]
fn a_call_with_fewer_arguments_reads_the_captured_variable() {
    for given in 0..3 {
        let mut p = Program::new();
        p.set_language(TYPESCRIPT);
        let inner = p.declare("pkg.use$1");
        let mut b = FuncBuilder::new(inner, "pkg.use$1");
        let _ = (b.param(0, S), b.param(1, S));
        let kept = b.capture_param(2, 0, S);
        let c = p.extern_callee("one.Do");
        b.call(Disp::Static, static_call(c), false, &[kept], &[]);
        b.finish(&mut p);

        let id = p.declare("pkg.use");
        let mut b = FuncBuilder::new(id, "pkg.use");
        let c = p.extern_callee("src.Get");
        let data = b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0];
        let f = b.func_ref(inner);
        b.store(data, Content::capture(0), f);
        let args: Vec<NodeId> = (0..given).map(|_| b.local(S)).collect();
        b.call_value(f, &args, &[]);
        b.finish(&mut p);

        let on = solve(&p, true);
        assert_eq!(hits(&on), ONE, "{given} arguments: {:#?}", on.findings);
    }
}

/// `func do(f func(*First)) { f(x) }`: the caller gives a value that can be
/// either function. The call in `do` tells which one runs.
#[test]
fn the_call_in_a_helper_selects_the_function_that_the_caller_gives() {
    let mut p = Program::new();
    let one = shows(&mut p, "one", "one.Do", &[FIRST], &[]);
    let two = shows(&mut p, "two", "two.Do", &[SECOND], &[]);

    let help = p.declare("pkg.do");
    let mut b = FuncBuilder::new(help, "pkg.do");
    let f = b.param(0, F);
    call(&mut p, &mut b, f, &[FIRST], &[]);
    b.finish(&mut p);

    let id = p.declare("pkg.use");
    let mut b = FuncBuilder::new(id, "pkg.use");
    let (list, any) = (b.local(P), b.local(F));
    for f in [one, two] {
        let v = b.func_ref(f);
        b.store(v, Content::element(), list);
    }
    b.load(list, Content::element(), any);
    b.call(
        Disp::Static,
        static_call(Callee::Func(help)),
        false,
        &[any],
        &[],
    );
    b.finish(&mut p);

    let (off, on) = (solve(&p, false), solve(&p, true));
    let sinks = |o: &Out| -> Vec<String> { hits(o).iter().map(|h| h.0.to_string()).collect() };
    assert_eq!(sinks(&off), ["log", "sql"], "{:#?}", off.findings);
    assert_eq!(sinks(&on), ["sql"], "{:#?}", on.findings);
    assert!(on.others > 0);
}
