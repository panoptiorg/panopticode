//! A function value stored in a field (or a slice field) of an object by
//! one function and called from another. The stored value is a closure with
//! a captured source value; the call of the loaded value must run the
//! closure and reach the sink. The shapes go from the smallest one up:
//! a plain field, a slice field with append and an indexed load, methods of
//! one receiver, and the full shape where the call sits inside a closure
//! that is handed to a callee without a body.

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

fn solve(p: &mut Program) -> Vec<flow::cli::JFinding> {
    p.seal();
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    // the shapes here are sized to pass a pair limit of 16 (20 paths of
    // one pair), whatever the default is
    s.limits.paths_per_pair = 16;
    s.solve_all();
    flow::cli::findings_json(p, &cat, &s.findings())
}

/// The closure `main$1`: its captured variable goes to the sink.
fn add_lam(p: &mut Program) -> u32 {
    let lam = p.declare("main$1");
    let mut lb = FuncBuilder::new(lam, "main$1");
    let x = lb.capture_param(0, 0, S);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[x], &[]);
    lb.finish(p);
    lam
}

/// A function value with the source stored into its capture 0.
fn make_hook(b: &mut FuncBuilder, p: &mut Program, lam: u32, clean: bool) -> NodeId {
    let f = b.func_ref(lam);
    if clean {
        let z = b.local(S);
        b.store(z, Content::capture(0), f);
    } else {
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.store(v, Content::capture(0), f);
    }
    f
}

/// A function value stored in a field of an object by one function,
/// loaded and called by another. No slice, no closure in between.
#[test]
fn a_field_store_and_load_then_call() {
    let mut p = Program::new();
    let lam = add_lam(&mut p);

    // setter(o, hook): o.hook = hook
    let setter = p.declare("setter");
    let mut sb = FuncBuilder::new(setter, "setter");
    let so = sb.param(0, Class::TypeStructPointer);
    let sh = sb.param(1, Class::TypeFunction);
    let hook = p.field("hook");
    sb.store(sh, hook, so);
    sb.finish(&mut p);

    // runner(o): fv = o.hook; fv()
    let runner = p.declare("runner");
    let mut rb = FuncBuilder::new(runner, "runner");
    let ro = rb.param(0, Class::TypeStructPointer);
    let fv = rb.local(Class::TypeFunction);
    rb.load(ro, hook, fv);
    rb.call_value(fv, &[], &[]);
    rb.finish(&mut p);

    // main: o = new; hook = main$1 with the source in its capture;
    // setter(o, hook); runner(o)
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(Class::TypeStructPointer);
    let h = make_hook(&mut b, &mut p, lam, false);
    let st = p.extern_callee("setter");
    b.call(
        Disp::Static,
        static_call(Callee::Func(setter)),
        false,
        &[o, h],
        &[],
    );
    let rn = p.extern_callee("runner");
    b.call(
        Disp::Static,
        static_call(Callee::Func(runner)),
        false,
        &[o],
        &[],
    );
    let _st = st;
    let _rn = rn;
    b.finish(&mut p);

    let js = solve(&mut p);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "exact paths and a known function: {js:#?}");
    assert!(js[0].guesses.is_empty(), "no guess: {js:#?}");
}

/// The same through a slice field: the hook is appended (a store below
/// the element content) and loaded by index.
#[test]
fn slice_field_append_and_indexed_load() {
    let mut p = Program::new();
    let lam = add_lam(&mut p);

    let queries = p.field("queries");
    let setter = p.declare("setter");
    let mut sb = FuncBuilder::new(setter, "setter");
    let so = sb.param(0, Class::TypeStructPointer);
    let sh = sb.param(1, Class::TypeFunction);
    // append: the slice grows; in the IR the value lands below the element
    // content of the field path
    let tmp = sb.local(Class::TypeCollection);
    sb.store(sh, Content::element(), tmp);
    sb.store(tmp, queries, so);
    sb.finish(&mut p);

    let runner = p.declare("runner");
    let mut rb = FuncBuilder::new(runner, "runner");
    let ro = rb.param(0, Class::TypeStructPointer);
    let sl = rb.local(Class::TypeCollection);
    rb.load(ro, queries, sl);
    let fv = rb.local(Class::TypeFunction);
    rb.load(sl, Content::element(), fv);
    rb.call_value(fv, &[], &[]);
    rb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(Class::TypeStructPointer);
    let h = make_hook(&mut b, &mut p, lam, false);
    b.call(
        Disp::Static,
        static_call(Callee::Func(setter)),
        false,
        &[o, h],
        &[],
    );
    b.call(
        Disp::Static,
        static_call(Callee::Func(runner)),
        false,
        &[o],
        &[],
    );
    b.finish(&mut p);

    let js = solve(&mut p);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "exact paths and a known function: {js:#?}");
    assert!(js[0].guesses.is_empty(), "no guess: {js:#?}");
}

