//! The superset law of the type facts.
//!
//! A declared type must only ADD knowledge: for every shape,
//! running with the fact gives a label set that is a superset of the set
//! without it, and the class cut decides the same way (the `plain` flag
//! is equal). The class table here has NO `text_free` barrier: the law
//! must hold on a table of coarse classes and named barrier types alone.
//!
//! Shapes:
//! - a typed default to a number result: the result of a bodyless
//!   call is declared text-free `lib.Uint64`; the sql-text class barriers
//!   `number`. Without the fact the value carries `number` (the class
//!   stamp) and the class cuts it; with the fact the stamp must keep
//!   `number` beside `simple:lib.Uint64` and `text_free`, so the cut
//!   stands.
//! - a number node: the same stamp on a plain node (no call
//!   default): the class stamp and the type stamp must compose, not
//!   replace.
//! - a text-free struct result: the declared type is text-free but
//!   no class lists it or `text_free`: the stamp may not cut — the
//!   finding stays plain with and without the fact.
//! - a barrier-type result: the result is declared `lib.Uuid`, a
//!   barrier type of the id-log class; the input already carries the same
//!   barrier. With the fact the cut stands and the value types keep the
//!   bare name beside the type stamp.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const N: Class = Class::TypeNumber;
const SP: Class = Class::TypeStructPointer;

/// The findings of one run, sorted by sink for a stable comparison.
fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    let mut js = flow::cli::findings_json(p, cat, &s.findings());
    js.sort_by(|a, b| a.sink.rule.cmp(&b.sink.rule));
    js
}

fn set_type(p: &mut Program, f: u32, n: u32, ty: &str) {
    let t = p.type_id(ty);
    p.funcs[f as usize].flow.nodes[n as usize].r#type = t;
}

/// The class table of the law: no `text_free` barrier anywhere.
const CAT_LAW: &str = r#"
kinds = ["t"]

[[class]]
name = "sql-text"
barrier_types = ["number"]
accepts = ["t"]

[[class]]
name = "id-log"
barrier_types = ["lib.Uuid"]
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "sql-text"

[[sink]]
callee = "idlog.Line"
arg = 0
class = "id-log"
"#;

fn cat(p: &mut Program) -> Catalog {
    Catalog::parse(CAT_LAW, p).expect("catalog")
}

/// The law for one shape: the findings with and without the declared
/// type, compared per the superset law.
fn assert_law(with: Vec<flow::cli::JFinding>, without: Vec<flow::cli::JFinding>, what: &str) {
    assert_eq!(
        with.len(),
        without.len(),
        "{what}: the fact adds no finding: with {with:#?} without {without:#?}"
    );
    for (w, o) in with.iter().zip(without.iter()) {
        assert_eq!(
            w.plain, o.plain,
            "{what}: the cut decision is equal with and without the fact: with {w:#?} without {o:#?}"
        );
        for t in &o.value_types {
            assert!(
                w.value_types.contains(t),
                "{what}: value_types with the fact must hold every type of the run without it: with {:#?} without {:#?}",
                w.value_types,
                o.value_types
            );
        }
    }
}

/// A typed default to a number result: the text-free `lib.Uint64`
/// stamp must keep the `number` label the class gave the value, so the
/// sql-text cut stands with and without the fact.
#[test]
fn typed_default_to_number_result_keeps_the_class_label() {
    let build = |typed: bool| {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[N]).1[0];
        let conv = p.extern_callee("lib.Conv");
        let w = b.call(Disp::Static, static_call(conv), false, &[v], &[N]).1[0];
        let sk = p.extern_callee("log.Line");
        b.call(Disp::Static, static_call(sk), false, &[w], &[]);
        b.finish(&mut p);
        p.seal();
        if typed {
            set_type(&mut p, main, w, "lib.Uint64");
            let t = p.type_id("lib.Uint64");
            p.has_text_free_types = true;
            p.text_free_types.insert(t);
        }
        let cat = cat(&mut p);
        findings(&p, &cat)
    };
    assert_law(build(true), build(false), "L1");
}

/// A number node: the type stamp composes with the class stamp on
/// the same node; the sql-text cut survives the type fact.
#[test]
fn number_node_keeps_the_class_label() {
    let build = |typed: bool| {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[N]).1[0];
        let sk = p.extern_callee("log.Line");
        b.call(Disp::Static, static_call(sk), false, &[v], &[]);
        b.finish(&mut p);
        p.seal();
        if typed {
            set_type(&mut p, main, v, "lib.Uint64");
            let t = p.type_id("lib.Uint64");
            p.has_text_free_types = true;
            p.text_free_types.insert(t);
        }
        let cat = cat(&mut p);
        findings(&p, &cat)
    };
    assert_law(build(true), build(false), "L2");
}

/// A text-free struct result: no class lists the type or
/// `text_free`, so the stamp must not cut — the finding stays plain with
/// and without the fact.
#[test]
fn text_free_struct_result_stamps_no_cut() {
    let build = |typed: bool| {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let _v = b.call(Disp::Static, static_call(src), false, &[], &[N]).1[0];
        let new = p.extern_callee("lib.New");
        let w = b.call(Disp::Static, static_call(new), false, &[], &[SP]).1[0];
        let sk = p.extern_callee("log.Line");
        b.call(Disp::Static, static_call(sk), false, &[w], &[]);
        b.finish(&mut p);
        p.seal();
        if typed {
            set_type(&mut p, main, w, "lib.Plain");
            let t = p.type_id("lib.Plain");
            p.has_text_free_types = true;
            p.text_free_types.insert(t);
        }
        let cat = cat(&mut p);
        findings(&p, &cat)
    };
    assert_law(build(true), build(false), "L3");
}

/// A barrier-type result: the result is declared `lib.Uuid` (a
/// barrier type of id-log); the input carries the same barrier. The cut
/// stands with the fact and the bare name stays beside the type stamp.
#[test]
fn barrier_type_result_keeps_the_bare_barrier_name() {
    let build = |typed: bool| {
        let mut p = Program::new();
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let wrap = p.extern_callee("lib.Wrap");
        let w = b
            .call(Disp::Static, static_call(wrap), false, &[v], &[SP])
            .1[0];
        let sk = p.extern_callee("idlog.Line");
        b.call(Disp::Static, static_call(sk), false, &[w], &[]);
        b.finish(&mut p);
        p.seal();
        set_type(&mut p, main, v, "lib.Uuid");
        if typed {
            set_type(&mut p, main, w, "lib.Uuid");
        }
        let cat = cat(&mut p);
        findings(&p, &cat)
    };
    assert_law(build(true), build(false), "L4");
}
