//! Three route forms that the checker must read:
//! a call hop with row `...ReturnValue -> Return(0)` at a call site that
//! has no result, a load that reads a sibling of the content that the
//! value is under, and a dynamic hop whose path the checker cannot parse.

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

/// The stored hook: it hands its capture (the tainted value) to the sink.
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

/// run(h, x): fv = h.hooks[0]; fv(x) -- the call of the value has NO result.
fn add_run(p: &mut Program) -> u32 {
    let id = p.declare("run");
    let mut b = FuncBuilder::new(id, "run");
    let h = b.param(0, O);
    let x = b.param(1, S);
    let sl = b.local(Class::TypeCollection);
    b.load(h, p.field("hooks"), sl);
    let fv = b.local(F);
    b.load(sl, Content::element(), fv);
    b.call_value(fv, &[x], &[]);
    b.finish(p);
    id
}

fn build() -> Program {
    let mut p = Program::new();
    let lam = add_hook(&mut p);
    let add_id = add_add(&mut p);
    let run_id = add_run(&mut p);

    // WithWrite(hook, x): h = new; h.add(hook); h.run(x)
    let with = p.declare("WithWrite");
    let mut wb = FuncBuilder::new(with, "WithWrite");
    let hook = wb.param(0, F);
    let xw = wb.param(1, S);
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
        &[h, xw],
        &[],
    );
    wb.finish(&mut p);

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
    eb.call(
        Disp::Static,
        static_call(Callee::Func(with)),
        false,
        &[f, x],
        &[],
    );
    eb.finish(&mut p);
    p
}

#[test]
fn resultless_open_call_route_checks() {
    let mut p = build();
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    eprintln!("FINDINGS: {}", js.len());
    for (n, j) in js.iter().enumerate() {
        eprintln!("finding {n}: tier {} guesses {:?}", j.tier, j.guesses);
        for h in &j.route {
            eprintln!("  d{} {} {}", h.depth, h.kind, h.text);
        }
    }
    let r = flow::check::check_routes(&p, &cat, &js);
    for f in &r.failures {
        eprintln!("FAILURE: {}", f.reason);
    }
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}
