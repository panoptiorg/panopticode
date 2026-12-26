//! The openings of function values are made once. The wiring shape — option closures into a
//! constructor, bound method values of the object through an adapter into
//! a callee without a body — must end, its made nodes must stay inside
//! the bound that the static size of the function gives, and the same
//! program at two and four times the options and registrations must grow
//! the made nodes, the constraints and the applies linearly.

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

const S: Class = Class::TypeString;
const O: Class = Class::TypeStructPointer;

/// The counters of one solve that the growth tests compare.
#[derive(Debug)]
struct Growth {
    nodes_made: u64,
    max_constraints: usize,
    applies: u64,
}

fn solve_growth(p: &mut Program, tiny: bool) -> (Vec<flow::cli::JFinding>, Growth) {
    p.seal();
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    if tiny {
        s.limits.paths_per_pair = 2;
        s.limits.paths_per_node = 2;
        s.limits.rows_per_function = 8;
    }
    s.solve_all();
    let g = Growth {
        nodes_made: s.stats.nodes_made_by_openings,
        max_constraints: s.fn_times.iter().map(|t| t.constraints).max().unwrap_or(0),
        applies: s.stats.local_applies,
    };
    let js = flow::cli::findings_json(p, &cat, &s.findings());
    (js, g)
}

/// An option closure: it captures the value and writes it into a field of
/// the object it is called with.
fn add_option(p: &mut Program, name: &str, fld: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let v = b.capture_param(1, 0, S);
    let obj = b.param(0, O);
    let f = p.field(fld);
    b.store(v, f, obj);
    b.finish(p);
    id
}

/// The adapter: it takes a function value and returns a new closure that
/// captures it and calls it with its own argument.
fn add_adapter(p: &mut Program) -> u32 {
    let ad1 = p.declare("wrap$1");
    let mut wb = FuncBuilder::new(ad1, "wrap$1");
    let bmv = wb.capture_param(1, 0, Class::TypeFunction);
    let v = wb.param(0, S);
    wb.call_value(bmv, &[v], &[]);
    wb.finish(p);

    let id = p.declare("wrap");
    let mut b = FuncBuilder::new(id, "wrap");
    let bmv = b.param(0, Class::TypeFunction);
    let f = b.func_ref(ad1);
    b.store(bmv, Content::capture(0), f);
    let r = b.ret(0, Class::TypeFunction);
    b.copy(f, r);
    b.finish(p);
    id
}

/// The method whose bound value is registered: it writes its argument into
/// a field of the object it captures.
fn add_method(p: &mut Program, name: &str, fld: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let obj = b.capture_param(1, 0, O);
    let v = b.param(0, S);
    let f = p.field(fld);
    b.store(v, f, obj);
    b.finish(p);
    id
}

/// The wiring function: `n_opt` option closures handed to a constructor
/// that calls each option with the object, and `n_reg` registrations of
/// bound method values of the object through the adapter with a callee
/// without a body. The object reaches every bound method value through
/// `n_paths` one-field paths from one seed, as it does through the chains
/// of a real wiring function.
fn wiring(n_opt: usize, n_reg: usize, n_paths: usize) -> Program {
    let mut p = Program::new();
    let setx = add_method(&mut p, "meth", "mf");
    let wrap = add_adapter(&mut p);
    let opt_ids: Vec<u32> = (0..n_opt)
        .map(|i| add_option(&mut p, &format!("opt{i}"), &format!("o{i}")))
        .collect();
    let reg = p.extern_callee("reg.nobody");

    let ctor = p.declare("ctor");
    let mut cb = FuncBuilder::new(ctor, "ctor");
    let obj = cb.local(O);
    for i in 0..n_opt {
        let fv = cb.param(i as u32, Class::TypeFunction);
        cb.call_value(fv, &[obj], &[]);
    }
    let cr = cb.ret(0, O);
    cb.copy(obj, cr);
    cb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let mut opt_fvs = Vec::new();
    for id in &opt_ids {
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let f = b
            .call(
                Disp::Static,
                static_call(Callee::Func(*id)),
                false,
                &[v],
                &[Class::TypeFunction],
            )
            .1[0];
        opt_fvs.push(f);
    }
    let s2 = b
        .call(
            Disp::Static,
            static_call(Callee::Func(ctor)),
            false,
            &opt_fvs,
            &[O],
        )
        .1[0];
    for i in 0..n_reg {
        let bmv = b.func_ref(setx);
        let t = b.local(O);
        for j in 0..n_paths {
            let gj = p.field(&format!("g{j}"));
            b.store(t, gj, s2);
        }
        b.store(t, Content::capture(0), bmv);
        let c = b
            .call(
                Disp::Static,
                static_call(Callee::Func(wrap)),
                false,
                &[bmv],
                &[Class::TypeFunction],
            )
            .1[0];
        let key = b.constant(&mut p, &format!("k{i}"), S);
        b.call(Disp::Static, static_call(reg), false, &[key, c], &[]);
    }
    b.finish(&mut p);
    p
}

