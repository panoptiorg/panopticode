//! Structural limits: a limit widens only the arrival that runs over it,
//! never the exact facts that were already inside the budget. The pair
//! limit and the function row cap widen an overflow arrival by PREFIX —
//! the head of the path plus `.*` — and reach `DEEP -> DEEP` only when
//! even the one-item head does not fit the overflow budget. The exact
//! keys inside the budget are chosen by a canonical rank (shorter paths
//! first, then the key order), so the flows the function admits do not
//! depend on the arrival order.
//!
//! The shape: a caller stores a tainted value into `t.a_domain` and calls `F(t)`. F
//! copies 80 fields of `t` into one node `n` (the pair `(t, n)` runs over
//! its budget) and copies `n.z` back into `t.token_uid`. One deep row for
//! the whole pair would carry the domain taint to every path of `n`, and
//! the sink on the token id would fire. With the prefix widening the exact domain row stays, the token
//! id stays clean, and the fields that really flow still flow.

use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

type MinSets = flow::algebra::MinSets;
const S: Class = Class::TypeString;
const ST: Class = Class::TypeStruct;
/// Loads of a struct field whose loaded value is written into: the
/// pointer form, so the write-back to the owner node fires.
const SP: Class = Class::TypeStructPointer;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
"#;

const N_FIELDS: usize = 78;

struct Built {
    p: Program,
    cat: Catalog,
}

/// The caller: a source into `t.a_domain`, the call, then the two sinks:
/// the domain read directly (must stay, tier 1) and the token id read
/// after the call (must stay clean). The field taint goes through the
/// nested write-back: `t.data.f_i`.
fn caller(b: &mut FuncBuilder, p: &mut Program, t: NodeId) {
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.store(v, p.field_def("T", "a_domain", ""), t);
    // the 78 field taints, through the nested write-back t.data.f_i
    for i in 0..N_FIELDS {
        let v2 = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        let d = b.local(SP);
        b.load(t, p.field_def("T", "data", ""), d);
        b.store(v2, p.field_def("D", &f_name(i), ""), d);
    }
}

fn f_name(i: usize) -> String {
    format!("f{i:03}")
}

fn g_name(i: usize) -> String {
    format!("g{i:03}")
}

/// the exact row: n.a_domain = t.a_domain
fn copy_domain(b: &mut FuncBuilder, p: &mut Program, t: NodeId, n: NodeId) {
    let a1 = b.local(S);
    b.load(t, p.field_def("T", "a_domain", ""), a1);
    b.store(a1, p.field_def("N", "a_domain", ""), n);
}

/// the 80 overflow rows: n.agg.g_i = t.data.f_i — two items on each side,
/// so the canonical rank of an overflow row (4) is worse than the rank of
/// the exact domain row (2), whatever the order of the field names is.
fn copy_fields(b: &mut FuncBuilder, p: &mut Program, t: NodeId, n: NodeId) {
    for i in 0..N_FIELDS {
        let d = b.local(SP);
        b.load(t, p.field_def("T", "data", ""), d);
        let r = b.local(S);
        b.load(d, p.field_def("D", &f_name(i), ""), r);
        let m = b.local(SP);
        b.load(n, p.field_def("N", "agg", ""), m);
        b.store(r, p.field_def("A", &g_name(i), ""), m);
    }
}

/// the false path: t.props.token.uid = n.z
fn copy_back(b: &mut FuncBuilder, p: &mut Program, t: NodeId, n: NodeId) {
    let z = b.local(S);
    b.load(n, p.field_def("N", "z", ""), z);
    let w1 = b.local(SP);
    b.load(t, p.field_def("T", "props", ""), w1);
    let w2 = b.local(SP);
    b.load(w1, p.field_def("P", "token", ""), w2);
    b.store(z, p.field_def("P", "uid", ""), w2);
}

