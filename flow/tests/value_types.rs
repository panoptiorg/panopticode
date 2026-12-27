//! The value types from the declared types (the typed default),
//! and the MAP_KEYS constant test.
//!
//! - a bodyless default whose result type is a named byte-array type
//!   (`Id = [16]byte`, not text-free): the finding stays and carries the
//!   type mark `simple:Id`, never `text_free`.
//! - a bodyless default whose result type is text-free (a decimal):
//!   the sql-text class lists `text_free`, so the finding is marked
//!   `text_free` and the default profile drops it; `all` keeps it.
//! - a struct with a string field: no mark anywhere.
//! - a cyclic type in the text-free list: the stamp applies, the
//!   solve ends.
//! - the fact absent: no mark anywhere.
//! - the `proved` profile (`max_tier = 1`): the tier-1 finding of a
//!   summary row stays, the tier-2 typed default drops.
//! - a MAP_KEYS test with no constants clears the guarded read, like
//!   EQUALS.
//! - the same shape without the guard keeps the finding.
//! - a Go-shaped EQUALS with many constants on a map-membership ok
//!   node clears the guarded read.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::{ConstTestKind, Outcome};
use flow::solve::Solver;

const S: Class = Class::TypeString;
const B: Class = Class::TypeBool;
const SP: Class = Class::TypeStructPointer;

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The declared type of the node `n` of function `f`: a result node of a
/// call the frontend typed.
fn set_type(p: &mut Program, f: u32, n: u32, ty: &str) {
    let t = p.type_id(ty);
    p.funcs[f as usize].flow.nodes[n as usize].r#type = t;
}

const CAT_PARSE: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;

/// `Id = [16]byte`: the value made by the bodyless default of
/// `lib.Parse` has a declared type that proves no cut (no class lists it,
/// it is not text-free), so the default stamps nothing and the finding
/// stays plain, with no mark.
#[test]
fn byte_array_id_is_typed_but_not_text_free() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let parse = p.extern_callee("lib.Parse");
    let id = b
        .call(Disp::Static, static_call(parse), false, &[v], &[SP])
        .1[0];
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[id], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, id, "lib.Id");
    // the program states the fact, but no type of it is text-free
    p.has_text_free_types = true;
    let cat = Catalog::parse(CAT_PARSE, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(
        !js[0].value_types.contains(&"text_free".to_string()),
        "a byte array holds no text-free mark: {js:#?}"
    );
    assert!(
        js[0].value_types.is_empty(),
        "a type that proves no cut stamps nothing: {js:#?}"
    );
    assert!(js[0].plain, "the route stays plain: {js:#?}");
    // the value comes from the typed default of lib.Parse: a guess, tier
    // 2, so the finding goes to `guessed`
    assert_eq!(js[0].tier, 2, "the typed default carries a guess: {js:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, &js[0], "default"),
        "a tier-2 finding leaves the default view: {js:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, &js[0], "guessed"),
        "no class lists the type: the finding goes to `guessed`: {js:#?}"
    );
}

const CAT_DEC: &str = r#"
kinds = ["t"]

[[class]]
name = "sql-text"
barrier_types = ["text_free"]
accepts = ["t"]

[[profile]]
name = "proved"
max_tier = 1

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "db.Query"
arg = 0
class = "sql-text"
"#;

/// A decimal made by the bodyless default of `lib.NewFromString` is
/// text-free: the sql-text class lists `text_free`, so the finding is
/// marked and the default profile drops it; `all` keeps it.
#[test]
fn decimal_is_text_free_and_the_default_profile_drops_it() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let newf = p.extern_callee("lib.NewFromString");
    let dec = b
        .call(Disp::Static, static_call(newf), false, &[v], &[SP])
        .1[0];
    let sk = p.extern_callee("db.Query");
    b.call(Disp::Static, static_call(sk), false, &[dec], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, dec, "lib.Dec");
    // the fact: lib.Dec can hold no text
    let t = p.type_id("lib.Dec");
    p.has_text_free_types = true;
    p.text_free_types.insert(t);
    let cat = Catalog::parse(CAT_DEC, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(
        js.len(),
        1,
        "the finding exists (a mark, not a cut): {js:#?}"
    );
    let f = &js[0];
    assert!(
        f.value_types.contains(&"text_free".to_string())
            && f.value_types.contains(&"simple:lib.Dec".to_string()),
        "the finding carries the type marks: {f:#?}"
    );
    assert!(!f.plain, "every route carries the text-free mark: {f:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, f, "default"),
        "the default profile drops it: {f:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, f, "all"),
        "the tool view keeps it: {f:#?}"
    );
    assert!(
        !flow::cli::profile_keeps(&cat, f, "proved"),
        "the typed default is tier 2: proved drops it: {f:#?}"
    );
}

