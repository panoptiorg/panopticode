//! Small programs made by hand, solved with the settings that users get.
#![allow(dead_code)]

use flow::algebra::*;
use flow::cli::JFinding;
use flow::engine;
use flow::ir::*;
use flow::settings::Settings;

/// `src.Get()` gives data from outside, and so does the request of an `http`
/// entry. `one.Do(x)` and `two.Do(x)` are the ends.
pub const RULES: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[source]]
endpoint = "http"
kind = "remote"

[[sink]]
callee = "one.Do"
arg = 0
class = "one"
accepts = ["remote"]

[[sink]]
callee = "two.Do"
arg = 0
class = "two"
accepts = ["remote"]
"#;

pub const S: Class = Class::TypeString;
pub const F: Class = Class::TypeFunction;
pub const P: Class = Class::TypeStructPointer;
pub const L: Class = Class::TypeCollection;
pub const ANY: Class = Class::TypeInterface;

/// `<object#name>` in a rule: a field of an object of a language without names
/// for its types.
pub fn part(p: &mut Program, name: &str) -> Content {
    p.field_def("object", name, "")
}

/// The call of a library function. Gives its result.
pub fn library(
    p: &mut Program,
    b: &mut FuncBuilder,
    name: &str,
    args: &[NodeId],
    class: Class,
) -> NodeId {
    let c = p.extern_callee(name);
    b.call(Disp::Static, static_call(c), false, args, &[class])
        .1[0]
}

/// The call of a method of a library: the first argument is the object.
pub fn method(
    p: &mut Program,
    b: &mut FuncBuilder,
    name: &str,
    args: &[NodeId],
    class: Class,
) -> NodeId {
    let c = p.extern_callee(name);
    b.call(Disp::Static, static_call(c), true, args, &[class]).1[0]
}

/// The call of a function of the program.
pub fn own(b: &mut FuncBuilder, f: u32, args: &[NodeId], results: &[Class]) -> Vec<NodeId> {
    let c = static_call(Callee::Func(f));
    b.call(Disp::Static, c, false, args, results).1
}

/// `src.Get()`
pub fn data(p: &mut Program, b: &mut FuncBuilder) -> NodeId {
    library(p, b, "src.Get", &[], S)
}

/// `<sink>(x)`
pub fn show(p: &mut Program, b: &mut FuncBuilder, sink: &str, x: NodeId) {
    let c = p.extern_callee(sink);
    b.call(Disp::Static, static_call(c), false, &[x], &[]);
}

/// `func <name>(x) { <sink>(x) }`
pub fn shows(p: &mut Program, name: &str, sink: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let x = b.param(0, S);
    show(p, &mut b, sink, x);
    b.finish(p);
    id
}

/// The program with one function, `main`.
pub fn main_of(body: impl FnOnce(&mut Program, &mut FuncBuilder)) -> Program {
    let mut p = Program::new();
    add(&mut p, "main", body);
    p
}

/// Adds a function without parameters.
pub fn add(p: &mut Program, name: &str, body: impl FnOnce(&mut Program, &mut FuncBuilder)) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    body(p, &mut b);
    b.finish(p);
    id
}

pub fn run_with(
    p: &Program,
    rules: &str,
    settings: &Settings,
) -> (Vec<JFinding>, flow::solve::Stats) {
    // the settings of a run and the table of the request parts belong to the process
    static ONE_RUN: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE_RUN.lock().unwrap_or_else(|e| e.into_inner());
    let mut p = p.clone();
    p.seal();
    engine::set_process_modes(settings);
    let mut cat = flow::catalog::Catalog::parse_many(&[RULES, rules], &mut p).expect("the rules");
    let solved = engine::solve(&mut p, &mut cat, settings, |_, _| Ok(())).expect("a result");
    let (findings, stats) = (solved.solver.findings(), solved.solver.stats.clone());
    let (prog, cat) = (solved.solver.prog, solved.solver.cat);
    let found = flow::cli::findings_json(prog, cat, &findings);
    let checked = flow::check::check_routes(prog, cat, &found);
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    (found, stats)
}

/// The findings. The checker follows each route.
pub fn run(p: &Program, rules: &str) -> Vec<JFinding> {
    run_with(p, rules, &Settings::product()).0
}

/// The classes of the findings, sorted.
pub fn ends(p: &Program, rules: &str) -> Vec<String> {
    let mut out: Vec<String> = run(p, rules).into_iter().map(|f| f.sink.class).collect();
    out.sort();
    out
}