/// F with the fields copied into `n` either before (overflow first) or
/// after (exact first) the domain copy.
fn build(exact_first: bool) -> Built {
    let mut p = Program::new();
    let main = p.declare("main");
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let t = b.param(0, ST);
        let n = b.local(ST);
        if exact_first {
            copy_domain(&mut b, &mut p, t, n);
            copy_fields(&mut b, &mut p, t, n);
            copy_back(&mut b, &mut p, t, n);
        } else {
            copy_fields(&mut b, &mut p, t, n);
            copy_domain(&mut b, &mut p, t, n);
            copy_back(&mut b, &mut p, t, n);
        }
        let r = b.ret(0, ST);
        b.copy(n, r);
        b.finish(&mut p);
    }
    {
        let mut b = FuncBuilder::new(main, "main");
        let t = b.local(ST);
        caller(&mut b, &mut p, t);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(f)),
                false,
                &[t],
                &[ST],
            )
            .1[0];
        let lg = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(lg), false, &[res], &[]);
        // the token id read after the call
        let w1 = b.local(SP);
        b.load(t, p.field_def("T", "props", ""), w1);
        let w2 = b.local(SP);
        b.load(w1, p.field_def("P", "token", ""), w2);
        let uid = b.local(S);
        b.load(w2, p.field_def("P", "uid", ""), uid);
        b.call(Disp::Static, static_call(lg), false, &[uid], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    Built { p, cat }
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    // 78 field rows + the exact domain row: the pair overflows with room
    // in the overflow budget (15 <= 16), so the deep form is not reached;
    // the node budget stays far above the 79 paths of one node, so the
    // pair limit is the only limit under test
    s.limits.paths_per_pair = 70;
    s.limits.paths_per_node = 256;
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The g-fields whose taint reached a sink: the set of `gNNN` names in the
/// route texts, which identifies which source fields flowed.
fn flowed(js: &[flow::cli::JFinding]) -> Vec<String> {
    let mut out = Vec::new();
    for f in js {
        for h in &f.route {
            for i in 0..N_FIELDS {
                if h.text.contains(&g_name(i)) && !out.contains(&g_name(i)) {
                    out.push(g_name(i));
                }
            }
        }
    }
    out.sort();
    out
}

/// The domain finding through F (the exact row kept): source -> the call
/// -> the log sink, tier 1.
fn domain_finding(js: &[flow::cli::JFinding]) -> Option<&flow::cli::JFinding> {
    js.iter().find(|f| {
        f.source.rule == "src.Get"
            && f.sink.function == "main"
            && f.route.iter().any(|h| h.function == "F")
    })
}

/// The token-id finding, a false one: its route
/// writes the token id back, the only `store uid` hop in the program.
fn token_finding(js: &[flow::cli::JFinding]) -> Option<&flow::cli::JFinding> {
    js.iter()
        .find(|f| f.route.iter().any(|h| h.text.contains("store uid")))
}

/// The exact domain row survives the pair overflow; the token id
/// stays clean.
#[test]
fn exact_row_survives_the_pair_overflow() {
    let Built { p, cat } = build(true);
    let js = findings(&p, &cat);
    let dom = domain_finding(&js);
    assert!(dom.is_some(), "the domain finding stands: {js:#?}");
    assert_eq!(
        dom.unwrap().tier,
        1,
        "the exact route keeps its tier: {js:#?}"
    );
    assert!(
        token_finding(&js).is_none(),
        "the token id stays clean: {js:#?}"
    );
}

/// The same facts with the overflow first. The findings are the same:
/// the canonical rank keeps the exact keys, the order does not matter.
#[test]
fn the_other_arrival_order_gives_the_same_findings() {
    let Built { p, cat } = build(false);
    let js = findings(&p, &cat);
    let dom = domain_finding(&js);
    assert!(dom.is_some(), "the domain finding stands: {js:#?}");
    assert_eq!(dom.unwrap().tier, 1, "{js:#?}");
    assert!(token_finding(&js).is_none(), "{js:#?}");
    let Built { p: p1, cat: c1 } = build(true);
    let js1 = findings(&p1, &c1);
    let key = |f: &flow::cli::JFinding| {
        (
            f.source.rule.clone(),
            f.sink.rule.clone(),
            f.tier,
            f.guesses.clone(),
            f.route.len(),
        )
    };
    let mut a: Vec<_> = js.iter().map(key).collect();
    let mut b: Vec<_> = js1.iter().map(key).collect();
    a.sort();
    b.sort();
    assert_eq!(a, b, "the two orders admit the same findings");
}

/// An overflow fact that is really on the route keeps its flow. The
/// rows over the pair budget are stamped wide: the flow stands as a
/// widened finding (tier 2) whose route carries the row-limit cut, while
/// the exact rows under the budget keep tier 1.
#[test]
fn an_overflow_fact_on_the_route_still_flows() {
    let Built { p, cat } = build(true);
    let js = findings(&p, &cat);
    // the fields' taint reaches the log sink through a widened row: a
    // tier-2 route with the widened guess stands (its route carries the
    // caller's own store, the shared derivation inside F names a
    // representative field). The sources of one function share the stable
    // key, so the widened routes of one mark tuple keep one — the best by
    // the stable order — and the record shows that representative. The
    // overflow row is stamped: its route carries the row-limit cut.
    let wide = js.iter().any(|f| {
        let mut routes = std::iter::once((&f.tier, &f.guesses, &f.route)).chain(
            f.alternatives
                .iter()
                .map(|a| (&a.tier, &a.guesses, &a.route)),
        );
        routes.any(|(tier, guesses, route)| {
            *tier == 2
                && guesses.iter().any(|g| g.starts_with("widened"))
                && !route.is_empty()
                && route.iter().any(|h| h.text.contains("row limit cut"))
        })
    });
    assert!(
        wide,
        "the overflow flow stands, tier 2 with the row-limit cut: {js:#?}"
    );
}

/// The function row cap widens only the arrival that crosses it. The
/// exact row stored before the crossing keeps its tier; the arrival that
/// crosses still flows.
#[test]
fn rows_per_function_widens_the_arrival_only() {
    let mut p = Program::new();
    let main = p.declare("main");
    let g = p.declare("G");
    {
        let mut b = FuncBuilder::new(g, "G");
        let u = b.param(0, ST);
        let n = b.local(ST);
        // the exact row, stored early
        let e1 = b.local(S);
        b.load(u, p.field_def("U", "exact", ""), e1);
        b.store(e1, p.field_def("N", "out", ""), n);
        // junk rows to cross the function cap
        for i in 0..12 {
            let j = b.local(S);
            b.load(u, p.field_def("U", &format!("junk{i}"), ""), j);
            let m = b.local(S);
            b.copy(j, m);
        }
        // a second row of the exact row's pair, after the crossing
        let e2 = b.local(S);
        b.load(u, p.field_def("U", "exact2", ""), e2);
        b.store(e2, p.field_def("N", "out2", ""), n);
        let r = b.ret(0, ST);
        b.copy(n, r);
        b.finish(&mut p);
    }
    {
        let mut b = FuncBuilder::new(main, "main");
        let u = b.local(ST);
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.store(v, p.field_def("U", "exact", ""), u);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(g)),
                false,
                &[u],
                &[ST],
            )
            .1[0];
        let lg = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(lg), false, &[res], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    // the exact row's composed fact and its export sit under the cap (the
    // work heap runs the cheap copy facts first); the second row of the
    // same pair arrives over the cap and is the one that widens
    s.limits.rows_per_function = 30;
    s.limits.paths_per_pair = 64;
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    let exact = js
        .iter()
        .find(|f| f.tier == 1 && f.route.iter().any(|h| h.function == "G"));
    assert!(
        exact.is_some(),
        "the exact row stored before the crossing keeps its tier: {js:#?}"
    );
}