/// A struct with a string field: the field source's value is read
/// out into a node whose declared type is the struct itself. The struct
/// is not text-free and no bodyless default makes the value, so no mark
/// appears.
#[test]
fn struct_with_a_string_field_carries_no_mark() {
    let cat_text = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
field = "Req#name"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let obj = b.local(SP);
    let v = b.local(S);
    b.load(obj, p.field_def("Req", "name", ""), v);
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    // the field's value node carries the declared type of the field: the
    // struct (not text-free — it holds a string)
    set_type(&mut p, main, v, "lib.Req");
    p.has_text_free_types = true;
    // the load step declares the owner type of the field, as the frontend
    // does (a field row never matches without it)
    p.funcs[main as usize].flow.steps[0].decl_types = vec![p.type_id("Req")];
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(
        js[0].value_types.is_empty(),
        "a string field marks nothing: {js:#?}"
    );
}

/// A cyclic type (`type T struct { next *T; n int }`): the frontend
/// counts a type on its walk path as text-free, so `T` sits in the fact.
/// A value read out of a `T` field carries the mark, and the solve ends.
#[test]
fn cyclic_text_free_type_stamps_and_ends() {
    let cat_text = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
field = "T#next"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let obj = b.local(SP);
    let v = b.local(SP);
    b.load(obj, p.field_def("T", "next", ""), v);
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[v], &[]);
    b.finish(&mut p);
    p.seal();
    // the field's value node carries the declared type of the field: T
    // itself, in the text-free list (its cycle guard)
    set_type(&mut p, main, v, "T");
    let tt = p.type_id("T");
    p.has_text_free_types = true;
    p.text_free_types.insert(tt);
    // the load step declares the owner type of the field, as the frontend
    // does (a field row never matches without it)
    p.funcs[main as usize].flow.steps[0].decl_types = vec![tt];
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the solve ends with the finding: {js:#?}");
    assert!(
        js[0].value_types.contains(&"text_free".to_string())
            && js[0].value_types.contains(&"simple:T".to_string()),
        "the typed receive carries the marks: {js:#?}"
    );
}

/// The fact absent: the same shape as the first test without
/// `has_text_free_types` — no mark appears anywhere.
#[test]
fn without_the_fact_no_mark_appears() {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let parse = p.extern_callee("lib.Parse");
    let id = b
        .call(Disp::Static, static_call(parse), false, &[v], &[SP])
        .1[0];
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[id], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, id, "lib.Id");
    assert!(!p.has_text_free_types, "no fact: no type is text-free");
    let cat = Catalog::parse(CAT_PARSE, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(js[0].value_types.is_empty(), "no fact, no mark: {js:#?}");
}

/// The proved profile: the finding through the summary row is tier 1
/// and stays; the finding through the typed default is tier 2 and drops.
#[test]
fn proved_profile_keeps_tier_one_only() {
    let cat_text = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[profile]]
