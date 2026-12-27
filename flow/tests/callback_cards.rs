//! A catalog row that says what a library function does with a function
//! value: which data it gives to the parameters, and where the result goes.
//! `Map(list, f)` calls `f` with each element and puts the results into a
//! new list. `Go(f)` calls `f`.

use flow::algebra::MinSets;
use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;

const BASE: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.List"
out = "Return(0)"
path = "[]"
kind = "t"

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 0
class = "log"
accepts = ["t"]

[[sink]]
callee = "db.Exec"
arg = 0
class = "sql"
accepts = ["t"]
"#;

const MAP: &str = r#"
[[summary]]
callee = "lo.Map"
from = "Arg(0).[]"
to = "Arg(1).Parameter(0)"
flow = "value"

[[summary]]
callee = "lo.Map"
from = "Arg(1).ReturnValue"
to = "Return(0).[]"
flow = "value"
"#;

const EACH: &str = r#"
[[summary]]
callee = "lo.Map"
from = "Arg(0).[]"
to = "Arg(1).Parameter(0)"
flow = "value"
"#;

/// `Reduce(list, f)`: the result of one call is the first parameter of the
/// next call.
const REDUCE: &str = r#"
[[summary]]
callee = "lo.Map"
from = "Arg(0).[]"
to = "Arg(1).Parameter(1)"
flow = "value"

[[summary]]
callee = "lo.Map"
from = "Arg(1).ReturnValue"
to = "Arg(1).Parameter(0)"
flow = "value"

[[summary]]
callee = "lo.Map"
from = "Arg(1).ReturnValue"
to = "Return(0).[]"
flow = "value"
"#;

const GO: &str = r#"
[[summary]]
callee = "(*g.Group).Go"
from = "Arg(1).ReturnValue"
to = "ArgOut(0)"
flow = "value"
"#;

/// `Run(rules, env)` evaluates a rule text. The text can call each function
/// in `env` with each value in `env`, and with the result of another call.
const RULES: &str = r#"
[[summary]]
callee = "rule.Run"
from = "Arg(1).{}"
to = "Arg(1).{}.Parameter(0)"
flow = "taint"

[[summary]]
callee = "rule.Run"
from = "Arg(1).{}.ReturnValue"
to = "Return(0)"
flow = "taint"
"#;

fn solve(p: &Program, cat: &str) -> Vec<flow::cli::JFinding> {
    let mut p2 = p.clone();
    let cat = Catalog::parse(cat, &mut p2).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p2, &cat);
    s.solve_all();
    flow::cli::findings_json(&p2, &cat, &s.findings())
}