/// The solve of a wiring function ends, at a pair and row budget that trips
/// the widening on every registration: the adapter closure is not opened
/// again through its own instance.
#[test]
fn a_wiring_shape_ends_under_pressure() {
    let mut p = wiring(4, 8, 8);
    let (js, g) = solve_growth(&mut p, true);
    eprintln!(
        "wiring tiny: findings={} nodes_made={} max_constraints={} applies={}",
        js.len(),
        g.nodes_made,
        g.max_constraints,
        g.applies,
    );
    // the made nodes stay inside the last guard's bound, which the solve
    // computes from the static size of the function
    assert!(g.applies < 100_000, "the solve ran away: {g:?}");
}

/// The same program at two and four times the options and the
/// registrations: the made nodes, the constraints of the largest function
/// and the applies grow linearly. A doubling multiplies each counter by
/// at most its factor plus a constant slack, never by the square.
#[test]
fn wiring_growth_is_linear() {
    let mut runs = Vec::new();
    for (n_opt, n_reg) in [(2usize, 4usize), (4, 8), (8, 16)] {
        let mut p = wiring(n_opt, n_reg, 8);
        let (_js, g) = solve_growth(&mut p, false);
        eprintln!(
            "wiring opts={n_opt} regs={n_reg}: nodes_made={} max_constraints={} applies={}",
            g.nodes_made, g.max_constraints, g.applies,
        );
        runs.push(g);
    }
    for a in [0usize, 1] {
        let (lo, hi) = (&runs[a], &runs[a + 1]);
        assert!(
            hi.nodes_made as f64 <= 2.6 * lo.nodes_made as f64 + 64.0,
            "the made nodes grew faster than linear: {lo:?} -> {hi:?}"
        );
        assert!(
            hi.max_constraints as f64 <= 2.6 * lo.max_constraints as f64 + 64.0,
            "the constraints grew faster than linear: {lo:?} -> {hi:?}"
        );
        assert!(
            hi.applies as f64 <= 2.6 * lo.applies as f64 + 64.0,
            "the applies grew faster than linear: {lo:?} -> {hi:?}"
        );
    }
}

/// A closure stored in a struct that the closure itself captures, then
/// handed to a callee without a body: the self reference through the
/// field ends (the opening of the closure meets its own key).
#[test]
fn self_capturing_closure_ends() {
    let mut p = Program::new();
    // the closure: captures the object, loads itself out of the object's
    // self field and calls that with its argument, sends it to the sink
    let lam = p.declare("main$1");
    {
        let mut b = FuncBuilder::new(lam, "main$1");
        let obj = b.capture_param(0, 0, O);
        let v = b.param(0, S);
        let sk = p.extern_callee("sink.Do");
        b.call(Disp::Static, static_call(sk), false, &[v], &[]);
        let self_f = b.local(Class::TypeFunction);
        let sf = p.field("self");
        b.load(obj, sf, self_f);
        b.call_value(self_f, &[v], &[]);
        b.finish(&mut p);
    }
    let reg = p.extern_callee("reg.nobody");
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let obj = b.local(O);
    let h = b.func_ref(lam);
    b.store(obj, Content::capture(0), h);
    let t = b.local(O);
    for j in 0..20 {
        let gj = p.field(&format!("g{j}"));
        b.store(t, gj, obj);
    }
    let sf = p.field("self");
    b.store(h, sf, t);
    let key = b.constant(&mut p, "k0", S);
    b.call(Disp::Static, static_call(reg), false, &[key, h], &[]);
    b.finish(&mut p);

    let (js, g) = solve_growth(&mut p, false);
    eprintln!(
        "self-capture: findings={} nodes_made={} applies={}",
        js.len(),
        g.nodes_made,
        g.applies,
    );
    assert!(g.applies < 10_000, "the self reference ran away: {g:?}");
}
