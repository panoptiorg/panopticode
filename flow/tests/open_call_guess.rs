//! The guessed open-call row. When the solver cannot open a function
//! value past its bound, the call runs as a guess and the composed row
//! reads the result of calling the value: the port continues into
//! `.ReturnValue` (`Param(i).ReturnValue -> Return(0)`). The proof of the
//! guess is one dynamic marker hop and nothing after it, so the
//! derivation ends at the call site's result node, not at a return node
//! of the callee. The checker takes the derivation there. A row whose
//! proof is not the guess form (a plain port, or an open-call port with
//! hops after the marker) still must end at the return node.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::check::check_routes;
use flow::cli::{JFinding, JHop, JSink, JSource};
use flow::ir::*;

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
const T: Class = Class::TypeStructPointer;

/// `main: v = src.Get(); wrap(fv, _, _, v)` with
/// `wrap(p0..p3): ^p3 = ...; cl(p0)` — `cl` is a closure whose capture 4
/// is a function value it calls (`Param(6)`), and `wrap` calls `cl`. The
/// value enters `wrap` at `Param(3)`, a
/// deref store moves it, the call of `cl` composes the guessed row
/// `Param(6).^.Call.ReturnValue -> Return(0)`, and the proof of that row
/// ends at the dynamic marker of the call of the value.
fn build() -> (Program, Catalog) {
    let mut p = Program::new();
    // cl: two declared params; capture 4 (parameter 6) is the function value.
    let cl = p.declare("cl");
    let mut cb = FuncBuilder::new(cl, "cl");
    let c0 = cb.param(0, S);
    let p6 = cb.capture_param(2, 4, T);
    cb.call_value(p6, &[c0], &[S]);
    cb.finish(&mut p);

    // wrap: four declared params; the deref store of param 3; a copy of
    // param 3 to the return; the call of cl.
    let wrap = p.declare("wrap");
    let mut wb = FuncBuilder::new(wrap, "wrap");
    let w0 = wb.param(0, S);
    let w1 = wb.param(1, S);
    let _w2 = wb.param(2, S);
    let w3 = wb.param(3, T);
    let wret = wb.ret(0, S);
    let wloc = wb.local(T);
    wb.store(w3, Content::deref(), wloc); // step 0
    wb.copy(w3, wret); // step 1
    let sc = wb
        .call(
            Disp::Static,
            static_call(Callee::Func(cl)),
            false,
            &[w0, w1],
            &[S],
        )
        .0;
    let _ = sc;
    wb.finish(&mut p);

    // main: the function value, the source, the call of wrap, the sink.
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let fv = b.func_ref(cl);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let k = b.constant(&mut p, "x", S);
    let (sw, sw_res) = b.call(
        Disp::Static,
        static_call(Callee::Func(wrap)),
        false,
        &[fv, k, k, v],
        &[S],
    );
    let sk = p.extern_callee("sink.Do");
    let ss = b
        .call(Disp::Static, static_call(sk), false, &[sw_res[0]], &[])
        .0;
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let _ = (sc, ss, sw);
    (p, cat)
}

fn check(p: &Program, cat: &Catalog, route: Vec<JHop>) -> Vec<String> {
    let js = vec![JFinding {
        reached_from_entry: true,
        plain: true,
        value_types: Vec::new(),
        position_ok: true,
        origin_fixed: false,
        unreachable_call: false,
        route_marks: Vec::new(),
        widened_only: false,
        covered_by: None,
        also_sources: Vec::new(),
        alternatives: Vec::new(),
        sink_callees: Vec::new(),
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
        meet_function: "main".into(),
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
    }];
    check_routes(p, cat, &js)
        .failures
        .iter()
        .map(|x| x.reason.clone())
        .collect()
}

/// The guessed open-call row: the derivation inside ends at the dynamic
/// marker, so the checker takes it at the call site's result node and
/// does not demand a return node.
#[test]
fn the_guessed_open_call_row_passes() {
    let (p, cat) = build();
    let main = p.funcs.iter().position(|f| f.name == "main").unwrap() as u32;
    let wrap = p.funcs.iter().position(|f| f.name == "wrap").unwrap() as u32;
    let cl = p.funcs.iter().position(|f| f.name == "cl").unwrap() as u32;
    let src_site = 0u32;
    let wrap_site = 1u32;
    let store_step = 0u32;
    let cl_site = 0u32;
    let sink_site = 2u32;
    let route = vec![
        JHop {
            kind: "model".into(),
            rule_kind: "source".into(),
            rule_index: 0,
            site: Some(src_site),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model source src.Get".into(),
            ..JHop::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(wrap_site),
            callee: Some(wrap),
            input: "Param(3).ReturnValue".into(),
            output: "Return(0)".into(),
            path: "e".into(),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "call wrap (site 1) row Param(3).ReturnValue -> Return(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "seed".into(),
            input: "Param(3)".into(),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "start at Param(3)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(store_step),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "store ^ p3 -> loc".into(),
            ..Default::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(cl_site),
            callee: Some(cl),
            input: "Param(6).^.Call.ReturnValue".into(),
            output: "Return(0)".into(),
            path: "e".into(),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "call cl (site 0) row Param(6).^.Call.ReturnValue -> Return(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "dynamic".into(),
            site: Some(0),
            fid: cl,
            function: "cl".into(),
            depth: 2,
            text: "call of a function value (site 0): data at Param(6).^.Call.ReturnValue".into(),
            ..Default::default()
        },
        JHop {
            kind: "model".into(),
            rule_kind: "sink".into(),
            rule_index: 0,
            site: Some(sink_site),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model sink sink.Do".into(),
            ..Default::default()
        },
    ];
    assert!(check(&p, &cat, route).is_empty());
}