name = "proved"
max_tier = 1

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[summary]]
callee = "lib.Wrap"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    // tier 1: the summary row moves the value
    let wrap = p.extern_callee("lib.Wrap");
    let w = b.call(Disp::Static, static_call(wrap), false, &[v], &[S]).1[0];
    // tier 2: the bodyless default makes the value
    let parse = p.extern_callee("lib.Parse");
    let id = b
        .call(Disp::Static, static_call(parse), false, &[v], &[SP])
        .1[0];
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.call(Disp::Static, static_call(sk), false, &[id], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, id, "lib.Id");
    p.has_text_free_types = true;
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    // the two flows share the stable key (one source row, one sink), so
    // they merge into one record: the tier-2 route stands as an
    // alternative of the tier-1 one
    assert_eq!(js.len(), 1, "one record per key: {js:#?}");
    assert_eq!(js[0].tier, 1, "the primary is the tier-1 route: {js:#?}");
    assert_eq!(
        js[0].alternatives.len(),
        1,
        "the tier-2 route is an alternative: {js:#?}"
    );
    let kept: Vec<&flow::cli::JFinding> = js
        .iter()
        .filter(|f| flow::cli::profile_keeps(&cat, f, "proved"))
        .collect();
    assert_eq!(kept.len(), 1, "proved keeps one finding: {kept:#?}");
    assert_eq!(kept[0].tier, 1, "the tier-1 finding stays: {kept:#?}");
    assert!(
        kept[0].route.iter().any(|h| h.text.contains("lib.Wrap")),
        "the kept finding is the row one: {:#?}",
        kept[0].route
    );
}

/// The shape of the map tests: the source value is copied into `w` under a
/// guard whose test record `kind` and `consts` the caller picks. `guarded`
/// = false builds the same flow with no guard at all.
fn map_shape(kind: ConstTestKind, consts: &[&str], negated: bool) -> (Program, Catalog) {
    let cat_text = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]
barrier_types = ["closed_set"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let ok = b.local(B);
    let w = b.local(S);
    if negated {
        // the Go shape `b, ok := m[x]; if !ok { return }`: the read sits
        // under the FALSE outcome of the negated test
        b.copy_test_guarded(v, w, ok, 0, Outcome::False, true, &[]);
    } else {
        b.copy_test_guarded(v, w, ok, 0, Outcome::True, false, &[]);
    }
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    // the CONST nodes of the key set, before the builder moves into finish
    let cs: Vec<u32> = consts.iter().map(|c| b.constant(&mut p, c, S)).collect();
    b.finish(&mut p);
    p.seal();
    // the test record of the guard: kind and constants
    let t = &mut p.funcs[main as usize].flow.tests[0];
    t.kind = kind as i32;
    t.consts = cs;
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    (p, cat)
}

/// The MAP_KEYS kind with no constants: the guarded copy passes, and
/// the value carries the closed_set mark. The log class lists `closed_set`
/// as a barrier, so the finding reports the mark and leaves the default
/// profile; the raw view keeps it.
#[test]
fn map_keys_with_no_consts_marks() {
    let (p, cat) = map_shape(ConstTestKind::ConstTestMapKeys, &[], false);
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the copy passes: {js:#?}");
    assert!(
        js[0].value_types.contains(&"closed_set".to_string()),
        "the value is marked: {js:#?}"
    );
    assert!(!js[0].plain, "{js:#?}");
}

/// The same shape with no guard at all: the finding stands.
#[test]
fn without_the_test_the_finding_stands() {
    let cat_text = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let w = b.local(S);
    b.copy(v, w);
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "no test, no clear: {js:#?}");
}

/// The Go shape: an EQUALS test with many constants on a
/// map-membership ok node — the read under the passing outcome is marked.
#[test]
fn equals_with_many_consts_on_the_ok_node_marks() {
    let (p, cat) = map_shape(
        ConstTestKind::ConstTestEquals,
        &["k1", "k2", "k3", "k4", "k5", "k6", "k7", "k8"],
        false,
    );
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert!(
        js[0].value_types.contains(&"closed_set".to_string()),
        "the value is marked: {js:#?}"
    );
}

/// The negated MAP_KEYS shape (`if !ok { return }`): the
/// FALSE outcome of the negated test passes, and the read is marked.
#[test]
fn negated_map_keys_false_outcome_marks() {
    let (p, cat) = map_shape(ConstTestKind::ConstTestMapKeys, &[], true);
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "{js:#?}");
    assert!(
        js[0].value_types.contains(&"closed_set".to_string()),
        "the value is marked: {js:#?}"
    );
}

const CAT_BLD: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;

