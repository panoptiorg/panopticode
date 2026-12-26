//! The solve carries one row for the sink rows that `sinks_of` classes share.
//!
//! The classes that share sink rows differ only in the barrier, the required
//! positions and the default kinds — all decisions on labels at the sink.
//! So the solve keeps one row and one member per (taint entry, sink site),
//! and the per-class decision happens when findings are written: every
//! class of the row's family reads the same label states and cuts by its
//! own barrier list. The findings are those of one copy of the rows for each
//! class, and the solve does not walk the rows once per class.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const N: Class = Class::TypeNumber;
const S: Class = Class::TypeString;

const CAT: &str = r#"
kinds = ["write", "read"]

[[class]]
name = "log"
barrier_types = ["text_free"]
accepts = ["write", "read"]

[[class]]
name = "log_data"
sinks_of = "log"
accepts = ["write", "read"]

[[source]]
callee = "src.GetStr"
out = "Return(0)"
kind = "write"

[[source]]
callee = "src.GetNum"
out = "Return(0)"
kind = "write"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"

[[sink]]
callee = "data.Put"
arg = 0
class = "log"
accepts = ["write"]
"#;

const CAT_KINDS: &str = r#"
kinds = ["write", "read"]

[[class]]
name = "log"
accepts = ["write"]

[[class]]
name = "log_data"
sinks_of = "log"
accepts = ["read"]

[[source]]
callee = "src.GetStr"
out = "Return(0)"
kind = "write"

[[source]]
callee = "src.GetRead"
out = "Return(0)"
kind = "read"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"

[[sink]]
callee = "data.Put"
arg = 0
class = "log"
accepts = ["write"]
"#;

fn set_type(p: &mut Program, f: u32, n: u32, ty: &str) {
    let t = p.type_id(ty);
    p.funcs[f as usize].flow.nodes[n as usize].r#type = t;
}

/// The marks: the log class lists text_free, so the number flow is cut
/// there (plain false, the stamp marked); log_data lists no barrier, so
/// the same label states pass plain. The findings stay identical to the
/// per-row copies of the base.
#[test]
fn sinks_of_shared_rows_cut_per_class_from_one_member_set() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let gs = p.extern_callee("src.GetStr");
    let gn = p.extern_callee("src.GetNum");
    let s = b.call(Disp::Static, static_call(gs), false, &[], &[S]).1[0];
    let n = b.call(Disp::Static, static_call(gn), false, &[], &[N]).1[0];
    let line = p.extern_callee("log.Line");
    let put = p.extern_callee("data.Put");
    b.call(Disp::Static, static_call(line), false, &[s], &[]);
    b.call(Disp::Static, static_call(line), false, &[n], &[]);
    b.call(Disp::Static, static_call(put), false, &[s], &[]);
    b.call(Disp::Static, static_call(put), false, &[n], &[]);
    b.finish(&mut p);
    // the number node is declared text-free
    set_type(&mut p, main, n, "lib.Uint64");
    let t = p.type_id("lib.Uint64");
    p.has_text_free_types = true;
    p.text_free_types.insert(t);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.solve_all();
    let (frames, members, max_members) = solver.frame_census();
    let mut js = flow::cli::findings_json(&p, &cat, &solver.findings());
    js.sort_by(|a, b| {
        (
            a.sink.class.as_str(),
            a.sink.rule.as_str(),
            a.source.rule.as_str(),
        )
            .cmp(&(
                b.sink.class.as_str(),
                b.sink.rule.as_str(),
                b.source.rule.as_str(),
            ))
    });

    // ONE kind in the solve: the catalog holds one row per sink callee
    // (the base held one per family class), and the frames hold one member
    // per (taint entry, sink site) — 2 source states x 2 sink sites — not
    // one per class of the family (the base: 8 members, 4 frames).
    assert_eq!(cat.sinks.len(), 2, "one row per sink callee, not per class");
    assert_eq!(
        members, 4,
        "one member per (taint entry, sink site), not one per class: \
         frames={frames} max={max_members}"
    );

    // Eight findings: four flows (2 values x 2 sinks) x 2 classes.
    assert_eq!(
        js.len(),
        8,
        "one finding per flow and family class: {js:#?}"
    );

    let find = |class: &str, rule: &str, num: bool| {
        js.iter()
            .find(|f| {
                f.sink.class == class && f.sink.rule == rule && f.source.rule.contains("Num") == num
            })
            .unwrap_or_else(|| panic!("no finding {class} {rule} num={num}: {js:#?}"))
    };

    // The per-class cut: log lists text_free, so the number flow is cut
    // there (plain false, the stamp marked); log_data lists no barrier, so
    // the same flow passes plain.
    let nl = find("log", "log.Line", true);
    assert!(!nl.plain, "log cuts the text-free number: {nl:#?}");
    assert!(
        nl.value_types.contains(&"text_free".to_string()),
        "the text-free stamp rides: {nl:#?}"
    );
    let nd = find("log_data", "log.Line", true);
    assert!(
        nd.plain,
        "log_data lists no barrier: the number passes: {nd:#?}"
    );
    let pd = find("log_data", "data.Put", true);
    assert!(
        pd.plain,
        "log_data lists no barrier: the number passes: {pd:#?}"
    );
    let pl = find("log", "data.Put", true);
    assert!(!pl.plain, "log cuts the text-free number: {pl:#?}");

    // kinds: `data.Put` names `write`, so both classes take write only;
    // `log.Line` names none, so both take the flow's kind write.
    for f in &js {
        assert_eq!(f.kinds, vec!["write".to_string()], "{f:#?}");
    }

    // The sink callee of each single-row finding.
    for f in &js {
        assert_eq!(f.sink_callees.len(), 1, "{f:#?}");
    }
}