/// A row on a plain port (no `.ReturnValue`) is not the guess form: the
/// derivation must end at the return node of the callee.
#[test]
fn a_plain_row_still_must_end_at_the_return() {
    let (p, cat) = build();
    let main = p.funcs.iter().position(|f| f.name == "main").unwrap() as u32;
    let wrap = p.funcs.iter().position(|f| f.name == "wrap").unwrap() as u32;
    let cl = p.funcs.iter().position(|f| f.name == "cl").unwrap() as u32;
    let mut route = vec![
        JHop {
            kind: "model".into(),
            rule_kind: "source".into(),
            rule_index: 0,
            site: Some(0),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model source src.Get".into(),
            ..JHop::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(1),
            callee: Some(wrap),
            input: "Param(3)".into(),
            output: "Return(0)".into(),
            path: "e".into(),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "call wrap (site 1) row Param(3) -> Return(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "seed".into(),
            input: "Param(3)".into(),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "start at Param(3)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(0),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "store ^ p3 -> loc".into(),
            ..Default::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(0),
            callee: Some(cl),
            input: "Param(6).^.Call.ReturnValue".into(),
            output: "Return(0)".into(),
            path: "e".into(),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "call cl (site 0) row Param(6).^.Call.ReturnValue -> Return(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "dynamic".into(),
            site: Some(0),
            fid: cl,
            function: "cl".into(),
            depth: 2,
            text: "call of a function value (site 0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "model".into(),
            rule_kind: "sink".into(),
            rule_index: 0,
            site: Some(2),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model sink sink.Do".into(),
            ..Default::default()
        },
    ];
    // the same route with the open-call port passes (the test above); with
    // the plain port the derivation ends at the deref store's node, not at
    // the return node of wrap
    route[1].input = "Param(3)".into();
    let fails = check(&p, &cat, route);
    assert!(
        fails.iter().any(|r| r.contains("not at Return(0)")),
        "expected the end-check, got {fails:?}"
    );
}

/// An open-call row whose proof is not the guess form (hops of another
/// kind after the marker, or no marker at all) is still checked: the
/// derivation must end at the return node.
#[test]
fn an_open_call_row_with_a_proven_end_is_checked() {
    let (p, cat) = build();
    let main = p.funcs.iter().position(|f| f.name == "main").unwrap() as u32;
    let wrap = p.funcs.iter().position(|f| f.name == "wrap").unwrap() as u32;
    // the derivation ends at the deref store's node, not at the return
    let route = vec![
        JHop {
            kind: "model".into(),
            rule_kind: "source".into(),
            rule_index: 0,
            site: Some(0),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model source src.Get".into(),
            ..JHop::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(1),
            callee: Some(wrap),
            input: "Param(3).ReturnValue".into(),
            output: "Return(0)".into(),
            path: "e".into(),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "call wrap (site 1) row Param(3).ReturnValue -> Return(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "seed".into(),
            input: "Param(3)".into(),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "start at Param(3)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(0),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "store ^ p3 -> loc".into(),
            ..Default::default()
        },
        JHop {
            kind: "model".into(),
            rule_kind: "sink".into(),
            rule_index: 0,
            site: Some(2),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model sink sink.Do".into(),
            ..Default::default()
        },
    ];
    let fails = check(&p, &cat, route);
    assert!(
        fails.iter().any(|r| r.contains("not at Return(0)")),
        "expected the end-check, got {fails:?}"
    );
}

/// The same open-call row whose proof really ends at the return node
/// passes the check.
#[test]
fn an_open_call_row_that_really_ends_at_the_return_passes() {
    let (p, cat) = build();
    let main = p.funcs.iter().position(|f| f.name == "main").unwrap() as u32;
    let wrap = p.funcs.iter().position(|f| f.name == "wrap").unwrap() as u32;
    // the copy step gives the value to the return node of wrap
    let route = vec![
        JHop {
            kind: "model".into(),
            rule_kind: "source".into(),
            rule_index: 0,
            site: Some(0),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model source src.Get".into(),
            ..JHop::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(1),
            callee: Some(wrap),
            input: "Param(3).ReturnValue".into(),
            output: "Return(0)".into(),
            path: "e".into(),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "call wrap (site 1) row Param(3).ReturnValue -> Return(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "seed".into(),
            input: "Param(3)".into(),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "start at Param(3)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(1),
            fid: wrap,
            function: "wrap".into(),
            depth: 1,
            text: "copy p3 -> ret".into(),
            ..Default::default()
        },
        JHop {
            kind: "model".into(),
            rule_kind: "sink".into(),
            rule_index: 0,
            site: Some(2),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "model sink sink.Do".into(),
            ..Default::default()
        },
    ];
    assert!(check(&p, &cat, route).is_empty());
}