/// A builder chain: a bodyless method with a
/// pointer receiver stores the argument into the receiver and returns the
/// receiver; the caller reads the field back out. With the fact stated the
/// finding must survive (marks, not cuts).
fn bld_shape() -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let newf = p.extern_callee("bld.New");
    let b0 = b.call(Disp::Static, static_call(newf), false, &[], &[SP]).1[0];
    let setf = p.extern_callee("(*bld.Bld).Set");
    let (_s1, r1) = b.call(Disp::Static, static_call(setf), true, &[b0, v], &[SP]);
    let f = p.field("B");
    let out = b.local(S);
    b.load(r1[0], f, out);
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[out], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, b0, "bld.Bld");
    set_type(&mut p, main, r1[0], "bld.Bld");
    p.has_text_free_types = true;
    let cat = Catalog::parse(CAT_BLD, &mut p).expect("catalog");
    (p, cat)
}

#[test]
fn builder_chain_default_rows_keep_the_finding() {
    let (p, cat) = bld_shape();
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands with the fact: {js:#?}");
}

/// The same builder shape with two chained methods: the taint rides
/// the receiver through a second bodyless default.
fn bld2_shape() -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let newf = p.extern_callee("bld.New");
    let b0 = b.call(Disp::Static, static_call(newf), false, &[], &[SP]).1[0];
    let seta = p.extern_callee("(*bld.Bld).SetA");
    let (_sa, ra) = b.call(Disp::Static, static_call(seta), true, &[b0, v], &[SP]);
    let setb = p.extern_callee("(*bld.Bld).SetB");
    let constn = b.constant(&mut p, "k", S);
    let (_sb, rb) = b.call(
        Disp::Static,
        static_call(setb),
        true,
        &[ra[0], constn],
        &[SP],
    );
    let f = p.field("B");
    let out = b.local(S);
    b.load(rb[0], f, out);
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[out], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, b0, "bld.Bld");
    set_type(&mut p, main, ra[0], "bld.Bld");
    set_type(&mut p, main, rb[0], "bld.Bld");
    p.has_text_free_types = true;
    let cat = Catalog::parse(CAT_BLD, &mut p).expect("catalog");
    (p, cat)
}

#[test]
fn builder_chain_two_methods_keep_the_finding() {
    for fact in [true, false] {
        let (mut p, cat) = bld2_shape();
        p.has_text_free_types = fact;
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        let fs = s.findings();
        for f in &fs {
            eprintln!(
                "fact={fact} tier={:?} plain={:?} guesses={:?} widened={}",
                f.tier, f.plain, f.guesses, f.widened_only
            );
        }
        assert_eq!(fs.len(), 1, "the finding stands with fact={fact}");
    }
}

const CAT_RAW: &str = r#"
kinds = ["t"]

[[class]]
name = "sql-text"
barrier_types = ["text_free"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[summary]]
callee = "lib.Store"
from = "Arg(0)"
to = 'Return(0).TO'
flow = "value"

[[sink]]
callee = "db.Query"
arg = 0
class = "sql-text"
accepts = ["t"]
"#;

