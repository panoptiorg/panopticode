//! `--classes`: a run that looks for some sink classes only. The runs for the
//! parts of the class list together find what one run for all classes finds.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;
use std::collections::BTreeSet;

const S: Class = Class::TypeString;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log_data"
accepts = ["t"]
sinks_of = "log"

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Print"
arg = 0
class = "log"
accepts = ["t"]

[[sink]]
callee = "db.Exec"
arg = 0
class = "sql"
accepts = ["t"]
"#;

/// main: v := src.Get(); helper(v). helper(p): log.Print(p); r := db.Exec(p);
/// log.Print(r). The library gives nothing back from db.Exec: its row says
/// that the callee is known.
fn program() -> Program {
    let mut p = Program::new();
    let main = p.declare("main");
    let helper = p.declare("helper");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(helper)),
        false,
        &[v],
        &[],
    );
    b.finish(&mut p);
    let mut b = FuncBuilder::new(helper, "helper");
    let v = b.param(0, S);
    let log = p.extern_callee("log.Print");
    let exec = p.extern_callee("db.Exec");
    b.call(Disp::Static, static_call(log), false, &[v], &[]);
    let r = b.call(Disp::Static, static_call(exec), false, &[v], &[S]).1[0];
    b.call(Disp::Static, static_call(log), false, &[r], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

/// The findings as (class, line of the sink), and the number of rows.
fn found(classes: Option<&str>) -> (BTreeSet<(String, u32)>, usize) {
    let mut p = program();
    let mut cat = Catalog::parse(CAT, &mut p).expect("catalog");
    if let Some(list) = classes {
        cat.keep_classes(list).expect("classes");
    }
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let rows = s.summaries.iter().flatten().map(|x| x.rows.len()).sum();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    (
        fs.iter()
            .map(|f| (f.sink.class.clone(), f.sink.line))
            .collect(),
        rows,
    )
}

#[test]
fn the_parts_together_are_the_whole() {
    let (all, rows) = found(None);
    let classes: BTreeSet<&str> = all.iter().map(|(c, _)| c.as_str()).collect();
    assert_eq!(
        classes,
        BTreeSet::from(["log", "log_data", "sql"]),
        "{all:?}"
    );
    let (logs, few) = found(Some("log,log_data"));
    let (rest, _) = found(Some("-log,-log_data"));
    assert!(few < rows, "{few} rows for a part, {rows} for all");
    assert!(rest.iter().all(|(c, _)| c == "sql"), "{rest:?}");
    assert_eq!(all, logs.union(&rest).cloned().collect());
}

/// A class that takes the sink rows of another class can be alone.
#[test]
fn a_class_with_the_rows_of_another_one() {
    let (all, _) = found(None);
    let (data, _) = found(Some("log_data"));
    assert!(!data.is_empty());
    assert_eq!(
        data,
        all.into_iter().filter(|(c, _)| c == "log_data").collect()
    );
}

#[test]
fn a_wrong_list_is_an_error() {
    let mut p = program();
    let mut cat = Catalog::parse(CAT, &mut p).expect("catalog");
    for list in ["", "log,-sql", "logs"] {
        assert!(cat.keep_classes(list).is_err(), "{list:?}");
    }
}
