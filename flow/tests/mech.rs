//! One test per mechanism of the local solve and the call composition, on
//! hand-built Flow IR. Each mechanism has a TRUE case (the flow exists and
//! must be found) and a FALSE case (no flow, or only a guess).

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

const CAT: &str = r#"
kinds = ["remote", "stored"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "src.Both"
out = "Return(0)"
kinds = ["remote", "stored"]

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "sink.Two"
arg = 1
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "sink.Stored"
arg = 0
class = "audit"
accepts = ["stored"]

[[summary]]
callee = "san.Clean"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[barrier]]
callee = "san.Clean"
out = "Return(0)"
clears = ["remote"]

[[guard]]
callee = "validator.Validate"
arg = 0
outcome = "nil"
clears = ["remote"]

[[guard]]
callee = "validator.OnlyStored"
arg = 0
outcome = "nil"
clears = ["stored"]
"#;

const S: Class = Class::TypeString;
const T: Class = Class::TypeStruct;

fn source(b: &mut FuncBuilder, p: &mut Program) -> NodeId {
    let c = p.extern_callee("src.Get");
    b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0]
}

fn sink(b: &mut FuncBuilder, p: &mut Program, n: NodeId) {
    let c = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(c), false, &[n], &[]);
}

struct World {
    prog: Program,
}

impl World {
    fn new() -> World {
        World {
            prog: Program::new(),
        }
    }
    fn func(&mut self, name: &str) -> (u32, FuncBuilder) {
        let id = self.prog.declare(name);
        (id, FuncBuilder::new(id, name))
    }
    fn solve(mut self) -> Outcome {
        self.prog.seal();
        let cat = Catalog::parse(CAT, &mut self.prog).expect("catalog");
        let mut s = Solver::<CheapestSet>::new(&self.prog, &cat);
        s.solve_all();
        let findings = s.findings();
        let stats = s.stats.clone();
        Outcome { findings, stats }
    }
}

struct Outcome {
    findings: Vec<Finding>,
    stats: flow::solve::Stats,
}

impl Outcome {
    fn count(&self) -> usize {
        self.findings.len()
    }
    fn only(&self) -> &Finding {
        assert_eq!(
            self.findings.len(),
            1,
            "expected one finding, got {:#?}",
            self.findings
                .iter()
                .map(|f| (&f.sink_class, f.tier, &f.guesses))
                .collect::<Vec<_>>()
        );
        &self.findings[0]
    }
}

fn main_only(build: impl FnOnce(&mut Program, &mut FuncBuilder)) -> Outcome {
    let mut w = World::new();
    let (id, mut b) = w.func("main");
    build(&mut w.prog, &mut b);
    b.finish(&mut w.prog);
    let _ = id;
    w.solve()
}

// ---- sibling field ----

fn sibling(read: &str) -> Outcome {
    main_only(|p, b| {
        let a = p.field("A");
        let bb = p.field("B");
        let v = source(b, p);
        let s = b.local(T);
        b.store(v, a, s);
        let out = b.local(S);
        b.load(s, if read == "A" { a } else { bb }, out);
        sink(b, p, out);
    })
}

#[test]
fn sibling_field_true() {
    let o = sibling("A");
    let f = o.only();
    assert_eq!(f.tier, 1);
    eprintln!("ROUTE sibling_field_true\n{}", f.route_text());
}

#[test]
fn sibling_field_false() {
    assert_eq!(sibling("B").count(), 0);
}

// ---- residual path through a pass-through: id(r).B ----

