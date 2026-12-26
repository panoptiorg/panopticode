//! One parameter read into more distinct nodes than the node budget, one
//! of them to a log sink at a depth-1 caller.
//!
//! The callee's result node overflows. Its collapsed rows share the one-item
//! head form (`[first]+.*`) and join, so the caller's pair holds 17 wide
//! forms (16 exact + 1 joined), and every composed key fits the 64-row pair
//! budget. If each arrival kept its full path in a wide row of its own, the
//! caller's pair would fill past `paths_per_pair` with the products of the
//! parameter's `EMPTY` fact and the wide forms. Then the canonical rank would
//! evict exact keys, and proved findings would drop to tier 2 with a
//! `row limit cut` hop.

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
callee = "src.Get"
out = "Return(0)"
kind = "t"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
"#;

fn a_name(i: u32) -> Content {
    Content::field(100 + i)
}

/// The callee W: one exact row per field, `(Param(0), a_k) ->
/// (Return(0), [f500, f400+k])` — every output path shares the first item
/// `f500`: the callee builds one result value whose fields the caller reads.
const N_ROWS: usize = 46;
/// Defaults: the node budget of the caller's result node is 16, the pair
/// budget 64, the function row cap 4096 — nothing is tuned down: the
/// shape overflows them by size alone.
const NODE_BUDGET: usize = 16;
const PAIR_BUDGET: u32 = 64;
const FUNC_CAP: usize = 4096;

fn build() -> (Program, Catalog) {
    let mut p = Program::new();
    let w = p.declare("W");
    {
        let mut b = FuncBuilder::new(w, "W");
        let t = b.param(0, SP);
        let r = b.ret(0, SP);
        for k in 0..N_ROWS {
            let d = b.local(S);
            b.load(t, a_name(k as u32), d);
            let t1 = b.local(SP);
            b.store(d, Content::field(400 + k as u32), t1);
            b.store(t1, Content::field(500), r);
        }
        b.finish(&mut p);
    }
    let f = p.declare("F");
    {
        let mut b = FuncBuilder::new(f, "F");
        let pr = b.param(0, SP);
        // the depth-1 caller: the parameter goes into the callee, the
        // callee's result feeds the sink
        let r1 = b
            .call(
                Disp::Static,
                static_call(Callee::Func(w)),
                false,
                &[pr],
                &[SP],
            )
            .1[0];
        let v = b.local(S);
        b.load(r1, Content::field(500), v);
        let lg = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(lg), false, &[v], &[]);
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        let x = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        // one store per row fills the callee's argument
        for k in 0..N_ROWS as u32 {
            let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
            b.store(v, a_name(k), x);
        }
        let _r = b
            .call(
                Disp::Static,
                static_call(Callee::Func(f)),
                false,
                &[x],
                &[SP],
            )
            .1[0];
        b.finish(&mut p);
    }
    p.seal();
    // The stable key of a finding names the source position, and records
    // whose sources share one position merge into one record (the routes
    // join into it). The synthetic program gives every site line 0, so
    // the 47 source sites of `main` would share one stable key and one
    // record — the per-site assertions below would lose their findings.
    // Each source site gets its own line, as a real frontend writes.
    let main_id = p.funcs.iter().position(|f| f.name == "main").unwrap();
    for (i, s) in p.funcs[main_id].flow.sites.iter_mut().enumerate() {
        s.line = i as u32 + 1;
    }
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.limits.paths_per_node = NODE_BUDGET;
    s.limits.paths_per_pair = PAIR_BUDGET;
    s.limits.rows_per_function = FUNC_CAP;
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// No finding has a row-limit cut. The wide forms of the overflowing result
/// node join per head, so no exact composed key of the caller's pair is
/// evicted, and the base rows answer to the pair's own budget, not to a
/// stricter one.
#[test]
fn a_result_with_more_fields_than_the_node_budget_stays_tier_1() {
    let (p, cat) = build();
    let js = findings(&p, &cat);
    assert!(!js.is_empty(), "the flows stand: {js:#?}");

    // the exact rows of the overflowing node (the first 16 arrivals) keep
    // their exact findings
    for want in ["field100", "field114"] {
        let f = js
            .iter()
            .find(|f| {
                f.route
                    .iter()
                    .any(|h| h.text.contains(&format!("store {want} n")))
            })
            .unwrap_or_else(|| panic!("the {want} flow stands: {js:#?}"));
        assert_eq!(f.tier, 1, "the exact row of {want} stays exact: {f:#?}");
        assert!(
            !f.route.iter().any(|h| h.text.contains("limit cut")),
            "no cut hop on the exact route of {want}: {:#?}",
            f.route
        );
        assert!(
            !f.guesses.iter().any(|g| g.starts_with("widened")),
            "no widened guess on the exact route of {want}: {f:#?}"
        );
    }

    // the pair has room for all rows
    let cut: Vec<_> = js
        .iter()
        .filter(|f| f.route.iter().any(|h| h.text.contains("row limit cut")))
        .map(|f| (f.source.rule.clone(), f.sink.rule.clone()))
        .collect();
    assert!(
        cut.is_empty(),
        "no finding may carry a row-limit cut: {cut:#?}"
    );
}
