//! The route checker across the frame boundaries that the tier 2 frame
//! walk produces: the call hop of a sink class row names the access path
//! of the callee's row (the derivation inside replays it), and a limit cut
//! names the node the derivation continues from.

use flow::algebra::*;
use flow::catalog::Catalog;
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

/// `main: v = src.Get(); o.fother = v; rd(o)` with
/// `rd(p): x = p.fa; y = x.fb; sink.Do(y)`. Also returns the rendered
/// access path `fa.fb` of the callee's row.
fn build() -> (Program, Catalog, String) {
    let mut p = Program::new();
    let fa = p.field("fa");
    let fother = p.field("fother");
    let rd = p.declare("rd");
    let mut rb = FuncBuilder::new(rd, "rd");
    let ro = rb.param(0, T);
    let x = rb.local(T);
    rb.load(ro, fa, x);
    let y = rb.local(S);
    rb.load(x, fa, y);
    let sk = p.extern_callee("sink.Do");
    rb.call(Disp::Static, static_call(sk), false, &[y], &[]);
    rb.finish(&mut p);

    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let o = b.local(T);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.store(v, fother, o);
    b.call(
        Disp::Static,
        static_call(Callee::Func(rd)),
        false,
        &[o],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let (row_path, _) = Path::from_items(&[fa, fa], false);
    (p, cat, format!("{row_path:?}"))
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
    flow::check::check_routes(p, cat, &js)
        .failures
        .iter()
        .map(|x| x.reason.clone())
        .collect()
}

/// The call hop of a sink class row carries the access path of the
/// callee's row. After a glue hop the walk holds the path of another
/// frame; the row's path replaces it, so the loads inside the callee read
/// the location that the callee's row names and not a sibling of a stale
/// path.
#[test]
fn the_row_path_of_a_sink_class_call_replaces_a_stale_path() {
    let (p, cat, row_path) = build();
    let main = p.funcs.iter().position(|f| f.name == "main").unwrap() as u32;
    let rdf = p.funcs.iter().position(|f| f.name == "rd").unwrap() as u32;
    let src_site = 0u32;
    let rd_site = 1u32;
    let store_step = 0u32;
    let load_a = 0u32;
    let load_b = 1u32;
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
            kind: "step".into(),
            step: Some(store_step),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "store fother n1 -> n2 (line 0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "link".into(),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "global k: written in the hops above, read in the hops below".into(),
            ..Default::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(rd_site),
            callee: Some(rdf),
            input: "Param(0)".into(),
            output: "SinkClass(0)".into(),
            path: row_path,
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "call rd (site 1) row Param(0) -> SinkClass(0) at fa.fb".into(),
            ..Default::default()
        },
        JHop {
            kind: "seed".into(),
            input: "Param(0)".into(),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "start at Param(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(load_a),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "load fa n0 -> n2 (line 0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(load_b),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "load fb n1 -> n2 (line 0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "model".into(),
            rule_kind: "sink".into(),
            rule_index: 0,
            site: Some(0),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "model sink sink.Do".into(),
            ..Default::default()
        },
    ];
    let fails = check(&p, &cat, route);
    assert!(fails.is_empty(), "{fails:?}");
}

/// A limit cut names the node the derivation continues from: the step after
/// the cut takes the value from that node, and the checker verifies it.
#[test]
fn a_cut_anchors_the_value_at_the_node_it_names() {
    let (p, cat, _) = build();
    let main = p.funcs.iter().position(|f| f.name == "main").unwrap() as u32;
    let src_site = 0u32;
    let rd_site = 1u32;
    // the node that the cut names: the object that the call takes
    let rdf = p.funcs.iter().position(|f| f.name == "rd").unwrap() as u32;
    let onode = p.funcs[main as usize].flow.sites[rd_site as usize].args[0];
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
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(0),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "store fother n1 -> n2 (line 0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "cut".into(),
            input: format!("Node({onode})"),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: format!("limit cut at Node({onode})"),
            ..Default::default()
        },
        JHop {
            kind: "call".into(),
            site: Some(rd_site),
            callee: Some(rdf),
            input: "Param(0)".into(),
            output: "SinkClass(0)".into(),
            fid: main,
            function: "main".into(),
            depth: 0,
            text: "call rd (site 1) row Param(0) -> SinkClass(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "seed".into(),
            input: "Param(0)".into(),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "start at Param(0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(0),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "load fa n0 -> n1 (line 0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "step".into(),
            step: Some(1),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "load fa n1 -> n2 (line 0)".into(),
            ..Default::default()
        },
        JHop {
            kind: "model".into(),
            rule_kind: "sink".into(),
            rule_index: 0,
            site: Some(0),
            fid: rdf,
            function: "rd".into(),
            depth: 1,
            text: "model sink sink.Do".into(),
            ..Default::default()
        },
    ];
    let fails = check(&p, &cat, route);
    assert!(fails.is_empty(), "{fails:?}");
}
