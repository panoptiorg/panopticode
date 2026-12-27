//! Catalog rows with a content keyed by an argument of the call (`{Arg(i)}`),
//! and the layers of catalog files. Each has a TRUE case (the data is found)
//! and a FALSE case (it is not).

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
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[summary]]
callee = "ctx.With"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "ctx.With"
from = "Arg(2)"
to = "Return(0).{Arg(1)}"
flow = "value"

[[summary]]
callee = "ctx.Get"
from = "Arg(0).{Arg(1)}"
to = "Return(0)"
flow = "value"
"#;

const S: Class = Class::TypeString;
const C: Class = Class::TypeContext;

/// How a key argument is written in the program.
#[derive(Clone, Copy)]
enum Key {
    Const(&'static str),
    ConstThroughCopies(&'static str),
    Global(&'static str),
    /// A parameter: the key is computed.
    Computed,
    /// A local with two origins that are different constants.
    TwoConsts(&'static str, &'static str),
}

fn key_node(b: &mut FuncBuilder, p: &mut Program, k: Key, computed: NodeId) -> NodeId {
    match k {
        Key::Const(t) => b.constant(p, t, S),
        Key::ConstThroughCopies(t) => {
            let c = b.constant(p, t, S);
            let l1 = b.local(S);
            let l2 = b.local(S);
            b.copy(c, l1);
            b.copy(l1, l2);
            l2
        }
        Key::Global(g) => b.global(p, g, S),
        Key::Computed => computed,
        Key::TwoConsts(x, y) => {
            let (cx, cy) = (b.constant(p, x, S), b.constant(p, y, S));
            let l = b.local(S);
            b.copy(cx, l);
            b.copy(cy, l);
            l
        }
    }
}

/// `c := ctx.With(parent, store_key, tainted); sink(ctx.Get(c, read_key))`
fn run(store: Key, read: Key) -> Vec<Finding> {
    run_with(CAT, store, read)
}

fn run_with(cat: &str, store: Key, read: Key) -> Vec<Finding> {
    let mut p = Program::new();
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let computed = b.param(0, S);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let parent = b.local(C);
    let sk = key_node(&mut b, &mut p, store, computed);
    let with = p.extern_callee("ctx.With");
    let c = b
        .call(
            Disp::Static,
            static_call(with),
            false,
            &[parent, sk, v],
            &[C],
        )
        .1[0];
    let rk = key_node(&mut b, &mut p, read, computed);
    let get = p.extern_callee("ctx.Get");
    let r = b
        .call(Disp::Static, static_call(get), false, &[c, rk], &[S])
        .1[0];
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat, &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    s.findings()
}

#[test]
fn same_constant_key_finds() {
    let f = run(Key::Const("a"), Key::Const("a"));
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1);
}

#[test]
fn other_constant_key_does_not_find() {
    assert!(run(Key::Const("a"), Key::Const("b")).is_empty());
}

/// The functions write the key in one form: two texts of it are one key.
#[test]
fn two_texts_of_one_key() {
    let form = |f: &str| CAT.replace("{Arg(1)}", &format!("{{{f}(Arg(1))}}"));
    let found = |f: &str, a, b| run_with(&form(f), Key::Const(a), Key::Const(b)).len();
    assert_eq!(run(Key::Const("x-user"), Key::Const("X-USER")).len(), 0);
    assert_eq!(found("Header", "x-user", "X-USER"), 1);
    assert_eq!(found("Header", "x-user", "x-page"), 0);
    assert_eq!(found("Lower", "X-User", "x-USER"), 1);
    assert_eq!(found("Lower", "X-User", "x-page"), 0);
    assert_eq!(
        run_with(&form("Header"), Key::Const("a"), Key::Computed).len(),
        1
    );
    let mut p = Program::new();
    assert!(Catalog::parse(&CAT.replace("{Arg(1)}", "{Header(Arg(x))}"), &mut p).is_err());
}

#[test]
fn key_through_copies_is_the_constant() {
    assert_eq!(run(Key::ConstThroughCopies("a"), Key::Const("a")).len(), 1);
    assert!(run(Key::ConstThroughCopies("a"), Key::Const("b")).is_empty());
    assert!(run(Key::Const("a"), Key::ConstThroughCopies("b")).is_empty());
}

#[test]
fn computed_key_reads_all() {
    assert_eq!(run(Key::Const("a"), Key::Computed).len(), 1);
}

#[test]
fn computed_key_stores_under_any_key() {
    assert_eq!(run(Key::Computed, Key::Const("a")).len(), 1);
}

#[test]
fn a_value_with_two_constant_origins_is_not_one_key() {
    assert_eq!(run(Key::Const("a"), Key::TwoConsts("a", "b")).len(), 1);
    assert_eq!(run(Key::TwoConsts("a", "b"), Key::Const("b")).len(), 1);
}

#[test]
fn global_key_is_one_key_by_symbol() {
    assert_eq!(run(Key::Global("pkg.k"), Key::Global("pkg.k")).len(), 1);
    assert!(run(Key::Global("pkg.k"), Key::Global("pkg.other")).is_empty());
}

#[test]
fn a_global_and_a_constant_of_the_same_text_are_two_keys() {
    assert!(run(Key::Global("a"), Key::Const("a")).is_empty());
    assert!(run(Key::Const("a"), Key::Global("a")).is_empty());
}

/// The key is equal across functions that have no node in common: it is
/// the constant text and the global symbol, not a node id.
#[test]
fn key_is_equal_across_functions() {
    let mut p = Program::new();
    let put_id = p.declare("put");
    let get_id = p.declare("get");
    let main_id = p.declare("main");
    let src = p.extern_callee("src.Get");
    let with = p.extern_callee("ctx.With");
    let get = p.extern_callee("ctx.Get");
    let sink = p.extern_callee("sink.Do");

    let mut put = FuncBuilder::new(put_id, "put");
    let pv = put.param(0, S);
    let pr = put.ret(0, C);
    let parent = put.local(C);
    let k = put.global(&mut p, "pkg.key", S);
    let c = put
        .call(
            Disp::Static,
            static_call(with),
            false,
            &[parent, k, pv],
            &[C],
        )
        .1[0];
    put.copy(c, pr);
    put.finish(&mut p);

    let build_get = |p: &mut Program, name: &str, sym: &str, id: u32| {
        let mut g = FuncBuilder::new(id, name);
        let pc = g.param(0, C);
        let r = g.ret(0, S);
        let k = g.global(p, sym, S);
        let v = g
            .call(Disp::Static, static_call(get), false, &[pc, k], &[S])
            .1[0];
        g.copy(v, r);
        g.finish(p);
    };
    build_get(&mut p, "get", "pkg.key", get_id);
    let other_id = p.declare("getOther");
    build_get(&mut p, "getOther", "pkg.other", other_id);

    let mut m = FuncBuilder::new(main_id, "main");
    let v = m.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let c = m
        .call(
            Disp::Static,
            static_call(Callee::Func(put_id)),
            false,
            &[v],
            &[C],
        )
        .1[0];
    let r = m
        .call(
            Disp::Static,
            static_call(Callee::Func(get_id)),
            false,
            &[c],
            &[S],
        )
        .1[0];
    m.call(Disp::Static, static_call(sink), false, &[r], &[]);
    let r2 = m
        .call(
            Disp::Static,
            static_call(Callee::Func(other_id)),
            false,
            &[c],
            &[S],
        )
        .1[0];
    m.call(Disp::Static, static_call(sink), false, &[r2], &[]);
    m.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    let f = s.findings();
    assert_eq!(f.len(), 1, "only the read of the same global finds");
}

// ---- layers ----

const BASE: &str = r#"
kinds = ["remote"]

[[summary]]
callee = "lib.F"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "(*lib.T).M"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "lib.Other"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[neutral]]
callee = "lib.N"
"#;

const TOP: &str = r#"
layer = 1

[[neutral]]
callee = "lib.F"

[[summary]]
callee = "(lib.T).M"
from = "Arg(1)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "lib.N"
from = "Arg(0)"
to = "Return(0)"
flow = "value"
"#;

#[test]
fn a_higher_layer_replaces_the_rows_of_a_lower_layer_for_a_callee() {
    for order in [[BASE, TOP], [TOP, BASE]] {
        let mut p = Program::new();
        let c = Catalog::parse_many(&order, &mut p).unwrap();
        let used: Vec<&str> = c.summaries.iter().map(|s| s.callee.as_str()).collect();
        assert!(
            !used.contains(&"lib.F"),
            "lib.F is neutral in the top layer"
        );
        assert_eq!(used.iter().filter(|n| n.ends_with("T).M")).count(), 1);
        assert!(used.contains(&"lib.Other"), "no top row for lib.Other");
        assert!(used.contains(&"lib.N"));
        assert!(c.neutrals.iter().all(|n| n.callee != "lib.N"));
        let mut r: Vec<(String, usize, usize)> = c
            .replaced
            .iter()
            .map(|r| (r.callee.clone(), r.summary_rows, r.neutral_rows))
            .collect();
        r.sort();
        assert_eq!(
            r,
            vec![
                ("(*lib.T).M".to_string(), 1, 0),
                ("lib.F".to_string(), 1, 0),
                ("lib.N".to_string(), 0, 1),
            ]
        );
        assert!(c.models_above_base("lib.F"));
        assert!(!c.models_above_base("lib.Other"));
    }
}

#[test]
fn rows_of_equal_layers_are_all_kept() {
    let mut p = Program::new();
    let c = Catalog::parse_many(&[BASE, BASE], &mut p).unwrap();
    assert_eq!(c.summaries.len(), 6);
    assert!(c.replaced.is_empty());
}

#[test]
fn a_keyed_item_is_only_for_a_summary() {
    let mut p = Program::new();
    let bad = r#"
kinds = ["remote"]
[[sink]]
callee = "x.Do"
arg = 0
path = "{Arg(1)}"
class = "sql"
accepts = ["remote"]
"#;
    assert!(Catalog::parse(bad, &mut p).is_err());
}

/// `box.New(x)` for a generic type `Box[T]`: a rule names the type without its
/// arguments, and means the instance at the call.
#[test]
fn a_rule_names_a_field_of_a_generic_type() {
    let rule = r#"
kinds = ["remote"]
[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"
[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
[[summary]]
callee = "box.New"
from = "Arg(0)"
to = "Return(0).<box.Box#Value>"
flow = "value"
"#;
    for (reads, found) in [("Value", 1), ("Name", 0)] {
        let mut p = Program::new();
        let fields = ["box.Box[int]#Value", "box.Box[string]#Value"].map(|f| p.resolve_field(f));
        assert!(fields.iter().all(|f| f.is_ok()));
        let read = p
            .resolve_field(&format!("box.Box[string]#{reads}"))
            .unwrap();
        let instance = p.type_id("*box.Box[string]");
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let get = p.extern_callee("src.Get");
        let x = b
            .call(
                flow::proto::Dispatch::Static,
                static_call(get),
                false,
                &[],
                &[S],
            )
            .1[0];
        let new = p.extern_callee("box.New");
        let made = b.call(
            flow::proto::Dispatch::Static,
            static_call(new),
            false,
            &[x],
            &[Class::TypeStructPointer],
        );
        let o = b.typed(made.1[0], instance);
        let y = b.local(S);
        b.load(o, read, y);
        let sink = p.extern_callee("sink.Do");
        b.call(
            flow::proto::Dispatch::Static,
            static_call(sink),
            false,
            &[y],
            &[],
        );
        b.finish(&mut p);
        flow::one_body::join_fields(&mut p);
        p.seal();
        let cat = Catalog::parse(rule, &mut p).unwrap();
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        assert_eq!(s.findings().len(), found, "{reads}");
    }
}
