//! The base collapse of the node limit marks nothing. The first overflow
//! at a node widens the arrival to its own path with `.*` below it — the
//! widened form keeps every item of the arrival's path, so the path the
//! flow uses is unchanged. A `Widened` guess and a cut hop would name a cut
//! that cut nothing, and the finding would drop from tier 1 to tier 2.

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

/// The callee exports one exact row per field: `(Param(0), a_k) ->
/// (Return(0), b_k)`. The caller's result node holds one exact path per
/// row — twelve exact paths, no wide ones (no pair limit is involved).
const N_ROWS: usize = 12;
/// The node budget of the caller's result node: exactly the twelve exact
/// paths of the callee rows. The finding's own fact arrives after them
/// and runs over: the widened form keeps its one item and opens below it
/// — the base collapse.
const NODE_BUDGET: usize = N_ROWS;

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
            b.store(d, Content::field(300 + k as u32), r);
        }
        b.finish(&mut p);
    }
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        let src = p.extern_callee("src.Get");
        // x fills the callee's argument: one store per row gives the
        // argument node one path per row, so all twelve rows apply and
        // the result node holds twelve exact paths
        let x = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        for k in 0..N_ROWS {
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
        // the finding's own fact: three stores before it reaches the
        // result node, so it lands strictly after the callee's rows —
        // the node is over its budget when it arrives
        let y = b.call(Disp::Static, static_call(src), false, &[], &[SP]).1[0];
        let t1 = b.local(SP);
        b.store(y, Content::field(500), t1);
        let t2 = b.local(SP);
        b.store(t1, Content::field(501), t2);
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
    s.limits.paths_per_node = NODE_BUDGET;
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The arrival that runs over a node budget full of exact paths keeps its
/// path (one item, opened below it) with no guess and no cut hop: the
/// finding stays tier 1 on the exact route.
#[test]
fn the_base_collapse_marks_nothing() {
    let (p, cat) = build();
    let js = findings(&p, &cat);
    let f = js
        .iter()
        .find(|f| f.route.iter().any(|h| h.text.contains("store field400")))
        .expect("the caller's own flow stands");
    assert_eq!(f.tier, 1, "the base collapse keeps the tier: {js:#?}");
    assert!(
        !f.route.iter().any(|h| h.text.contains("node limit cut")),
        "no node-limit cut on the base-collapse route: {js:#?}"
    );
    assert!(
        !f.guesses.iter().any(|g| g.starts_with("widened")),
        "no widened guess on the base-collapse route: {f:#?}"
    );
}
