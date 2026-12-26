//! A write-back hop after a limit cut. The cut hop names the node that the
//! derivation continues from (`Port::Node` renders as `n{n}`). The checker
//! must read that form, or the write back has no value to take.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::cli::{JFinding, JHop, JSink, JSource};
use flow::ir::*;
use flow::proto::Op;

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

const O: Class = Class::TypeStructPointer;

/// main calls A. A: v = src.Get(); t = *u (the load step of the write
/// back); sink.Do(u) — the sink reads the container the value is written
/// back into.
fn build() -> (Program, Catalog, u32) {
    let mut p = Program::new();
    let a = p.declare("A");
    let mut ab = FuncBuilder::new(a, "A");
    let _v = ab
        .call(
            Disp::Static,
            static_call(p.extern_callee("src.Get")),
            false,
            &[],
            &[O],
        )
        .1[0];
    let u = ab.local(O);
    let t = ab.local(O);
    ab.load(u, Content::deref(), t);
    let sk = p.extern_callee("sink.Do");
    ab.call(Disp::Static, static_call(sk), false, &[u], &[]);
    ab.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    b.call(Disp::Static, static_call(Callee::Func(a)), false, &[], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat, a)
}

fn hop(kind: &str, fid: u32, depth: u32, text: &str) -> JHop {
    JHop {
        depth,
        kind: kind.into(),
        function: if fid == 0 { "A".into() } else { "main".into() },
        fid,
        iid: String::new(),
        file: String::new(),
        line: 0,
        text: text.into(),
        step: None,
        site: None,
        callee: None,
        callee_name: None,
        input: String::new(),
        output: String::new(),
        path: String::new(),
        rule_kind: String::new(),
        rule_index: 0,
        arg: 0,
        result: 0,
    }
}

#[test]
fn a_write_back_after_a_limit_cut_passes() {
    let (p, cat, a) = build();
    // the load step of the write back: the cut names the node the write
    // back takes (the step's `to`)
    let step_i = p.funcs[a as usize]
        .flow
        .steps
        .iter()
        .position(|s| s.op() == Op::Load)
        .expect("the program has the load step");
    let st = &p.funcs[a as usize].flow.steps[step_i];
    let route = vec![
        // main calls A; the derivation ends in a sink of class 0 ("sql")
        JHop {
            site: Some(0),
            callee: Some(p.callee_id(Callee::Func(a))),
            input: "start".into(),
            output: "SinkClass(0)".into(),
            ..hop("call", 1, 0, "call A")
        },
        JHop {
            rule_kind: "source".into(),
            rule_index: 0,
            site: Some(0),
            ..hop("model", a, 1, "model source src.Get")
        },
        JHop {
            input: format!("n{}", st.to),
            ..hop("cut", a, 1, "limit cut: the row holds any input path")
        },
        JHop {
            step: Some(step_i as u32),
            ..hop("writeback", a, 1, "write back into ^ of the load")
        },
        JHop {
            rule_kind: "sink".into(),
            rule_index: 0,
            site: Some(1),
            ..hop("model", a, 1, "model sink sink.Do")
        },
    ];
    let js = vec![JFinding {
        reached_from_entry: true,
        plain: true,
        value_types: Vec::new(),
        position_ok: true,
        origin_fixed: false,
        unreachable_call: false,
        route_marks: Vec::new(),
        sink_callees: Vec::new(),
        widened_only: false,
        covered_by: None,
        also_sources: Vec::new(),
        source: JSource {
            rule: "src.Get".into(),
            file: String::new(),
            line: 0,
            function: String::new(),
        },
        sink: JSink {
            rule: "sink.Do".into(),
            file: String::new(),
            line: 0,
            function: String::new(),
            arg: 0,
            class: "sql".into(),
        },
        meet_function: "A".into(),
        tier: 2,
        kinds: vec!["remote".into()],
        guesses: vec![],
        guess_callees: vec![],
        guess_sets: vec![],
        guess_sets_truncated: false,
        guess_set_callees: vec![],
        route,
        repo: String::new(),
        key: String::new(),
        alternatives: Vec::new(),
    }];
    let rep = flow::check::check_routes(&p, &cat, &js);
    for f in &rep.failures {
        eprintln!("FAILURE: {}", f.reason);
    }
    assert!(
        rep.failures.is_empty(),
        "the write back after a limit cut passes: {:?}",
        rep.failures
    );
}