/// The kinds of a row that names no `accepts` come from EACH class's own
/// defaults: the write flow fires the row for log (accepts write) and the
/// read flow fires it for log_data (accepts read) — the same row, one
/// member set, two per-class decisions.
#[test]
fn sinks_of_row_kinds_come_from_each_class_defaults() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let gs = p.extern_callee("src.GetStr");
    let gr = p.extern_callee("src.GetRead");
    let s = b.call(Disp::Static, static_call(gs), false, &[], &[S]).1[0];
    let r = b.call(Disp::Static, static_call(gr), false, &[], &[S]).1[0];
    let line = p.extern_callee("log.Line");
    let put = p.extern_callee("data.Put");
    b.call(Disp::Static, static_call(line), false, &[s], &[]);
    b.call(Disp::Static, static_call(put), false, &[s], &[]);
    b.call(Disp::Static, static_call(line), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_KINDS, &mut p).expect("catalog");
    let mut solver = Solver::<MinSets>::new(&p, &cat);
    solver.solve_all();
    let mut js = flow::cli::findings_json(&p, &cat, &solver.findings());
    js.sort_by(|a, b| {
        (
            a.sink.class.as_str(),
            a.sink.rule.as_str(),
            a.source.rule.as_str(),
        )
            .cmp(&(
                b.sink.class.as_str(),
                b.sink.rule.as_str(),
                b.source.rule.as_str(),
            ))
    });

    // write flow -> log.Line (log), data.Put (log, log_data);
    // read flow -> log.Line (log_data) only.
    assert_eq!(js.len(), 4, "{js:#?}");
    let get = |class: &str, rule: &str, read: bool| {
        js.iter()
            .find(|f| {
                f.sink.class == class
                    && f.sink.rule == rule
                    && f.source.rule.contains("Read") == read
            })
            .unwrap_or_else(|| panic!("no finding {class} {rule} read={read}: {js:#?}"))
    };
    assert_eq!(
        get("log", "log.Line", false).kinds,
        vec!["write".to_string()]
    );
    assert_eq!(
        get("log_data", "log.Line", true).kinds,
        vec!["read".to_string()]
    );
    assert_eq!(
        get("log", "data.Put", false).kinds,
        vec!["write".to_string()]
    );
    assert_eq!(
        get("log_data", "data.Put", false).kinds,
        vec!["write".to_string()]
    );
}
