//! An open call port goes up to the caller that knows the value. A helper
//! function makes the object, adds the hook (a closure literal of the entry)
//! and runs it; the hook is a parameter of the helper, so the value is known
//! only one call up. The port of the stored hook's call must become an open
//! call port of the helper's summary on its own in port, so the caller that
//! knows the value closes it — through any number of helper levels.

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
const F: Class = Class::TypeFunction;

fn solve(p: &mut Program) -> Vec<flow::cli::JFinding> {
    p.seal();
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    s.solve_all();
    for name in ["run", "WithWrite", "Middle"] {
        if let Some(i) = p.funcs.iter().position(|f| f.name == name) {
            eprintln!("SUMMARY {name}:");
            if let Some(s) = &s.summaries[i] {
                for r in &s.rows {
                    eprintln!(
                        "  {:?} [{:?}] -> {:?} [{:?}]",
                        r.in_port, r.in_path, r.out_port, r.out_path
                    );
                }
            }
        }
    }
    flow::cli::findings_json(p, &cat, &s.findings())
}

/// The stored hook: it carries the source value in its capture and hands it
/// to a callee that sinks it.
fn add_hook(p: &mut Program) -> u32 {
    let lam = p.declare("main$1");
    let mut lb = FuncBuilder::new(lam, "main$1");
    let cap = lb.capture_param(2, 0, S);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[cap], &[]);
    lb.finish(p);
    lam
}

/// add(h, f): h.hooks = append(h.hooks, f)
fn add_add(p: &mut Program) -> u32 {
    let id = p.declare("add");
    let mut b = FuncBuilder::new(id, "add");
    let h = b.param(0, O);
    let f = b.param(1, F);
    let sl = b.local(Class::TypeCollection);
    b.load(h, p.field("hooks"), sl);
    let sl2 = b.local(Class::TypeCollection);
    b.copy(sl, sl2);
    b.store(f, Content::element(), sl2);
    b.store(sl2, p.field("hooks"), h);
    b.finish(p);
    id
}

/// run(h): fv = h.hooks[0]; fv(ctx)
fn add_run(p: &mut Program) -> u32 {
    let id = p.declare("run");
    let mut b = FuncBuilder::new(id, "run");
    let h = b.param(0, O);
    let sl = b.local(Class::TypeCollection);
    b.load(h, p.field("hooks"), sl);
    let fv = b.local(F);
    b.load(sl, Content::element(), fv);
    let ctx = b.local(S);
    b.call_value(fv, &[ctx], &[]);
    b.finish(p);
    id
}

fn build(one_more_level: bool) -> Program {
    let mut p = Program::new();
    let lam = add_hook(&mut p);
    let add_id = add_add(&mut p);
    let run_id = add_run(&mut p);

    // WithWrite(hook): h = new; h.add(hook); h.run()
    let with = p.declare("WithWrite");
    let mut wb = FuncBuilder::new(with, "WithWrite");
    let hook = wb.param(0, F);
    let h = wb.local(O);
    wb.call(
        Disp::Static,
        static_call(Callee::Func(add_id)),
        false,
        &[h, hook],
        &[],
    );
    wb.call(
        Disp::Static,
        static_call(Callee::Func(run_id)),
        false,
        &[h],
        &[],
    );
    wb.finish(&mut p);

    // two helper levels: Middle(hook) calls WithWrite(hook)
    let entry = p.declare("True");
    let mut eb = FuncBuilder::new(entry, "True");
    let x = eb
        .call(
            Disp::Static,
            static_call(p.extern_callee("src.Get")),
            false,
            &[],
            &[S],
        )
        .1[0];
    let f = eb.func_ref(lam);
    eb.store(x, Content::capture(0), f);
    let callee = if one_more_level {
        let middle = p.declare("Middle");
        let mut mb = FuncBuilder::new(middle, "Middle");
        let mhook = mb.param(0, F);
        mb.call(
            Disp::Static,
            static_call(Callee::Func(with)),
            false,
            &[mhook],
            &[],
        );
        mb.finish(&mut p);
        middle
    } else {
        with
    };
    eb.call(
        Disp::Static,
        static_call(Callee::Func(callee)),
        false,
        &[f],
        &[],
    );
    eb.finish(&mut p);
    p
}

/// The hook is a parameter of ONE helper level: the open call port of `run`
/// must reach `WithWrite`'s summary on `Param(0)`, and `True` closes it.
#[test]
fn a_one_helper_level() {
    let mut p = build(false);
    let js = solve(&mut p);
    eprintln!("ONE-LEVEL FINDINGS: {js:#?}");
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "{js:#?}");
    assert!(js[0].guesses.is_empty(), "{js:#?}");
}