/// A recursive shape whose keys grow per call settles: the prefix
/// widening reaches a fixpoint with the deep row as the top state, the
/// solve ends, and the finding stands.
#[test]
fn recursive_key_growth_settles() {
    let mut p = Program::new();
    let main = p.declare("main");
    let r = p.declare("R");
    {
        let mut b = FuncBuilder::new(r, "R");
        let px = b.param(0, ST);
        let nx = b.local(ST);
        b.load(px, p.field_def("T", "next", ""), nx);
        let v = b.local(S);
        b.load(nx, p.field_def("T", "val", ""), v);
        b.store(v, p.field_def("T", "val", ""), px);
        let src = p.extern_callee("src.Get");
        let sv = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.store(sv, p.field_def("T", "seed", ""), px);
        let sk = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(sk), false, &[v], &[]);
        let _ = sk;
        b.finish(&mut p);
    }
    {
        let mut b = FuncBuilder::new(main, "main");
        let t = b.local(ST);
        let src = p.extern_callee("src.Get");
        let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
        b.store(v, p.field_def("T", "next", ""), t);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(r)),
                false,
                &[t],
                &[ST],
            )
            .1[0];
        let _ = res;
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_pair = 1;
    s.limits.paths_per_node = 2;
    s.solve_all();
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert!(!js.is_empty(), "the solve settles and finds: {js:#?}");
    let fails = flow::check::check_routes(&p, &cat, &js);
    assert!(fails.failures.is_empty(), "{:?}", fails.failures);
}

/// The node limit with the same order test. Which exact path keeps its slot depends on the arrival order,
/// so the tiers may differ; what must not differ is the set of flows —
/// the same fields reach the sinks, the token id stays clean, and the
/// domain finding stands.
#[test]
fn the_node_limit_does_not_change_the_admitted_flows() {
    let run = |exact_first: bool| {
        let Built { p, cat } = build(exact_first);
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.limits.paths_per_node = 2;
        s.limits.paths_per_pair = 70;
        s.solve_all();
        flow::cli::findings_json(&p, &cat, &s.findings())
    };
    let jsa = run(true);
    let jsb = run(false);
    assert!(!jsa.is_empty());
    assert!(token_finding(&jsa).is_none(), "{jsa:#?}");
    assert!(token_finding(&jsb).is_none(), "{jsb:#?}");
    assert!(domain_finding(&jsa).is_some(), "{jsa:#?}");
    assert!(domain_finding(&jsb).is_some(), "{jsb:#?}");
    assert_eq!(
        flowed(&jsa),
        flowed(&jsb),
        "the node limit admits the same fields in both orders"
    );
}
