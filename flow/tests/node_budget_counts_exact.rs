//! The node budget counts the exact facts of a node. The widened rows of
//! a callee summary take no slot: they are the overflow form of the
//! callee's own budget. If they took slots, a callee summary with several
//! wide paths would fill the node of the consumer, and an exact one-item
//! fact that a load consumes would be widened: the finding would drop from
//! tier 1 to tier 2.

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

const N_ROWS: usize = 12;
/// The pair budget of the callee's (param, return) pair: two of the
/// twelve rows run over and are widened, so the callee's summary holds
/// ten exact rows and two wide ones.
const PAIR_BUDGET: usize = 10;
/// The node budget of the caller's result node: twelve paths pre-fix
/// (ten exact plus the two wide ones), so the caller's own store ran
/// over and was stamped. The exact count is eleven paths with the
/// store, under the budget.
const NODE_BUDGET: usize = 12;

fn a_name(i: usize) -> Content {
    Content::field(100 + i as u32)
}

fn build() -> (Program, Catalog) {
    let mut p = Program::new();
    let w = p.declare("W");
    {
        let mut b = FuncBuilder::new(w, "W");
        let t = b.param(0, SP);
        let r = b.ret(0, SP);
        for k in 0..N_ROWS {
            let d = b.local(S);
            b.load(t, a_name(k), d);
            // store into a distinct field of the return: the summary rows
            // `(Param(0), a_k) -> (Return(0), b_k)` differ in the output
            // path, so the caller's result node holds one path per row
            b.store(d, Content::field(300 + k as u32), r);
        }
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        // x fills the callee's argument: ten stores give the argument node
        // one path per exact summary row, so all twelve rows of W apply
        // (two of them wide). y carries the finding: its fact takes three
        // stores before it reaches the result node, so it lands strictly
        // after the callee's rows
        let x = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let y = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        for k in 0..PAIR_BUDGET {
            let v = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
            b.store(v, a_name(k), x);
        }
        let r1 = b
            .call(
                Disp::Static,
                static_call(Callee::Func(w)),
                false,
                &[x],
                &[SP],
            )
            .1[0];
        let t1 = b.local(SP);
        b.store(y, Content::field(500), t1);
        let t2 = b.local(SP);
        b.store(t1, Content::field(501), t2);
        // the caller's own exact fact at the result node: y -> r1.m
        b.store(t2, Content::field(400), r1);
        let v = b.local(S);
        b.load(r1, Content::field(400), v);
        let lg = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(lg), false, &[v], &[]);
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.limits.paths_per_pair = PAIR_BUDGET as u32;
    s.limits.paths_per_node = NODE_BUDGET;
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The wide rows of the callee summary take no slot at the caller's
/// result node: the caller's own exact fact fits the node budget and
/// keeps its exact route (tier 1, no cut hop, no widened guess).
#[test]
fn the_node_budget_counts_exact_facts_only() {
    let (p, cat) = build();
    let js = findings(&p, &cat);
    let f = js
        .iter()
        .find(|f| f.route.iter().any(|h| h.text.contains("store field400")))
        .expect("the caller's own flow stands");
    assert_eq!(f.tier, 1, "the exact route keeps its tier: {js:#?}");
    assert!(
        !f.route.iter().any(|h| h.text.contains("node limit cut")),
        "no node-limit cut on the exact route: {js:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("widened")),
        "no widened guess on the exact route: {f:#?}"
    );
}