fn residual(read: &str) -> Outcome {
    let mut w = World::new();
    let a = w.prog.field("A");
    let bf = w.prog.field("B");
    let (id_fn, mut idb) = w.func("id");
    let pnode = idb.param(0, T);
    let r = idb.ret(0, T);
    idb.copy(pnode, r);
    idb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let v = source(&mut m, &mut w.prog);
    let obj = m.local(T);
    m.store(v, bf, obj);
    let (_, res) = m.call(
        Disp::Static,
        static_call(Callee::Func(id_fn)),
        false,
        &[obj],
        &[T],
    );
    let out = m.local(S);
    m.load(res[0], if read == "B" { bf } else { a }, out);
    sink(&mut m, &mut w.prog, out);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn residual_path_true() {
    let o = residual("B");
    assert_eq!(o.only().tier, 1);
}

#[test]
fn residual_path_false() {
    assert_eq!(residual("A").count(), 0);
}

// ---- struct value copy against pointer alias ----

fn alias(by_pointer: bool) -> Outcome {
    main_only(|p, b| {
        let f = p.field("f");
        let t = source(b, p);
        let s = b.local(T);
        let q = b.local(T);
        if by_pointer {
            // p := &s; q := p; q.f = t; sink(p.f)
            let ptr = b.local(T);
            b.same(ptr, s);
            b.same(ptr, q);
            b.store(t, f, q);
            let out = b.local(S);
            b.load(ptr, f, out);
            sink(b, p, out);
        } else {
            // q := s (a value copy); q.f = t; sink(s.f)
            let q2 = b.local(T);
            b.copy(s, q);
            b.copy(q, q2);
            b.store(t, f, q2);
            let out = b.local(S);
            b.load(s, f, out);
            sink(b, p, out);
        }
    })
}

#[test]
fn pointer_alias_true() {
    assert_eq!(alias(true).only().tier, 1);
}

#[test]
fn value_copy_false() {
    assert_eq!(alias(false).count(), 0);
}

// ---- overwrite with clear ----

fn overwrite(cleared_field: &str) -> Outcome {
    main_only(|p, b| {
        let f = p.field("f");
        let g = p.field("g");
        let v = source(b, p);
        let clean = b.constant(p, "clean", S);
        let x1 = b.local(T);
        let x2 = b.local(T);
        b.store(v, f, x1);
        // x.<field> = clean: the old data under that field does not pass
        let c = if cleared_field == "f" { f } else { g };
        b.copy_clearing(x1, x2, c);
        b.store(clean, c, x2);
        let out = b.local(S);
        b.load(x2, f, out);
        sink(b, p, out);
    })
}

#[test]
fn overwrite_other_field_true() {
    assert_eq!(overwrite("g").only().tier, 1);
}

#[test]
fn overwrite_same_field_false() {
    assert_eq!(overwrite("f").count(), 0);
}

// ---- write through a pointer parameter (ArgOut) ----

fn arg_out(read: &str) -> Outcome {
    let mut w = World::new();
    let f = w.prog.field("f");
    let g = w.prog.field("g");
    let (fill, mut fb) = w.func("fill");
    let pn = fb.param(0, Class::TypeStructPointer);
    let v = source(&mut fb, &mut w.prog);
    fb.store(v, f, pn);
    fb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let t = m.local(Class::TypeStructPointer);
    m.call(
        Disp::Static,
        static_call(Callee::Func(fill)),
        false,
        &[t],
        &[],
    );
    let out = m.local(S);
    m.load(t, if read == "f" { f } else { g }, out);
    sink(&mut m, &mut w.prog, out);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn write_through_pointer_true() {
    assert_eq!(arg_out("f").only().tier, 1);
}

#[test]
fn write_through_pointer_false() {
    assert_eq!(arg_out("g").count(), 0);
}

// ---- source inside a helper ----

fn helper(returns_source: bool) -> Outcome {
    let mut w = World::new();
    let (h, mut hb) = w.func("helper");
    let r = hb.ret(0, S);
    if returns_source {
        let v = source(&mut hb, &mut w.prog);
        hb.copy(v, r);
    } else {
        let c = hb.constant(&mut w.prog, "const", S);
        hb.copy(c, r);
    }
    hb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let (_, res) = m.call(Disp::Static, static_call(Callee::Func(h)), false, &[], &[S]);
    sink(&mut m, &mut w.prog, res[0]);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn source_in_helper_true() {
    let o = helper(true);
    let f = o.only();
    assert_eq!(f.tier, 1);
    eprintln!("ROUTE source_in_helper_true\n{}", f.route_text());
    assert!(
        f.route.iter().all(|h| !h.func.is_empty()),
        "each hop names its function: {}",
        f.route_text()
    );
}

#[test]
fn source_in_helper_false() {
    assert_eq!(helper(false).count(), 0);
}

// ---- callee with no body: error result, context carrier, tier 2 ----

fn no_body(arg: Class, result: Class) -> Outcome {
    main_only(|p, b| {
        let v = source(b, p);
        let x = b.local(arg);
        b.copy(v, x);
        let c = p.extern_callee("ext.Call");
        let (_, res) = b.call(Disp::Static, static_call(c), false, &[x], &[result]);
        sink(b, p, res[0]);
    })
}

#[test]
fn no_body_data_result_true_tier2() {
    let o = no_body(S, S);
    let f = o.only();
    assert_eq!(f.tier, 2);
    assert!(
        matches!(f.guesses[0], Guess::Leaf { .. }),
        "{:?}",
        f.guesses
    );
    assert!(
        f.route_text().contains("ext.Call"),
        "route must name the callee:\n{}",
        f.route_text()
    );
    eprintln!("ROUTE no_body_data_result_true_tier2\n{}", f.route_text());
    assert!(
        f.route.iter().all(|h| !h.func.is_empty()),
        "each hop names its function: {}",
        f.route_text()
    );
}

#[test]
fn no_body_error_result_false() {
    assert_eq!(no_body(S, Class::TypeError).count(), 0);
}

#[test]
fn context_argument_false() {
    assert_eq!(no_body(Class::TypeContext, S).count(), 0);
}

#[test]
fn opaque_types_true_tier2_untyped() {
    let o = no_body(Class::TypeOpaque, Class::TypeOpaque);
    let f = o.only();
    assert_eq!(f.tier, 2);
    assert!(
        f.guesses.iter().any(|g| matches!(g, Guess::Untyped(_))),
        "{:?}",
        f.guesses
    );
}

#[test]
fn constant_result_with_body_false_and_without_body_tier2() {
    let mut w = World::new();
    let (k, mut kb) = w.func("constant");
    let _x = kb.param(0, S);
    let r = kb.ret(0, S);
    let c = kb.constant(&mut w.prog, "c", S);
    kb.copy(c, r);
    kb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let v = source(&mut m, &mut w.prog);
    let (_, res) = m.call(
        Disp::Static,
        static_call(Callee::Func(k)),
        false,
        &[v],
        &[S],
    );
    sink(&mut m, &mut w.prog, res[0]);
    m.finish(&mut w.prog);
    assert_eq!(
        w.solve().count(),
        0,
        "a body that returns a constant gives no flow"
    );
}

// ---- guards ----

fn guarded(callee: &str, outcome: Out) -> Outcome {
    main_only(|p, b| {
        let v = source(b, p);
        let c = p.extern_callee(callee);
        let (site, _) = b.call(
            Disp::Static,
            static_call(c),
            false,
            &[v],
            &[Class::TypeError],
        );
        let v2 = b.local(S);
        b.copy_guarded(v, v2, site, 0, outcome, 0);
        sink(b, p, v2);
    })
}

#[test]
fn guard_catalog_false() {
    assert_eq!(guarded("validator.Validate", Out::Nil).count(), 0);
}

#[test]
fn guard_other_outcome_true() {
    assert_eq!(guarded("validator.Validate", Out::NotNil).only().tier, 1);
}

#[test]
fn guard_other_kind_true() {
    assert_eq!(guarded("validator.OnlyStored", Out::Nil).only().tier, 1);
}

fn wrapper_guard(outcome: Out) -> Outcome {
    let mut w = World::new();
    let (chk, mut cb) = w.func("check");
    let x = cb.param(0, S);
    let r = cb.ret(0, Class::TypeError);
    let c = w.prog.extern_callee("validator.Validate");
    let (_, res) = cb.call(
        Disp::Static,
        static_call(c),
        false,
        &[x],
        &[Class::TypeError],
    );
    cb.copy(res[0], r);
    cb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let v = source(&mut m, &mut w.prog);
    let (site, _) = m.call(
        Disp::Static,
        static_call(Callee::Func(chk)),
        false,
        &[v],
        &[Class::TypeError],
    );
    let v2 = m.local(S);
    m.copy_guarded(v, v2, site, 0, outcome, 0);
    sink(&mut m, &mut w.prog, v2);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn guard_exported_by_wrapper_false() {
    assert_eq!(wrapper_guard(Out::Nil).count(), 0);
}

#[test]
fn guard_exported_by_wrapper_other_outcome_true() {
    assert_eq!(wrapper_guard(Out::NotNil).only().tier, 1);
}

// ---- interface dispatch with a type filter ----

fn dispatch(recv_type: Option<&str>) -> Outcome {
    let mut w = World::new();
    let ta = w.prog.type_id("A");
    let tb = w.prog.type_id("B");
    let (da, mut ab) = w.func("A.Do");
    let rcv = ab.receiver(T);
    let _ = rcv;
    let x = ab.param(0, S);
    sink(&mut ab, &mut w.prog, x);
    ab.finish(&mut w.prog);
    let (db, mut bb) = w.func("B.Do");
    bb.receiver(T);
    bb.param(0, S);
    bb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let v = source(&mut m, &mut w.prog);
    let r = match recv_type {
        Some(t) => {
            let n = m.local(T);
            let id = if t == "A" { ta } else { tb };
            m.typed(n, id);
            let i = m.local(Class::TypeInterface);
            m.copy(n, i);
            i
        }
        None => m.local(Class::TypeInterface),
    };
    let cands = vec![
        Candidate {
            callee: Callee::Func(da),
            recv_type: ta,
        },
        Candidate {
            callee: Callee::Func(db),
            recv_type: tb,
        },
    ];
    m.call(Disp::Interface, cands, true, &[r, v], &[]);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn interface_type_filter_keeps_one_true() {
    let f = dispatch(Some("A")).findings.remove(0);
    assert_eq!(f.tier, 1, "one target left after the filter: no guess");
}

#[test]
fn interface_type_filter_drops_other_false() {
    assert_eq!(dispatch(Some("B")).count(), 0);
}

#[test]
fn interface_without_type_both_targets_tier2() {
    let o = dispatch(None);
    let f = o.only();
    assert_eq!(f.tier, 2);
    assert!(
        f.guesses.iter().any(|g| matches!(g, Guess::Disp { .. })),
        "{:?}",
        f.guesses
    );
}

// ---- function values ----

/// `f := func(s) { sink(s) }; f(src)`  (or a callback that ignores s)
fn closure_call(uses_arg: bool) -> Outcome {
    let mut w = World::new();
    let (lam, mut lb) = w.func("lambda");
    let s = lb.param(0, S);
    if uses_arg {
        sink(&mut lb, &mut w.prog, s);
    }
    lb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let f = m.func_ref(lam);
    let f2 = m.local(Class::TypeFunction);
    m.copy(f, f2);
    let v = source(&mut m, &mut w.prog);
    m.call_value(f2, &[v], &[]);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn closure_call_true() {
    assert_eq!(closure_call(true).only().tier, 1);
}

#[test]
fn closure_call_false() {
    assert_eq!(closure_call(false).count(), 0);
}

/// A closure that captures a tainted variable.
fn closure_capture(captured_is_tainted: bool) -> Outcome {
    let mut w = World::new();
    let (lam, mut lb) = w.func("lambda");
    let x = lb.capture_param(0, 0, S);
    sink(&mut lb, &mut w.prog, x);
    lb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let f = m.func_ref(lam);
    let v = if captured_is_tainted {
        source(&mut m, &mut w.prog)
    } else {
        m.constant(&mut w.prog, "c", S)
    };
    m.store(v, Content::capture(0), f);
    m.call_value(f, &[], &[]);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn closure_capture_true() {
    assert_eq!(closure_capture(true).only().tier, 1);
}

#[test]
fn closure_capture_false() {
    assert_eq!(closure_capture(false).count(), 0);
}

/// `run(f) { f(src()) }` and `main { run(func(s) { sink(s) }) }`
fn run_callback(callback_uses_arg: bool) -> Outcome {
    let mut w = World::new();
    let (lam, mut lb) = w.func("lambda");
    let s = lb.param(0, S);
    if callback_uses_arg {
        sink(&mut lb, &mut w.prog, s);
    }
    lb.finish(&mut w.prog);
    let (run, mut rb) = w.func("run");
    let fp = rb.param(0, Class::TypeFunction);
    let v = source(&mut rb, &mut w.prog);
    rb.call_value(fp, &[v], &[]);
    rb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let f = m.func_ref(lam);
    m.call(
        Disp::Static,
        static_call(Callee::Func(run)),
        false,
        &[f],
        &[],
    );
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn run_callback_true() {
    let o = run_callback(true);
    let f = o.only();
    assert_eq!(f.tier, 1);
    eprintln!("ROUTE run_callback_true\n{}", f.route_text());
    assert!(
        f.route.iter().all(|h| !h.func.is_empty()),
        "each hop names its function: {}",
        f.route_text()
    );
}

#[test]
fn run_callback_false() {
    assert_eq!(run_callback(false).count(), 0);
}

/// `a(f) { b(f) }`, `b(g) { g(src()) }`, `main { a(func(s) { sink(s) }) }`
fn callback_two_levels(uses_arg: bool) -> Outcome {
    let mut w = World::new();
    let (lam, mut lb) = w.func("lambda");
    let s = lb.param(0, S);
    if uses_arg {
        sink(&mut lb, &mut w.prog, s);
    }
    lb.finish(&mut w.prog);
    let (bf, mut bb) = w.func("b");
    let g = bb.param(0, Class::TypeFunction);
    let v = source(&mut bb, &mut w.prog);
    bb.call_value(g, &[v], &[]);
    bb.finish(&mut w.prog);
    let (af, mut ab) = w.func("a");
    let f = ab.param(0, Class::TypeFunction);
    ab.call(
        Disp::Static,
        static_call(Callee::Func(bf)),
        false,
        &[f],
        &[],
    );
    ab.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let fr = m.func_ref(lam);
    m.call(
        Disp::Static,
        static_call(Callee::Func(af)),
        false,
        &[fr],
        &[],
    );
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn callback_two_levels_true() {
    let o = callback_two_levels(true);
    let f = o.only();
    assert_eq!(f.tier, 1);
    eprintln!("ROUTE callback_two_levels_true\n{}", f.route_text());
    assert!(
        f.route_text().contains("data at Param(0).Parameter(0)"),
        "an open row names the parameter index: {}",
        f.route_text()
    );
    assert!(
        f.route.iter().all(|h| !h.func.is_empty()),
        "each hop names its function: {}",
        f.route_text()
    );
}

#[test]
fn callback_two_levels_false() {
    assert_eq!(callback_two_levels(false).count(), 0);
}

/// The result of the callback flows back: `apply(f) string { return f(src()) }`
fn callback_return(callback_returns_arg: bool) -> Outcome {
    let mut w = World::new();
    let (lam, mut lb) = w.func("lambda");
    let s = lb.param(0, S);
    let r = lb.ret(0, S);
    if callback_returns_arg {
        lb.copy(s, r);
    } else {
        let c = lb.constant(&mut w.prog, "c", S);
        lb.copy(c, r);
    }
    lb.finish(&mut w.prog);
    let (ap, mut ab) = w.func("apply");
    let f = ab.param(0, Class::TypeFunction);
    let v = source(&mut ab, &mut w.prog);
    let (_, res) = ab.call_value(f, &[v], &[S]);
    let r = ab.ret(0, S);
    ab.copy(res[0], r);
    ab.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let fr = m.func_ref(lam);
    let (_, res) = m.call(
        Disp::Static,
        static_call(Callee::Func(ap)),
        false,
        &[fr],
        &[S],
    );
    sink(&mut m, &mut w.prog, res[0]);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn callback_return_true() {
    assert_eq!(callback_return(true).only().tier, 1);
}

#[test]
fn callback_return_false() {
    assert_eq!(callback_return(false).count(), 0);
}

// ---- map constant keys ----

fn map_keys(write: &str, read: &str) -> Outcome {
    main_only(|p, b| {
        let key = |p: &mut Program, k: &str| Content::map_value_at(p.constant(k));
        let v = source(b, p);
        let m = b.local(Class::TypeMap);
        let wc = if write == "?" {
            Content::map_value()
        } else {
            key(p, write)
        };
        b.store(v, wc, m);
        let out = b.local(S);
        let rc = if read == "?" {
            Content::map_value()
        } else {
            key(p, read)
        };
        b.load(m, rc, out);
        sink(b, p, out);
    })
}

#[test]
fn map_same_constant_key_true() {
    assert_eq!(map_keys("a", "a").only().tier, 1);
}

#[test]
fn map_other_constant_key_false() {
    assert_eq!(map_keys("a", "b").count(), 0);
}

#[test]
fn map_computed_read_true() {
    assert_eq!(map_keys("a", "?").only().tier, 1);
}

// ---- sink argument position ----

fn sink_position(tainted_arg: usize) -> Outcome {
    main_only(|p, b| {
        let v = source(b, p);
        let clean = b.constant(p, "c", S);
        let args = if tainted_arg == 1 {
            [clean, v]
        } else {
            [v, clean]
        };
        let c = p.extern_callee("sink.Two");
        b.call(Disp::Static, static_call(c), false, &args, &[]);
    })
}

#[test]
fn sink_argument_position_true() {
    assert_eq!(sink_position(1).only().tier, 1);
}

#[test]
fn sink_argument_position_false() {
    assert_eq!(sink_position(0).count(), 0);
}

// ---- sanitizer per kind; a second path is not sanitized ----

fn sanitizer(second_path: bool, sink_name: &str) -> Outcome {
    main_only(|p, b| {
        let c = p.extern_callee("src.Both");
        let v = b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0];
        let san = p.extern_callee("san.Clean");
        let cleaned = b.call(Disp::Static, static_call(san), false, &[v], &[S]).1[0];
        let joined = b.local(S);
        b.copy(cleaned, joined);
        if second_path {
            b.copy(v, joined);
        }
        let k = p.extern_callee(sink_name);
        b.call(Disp::Static, static_call(k), false, &[joined], &[]);
    })
}

#[test]
fn sanitizer_clears_its_kind_false() {
    assert_eq!(sanitizer(false, "sink.Do").count(), 0);
}

#[test]
fn sanitizer_keeps_other_kind_true() {
    let o = sanitizer(false, "sink.Stored");
    assert_eq!(o.only().tier, 1, "stored passes the sanitizer");
    assert_eq!(o.only().sink_class, "audit");
}

#[test]
fn sanitizer_second_path_not_sanitized_true() {
    assert_eq!(sanitizer(true, "sink.Do").only().tier, 1);
}

// ---- recursion ----

fn self_recursion(returns_arg_in_base_case: bool) -> Outcome {
    let mut w = World::new();
    let (f, mut fb) = w.func("f");
    let x = fb.param(0, S);
    let r = fb.ret(0, S);
    if returns_arg_in_base_case {
        fb.copy(x, r);
    } else {
        let c = fb.constant(&mut w.prog, "base", S);
        fb.copy(c, r);
    }
    let (_, res) = fb.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        &[x],
        &[S],
    );
    fb.copy(res[0], r);
    fb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let v = source(&mut m, &mut w.prog);
    let (_, res) = m.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        &[v],
        &[S],
    );
    sink(&mut m, &mut w.prog, res[0]);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn self_recursion_true() {
    assert_eq!(self_recursion(true).only().tier, 1);
}

#[test]
fn self_recursion_false() {
    assert_eq!(self_recursion(false).count(), 0);
}

fn mutual_recursion(g_forwards: bool) -> Outcome {
    let mut w = World::new();
    let (f, mut fb) = w.func("f");
    let (g, mut gb) = w.func("g");
    let x = fb.param(0, S);
    let r = fb.ret(0, S);
    fb.copy(x, r);
    let (_, res) = fb.call(
        Disp::Static,
        static_call(Callee::Func(g)),
        false,
        &[x],
        &[S],
    );
    fb.copy(res[0], r);
    fb.finish(&mut w.prog);
    let y = gb.param(0, S);
    let gr = gb.ret(0, S);
    if g_forwards {
        let (_, res) = gb.call(
            Disp::Static,
            static_call(Callee::Func(f)),
            false,
            &[y],
            &[S],
        );
        gb.copy(res[0], gr);
    } else {
        let c = gb.constant(&mut w.prog, "c", S);
        gb.copy(c, gr);
    }
    gb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let v = source(&mut m, &mut w.prog);
    let (_, res) = m.call(
        Disp::Static,
        static_call(Callee::Func(g)),
        false,
        &[v],
        &[S],
    );
    sink(&mut m, &mut w.prog, res[0]);
    m.finish(&mut w.prog);
    w.solve()
}

#[test]
fn mutual_recursion_true() {
    assert_eq!(mutual_recursion(true).only().tier, 1);
}

#[test]
fn mutual_recursion_false() {
    assert_eq!(mutual_recursion(false).count(), 0);
}

// ---- path over K ----

/// Store the source under `depth` nested fields, then read `read` of them.
fn deep(depth: usize, read_sibling: bool) -> Outcome {
    main_only(|p, b| {
        let fields: Vec<Content> = (0..depth).map(|i| p.field(&format!("f{i}"))).collect();
        let other = p.field("other");
        let v = source(b, p);
        // the innermost field is written first
        let mut cur = v;
        let mut objs = Vec::new();
        for c in fields.iter().rev() {
            let o = b.local(T);
            b.store(cur, *c, o);
            objs.push(o);
            cur = o;
        }
        // read back from the outermost object: f0, f1, ...
        let mut node = cur;
        for (i, c) in fields.iter().enumerate() {
            let n = b.local(if i + 1 == depth { S } else { T });
            let c = if read_sibling && i + 1 == depth {
                other
            } else {
                *c
            };
            b.load(node, c, n);
            node = n;
        }
        sink(b, p, node);
    })
}

#[test]
fn path_within_k_true_and_sibling_false() {
    set_long_paths(true);
    assert_eq!(deep(K, false).only().tier, 1);
    assert_eq!(deep(K, true).count(), 0);
}

#[test]
fn path_over_k_fires_only_with_widened() {
    set_long_paths(true);
    let t = deep(K + 1, false);
    let f = t.only();
    assert_eq!(f.tier, 2);
    assert!(
        f.guesses.iter().any(|g| matches!(g, Guess::Widened)),
        "{:?}",
        f.guesses
    );
    // the sibling of the deepest field is under the cut: it fires, but only
    // with the widened guess on the record
    let s = deep(K + 1, true);
    let f = s.only();
    assert!(
        f.guesses.iter().any(|g| matches!(g, Guess::Widened)),
        "{:?}",
        f.guesses
    );
}

// ---- limits are counted, never silent ----

#[test]
fn paths_per_node_limit_is_counted() {
    let o = main_only(|p, b| {
        let obj = b.local(T);
        for i in 0..40 {
            let f = p.field(&format!("w{i}"));
            let v = source(b, p);
            b.store(v, f, obj);
        }
        let out = b.local(S);
        let f = p.field("w3");
        b.load(obj, f, out);
        sink(b, p, out);
    });
    assert!(
        o.stats.paths_per_node > 0,
        "the limit event must be counted: {:?}",
        o.stats
    );
    assert!(o.count() >= 1, "a collapsed path still reaches the sink");
}

#[test]
fn output_is_deterministic() {
    let a = format!(
        "{:?}",
        closure_capture(true)
            .findings
            .iter()
            .map(|f| (f.sink_site, f.route_text()))
            .collect::<Vec<_>>()
    );
    let b = format!(
        "{:?}",
        closure_capture(true)
            .findings
            .iter()
            .map(|f| (f.sink_site, f.route_text()))
            .collect::<Vec<_>>()
    );
    assert_eq!(a, b);
}

// ---- the whole output is deterministic; the weight is a parameter ----

fn build_mixed() -> Program {
    let mut w = World::new();
    let (lam, mut lb) = w.func("lambda");
    let s = lb.param(0, S);
    sink(&mut lb, &mut w.prog, s);
    lb.finish(&mut w.prog);
    let (run, mut rb) = w.func("run");
    let fp = rb.param(0, Class::TypeFunction);
    let v = source(&mut rb, &mut w.prog);
    rb.call_value(fp, &[v], &[]);
    rb.finish(&mut w.prog);
    let (f, mut fb) = w.func("f");
    let x = fb.param(0, S);
    let r = fb.ret(0, S);
    fb.copy(x, r);
    let (_, res) = fb.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        &[x],
        &[S],
    );
    fb.copy(res[0], r);
    fb.finish(&mut w.prog);
    let (_, mut m) = w.func("main");
    let fr = m.func_ref(lam);
    m.call(
        Disp::Static,
        static_call(Callee::Func(run)),
        false,
        &[fr],
        &[],
    );
    let v = source(&mut m, &mut w.prog);
    let (_, res) = m.call(
        Disp::Static,
        static_call(Callee::Func(f)),
        false,
        &[v],
        &[S],
    );
    let c = w.prog.extern_callee("ext.Call");
    let (_, r2) = m.call(Disp::Static, static_call(c), false, &[res[0]], &[S]);
    sink(&mut m, &mut w.prog, r2[0]);
    m.finish(&mut w.prog);
    w.prog.seal();
    w.prog
}

#[test]
fn summaries_and_findings_are_identical_between_runs() {
    let render = || {
        let mut p = build_mixed();
        let cat = Catalog::parse(CAT, &mut p).unwrap();
        let mut s = Solver::<CheapestSet>::new(&p, &cat);
        s.solve_all();
        let rows = format!("{:?}", s.summaries);
        let found: Vec<String> = s
            .findings()
            .iter()
            .map(|f| format!("{:?} {}", f.guesses, f.route_text()))
            .collect();
        (rows, found)
    };
    let (a, fa) = render();
    let (b, fb) = render();
    assert_eq!(a, b);
    assert_eq!(fa, fb);
    assert!(fa.len() >= 2);
}

#[test]
fn solver_is_generic_over_the_weight() {
    let mut p = build_mixed();
    let cat = Catalog::parse(CAT, &mut p).unwrap();
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let found = s.findings();
    let mut t = Solver::<CheapestSet>::new(&p, &cat);
    t.solve_all();
    let base = t.findings();
    assert_eq!(found.len(), base.len());
    for (a, b) in found.iter().zip(&base) {
        assert_eq!((a.tier, a.sink_site), (b.tier, b.sink_site));
    }
}

#[test]
fn rows_per_function_limit_is_counted() {
    let mut w = World::new();
    let (_, mut m) = w.func("main");
    for i in 0..30 {
        let f = w.prog.field(&format!("g{i}"));
        let v = source(&mut m, &mut w.prog);
        let o = m.local(T);
        m.store(v, f, o);
        sink(&mut m, &mut w.prog, o);
    }
    m.finish(&mut w.prog);
    w.prog.seal();
    let cat = Catalog::parse(CAT, &mut w.prog).unwrap();
    let mut s = Solver::<CheapestSet>::new(&w.prog, &cat);
    s.limits.rows_per_function = 20;
    s.solve_all();
    assert!(s.stats.rows_per_function > 0, "{:?}", s.stats);
    assert!(!s.findings().is_empty());
}

// ---- the wider typed default: writes into the receiver or a pointer argument ----

/// `ext.Call(recv, tainted)` with a receiver of class `recv`, then a sink on
/// the receiver. `arg` is the class of the tainted argument.
fn leaf_out_receiver(recv: Class, arg: Class) -> Outcome {
    main_only(|p, b| {
        let v = source(b, p);
        let x = b.local(arg);
        b.copy(v, x);
        let r = b.local(recv);
        let c = p.extern_callee("ext.Add");
        b.call(Disp::Static, static_call(c), true, &[r, x], &[]);
        sink(b, p, r);
    })
}

/// `ext.Fill(tainted, dst)` with a destination of class `dst`, then a sink
/// on the destination.
fn leaf_out_argument(arg: Class, dst: Class) -> Outcome {
    main_only(|p, b| {
        let v = source(b, p);
        let x = b.local(arg);
        b.copy(v, x);
        let d = b.local(dst);
        let c = p.extern_callee("ext.Fill");
        b.call(Disp::Static, static_call(c), false, &[x, d], &[]);
        sink(b, p, d);
    })
}

#[test]
fn leaf_out_receiver_true() {
    for recv in [
        Class::TypePointer,
        Class::TypeStructPointer,
        Class::TypeCollection,
        Class::TypeMap,
        Class::TypeInterface,
    ] {
        let o = leaf_out_receiver(recv, S);
        let f = o.only();
        assert_eq!(f.tier, 2, "{recv:?}");
        assert!(
            matches!(
                f.guesses[0],
                Guess::LeafOut {
                    arg: 1,
                    target: 0,
                    ..
                }
            ),
            "{recv:?}: {:?}",
            f.guesses
        );
        assert!(f.route_text().contains("ext.Add"), "{}", f.route_text());
    }
}

#[test]
fn leaf_out_receiver_false() {
    // a receiver that is a value, a string, a context: nothing is written into it
    for recv in [Class::TypeStruct, S, Class::TypeContext, Class::TypeError] {
        assert_eq!(leaf_out_receiver(recv, S).count(), 0, "{recv:?}");
    }
    // an argument that is a context, an error or a number carries no data
    for arg in [Class::TypeContext, Class::TypeError, Class::TypeNumber] {
        assert_eq!(
            leaf_out_receiver(Class::TypePointer, arg).count(),
            0,
            "{arg:?}"
        );
    }
}

#[test]
fn leaf_out_argument_true() {
    for dst in [Class::TypePointer, Class::TypeStructPointer] {
        let o = leaf_out_argument(S, dst);
        let f = o.only();
        assert_eq!(f.tier, 2, "{dst:?}");
        assert!(
            matches!(
                f.guesses[0],
                Guess::LeafOut {
                    arg: 0,
                    target: 1,
                    ..
                }
            ),
            "{dst:?}: {:?}",
            f.guesses
        );
        assert!(f.route_text().contains("ext.Fill"), "{}", f.route_text());
    }
}

#[test]
fn leaf_out_argument_false() {
    // a destination that is not a pointer to data
    for dst in [
        S,
        Class::TypeStruct,
        Class::TypeContext,
        Class::TypeError,
        Class::TypeFunction,
        Class::TypeNumber,
    ] {
        assert_eq!(leaf_out_argument(S, dst).count(), 0, "{dst:?}");
    }
    // an argument that is a context or an error is never written anywhere
    for arg in [Class::TypeContext, Class::TypeError] {
        assert_eq!(
            leaf_out_argument(arg, Class::TypePointer).count(),
            0,
            "{arg:?}"
        );
    }
}

#[test]
fn leaf_out_does_not_write_an_argument_into_itself() {
    // one pointer argument, tainted: the sink after the call finds the flow
    // that the code has, without a guess
    let o = main_only(|p, b| {
        let v = source(b, p);
        let x = b.local(Class::TypePointer);
        b.copy(v, x);
        let c = p.extern_callee("ext.Touch");
        b.call(Disp::Static, static_call(c), false, &[x], &[]);
        sink(b, p, x);
    });
    let f = o.only();
    assert_eq!(f.tier, 1, "{:?}", f.guesses);
}

#[test]
fn leaf_out_sets_and_names_in_the_output() {
    let mut w = World::new();
    let (_, mut b) = w.func("main");
    let v = source(&mut b, &mut w.prog);
    let d = b.local(Class::TypePointer);
    let c = w.prog.extern_callee("ext.Fill");
    b.call(Disp::Static, static_call(c), false, &[v, d], &[]);
    sink(&mut b, &mut w.prog, d);
    b.finish(&mut w.prog);
    w.prog.seal();
    let cat = Catalog::parse(CAT, &mut w.prog).expect("catalog");
    let mut s = Solver::<MinSets>::new(&w.prog, &cat);
    s.solve_all();
    let fs = s.findings();
    assert_eq!(fs.len(), 1);
    assert_eq!(fs[0].guess_sets.len(), 1);
    assert!(!fs[0].guess_sets_truncated);
    let js = flow::cli::findings_json(&w.prog, &cat, &fs);
    assert!(
        js[0].guesses[0].starts_with("leaf_out:"),
        "{:?}",
        js[0].guesses
    );
    assert_eq!(js[0].guess_sets[0], js[0].guesses);
    assert!(
        s.stats.leaf_out_sites.len() == 1,
        "the call site is counted once"
    );
}