/// A source string enters a bodyless callee whose
/// result carries it at the catalog path `to`; the result value has a
/// declared type in the text-free set; the value goes to a sql-text sink.
/// `ty`: the declared type of the result node (in the text-free set).
fn raw_shape(to: &str, ty: &str, field: Option<(&str, &str)>) -> (Program, Catalog) {
    let mut p = Program::new();
    if let Some((owner, name)) = field {
        p.field_def(owner, name, "");
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let store = p.extern_callee("lib.Store");
    let w = b
        .call(Disp::Static, static_call(store), false, &[v], &[SP])
        .1[0];
    let sk = p.extern_callee("db.Query");
    b.call(Disp::Static, static_call(sk), false, &[w], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, w, ty);
    let t = p.type_id(ty);
    p.has_text_free_types = true;
    p.text_free_types.insert(t);
    let cat_text = CAT_RAW.replace("TO", to);
    let cat = Catalog::parse(&cat_text, &mut p).expect("catalog");
    (p, cat)
}

/// A fact that rides at a catalog content key (`{"sql_text"}`) is not
/// described by the declared type: the type says what the whole value
/// holds, not what a named content of it holds. The finding stays plain,
/// with no text_free mark and no type mark.
#[test]
fn content_key_path_is_not_text_free() {
    let (p, cat) = raw_shape("{\"sql_text\"}", "lib.Req", None);
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(
        !js[0].value_types.iter().any(|n| n.contains("text_free")),
        "a content key proves nothing about the type: {js:#?}"
    );
    assert!(
        !js[0].value_types.iter().any(|n| n.contains("simple:")),
        "the type stamp names the value, not a content of it: {js:#?}"
    );
    assert!(js[0].plain, "the route stays plain: {js:#?}");
}

/// The same shape with the fact in a real field of the declared
/// type: the type describes its own field, so the value there is
/// text-free and the default profile drops the finding.
#[test]
fn real_field_path_is_text_free() {
    let (p, cat) = raw_shape("Num", "lib.Req", Some(("lib.Req", "Num")));
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(
        js[0].value_types.contains(&"text_free".to_string()),
        "a field of a text-free struct is text-free: {js:#?}"
    );
    assert!(!js[0].plain, "the sql-text class cuts the value: {js:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, &js[0], "default"),
        "the default profile drops it: {js:#?}"
    );
}

/// The fact in the element of a text-free slice type: the type
/// describes its elements, so the value is text-free.
#[test]
fn element_path_is_text_free() {
    let (p, cat) = raw_shape("[]", "[]int", None);
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(
        js[0].value_types.contains(&"text_free".to_string()),
        "an element of a text-free slice is text-free: {js:#?}"
    );
    assert!(!js[0].plain, "the sql-text class cuts the value: {js:#?}");
}

const CAT_BAR: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
barrier_types = ["lib.U"]
accepts = ["t"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Line"
arg = 0
class = "log"
"#;

/// The shape of `uuid.Parse`: a source string enters a
/// bodyless `lib.Parse` whose result carries the declared type `ty`; the
/// value goes through a bodyless method call (a receiver, a string result
/// — the `.String()` shape) into a log sink whose class lists the barrier
/// type `lib.U`.
fn bar_shape(ty: &str) -> (Program, Catalog) {
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let parse = p.extern_callee("lib.Parse");
    let id = b
        .call(Disp::Static, static_call(parse), false, &[v], &[SP])
        .1[0];
    let ustr = p.extern_callee("lib.UString");
    let s = b.call(Disp::Static, static_call(ustr), true, &[id], &[S]).1[0];
    let sk = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(sk), false, &[s], &[]);
    b.finish(&mut p);
    p.seal();
    set_type(&mut p, main, id, ty);
    set_type(&mut p, main, s, "string");
    p.has_text_free_types = true;
    let cat = Catalog::parse(CAT_BAR, &mut p).expect("catalog");
    (p, cat)
}

/// The typed default of a bodyless method on a barrier type must not
/// clear the labels the receiver carries: the default result may add what
/// its declared type proves, never drop what the inputs hold. The value
/// passed the `lib.U` barrier at the parse result; the `.String()` result
/// is a plain string, whose type proves no cut — so the route keeps the
/// barrier labels and the log class cuts it.
#[test]
fn barrier_string_keeps_cut() {
    let (p, cat) = bar_shape("lib.U");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(
        !js[0].plain,
        "the log class cuts the route that passed the lib.U barrier: {js:#?}"
    );
    assert!(
        !flow::cli::profile_keeps(&cat, &js[0], "default"),
        "the default profile drops it: {js:#?}"
    );
}

/// The twin with a type no class lists: the typed default proves no
/// cut, so it stamps nothing, the route stays plain and carries no mark.
#[test]
fn non_barrier_string_stays_plain() {
    let (p, cat) = bar_shape("lib.V");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "the finding stands: {js:#?}");
    assert!(js[0].plain, "no class cuts the route: {js:#?}");
    assert!(
        js[0].value_types.is_empty(),
        "no type of the route proves a cut, so no mark: {js:#?}"
    );
    // the typed default is a guess (tier 2): the finding goes to
    // `guessed`, the default view shows tier 1 only
    assert_eq!(js[0].tier, 2, "the typed default carries a guess: {js:#?}");
    assert!(
        !flow::cli::profile_keeps(&cat, &js[0], "default"),
        "a tier-2 finding leaves the default view: {js:#?}"
    );
    assert!(
        flow::cli::profile_keeps(&cat, &js[0], "guessed"),
        "the finding goes to `guessed`: {js:#?}"
    );
}