/// `lo.Map(src.List(), f)`; `f(x)` logs `x` when `logs`, and returns `x`
/// when `gives`, a constant if not. The list goes into the SQL text.
fn map(logs: bool, gives: bool) -> Program {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let x = b.param(0, S);
    let r = b.ret(0, S);
    if gives {
        b.copy(x, r);
    }
    if logs {
        let log = p.extern_callee("log.Printf");
        b.call(Disp::Static, static_call(log), false, &[x], &[]);
    }
    b.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.List");
    let l = b
        .call(
            Disp::Static,
            static_call(src),
            false,
            &[],
            &[Class::TypeCollection],
        )
        .1[0];
    let fv = b.func_ref(f);
    let lo = p.extern_callee("lo.Map");
    let out = b
        .call(
            Disp::Static,
            static_call(lo),
            false,
            &[l, fv],
            &[Class::TypeCollection],
        )
        .1[0];
    let e = b.local(S);
    b.load(out, Content::element(), e);
    let db = p.extern_callee("db.Exec");
    b.call(Disp::Static, static_call(db), false, &[e], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

fn classes(fs: &[flow::cli::JFinding]) -> Vec<(String, u8)> {
    let mut v: Vec<_> = fs.iter().map(|f| (f.sink.class.clone(), f.tier)).collect();
    v.sort();
    v
}

#[test]
fn without_the_card_the_function_gets_no_data_and_the_result_gets_all() {
    // the log inside the function is not seen, and a function that returns a
    // constant gives a false SQL finding, with a guess
    assert_eq!(
        classes(&solve(&map(true, false), BASE)),
        vec![("sql".to_string(), 2)]
    );
}

#[test]
fn with_the_card_the_elements_go_into_the_function() {
    let cat = format!("{BASE}{MAP}");
    assert_eq!(
        classes(&solve(&map(true, false), &cat)),
        vec![("log".to_string(), 1)]
    );
    assert_eq!(
        classes(&solve(&map(false, true), &cat)),
        vec![("sql".to_string(), 1)]
    );
    assert_eq!(
        classes(&solve(&map(true, true), &cat)),
        vec![("log".to_string(), 1), ("sql".to_string(), 1)]
    );
    assert_eq!(classes(&solve(&map(false, false), &cat)), vec![]);
}

/// `g.Go(func() error { log(captured) })`.
fn group() -> Program {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let c = b.capture_param(0, 0, S);
    let _ = b.ret(0, S);
    let log = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(log), false, &[c], &[]);
    b.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let fv = b.func_ref(f);
    b.store(v, Content::capture(0), fv);
    let g = b.local(Class::TypeStruct);
    let go = p.extern_callee("(*g.Group).Go");
    b.call(Disp::Static, static_call(go), true, &[g, fv], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

#[test]
fn a_card_that_names_the_result_of_the_function_proves_the_call() {
    assert_eq!(
        classes(&solve(&group(), BASE)),
        vec![("log".to_string(), 2)]
    );
    assert_eq!(
        classes(&solve(&group(), &format!("{BASE}{GO}"))),
        vec![("log".to_string(), 1)]
    );
}

#[test]
fn a_function_place_is_only_for_a_summary() {
    let bad = format!(
        "{BASE}\n[[source]]\ncallee = \"x.Y\"\nout = \"Arg(0).Parameter(0)\"\nkind = \"t\"\n"
    );
    assert!(Catalog::parse(&bad, &mut Program::new()).is_err());
}

#[test]
fn a_card_that_only_gives_data_to_the_function_proves_the_call() {
    let cat = format!("{BASE}{EACH}");
    assert_eq!(
        classes(&solve(&map(true, true), &cat)),
        vec![("log".to_string(), 1)]
    );
}

/// `f(agg, x)` returns `x` and logs `agg`: the element comes to the log in
/// the second round.
#[test]
fn the_result_of_a_call_can_be_the_parameter_of_the_next_call() {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let agg = b.param(0, S);
    let x = b.param(1, S);
    let r = b.ret(0, S);
    b.copy(x, r);
    let log = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(log), false, &[agg], &[]);
    b.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.List");
    let l = b
        .call(
            Disp::Static,
            static_call(src),
            false,
            &[],
            &[Class::TypeCollection],
        )
        .1[0];
    let fv = b.func_ref(f);
    let lo = p.extern_callee("lo.Map");
    b.call(
        Disp::Static,
        static_call(lo),
        false,
        &[l, fv],
        &[Class::TypeCollection],
    );
    b.finish(&mut p);
    p.seal();
    assert_eq!(
        classes(&solve(&p, &format!("{BASE}{REDUCE}"))),
        vec![("log".to_string(), 1)]
    );
}

/// `env["Name"] = src.Get(); env["F"] = f; out := rule.Run("...", env); db.Exec(out)`.
/// `f(x)` logs `x` when `logs`, and returns `x` when `gives`.
fn rules(logs: bool, gives: bool) -> Program {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let x = b.param(0, S);
    let r = b.ret(0, S);
    if gives {
        b.copy(x, r);
    }
    if logs {
        let log = p.extern_callee("log.Printf");
        b.call(Disp::Static, static_call(log), false, &[x], &[]);
    }
    b.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let env = b.local(Class::TypeCollection);
    let (name, key) = (p.constant("Name"), p.constant("F"));
    b.store(v, Content::map_value_at(name), env);
    let fv = b.func_ref(f);
    b.store(fv, Content::map_value_at(key), env);
    let text = b.local(S);
    let run = p.extern_callee("rule.Run");
    let out = b
        .call(Disp::Static, static_call(run), false, &[text, env], &[S])
        .1[0];
    let db = p.extern_callee("db.Exec");
    b.call(Disp::Static, static_call(db), false, &[out], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

#[test]
fn a_card_can_name_the_functions_inside_an_argument() {
    let cat = format!("{BASE}{RULES}");
    let log = ("log".to_string(), 1);
    let sql = ("sql".to_string(), 1);
    assert_eq!(
        classes(&solve(&rules(true, false), &cat)),
        vec![log.clone()]
    );
    assert_eq!(
        classes(&solve(&rules(false, true), &cat)),
        vec![sql.clone()]
    );
    assert_eq!(classes(&solve(&rules(true, true), &cat)), vec![log, sql]);
    assert_eq!(classes(&solve(&rules(false, false), &cat)), vec![]);
}

/// `v, err := Do(func() (string, error) { return "c", captured })`: the
/// second result of the function is the second result of the call.
#[test]
fn a_card_can_name_a_later_result() {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let c = b.capture_param(0, 0, S);
    let _ = b.ret(0, S);
    let err = b.ret(1, S);
    b.copy(c, err);
    b.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let fv = b.func_ref(f);
    b.store(v, Content::capture(0), fv);
    let run = p.extern_callee("lib.Do");
    let out = b
        .call(Disp::Static, static_call(run), false, &[fv], &[S, S])
        .1;
    for (sink, v) in [("log.Printf", out[0]), ("db.Exec", out[1])] {
        let c = p.extern_callee(sink);
        b.call(Disp::Static, static_call(c), false, &[v], &[]);
    }
    b.finish(&mut p);
    p.seal();
    let row = |j: u32, from: &str| {
        format!("\n[[summary]]\ncallee = \"lib.Do\"\nfrom = \"Arg(0).{from}\"\nto = \"Return({j})\"\nflow = \"value\"\n")
    };
    let cat = format!(
        "{BASE}{}{}",
        row(0, "ReturnValue"),
        row(1, "ReturnValue(1)")
    );
    assert_eq!(classes(&solve(&p, &cat)), vec![("sql".to_string(), 1)]);
    assert!(Catalog::parse(
        &format!("{BASE}{}", row(0, "ReturnValue(x)")),
        &mut Program::new()
    )
    .is_err());
}

/// `wg.Go(func() { log(captured) })`: the function has no result, and the
/// card can still say that the callee calls it.
#[test]
fn a_card_proves_the_call_of_a_function_without_a_result() {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let c = b.capture_param(0, 0, S);
    let log = p.extern_callee("log.Printf");
    b.call(Disp::Static, static_call(log), false, &[c], &[]);
    b.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let fv = b.func_ref(f);
    b.store(v, Content::capture(0), fv);
    let g = b.local(Class::TypeStruct);
    let go = p.extern_callee("(*g.Group).Go");
    b.call(Disp::Static, static_call(go), true, &[g, fv], &[]);
    b.finish(&mut p);
    p.seal();
    assert_eq!(
        classes(&solve(&p, &format!("{BASE}{GO}"))),
        vec![("log".to_string(), 1)]
    );
}