/// The store is in a method `add` and the call in a method `run` of the
/// same receiver; a third function calls both.
#[test]
fn methods_of_one_receiver() {
    let mut p = Program::new();
    let lam = add_lam(&mut p);

    let queries = p.field("queries");
    // func (o) add(hook): o.queries = append(o.queries, hook)
    let add = p.declare("add");
    let mut ab = FuncBuilder::new(add, "add");
    let ao = ab.receiver(Class::TypeStructPointer);
    let ah = ab.param(0, Class::TypeFunction);
    let atmp = ab.local(Class::TypeCollection);
    ab.store(ah, Content::element(), atmp);
    ab.store(atmp, queries, ao);
    ab.finish(&mut p);

    // func (o) run(): fv = o.queries[0]; fv()
    let run = p.declare("run");
    let mut rb = FuncBuilder::new(run, "run");
    let ro = rb.receiver(Class::TypeStructPointer);
    let rsl = rb.local(Class::TypeCollection);
    rb.load(ro, queries, rsl);
    let rfv = rb.local(Class::TypeFunction);
    rb.load(rsl, Content::element(), rfv);
    rb.call_value(rfv, &[], &[]);
    rb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(Class::TypeStructPointer);
    let h = make_hook(&mut b, &mut p, lam, false);
    b.call(
        Disp::Static,
        static_call(Callee::Func(add)),
        true,
        &[o, h],
        &[],
    );
    b.call(
        Disp::Static,
        static_call(Callee::Func(run)),
        true,
        &[o],
        &[],
    );
    b.finish(&mut p);

    let js = solve(&mut p);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "exact paths and a known function: {js:#?}");
    assert!(js[0].guesses.is_empty(), "no guess: {js:#?}");
}

/// The full shape: the call of the loaded function value sits inside a
/// closure that is handed to a callee without a body.
#[test]
fn call_inside_closure_given_to_bodyless_callee() {
    let mut p = Program::new();
    let lam = add_lam(&mut p);

    let queries = p.field("queries");
    let add = p.declare("add");
    let mut ab = FuncBuilder::new(add, "add");
    let ao = ab.receiver(Class::TypeStructPointer);
    let ah = ab.param(0, Class::TypeFunction);
    let atmp = ab.local(Class::TypeCollection);
    ab.store(ah, Content::element(), atmp);
    ab.store(atmp, queries, ao);
    ab.finish(&mut p);

    // main$2 (the closure that runs): its captured variable is the object;
    // it loads the hook and calls it
    let inner = p.declare("main$2");
    let mut ib = FuncBuilder::new(inner, "main$2");
    let io = ib.capture_param(0, 0, Class::TypeStructPointer);
    let isl = ib.local(Class::TypeCollection);
    ib.load(io, queries, isl);
    let ifv = ib.local(Class::TypeFunction);
    ib.load(isl, Content::element(), ifv);
    ib.call_value(ifv, &[], &[]);
    ib.finish(&mut p);

    // run: makes main$2, stores the object into its capture, hands it to a
    // callee without a body
    let run = p.declare("run");
    let mut rb = FuncBuilder::new(run, "run");
    let ro = rb.receiver(Class::TypeStructPointer);
    let cl = rb.func_ref(inner);
    rb.store(ro, Content::capture(0), cl);
    let bf = p.extern_callee("beginfunc");
    rb.call(Disp::Static, static_call(bf), false, &[cl], &[]);
    rb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(Class::TypeStructPointer);
    let h = make_hook(&mut b, &mut p, lam, false);
    b.call(
        Disp::Static,
        static_call(Callee::Func(add)),
        true,
        &[o, h],
        &[],
    );
    b.call(
        Disp::Static,
        static_call(Callee::Func(run)),
        true,
        &[o],
        &[],
    );
    b.finish(&mut p);

    let js = solve(&mut p);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 2, "the bodiless callee is a guess: {js:#?}");
    assert_eq!(js[0].guesses.len(), 1, "exactly one guess: {js:#?}");
    assert!(
        js[0].guesses[0].contains("calls"),
        "the guess is `calls`: {js:#?}"
    );
}

