//! One sink row per class: a summary exports one row per (input port, input
//! path, class), with a frame that lists the concrete sinks and the callee
//! rows behind it, and the findings walk the frames down.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};
use std::collections::BTreeMap;

const HEAD: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"
"#;

const S: Class = Class::TypeString;

fn catalog(sinks: &[(&str, &str)]) -> String {
    let mut cat = HEAD.to_string();
    for (callee, class) in sinks {
        cat.push_str(&format!(
            "\n[[sink]]\ncallee = \"{callee}\"\narg = 0\nclass = \"{class}\"\naccepts = [\"remote\"]\n"
        ));
    }
    cat
}

struct Out {
    findings: Vec<Finding>,
    rows: BTreeMap<String, u64>,
    max_frame_members: u64,
    frames: flow::solve::FrameStats,
}

/// The parsed catalog, after a solve: for the checker.
fn parse(p: &mut Program, cat: &str) -> Catalog {
    Catalog::parse(cat, p).expect("catalog")
}

fn solve(p: &mut Program, cat: &str, cap: usize) -> Out {
    p.seal();
    let cat = Catalog::parse(cat, p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(p, &cat);
    s.limits.finding_cap = cap;
    s.solve_all();
    let findings = s.findings();
    let rows = s.row_census().0;
    let (_, _, max_frame_members) = s.frame_census();
    Out {
        findings,
        rows,
        max_frame_members,
        frames: s.frames.get(),
    }
}

/// `deep(x) { sink.Do(x) }` with each sink rule of `sinks` as one call, and
/// `main(x) { deep(x) }`.
fn deep_sinks(sinks: &[(&str, &str)]) -> (Program, String) {
    let mut p = Program::new();
    let deep = p.declare("deep");
    {
        let mut b = FuncBuilder::new(deep, "deep");
        let x = b.param(0, S);
        for (callee, _) in sinks {
            let c = p.extern_callee(callee);
            b.call(Disp::Static, static_call(c), false, &[x], &[]);
        }
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.call(
            Disp::Static,
            static_call(Callee::Func(deep)),
            false,
            &[v],
            &[],
        );
        b.finish(&mut p);
    }
    let cat = sinks
        .iter()
        .map(|(c, k)| (c.to_string(), k.to_string()))
        .collect::<Vec<_>>();
    (
        p,
        catalog(
            &cat.iter()
                .map(|(c, k)| (c.as_str(), k.as_str()))
                .collect::<Vec<_>>(),
        ),
    )
}

/// A context-like parameter that feeds 20 sink sites of one class: the callee
/// exports one sink row per class, and the findings name all 20 sinks.
#[test]
fn a_param_over_twenty_sink_sites_exports_one_row_per_class() {
    let sinks: Vec<(String, String)> = (0..20)
        .map(|i| (format!("sink.Do{i}"), "sql".to_string()))
        .collect();
    let names: Vec<(&str, &str)> = sinks
        .iter()
        .map(|(c, k)| (c.as_str(), k.as_str()))
        .collect();
    let (mut p, cat) = deep_sinks(&names);
    let o = solve(&mut p, &cat, 1024);
    assert_eq!(
        o.rows.get("Param>SinkClass").copied().unwrap_or(0),
        1,
        "one sink row per class: {:?}",
        o.rows
    );
    assert_eq!(
        o.rows.get("Param>Sink").copied().unwrap_or(0),
        0,
        "no per-sink rows: {:?}",
        o.rows
    );
    assert_eq!(
        o.max_frame_members, 20,
        "the callee frame lists all 20 sinks"
    );
    assert_eq!(o.findings.len(), 20, "all 20 sinks are found");
    let rules: std::collections::BTreeSet<u32> = o.findings.iter().map(|f| f.sink_rule).collect();
    assert_eq!(rules.len(), 20, "each sink once");
}

/// Two classes below one parameter give two sink rows with the right class.
#[test]
fn two_classes_below_one_param_give_two_rows() {
    let sinks = [("sink.Sql", "sql"), ("sink.Html", "html")];
    let (mut p, cat) = deep_sinks(&sinks);
    let o = solve(&mut p, &cat, 1024);
    assert_eq!(
        o.rows.get("Param>SinkClass").copied().unwrap_or(0),
        2,
        "{:?}",
        o.rows
    );
    assert_eq!(o.findings.len(), 2);
    let classes: std::collections::BTreeSet<&str> =
        o.findings.iter().map(|f| f.sink_class.as_str()).collect();
    assert_eq!(classes, ["html", "sql"].into_iter().collect());
}

/// The frame walk ends on a self-recursive and a mutually recursive callee,
/// and each sink is found once.
#[test]
fn a_recursive_walk_ends_and_finds_each_sink_once() {
    // self: r(x) { r(x); sink.Do(x) }
    let mut p = Program::new();
    let r = p.declare("r");
    {
        let mut b = FuncBuilder::new(r, "r");
        let x = b.param(0, S);
        b.call(Disp::Static, static_call(Callee::Func(r)), false, &[x], &[]);
        let sk = p.extern_callee("sink.Do");
        b.call(Disp::Static, static_call(sk), false, &[x], &[]);
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.call(Disp::Static, static_call(Callee::Func(r)), false, &[v], &[]);
        b.finish(&mut p);
    }
    let cat = catalog(&[("sink.Do", "sql")]);
    let o = solve(&mut p, &cat, 1024);
    assert_eq!(
        o.findings.len(),
        1,
        "the self-recursive walk ends: {:#?}",
        o.findings
    );
    assert_eq!(o.findings[0].sink_rule, 0);

    // mutual: a(x) { b(x) }, b(x) { a(x); sink.Do(x) }
    let mut p = Program::new();
    let a = p.declare("a");
    let b = p.declare("b");
    {
        let mut bb = FuncBuilder::new(b, "b");
        let x = bb.param(0, S);
        bb.call(Disp::Static, static_call(Callee::Func(a)), false, &[x], &[]);
        let sk = p.extern_callee("sink.Do");
        bb.call(Disp::Static, static_call(sk), false, &[x], &[]);
        bb.finish(&mut p);
    }
    {
        let mut ab = FuncBuilder::new(a, "a");
        let x = ab.param(0, S);
        ab.call(Disp::Static, static_call(Callee::Func(b)), false, &[x], &[]);
        ab.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut mb = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let v = mb.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        mb.call(Disp::Static, static_call(Callee::Func(a)), false, &[v], &[]);
        mb.finish(&mut p);
    }
    let cat = catalog(&[("sink.Do", "sql")]);
    let o = solve(&mut p, &cat, 1024);
    assert_eq!(
        o.findings.len(),
        1,
        "the mutual walk ends: {:#?}",
        o.findings
    );
    let cat = parse(&mut p, &cat);
    let js = flow::cli::findings_json(&p, &cat, &o.findings);
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// The cap keeps the cheapest concrete sinks per (source site, class) and
/// counts the dropped ones.
#[test]
fn the_cap_cuts_counts_and_keeps_the_cheapest() {
    let sinks: Vec<(String, String)> = (0..6)
        .map(|i| (format!("sink.Do{i}"), "sql".to_string()))
        .collect();
    let names: Vec<(&str, &str)> = sinks
        .iter()
        .map(|(c, k)| (c.as_str(), k.as_str()))
        .collect();
    let (mut p, cat) = deep_sinks(&names);
    let o = solve(&mut p, &cat, 3);
    assert_eq!(o.findings.len(), 3, "the cap keeps 3: {:#?}", o.findings);
    assert_eq!(o.frames.cap, 3, "the cap counted 3 drops: {:?}", o.frames);
    let rules: std::collections::BTreeSet<u32> = o.findings.iter().map(|f| f.sink_rule).collect();
    assert_eq!(rules.len(), 3, "the kept sinks are distinct");
}

/// A source in a global: written in one function, read in another, and the
/// value reaches the sink two calls down. The route passes the checker.
#[test]
fn a_global_read_two_calls_down_is_found_with_a_checked_route() {
    let mut p = Program::new();
    // write() { pkg.g = src.Get() }
    let write = p.declare("write");
    {
        let mut b = FuncBuilder::new(write, "write");
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let g = b.global(&mut p, "pkg.g", Class::TypePointer);
        b.store(v, Content::deref(), g);
        b.finish(&mut p);
    }
    // deep(x) { sink.Do(x) }
    let deep = p.declare("deep");
    {
        let mut b = FuncBuilder::new(deep, "deep");
        let x = b.param(0, S);
        let sk = p.extern_callee("sink.Do");
        b.call(Disp::Static, static_call(sk), false, &[x], &[]);
        b.finish(&mut p);
    }
    // mid() { v = pkg.g; deep(v) }
    let mid = p.declare("mid");
    {
        let mut b = FuncBuilder::new(mid, "mid");
        let g = b.global(&mut p, "pkg.g", Class::TypePointer);
        let v = b.local(S);
        b.load(g, Content::deref(), v);
        b.call(
            Disp::Static,
            static_call(Callee::Func(deep)),
            false,
            &[v],
            &[],
        );
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let w = p.extern_callee("write");
        b.call(Disp::Static, static_call(w), false, &[], &[]);
        let m = p.extern_callee("mid");
        b.call(Disp::Static, static_call(m), false, &[], &[]);
        b.finish(&mut p);
    }
    let cat = catalog(&[("sink.Do", "sql")]);
    let o = solve(&mut p, &cat, 1024);
    assert_eq!(o.findings.len(), 1, "{:#?}", o.findings);
    assert_eq!(o.findings[0].tier, 1, "no guess on the way");
    let cat = parse(&mut p, &cat);
    let text = o.findings[0].route_text();
    assert!(
        text.contains("write:") && text.contains("mid:") && text.contains("deep:"),
        "{text}"
    );
    let js = flow::cli::findings_json(&p, &cat, &o.findings);
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}
