//! The type of an object is one question: with `Limits::object_types` two
//! interface calls that reach methods of one type rest on one guess.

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

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]
"#;

const S: Class = Class::TypeString;
const P: Class = Class::TypeStructPointer;
const I: Class = Class::TypeInterface;

/// ```go
/// func (s *T) Put(v string, box *Box)  { s.v = v }        // or box.v = v
/// func (s *T) Show(box *Box)           { log.Do(s.v) }    // or box.v
/// ```
fn store(p: &mut Program, name: &str, boxed: Option<Content>) -> [u32; 2] {
    let own = p.field_def(&format!("app.{name}"), "v", "");
    let put = p.declare(&format!("(*app.{name}).Put"));
    let mut b = FuncBuilder::new(put, name);
    let (s, x, shared) = (b.receiver(P), b.param(0, S), b.param(1, P));
    match boxed {
        Some(v) => b.store(x, v, shared),
        None => b.store(x, own, s),
    };
    b.finish(p);
    let show = p.declare(&format!("(*app.{name}).Show"));
    let mut b = FuncBuilder::new(show, name);
    let (s, shared, x) = (b.receiver(P), b.param(0, P), b.local(S));
    match boxed {
        Some(v) => b.load(shared, v, x),
        None => b.load(s, own, x),
    };
    let log = p.extern_callee("log.Do");
    b.call(Disp::Static, static_call(log), false, &[x], &[]);
    b.finish(p);
    [put, show]
}

/// ```go
/// var s Store = open()   // a *Memory or a *Disk
/// s.Put(src.Get(), box)
/// s.Show(box)
/// ```
/// `types`: the frontend names the type of each target. `boxed`: the value
/// goes through the box, and not through the store. Gives for each log line
/// the store that writes it and the number of guesses of the route.
fn guesses(object_types: bool, types: bool, boxed: bool) -> Vec<(String, usize)> {
    let mut p = Program::new();
    let v = boxed.then(|| p.field_def("app.Box", "v", ""));
    let memory = store(&mut p, "Memory", v);
    let disk = store(&mut p, "Disk", v);
    let of = |p: &mut Program, name: &str| if types { p.type_id(name) } else { 0 };
    let (tm, td) = (of(&mut p, "app.Memory"), of(&mut p, "app.Disk"));
    let targets = |i: usize| {
        let to = |f: [u32; 2], recv_type| Candidate {
            callee: Callee::Func(f[i]),
            recv_type,
        };
        vec![to(memory, tm), to(disk, td)]
    };
    let main = p.declare("app.main");
    let mut b = FuncBuilder::new(main, "app.main");
    let (s, shared) = (b.local(I), b.local(P));
    let get = p.extern_callee("src.Get");
    let x = b.call(Disp::Static, static_call(get), false, &[], &[S]).1[0];
    b.call(Disp::Interface, targets(0), true, &[s, x, shared], &[]);
    b.call(Disp::Interface, targets(1), true, &[s, shared], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.limits.object_writes = true;
    solver.limits.object_types = object_types;
    solver.solve_all();
    let name = |site: u32| p.funcs[p.site_of_gid(site).0 as usize].name.clone();
    let mut out: Vec<_> = solver
        .findings()
        .iter()
        .map(|f| (name(f.sink_site), f.guesses.len()))
        .collect();
    out.sort();
    out
}

fn lines(memory: usize, disk: usize) -> Vec<(String, usize)> {
    vec![("Disk".to_string(), disk), ("Memory".to_string(), memory)]
}

#[test]
fn one_type_for_two_calls_is_one_guess() {
    assert_eq!(
        guesses(false, true, false),
        lines(2, 2),
        "a guess for each call"
    );
    assert_eq!(
        guesses(true, true, false),
        lines(1, 1),
        "a guess for the object"
    );
}

/// Both stores write the box. The engine follows one of two ways with the same
/// number of guesses, so the line of the other store still has two.
#[test]
fn a_way_through_two_types_has_two_guesses() {
    assert_eq!(guesses(true, true, true), lines(1, 2));
}

/// Without a type from the frontend each call is a guess of its own.
#[test]
fn without_types_each_call_is_a_guess() {
    assert_eq!(guesses(true, false, false), lines(2, 2));
}