/// FALSE twins: a hook stored in one object while another object is run
/// gives no finding; a hook whose captured value is clean gives no finding.
#[test]
fn hook_in_another_object_is_no_finding() {
    let mut p = Program::new();
    let lam = add_lam(&mut p);

    let hook = p.field("hook");
    let setter = p.declare("setter");
    let mut sb = FuncBuilder::new(setter, "setter");
    let so = sb.param(0, Class::TypeStructPointer);
    let sh = sb.param(1, Class::TypeFunction);
    sb.store(sh, hook, so);
    sb.finish(&mut p);

    let runner = p.declare("runner");
    let mut rb = FuncBuilder::new(runner, "runner");
    let ro = rb.param(0, Class::TypeStructPointer);
    let fv = rb.local(Class::TypeFunction);
    rb.load(ro, hook, fv);
    rb.call_value(fv, &[], &[]);
    rb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o1 = b.local(Class::TypeStructPointer);
    let o2 = b.local(Class::TypeStructPointer);
    let h = make_hook(&mut b, &mut p, lam, false);
    b.call(
        Disp::Static,
        static_call(Callee::Func(setter)),
        false,
        &[o1, h],
        &[],
    );
    b.call(
        Disp::Static,
        static_call(Callee::Func(runner)),
        false,
        &[o2],
        &[],
    );
    b.finish(&mut p);

    let js = solve(&mut p);
    assert!(js.is_empty(), "the hook is in o1, o2 is run: {js:#?}");
}

#[test]
fn clean_hook_is_no_finding() {
    let mut p = Program::new();
    let lam = add_lam(&mut p);

    let hook = p.field("hook");
    let setter = p.declare("setter");
    let mut sb = FuncBuilder::new(setter, "setter");
    let so = sb.param(0, Class::TypeStructPointer);
    let sh = sb.param(1, Class::TypeFunction);
    sb.store(sh, hook, so);
    sb.finish(&mut p);

    let runner = p.declare("runner");
    let mut rb = FuncBuilder::new(runner, "runner");
    let ro = rb.param(0, Class::TypeStructPointer);
    let fv = rb.local(Class::TypeFunction);
    rb.load(ro, hook, fv);
    rb.call_value(fv, &[], &[]);
    rb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(Class::TypeStructPointer);
    let h = make_hook(&mut b, &mut p, lam, true);
    b.call(
        Disp::Static,
        static_call(Callee::Func(setter)),
        false,
        &[o, h],
        &[],
    );
    b.call(
        Disp::Static,
        static_call(Callee::Func(runner)),
        false,
        &[o],
        &[],
    );
    b.finish(&mut p);

    let js = solve(&mut p);
    assert!(js.is_empty(), "the captured value is clean: {js:#?}");
}

/// The object program of the first shape, with `last` called after the
/// setter: `setter(o, hook)` stores the hook, the runner loads and calls
/// it, and main ends with a call of `last`.
fn program_with(p: &mut Program, hook: Content, last: Last) {
    let setter = p.declare("setter");
    let mut sb = FuncBuilder::new(setter, "setter");
    let so = sb.param(0, Class::TypeStructPointer);
    let sh = sb.param(1, Class::TypeFunction);
    sb.store(sh, hook, so);
    sb.finish(p);

    let runner = p.declare("runner");
    let mut rb = FuncBuilder::new(runner, "runner");
    let ro = rb.param(0, Class::TypeStructPointer);
    let fv = rb.local(Class::TypeFunction);
    rb.load(ro, hook, fv);
    let _ = rb.call_value(fv, &[], &[]);
    rb.finish(p);

    let loopf = p.declare("looper");
    let mut lb = FuncBuilder::new(loopf, "looper");
    let lo = lb.param(0, Class::TypeStructPointer);
    lb.call(
        Disp::Static,
        static_call(Callee::Func(runner)),
        false,
        &[lo],
        &[],
    );
    lb.call(
        Disp::Static,
        static_call(Callee::Func(loopf)),
        false,
        &[lo],
        &[],
    );
    lb.finish(p);

    let lam = add_lam(p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(Class::TypeStructPointer);
    let h = make_hook(&mut b, p, lam, false);
    b.call(
        Disp::Static,
        static_call(Callee::Func(setter)),
        false,
        &[o, h],
        &[],
    );
    let callee = match last {
        Last::Runner => runner,
        Last::Looper => loopf,
    };
    b.call(
        Disp::Static,
        static_call(Callee::Func(callee)),
        false,
        &[o],
        &[],
    );
    b.finish(p);
}

/// Which function main calls last.
#[derive(Clone, Copy)]
enum Last {
    Runner,
    Looper,
}

/// An open call port must survive the fixed point of a recursive component:
/// `looper` calls `runner` and itself, so its summary row with the open
/// call is joined with itself round after round. The rounds must settle (no
/// limit) and the finding must stay the exact one.
#[test]
fn recursive_component_with_an_open_port_settles() {
    let mut p = Program::new();
    let hf = p.field("hook");
    program_with(&mut p, hf, Last::Looper);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    assert_eq!(s.stats.scc_round_limit, 0, "the fixed point settles");
    assert_eq!(s.stats.scc_work_limit, 0, "the fixed point settles");
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "exact paths and a known function: {js:#?}");
    assert!(js[0].guesses.is_empty(), "no guess: {js:#?}");
}

