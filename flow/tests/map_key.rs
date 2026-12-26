//! A map element load (`m[k]`) carries the map's CONTENT, not the key. A
//! tainted key with an untainted map gives an untainted result. A load
//! with unknown content on a map reads the map values (`{}`), not the
//! keys: an unknown content would also match the `{key}` path, and a
//! tainted key would leak through `m[k]`. The `{key}` path itself is
//! unchanged: a range over a map (a load with the `{key}` content) still
//! hands out the keys.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "s"
accepts = ["t"]
"#;

const S: Class = Class::TypeString;
const M: Class = Class::TypeMap;

/// Tainted key, stored into an untainted map, read back through a load
/// with unknown content: the result must be untainted.
#[test]
fn a_tainted_key_through_unknown_content_load_is_untainted() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let key = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let m = b.local(M);
    b.store(key, Content::map_key(), m);
    let loaded = b.local(S);
    b.load(m, Content::unknown(), loaded);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[loaded], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert!(fs.is_empty(), "the key does not flow through m[k]: {fs:#?}");
}

/// Tainted value under a constant key, read back with the same key: the
/// finding stands.
#[test]
fn tainted_value_at_constant_key_gives_a_finding() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let kc = p.constant("k");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let m = b.local(M);
    b.store(v, Content::map_value_at(kc), m);
    let loaded = b.local(S);
    b.load(m, Content::map_value_at(kc), loaded);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[loaded], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "the tainted value reaches the sink: {fs:#?}");
}

/// A range over a map reads the keys (`{key}` load): a tainted key in the
/// map reaches the sink.
#[test]
fn range_over_a_map_with_a_tainted_key_gives_a_finding() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let key = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let m = b.local(M);
    b.store(key, Content::map_key(), m);
    let k = b.local(S);
    b.load(m, Content::map_key(), k);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[k], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "the range hands out the tainted key: {fs:#?}");
}

/// A tainted value under a non-constant key (content `{}`), read back with
/// a non-constant key: the finding stands — the map-value path is the
/// content of the map, and the load reads it.
#[test]
fn tainted_value_at_unknown_key_gives_a_finding() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let m = b.local(M);
    b.store(v, Content::map_value(), m);
    let loaded = b.local(S);
    b.load(m, Content::map_value(), loaded);
    let sk = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sk), false, &[loaded], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(fs.len(), 1, "the tainted value reaches the sink: {fs:#?}");
}