/// The same through two helper levels.
#[test]
fn two_helper_levels() {
    let mut p = build(true);
    let js = solve(&mut p);
    eprintln!("TWO-LEVEL FINDINGS: {js:#?}");
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "{js:#?}");
    assert!(js[0].guesses.is_empty(), "{js:#?}");
}

/// The owner of the hook sits behind a pointer, and the function that runs
/// the hook loads its receiver through the deref: the loads of the owner
/// name the position below the pointee (`^.f3.[]`), while the store side
/// names it below the node itself (`f3.[]`). The rebase of the open call
/// must match the store-side path with the one-deref shift, or the hook's
/// port never closes. A direct match and a shifted match cannot both bind
/// a different value: the shifted form only fires when the direct match
/// fails, and the paths then disagree at the head (a Deref against a
/// field) — one path cannot be both below the bound node and below its
/// pointee at once.
#[test]
fn owner_pointer_shift() {
    let mut p = Program::new();
    // the stored hook: it hands its capture (the tainted value) to the sink
    let lam = p.declare("main$1");
    let mut lb = FuncBuilder::new(lam, "main$1");
    let cap = lb.capture_param(2, 0, S);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[cap], &[]);
    lb.finish(&mut p);

    // run(p): h = *p; fv = h.f3[0]; fv()
    let run_id = p.declare("run");
    let mut b = FuncBuilder::new(run_id, "run");
    let hp = b.param(0, O);
    let hh = b.local(O);
    b.load(hp, Content::deref(), hh);
    let sl = b.local(Class::TypeCollection);
    b.load(hh, p.field("f3"), sl);
    let fv = b.local(F);
    b.load(sl, Content::element(), fv);
    b.call_value(fv, &[], &[]);
    b.finish(&mut p);

    // handler(o, g): o.f3[0] = g; run(o)
    let hand = p.declare("handler");
    let mut hb = FuncBuilder::new(hand, "handler");
    let o = hb.param(0, O);
    let g = hb.param(1, F);
    let hsl = hb.local(Class::TypeCollection);
    hb.store(g, Content::element(), hsl);
    hb.store(hsl, p.field("f3"), o);
    hb.call(
        Disp::Static,
        static_call(Callee::Func(run_id)),
        false,
        &[o],
        &[],
    );
    hb.finish(&mut p);

    // entry: x = src.Get(); f = hook; f.cap0 = x; handler(o, f)
    let entry = p.declare("True");
    let mut eb = FuncBuilder::new(entry, "True");
    let x = eb
        .call(
            Disp::Static,
            static_call(p.extern_callee("src.Get")),
            false,
            &[],
            &[S],
        )
        .1[0];
    let f = eb.func_ref(lam);
    eb.store(x, Content::capture(0), f);
    let eo = eb.local(O);
    eb.call(
        Disp::Static,
        static_call(Callee::Func(hand)),
        false,
        &[eo, f],
        &[],
    );
    eb.finish(&mut p);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    eprintln!("OWNER-POINTER FINDINGS: {js:#?}");
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "{js:#?}");
    assert!(js[0].guesses.is_empty(), "{js:#?}");
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// A call passes more arguments than the callee declares: JavaScript drops
/// the extra ones. The parameters after the declared ones of a closure are
/// its captures: an extra argument must not bind to a capture. A closure
/// with no declared parameter and one capture, called with one tainted
/// argument: the tainted value does not reach the sink through the capture.
#[test]
fn extra_call_argument_binds_nothing() {
    let mut p = Program::new();
    // the closure: capture(0) -> sink.Do; the capture stays clean
    let lam = p.declare("main$1");
    let mut lb = FuncBuilder::new(lam, "main$1");
    let cap = lb.capture_param(0, 0, O);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[cap], &[]);
    lb.finish(&mut p);

    // entry: x = src.Get(); fv = hook; fv(x) — x is an extra argument
    let entry = p.declare("True");
    let mut eb = FuncBuilder::new(entry, "True");
    let x = eb
        .call(
            Disp::Static,
            static_call(p.extern_callee("src.Get")),
            false,
            &[],
            &[S],
        )
        .1[0];
    let f = eb.func_ref(lam);
    eb.call_value(f, &[x], &[]);
    eb.finish(&mut p);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    eprintln!("EXTRA-ARG FINDINGS: {js:#?}");
    assert!(
        js.is_empty(),
        "the extra argument must not flow into the capture: {js:#?}"
    );
    assert_eq!(s.stats.call_args_dropped, 1, "the extra arg is counted");
}
