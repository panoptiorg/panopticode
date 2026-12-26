//! The cut keeps the fields of a value that passes through unchanged. A
//! widening that maps one field onto another makes a false flow: the tests
//! hold the shapes where a shorter cut (one item on the node, an open prefix
//! row on the pair) would mix sibling fields.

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
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const P: Class = Class::TypeStructPointer;
const S: Class = Class::TypeString;

/// The node limit widens by the largest prefix that fits, not always to
/// the one-item head. The callee fills its pointer parameter with ten
/// source fields (the node runs over its path budget) and then moves
/// `t.A` — a source value — into `t.props.X`. `t.props.*` would
/// cover the sibling `props.Y`; the cut keeps `t.props.X.*`, so the summary carries no row that maps one
/// property onto another.
#[test]
fn node_limit_keeps_sibling_properties_apart() {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut fb = FuncBuilder::new(f, "f");
    let t = fb.param(0, P);
    let src0 = p.extern_callee("src.Get");
    let v0 = fb.call(Disp::Static, static_call(src0), false, &[], &[S]).1[0];
    fb.store(v0, p.field("A"), t);
    for k in 0..10 {
        let src = p.extern_callee("src.Get");
        let v = fb.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        fb.store(v, p.field(&format!("w{k}")), t);
    }
    let a = fb.local(S);
    fb.load(t, p.field("A"), a);
    let w1 = fb.local(P);
    fb.load(t, p.field("props"), w1);
    fb.store(a, p.field("X"), w1);
    fb.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_node = 4;
    s.solve_all();
    assert!(
        s.stats.paths_per_node > 0,
        "the node limit must have widened: {:?}",
        s.stats
    );
    let fi = p.funcs.iter().position(|x| x.name == "f").unwrap();
    let rows = &s.summaries[fi].as_ref().unwrap().rows;
    // the mover row: the A value moved into props.X keeps the two-item
    // prefix and opens below it — never the one-item head
    let mover = rows
        .iter()
        .find(|r| r.in_path.len() == 1 && r.out_path.len() == 2)
        .unwrap_or_else(|| panic!("the mover row keeps props.X: {rows:?}"));
    let items: Vec<String> = mover
        .out_path
        .items()
        .iter()
        .map(|c| p.field_name(c.payload()))
        .collect();
    assert_eq!(
        items,
        vec!["props".to_string(), "X".to_string()],
        "the widened mover keeps the two-item prefix: {mover:?}"
    );
    assert!(
        mover.out_path.rest(),
        "the widened mover opens below props.X: {mover:?}"
    );
}

/// (A, B) The pair overflow keeps a pass-through value's fields: the callee
/// moves each of its parameter's fields through to the same field of its
/// result pointer (the rows share the input and output path), the pair runs
/// over its budget, and the cut descends to the pass-through top state.
/// A deep row (`DEEP -> DEEP`) would map every parameter field onto every
/// result field; the cut maps below-to-below, so the summary's wide
/// rows never map one field of the value onto another.
#[test]
fn pair_overflow_keeps_the_pass_through_fields() {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut fb = FuncBuilder::new(f, "f");
    let t = fb.param(0, P);
    let r = fb.ret(0, P);
    for k in 0..24 {
        let tmp = fb.local(S);
        fb.load(t, p.field(&format!("g{k}")), tmp);
        fb.store(tmp, p.field(&format!("g{k}")), r);
    }
    fb.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 4;
    s.solve_all();
    assert!(
        s.stats.rows_per_function > 0,
        "the pair limit must have cut a row: {:?}",
        s.stats
    );
    let fi = p.funcs.iter().position(|x| x.name == "f").unwrap();
    let rows = &s.summaries[fi].as_ref().unwrap().rows;
    // the pair rows map g_k to g_k — the same field on both sides. A deep
    // row (both paths open, keeps off) would map every field onto every
    // other; the pass-through top state (empty to empty, keeps on) maps
    // below-to-below and is allowed.
    for r in rows {
        let cross = r.in_path.len() != r.out_path.len() || r.in_path.items() != r.out_path.items();
        assert!(
            !cross || (r.out_path.is_itself() && r.keeps),
            "a pair row must not map one field onto another: {r:?}"
        );
    }
    // the pass-through top state is there: the whole value passes through
    let top = rows
        .iter()
        .find(|r| r.in_path.is_itself() && r.out_path.is_itself() && r.keeps)
        .unwrap_or_else(|| panic!("the pass-through top state is in the summary: {rows:?}"));
    let _ = top;
}

/// The final rows do not depend on the order of arrival: two programs
/// that differ only in the order the callee summaries arrive give the same
/// summary rows of the caller at the pair that ran over its budget.
#[test]
fn pair_depth_is_order_free() {
    let run = |reverse: bool| {
        let mut p = Program::new();
        let mut ids = Vec::new();
        for k in 0..3 {
            let f = p.declare(&format!("big{k}"));
            let mut fb = FuncBuilder::new(f, &format!("big{k}"));
            let x = fb.param(0, P);
            let r = fb.ret(0, P);
            for j in 0..40 {
                let tmp = fb.local(P);
                fb.load(x, p.field(&format!("g{j}")), tmp);
                fb.copy(tmp, r);
            }
            fb.finish(&mut p);
            ids.push(f);
        }
        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[P]).1[0];
        let mut res = Vec::new();
        let order: Vec<u32> = if reverse {
            vec![2, 1, 0]
        } else {
            vec![0, 1, 2]
        };
        for &k in &order {
            let c = p.extern_callee(&format!("big{k}"));
            let rr = b.call(Disp::Static, static_call(c), false, &[v], &[P]).1[0];
            res.push(rr);
        }
        let sk = p.extern_callee("sink.Do");
        for rr in &res {
            b.call(Disp::Static, static_call(sk), false, &[*rr], &[]);
        }
        b.finish(&mut p);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        let main = p.funcs.iter().position(|f| f.name == "main").unwrap();
        let mut rows: Vec<String> = s.summaries[main]
            .as_ref()
            .unwrap()
            .rows
            .iter()
            .map(|r| format!("{:?} {}", r.key(), r.keeps))
            .collect();
        rows.sort();
        rows
    };
    let a = run(false);
    let b = run(true);
    assert_eq!(a, b, "the same summary rows in both orders");
}
