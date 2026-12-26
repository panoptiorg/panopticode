//! A row that a limit cut: the route must say the cut before the steps that
//! the cut covers, and the checker must take the path as unknown from the
//! cut on. The connection of the hops stays checked.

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
const T: Class = Class::TypeStruct;

/// `mid(x) { w = x; sink.Do(w.C) }` with
/// `main { v = src.Get(); t.C.b = v; mid(t) }`.
/// The row cap cuts the sink row of `mid` to its prefix form (`.C.*`), and
/// that prefix is what admits the caller's value under `.C.b` — the exact
/// row (`.C`, nothing below) does not match a fact that sits deeper. The
/// finding is tier 2 and carries the cut hop; without the cut hop the route
/// claims an exact proof of a load that reads below the stored path.
/// Returns the program, the catalog and the findings as JSON.
fn build(limit: usize) -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    let mid = p.declare("mid");
    let mut mb = FuncBuilder::new(mid, "mid");
    let x = mb.param(0, Class::TypeStructPointer);
    let w = mb.local(Class::TypeStructPointer);
    mb.copy(x, w);
    let out = mb.local(S);
    mb.load(w, p.field("C"), out);
    let sk = p.extern_callee("sink.Do");
    mb.call(Disp::Static, static_call(sk), false, &[out], &[]);
    mb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let t = b.local(Class::TypeStructPointer);
    let c1 = b.local(Class::TypeStructPointer);
    b.load(t, p.field("C"), c1);
    b.store(v, p.field("b"), c1);
    b.call(
        Disp::Static,
        static_call(Callee::Func(mid)),
        false,
        &[t],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.rows_per_function = limit;
    s.solve_all();
    let fs = s.findings();
    let stats = s.stats.clone();
    assert!(
        stats.rows_per_function > 0,
        "the row limit must have cut a row: {stats:?}"
    );
    let js = flow::cli::findings_json(&p, &cat, &fs);
    (p, cat, js)
}

/// The route of a cut row passes the checker: the cut hop comes before the
/// steps it covers, and the path is unknown from the cut on.
#[test]
fn the_route_of_a_cut_row_passes_the_checker() {
    let (p, cat, js) = build(2);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 2, "a cut row is a guess");
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// The route says the cut before the hops that the cut covers.
#[test]
fn the_route_shows_the_cut_before_the_steps_it_covers() {
    let (_p, _cat, js) = build(2);
    assert_eq!(js.len(), 1);
    let kinds: Vec<&str> = js[0].route.iter().map(|h| h.kind.as_str()).collect();
    let cut = kinds.iter().position(|k| *k == "cut").expect("a cut hop");
    let sink = kinds
        .iter()
        .rposition(|k| *k == "model")
        .expect("a sink hop");
    assert!(
        cut < sink,
        "the cut must come before the sink row: {kinds:?}"
    );
    assert_eq!(
        *kinds.last().unwrap(),
        "model",
        "the route ends with the sink row"
    );
    for (i, h) in js[0].route.iter().enumerate() {
        assert!(
            !(h.kind == "cut" && i == kinds.len() - 1),
            "a route never ends with a cut hop: {kinds:?}"
        );
    }
}

/// The deep fallback of the overflow: with `overflow_rows_per_pair = 0`
/// even the one-item head does not fit, so the pair goes DEEP and the deep
/// row accepts any input and output path — the state the prefix widening
/// converges to. `mid(x) { t.C = x; w = t; sink.Do(w.A) }` with
/// `main { mid(src.Get()) }`: the load reads the sibling `A` of the field
/// `C` that the value was stored under, so a finding exists only when the
/// deep row covered it.
fn build_deep(limit: usize) -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    let mid = p.declare("mid");
    let mut mb = FuncBuilder::new(mid, "mid");
    let x = mb.param(0, S);
    let t = mb.local(T);
    mb.store(x, p.field("C"), t);
    let w = mb.local(T);
    mb.copy(t, w);
    let out = mb.local(S);
    mb.load(w, p.field("A"), out);
    let sk = p.extern_callee("sink.Do");
    mb.call(Disp::Static, static_call(sk), false, &[out], &[]);
    mb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(mid)),
        false,
        &[v],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.rows_per_function = limit;
    s.limits.overflow_rows_per_pair = 0;
    s.solve_all();
    let fs = s.findings();
    let stats = s.stats.clone();
    assert!(
        stats.rows_per_function > 0,
        "the row limit must have cut a row: {stats:?}"
    );
    let js = flow::cli::findings_json(&p, &cat, &fs);
    (p, cat, js)
}

