//! The tier split of the built-in views. The report shows what is proved:
//! profile `default` keeps a finding only when one of its routes passes
//! the sink class with no guess (tier 1); the profile `guessed` holds
//! the findings whose every
//! class-passing route carries a guess (tier 2). No finding is deleted,
//! and none is in both views.
//!
//! - two separate findings, one tier 1 and one tier 2, both pass the class:
//!   `default` holds only the tier-1 one, `guessed` only
//!   the tier-2 one, `all` holds both, `proved` holds the tier-1 one;
//! - one record with a tier-1 route and a tier-2 route (the tier-2 route
//!   is an alternative): `default` keeps it, `guessed` drops it.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const SP: Class = Class::TypeStructPointer;

fn findings(p: &Program, cat: &Catalog) -> Vec<JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

fn kept<'a>(js: &'a [JFinding], cat: &Catalog, name: &str) -> Vec<&'a JFinding> {
    js.iter()
        .filter(|f| flow::cli::profile_keeps(cat, f, name))
        .collect()
}

// Two separate flows from one source: through the summary row `lib.Wrap`
// (tier 1) to `log.Line`, and through the bodyless default `lib.Parse`
// (tier 2, the typed-default guess) to `log.Note`. The sink rules differ,
// so the two flows stand as two records.
#[test]
fn default_holds_tier_one_and_guessed_holds_tier_two() {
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

[[sink]]
callee = "log.Note"
arg = 0
class = "log"
"#;
    let mut p = Program::new();
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let wrap = p.extern_callee("lib.Wrap");
    let w = b.call(Disp::Static, static_call(wrap), false, &[v], &[S]).1[0];
    // the bodyless callee with no catalog row: its route is the typed
    // default, a guess, so the flow is tier 2
    let parse = p.extern_callee("lib.Parse");
    let id = b
        .call(Disp::Static, static_call(parse), false, &[v], &[SP])
        .1[0];
    let line = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(line), false, &[w], &[]);
    let note = p.extern_callee("log.Note");
    b.call(Disp::Static, static_call(note), false, &[id], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 2, "two records, one per sink rule: {js:#?}");
    let t1 = js.iter().find(|f| f.tier == 1).expect("a tier 1 finding");
    let t2 = js.iter().find(|f| f.tier == 2).expect("a tier 2 finding");
    assert!(
        t1.alternatives.is_empty(),
        "the tier-1 record has one route: {t1:#?}"
    );
    assert!(
        t2.alternatives.is_empty(),
        "the tier-2 record has one route: {t2:#?}"
    );
    // both pass the class: it has no barrier list and
    // requires no position, so each record passes on its own route
    assert!(t1.plain && t2.plain, "both records pass the class: {js:#?}");
    assert!(
        flow::cli::profile_keeps(&cat, t2, "guessed"),
        "tier 2 goes to guessed"
    );
    let d = kept(&js, &cat, "default");
    assert_eq!(d.len(), 1, "default holds the tier-1 record only: {d:#?}");
    assert_eq!(d[0].tier, 1);
    let g = kept(&js, &cat, "guessed");
    assert_eq!(g.len(), 1, "guessed holds the tier-2 record only: {g:#?}");
    assert_eq!(g[0].tier, 2);
    assert_eq!(kept(&js, &cat, "all").len(), 2, "all holds both");
    assert_eq!(
        kept(&js, &cat, "proved").len(),
        1,
        "proved holds the tier-1 record"
    );
    assert_eq!(kept(&js, &cat, "proved")[0].tier, 1);
    // every record that passes the class stands in exactly one of the two
    // views
    let union: Vec<u8> = d.iter().chain(g.iter()).map(|f| f.tier).collect();
    assert_eq!(union.len(), 2, "default and guessed have each record once");
}

// One flow with two routes: the tier-1 route through the summary row, the
// tier-2 route through the bodyless default. The walk merges the routes
// into one record (same stable key), the tier-1 route primary. The record
// stays in `default`; `guessed` holds it not — a finding with a
// guess-free route is a tier-1 finding.
#[test]
fn a_record_with_a_tier_one_route_stays_out_of_guessed() {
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
    let wrap = p.extern_callee("lib.Wrap");
    let w = b.call(Disp::Static, static_call(wrap), false, &[v], &[S]).1[0];
    let parse = p.extern_callee("lib.Parse");
    let id = b
        .call(Disp::Static, static_call(parse), false, &[v], &[SP])
        .1[0];
    let line = p.extern_callee("log.Line");
    b.call(Disp::Static, static_call(line), false, &[w], &[]);
    b.call(Disp::Static, static_call(line), false, &[id], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat_text, &mut p).expect("catalog");
    let js = findings(&p, &cat);
    assert_eq!(js.len(), 1, "one record per key: {js:#?}");
    assert_eq!(js[0].tier, 1, "the primary is the tier-1 route: {js:#?}");
    assert_eq!(
        js[0].alternatives.len(),
        1,
        "the tier-2 route is an alternative: {js:#?}"
    );
    assert!(flow::cli::profile_keeps(&cat, &js[0], "default"));
    assert!(
        !flow::cli::profile_keeps(&cat, &js[0], "guessed"),
        "a record with a guess-free route is not a tier-2 finding: {js:#?}"
    );
    assert!(flow::cli::profile_keeps(&cat, &js[0], "proved"));
}
