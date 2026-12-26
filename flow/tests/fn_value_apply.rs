//! The state of a function value that passed a limit. Its widened fact is
//! kept at the insertion point (the composed cut forms that arrive from
//! other functions are the ones that bind the calls and carry the
//! findings — a drop there loses them silently), but it no longer resolves
//! a call the narrow way: a call bound by such a fact takes the bodyless
//! default with its guess — never "all closures that passed the limit" —
//! and the real body still opens when the depth and node bound allow it,
//! so a finding inside the body is not lost either.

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
const F: Class = Class::TypeFunction;
const P: Class = Class::TypeStructPointer;

struct Run {
    findings: Vec<flow::cli::JFinding>,
    openings_defaulted: u64,
}

fn solve(p: &mut Program) -> Run {
    p.seal();
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    // the shapes here are sized to pass a pair limit of 16 (20 paths of
    // one pair), whatever the default is
    s.limits.paths_per_pair = 16;
    s.solve_all();
    let findings = {
        let f = s.findings();
        flow::cli::findings_json(p, &cat, &f)
    };
    Run {
        findings,
        openings_defaulted: s.stats.openings_defaulted,
    }
}

/// A closure that reads its capture and does nothing else: a call of it
/// moves nothing by itself, so any data through its call comes from the
/// bodyless default.
fn add_empty_lam(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let _ = b.capture_param(0, 0, S);
    b.finish(p);
    id
}

/// A function value with the source stored into its capture 0.
fn make_hook(b: &mut FuncBuilder, p: &mut Program, lam: u32) -> NodeId {
    let f = b.func_ref(lam);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.store(v, Content::capture(0), f);
    f
}

/// The callee that calls the value it receives: `runner(o)` loads the value
/// from `o.<pre...>.hook`, calls it, and returns the result. The source
/// rides in the capture of the value, so a finding through the call needs
/// the through-flow of the call (capture to result to the return). The
/// `pre` path walks into the spread fields, so the widened fact of the
/// overflow covers the read.
fn add_runner(p: &mut Program, name: &str, pre: &[&str]) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let ro = b.param(0, P);
    let mut last = ro;
    for name in pre {
        let nxt = b.local(P);
        b.load(last, p.field(name), nxt);
        last = nxt;
    }
    let hook = p.field("hook");
    let fv = b.local(F);
    b.load(last, hook, fv);
    let r = b.call_value(fv, &[], &[S]).1[0];
    let ret = b.ret(0, S);
    b.copy(r, ret);
    b.finish(p);
    id
}

/// The value reaches the call argument through more one-field paths than a
/// pair may hold, so the pair of its facts widens: the fact at the call
/// argument is the cut form. With `after_store` the caller stores the
/// argument on after the call, so a widened fact arrives at the insertion
/// point from a composition.
fn add_limit_main(
    p: &mut Program,
    name: &str,
    setter_id: u32,
    runner: u32,
    lam: u32,
    after_store: bool,
) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let o = b.local(P);
    let h = make_hook(&mut b, p, lam);
    b.call(
        Disp::Static,
        static_call(Callee::Func(setter_id)),
        false,
        &[o, h],
        &[],
    );
    let t = b.local(P);
    for i in 0..20 {
        let gi = p.field(&format!("g{i}"));
        b.store(o, gi, t);
    }
    if after_store {
        let o2 = b.local(P);
        let fld = p.field("fld");
        b.store(t, fld, o2);
    }
    let x = b
        .call(
            Disp::Static,
            static_call(Callee::Func(runner)),
            false,
            &[t],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(p);
    id
}

fn add_setter(p: &mut Program) -> u32 {
    let setter = p.declare("setter");
    let mut sb = FuncBuilder::new(setter, "setter");
    let so = sb.param(0, P);
    let sh = sb.param(1, F);
    let hook = p.field("hook");
    sb.store(sh, hook, so);
    sb.finish(p);
    setter
}

/// A call through a value that passed a limit takes the bodyless default
/// with its guess: the capture of the value flows to the result of the call
/// and to the return of the callee, so the source reaches the sink at
/// tier 2. The closure body is empty, so the finding can only come from
/// the default.
#[test]
fn a_call_through_a_limit_passed_value_takes_the_default() {
    let mut p = Program::new();
    let lam = add_empty_lam(&mut p, "lam");
    let setter = add_setter(&mut p);
    let runner = add_runner(&mut p, "runner", &["g19"]);
    add_limit_main(&mut p, "main", setter, runner, lam, false);
    let r = solve(&mut p);
    assert_eq!(
        r.findings.len(),
        1,
        "the source flows through the call of the limit-passed value: {:#?}",
        r.findings
    );
    assert_eq!(
        r.findings[0].tier, 2,
        "the default pays a guess: {:#?}",
        r.findings
    );
    assert!(
        r.findings[0]
            .guesses
            .iter()
            .any(|g| g.contains("calls") || g.contains("widened")),
        "the guess names the default: {:#?}",
        r.findings
    );
}

/// The same value without the limit: the narrow fact opens the real body,
/// the call is proven, and (the body being empty) the source does not
/// reach the sink through it — the guessed through-flow of the default is
/// not a substitute for a proven call.
#[test]
fn a_narrow_value_still_opens_the_real_body() {
    let mut p = Program::new();
    let lam = add_empty_lam(&mut p, "lam");
    let setter = add_setter(&mut p);
    let runner = add_runner(&mut p, "runner", &[]);
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let o = b.local(P);
    let h = make_hook(&mut b, &mut p, lam);
    b.call(
        Disp::Static,
        static_call(Callee::Func(setter)),
        false,
        &[o, h],
        &[],
    );
    let x = b
        .call(
            Disp::Static,
            static_call(Callee::Func(runner)),
            false,
            &[o],
            &[S],
        )
        .1[0];
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    let r = solve(&mut p);
    assert!(
        r.findings.is_empty(),
        "no through-flow without the default: {:#?}",
        r.findings
    );
    assert_eq!(
        r.openings_defaulted, 0,
        "nothing was widened, no call ran as a default"
    );
}

/// A widened function-value fact that arrives at the caller through the
/// setter's summary (the callee carried the value, the caller stores it on)
/// is kept, and the call bound by it runs as the bodyless default with its
/// guess: the source flows through the call to the sink at tier 2. The
/// drops of the widened facts sit only at the widenings.
#[test]
fn a_summary_value_with_a_deep_path_still_carries_the_default() {
    let mut p = Program::new();
    let lam = add_empty_lam(&mut p, "lam");
    let setter = add_setter(&mut p);
    let runner = add_runner(&mut p, "runner", &["g19"]);
    add_limit_main(&mut p, "main", setter, runner, lam, true);
    let r = solve(&mut p);
    assert_eq!(
        r.findings.len(),
        1,
        "the call bound by the widened value takes the default: {:#?}",
        r.findings
    );
    assert_eq!(
        r.findings[0].tier, 2,
        "the default pays a guess: {:#?}",
        r.findings
    );
    assert!(
        r.findings[0]
            .guesses
            .iter()
            .any(|g| g.contains("calls") || g.contains("widened")),
        "the guess names the default: {:#?}",
        r.findings
    );
}