/// The same for a path cut at the length limit, two calls down with the lower
/// call a closure: `lambda(p) { w = p.^; sink.Do(w) }` (a class row
/// `Param(0) -> SinkClass at ^.*`), `mid(y) { f = func_ref(lambda); a =
/// y.B1.B2.B3.B4; f(a) }`, `main { mid(src.Get()) }`. The parameter seed of
/// `mid` walks a concrete path of four items (the length limit), and the
/// class row of `lambda` reads one more hop `^`, so the composition at the
/// closure call cuts at the length limit. The call member has the cut too.
#[test]
fn a_path_cut_class_row_two_calls_down_is_tier_2_with_a_cut_hop() {
    let mut p = Program::new();
    let lam = p.declare("lambda");
    let mut lb = FuncBuilder::new(lam, "lambda");
    let lp = lb.param(0, S);
    let lw = lb.local(S);
    lb.load(lp, Content::deref(), lw);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[lw], &[]);
    lb.finish(&mut p);
    let mid = p.declare("mid");
    let mut mb = FuncBuilder::new(mid, "mid");
    let y = mb.param(0, S);
    let fr = mb.func_ref(lam);
    let mut a = y;
    for name in ["B1", "B2", "B3", "B4"] {
        let na = mb.local(S);
        mb.load(a, p.field(name), na);
        a = na;
    }
    mb.call_value(fr, &[a], &[]);
    mb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.call(
        Disp::Static,
        static_call(Callee::Func(mid)),
        false,
        &[v],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let cuts = s.cut_finding_kinds(&fs);
    assert_eq!(
        cuts.get("path length"),
        Some(&1),
        "one finding with a path-length cut hop: {cuts:?}"
    );
    let js = flow::cli::findings_json(&p, &cat, &fs);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(
        js[0].tier, 2,
        "a path-cut class row member is a guess: {:#?}",
        js[0].guesses
    );
    assert!(
        js[0].guesses.iter().any(|g| g.contains("widened")),
        "the finding must carry the widened guess: {:#?}",
        js[0].guesses
    );
    let kinds: Vec<&str> = js[0].route.iter().map(|h| h.kind.as_str()).collect();
    let cut = kinds.iter().position(|k| *k == "cut").expect("a cut hop");
    let sink = kinds
        .iter()
        .rposition(|k| *k == "model")
        .expect("a sink hop");
    assert!(
        cut < sink,
        "the cut must come before the sink row: {kinds:?}"
    );
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// Mutation: the same route without the cut hop must fail the checker. A cut
/// hop stands for the steps the cut covered; a route that hides the cut but
/// keeps the steps claims a proof it does not have.
#[test]
fn the_same_route_without_the_cut_hop_fails() {
    let (p, cat, js) = build_deep(2);
    assert_eq!(js.len(), 1);
    let mut stripped = js.clone();
    for f in stripped.iter_mut() {
        f.route.retain(|h| h.kind != "cut");
    }
    let r = flow::check::check_routes(&p, &cat, &stripped);
    assert!(
        !r.failures.is_empty(),
        "the route without the cut hop must fail: {:#?}",
        stripped[0].route
    );
}

/// A class row that a row limit cut: the member sits at the prefix key
/// (`.A.*`), and a caller that holds the value under a path the prefix
/// covers reaches it. The finding must carry the `widened` guess and a cut
/// hop, and pass the checker.
const CAT_SIBLING: &str = r#"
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

/// `mid(x) { sink.Do(x.A) }` with `main { v = src.Get(); t.A.b = v; mid(t) }`.
/// The class row of `mid` is `(Param(0), A) -> SinkClass`; the row limit cuts
/// the arrival over the cap to the prefix key `.A.*`, so the caller reaches
/// it with the value under `.A.b` — inside the subtree the prefix covers.
#[test]
fn a_cut_class_row_member_is_tier_2_with_a_cut_hop() {
    let mut p = Program::new();
    let mid = p.declare("mid");
    let mut mb = FuncBuilder::new(mid, "mid");
    let x = mb.param(0, S);
    let out = mb.local(S);
    mb.load(x, p.field("A"), out);
    let sk = p.extern_callee("sink.Do");
    mb.call(Disp::Static, static_call(sk), false, &[out], &[]);
    mb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let t = b.local(Class::TypeStructPointer);
    let a1 = b.local(Class::TypeStructPointer);
    b.load(t, p.field("A"), a1);
    b.store(v, p.field("b"), a1);
    b.call(
        Disp::Static,
        static_call(Callee::Func(mid)),
        false,
        &[t],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_SIBLING, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.rows_per_function = 2;
    s.solve_all();
    assert!(
        s.stats.rows_per_function > 0,
        "the row limit must have cut: {:?}",
        s.stats
    );
    let fs = s.findings();
    let cuts = s.cut_finding_kinds(&fs);
    assert_eq!(
        cuts.get("row limit"),
        Some(&1),
        "one finding with a row-limit cut hop: {cuts:?}"
    );
    let js = flow::cli::findings_json(&p, &cat, &fs);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(
        js[0].tier, 2,
        "a cut class row member is a guess: {:#?}",
        js[0].guesses
    );
    assert!(
        js[0].guesses.iter().any(|g| g.contains("widened")),
        "the finding must carry the widened guess: {:#?}",
        js[0].guesses
    );
    assert!(
        js[0].route.iter().any(|h| h.kind == "cut"),
        "the route must show the cut: {:#?}",
        js[0].route
    );
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
}

/// The cut hop's text names the kind of the limit and, for a row limit,
/// the pair it cut: `row limit cut at {port} (pair {in} -> {out})`. A cut
/// with no pair names only the port. The checker takes a cut text as free
/// text; this fixes the reader-facing form.
#[test]
fn a_cut_hop_text_names_the_kind_and_the_pair() {
    let mut p = Program::new();
    let mid = p.declare("mid");
    let mut mb = FuncBuilder::new(mid, "mid");
    let x = mb.param(0, S);
    let out = mb.local(S);
    mb.load(x, p.field("A"), out);
    let sk = p.extern_callee("sink.Do");
    mb.call(Disp::Static, static_call(sk), false, &[out], &[]);
    mb.finish(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let t = b.local(Class::TypeStructPointer);
    let a1 = b.local(Class::TypeStructPointer);
    b.load(t, p.field("A"), a1);
    b.store(v, p.field("b"), a1);
    b.call(
        Disp::Static,
        static_call(Callee::Func(mid)),
        false,
        &[t],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT_SIBLING, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.rows_per_function = 2;
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    let cuts: Vec<&str> = js[0]
        .route
        .iter()
        .filter(|h| h.kind == "cut")
        .map(|h| h.text.as_str())
        .collect();
    assert_eq!(cuts.len(), 1, "one cut hop: {cuts:?}");
    assert!(
        cuts[0].starts_with("row limit cut at "),
        "the text names the kind: {cuts:?}"
    );
    assert!(
        cuts[0].contains("(pair ") && cuts[0].ends_with(')'),
        "a paired cut names the pair: {cuts:?}"
    );
}