/// The same shape where the object reaches the runner through more
/// one-field paths than a pair may hold. The pair widens; the finding must
/// survive the cut with only the guess of the cut, and a hook in another
/// object must still find nothing.
#[test]
fn an_open_port_pair_that_reaches_the_pair_limit_still_closes() {
    let build = |hook_in_other: bool| -> Vec<flow::cli::JFinding> {
        let mut p = Program::new();
        let lam = add_lam(&mut p);
        let fld = p.field("fld");
        let setter = p.declare("setter");
        let mut sb = FuncBuilder::new(setter, "setter");
        let so = sb.param(0, Class::TypeStructPointer);
        let sh = sb.param(1, Class::TypeFunction);
        sb.store(sh, fld, so);
        sb.finish(&mut p);

        let runner = p.declare("runner");
        let mut rb = FuncBuilder::new(runner, "runner");
        let ro = rb.param(0, Class::TypeStructPointer);
        // the read walks the last spread path: the widened fact of the
        // overflow covers it, so the call binds and the port still closes
        let g19 = p.field("g19");
        let spread = rb.local(Class::TypeStructPointer);
        rb.load(ro, g19, spread);
        let fv = rb.local(Class::TypeFunction);
        rb.load(spread, fld, fv);
        let _ = rb.call_value(fv, &[], &[]);
        rb.finish(&mut p);

        let main = p.declare("main");
        let mut b = FuncBuilder::new(main, "main");
        let o1 = b.local(Class::TypeStructPointer);
        let h = make_hook(&mut b, &mut p, lam, false);
        b.call(
            Disp::Static,
            static_call(Callee::Func(setter)),
            false,
            &[o1, h],
            &[],
        );
        let run_target = if hook_in_other {
            b.local(Class::TypeStructPointer)
        } else {
            o1
        };
        // more one-field paths from the object to the run argument than a
        // pair holds
        let t = b.local(Class::TypeStructPointer);
        for i in 0..20 {
            let gi = p.field(&format!("g{i}"));
            b.store(run_target, gi, t);
        }
        b.call(
            Disp::Static,
            static_call(Callee::Func(runner)),
            false,
            &[t],
            &[],
        );
        b.finish(&mut p);

        let js = solve(&mut p);
        if hook_in_other {
            assert!(js.is_empty(), "the hook is in o1, o2 is run: {js:#?}");
        }
        js
    };

    let js = build(false);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert!(
        js[0].tier <= 2,
        "the cut may cost at most one tier: {js:#?}"
    );
    assert!(
        js[0].guesses.iter().all(|g| g.contains("widened")),
        "only the guess of the cut: {js:#?}"
    );
    build(true);
}

/// The route of the first shape must name the store of the function value:
/// removing that hop from the route must fail the checker.
#[test]
fn removing_the_function_value_store_from_the_route_fails() {
    let mut p = Program::new();
    let hook = p.field("hook");
    program_with(&mut p, hook, Last::Runner);

    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let mut js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 1);
    assert!(
        flow::check::check_routes(&p, &cat, &js).failures.is_empty(),
        "the unchanged route passes: {:?}",
        flow::check::check_routes(&p, &cat, &js).failures
    );

    // drop the step in the setter that stores the function value
    let i = js[0]
        .route
        .iter()
        .position(|h| h.kind == "step" && h.function == "setter")
        .expect("the route names the store in the setter");
    js[0].route.remove(i);
    let fails = flow::check::check_routes(&p, &cat, &js)
        .failures
        .iter()
        .map(|x| x.reason.clone())
        .collect::<Vec<_>>();
    assert_eq!(fails.len(), 1, "{fails:?}");
}
