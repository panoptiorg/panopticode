//! The base collapse of the node limit takes no exact slot of its pair.
//! The base row (a node's first overflow, which keeps every item and only
//! opens below it) is a wide form: it adds flow and never takes the place
//! of an exact row that arrives later.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

type MinSets = flow::algebra::MinSets;
const S: Class = Class::TypeString;
const SP: Class = Class::TypeStructPointer;

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "log"
accepts = ["t"]

[[source]]
callee = "srcB.Get"
out = "Return(0)"
kind = "t"

[[source]]
callee = "srcE.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"

[[sink]]
callee = "log2.Do"
arg = 0
class = "log"

[[sink]]
callee = "log3.Do"
arg = 0
class = "log"
"#;

/// The node budget of `n`: two exact paths (`f0`, `f1`). The rows with
/// distinct outputs `f2`, `f3` run over and base-collapse.
const NODE_BUDGET: usize = 2;
/// The pair budget of `(Param(0) -> n)`: four exact keys — the two exact
/// rows of `f0` and `f1` from the start, and two of the four late rows. The
/// other two late rows run over and are cut.
const PAIR_BUDGET: usize = 4;

fn a_name(i: u32) -> Content {
    Content::field(100 + i)
}

fn build() -> (Program, Catalog) {
    let mut p = Program::new();
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let pr = b.param(0, SP);
        let n = b.local(SP);
        // The two exact outputs of n (they fill the node budget)
        let t = b.local(S);
        b.load(pr, a_name(0), t);
        b.store(t, Content::field(200), n);
        let t = b.local(S);
        b.load(pr, a_name(1), t);
        b.store(t, Content::field(201), n);
        // Distinct outputs beyond the node budget — the base collapse.
        // They run right after the first two, so the base rows are at the
        // pair before the late rows arrive.
        for k in [2u32, 3] {
            let t = b.local(S);
            b.load(pr, a_name(k), t);
            b.store(t, Content::field(200 + k), n);
        }
        // Two late exact rows on the shared output f0 (already at n, so no
        // node overflow): keys `(Param(0), a4/a5) -> (n, f0)`. Copies
        // delay them, so they land after the base rows. With the base
        // rows holding no pair slot they fit the pair budget.
        for k in [4u32, 5] {
            let t = b.local(S);
            b.load(pr, a_name(k), t);
            let mut d = t;
            for _ in 0..2 {
                let e = b.local(S);
                b.copy(d, e);
                d = e;
            }
            b.store(d, Content::field(200), n);
        }
        // Two more late exact rows on the shared output f1 — beyond the
        // pair budget, so they are cut.
        for k in [6u32, 7] {
            let t = b.local(S);
            b.load(pr, a_name(k), t);
            let mut d = t;
            for _ in 0..2 {
                let e = b.local(S);
                b.copy(d, e);
                d = e;
            }
            b.store(d, Content::field(201), n);
        }
        // the sinks: f0 (the late rows that fit), f1 (the late rows that
        // are cut), f2 (the base-collapse flow)
        let v = b.local(S);
        b.load(n, Content::field(200), v);
        let lg = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(lg), false, &[v], &[]);
        let v = b.local(S);
        b.load(n, Content::field(201), v);
        let lg = p.extern_callee("log2.Do");
        b.call(Disp::Static, static_call(lg), false, &[v], &[]);
        let v = b.local(S);
        b.load(n, Content::field(202), v);
        let lg = p.extern_callee("log3.Do");
        b.call(Disp::Static, static_call(lg), false, &[v], &[]);
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        // x carries eight facts: a0..a3 from srcB (the base rows and the
        // two exact B rows), a4..a7 from srcE (the four E rows)
        let x = b
            .call(
                Disp::Static,
                static_call(p.extern_callee("srcB.Get")),
                false,
                &[],
                &[SP],
            )
            .1[0];
        for k in 0..4u32 {
            let v = b
                .call(
                    Disp::Static,
                    static_call(p.extern_callee("srcB.Get")),
                    false,
                    &[],
                    &[SP],
                )
                .1[0];
            b.store(v, a_name(k), x);
        }
        for k in 4..8u32 {
            let v = b
                .call(
                    Disp::Static,
                    static_call(p.extern_callee("srcE.Get")),
                    false,
                    &[],
                    &[SP],
                )
                .1[0];
            b.store(v, a_name(k), x);
        }
        b.call(
            Disp::Static,
            static_call(Callee::Func(f)),
            false,
            &[x],
            &[SP],
        );
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.limits.paths_per_node = NODE_BUDGET;
    s.limits.paths_per_pair = PAIR_BUDGET as u32;
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The exact rows of the pair stay exact when the base-collapse rows
/// arrive first: the base rows hold no exact slot, so the late rows fit
/// the pair budget (tier 1, no cut hop). The base-collapse flow itself is
/// tier 1. An exact row beyond the pair budget is cut (tier 2,
/// the row-limit cut, the widened guess).
#[test]
fn the_base_collapse_takes_no_exact_pair_slot() {
    let (p, cat) = build();
    let js = findings(&p, &cat);
    let by = |src: &str, sink: &str| {
        js.iter()
            .find(|f| f.source.rule == src && f.sink.rule == sink)
    };

    // the exact rows within the pair budget stay exact
    let e = by("srcE.Get", "log.Do").expect("the late flow reaches log.Do");
    assert_eq!(
        e.tier, 1,
        "the exact rows fit once the base rows hold no slot: {js:#?}"
    );
    assert!(
        !e.route.iter().any(|h| h.text.contains("limit cut")),
        "no cut hop on the exact route: {:#?}",
        e.route
    );
    assert!(
        !e.guesses.iter().any(|g| g.starts_with("widened")),
        "no widened guess on the exact route: {e:#?}"
    );

    // the base-collapse flow is tier 1
    let b = by("srcB.Get", "log3.Do").expect("the base flow reaches log3.Do");
    assert_eq!(b.tier, 1, "the base collapse marks nothing: {js:#?}");
    assert!(
        !b.route.iter().any(|h| h.text.contains("limit cut")),
        "no cut hop on the base route: {:#?}",
        b.route
    );
    assert!(
        !b.guesses.iter().any(|g| g.starts_with("widened")),
        "no widened guess on the base route: {b:#?}"
    );

    // an exact row beyond the pair budget is cut
    let c = by("srcE.Get", "log2.Do").expect("the cut flow reaches log2.Do");
    assert_eq!(c.tier, 2, "the row beyond the budget is cut: {js:#?}");
    assert!(
        c.route.iter().any(|h| h.text.contains("row limit cut")),
        "the row-limit cut hop stands: {:#?}",
        c.route
    );
    assert!(
        c.guesses.iter().any(|g| g.starts_with("widened")),
        "the Widened guess stands: {c:#?}"
    );
}
