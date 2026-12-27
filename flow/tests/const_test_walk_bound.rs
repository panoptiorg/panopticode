//! The walk-cost bound of the const-test marks.
//!
//! K constant-guard sites on routes from one endpoint to one sink through
//! one shared global variable. Each guarded route is its own global fact
//! (one per parameter), and every fact composes with every reader of the
//! variable: K facts x K readers = K*K seeds. The seeds of one reader all
//! carry the same frame shape, the same label state and the same weight —
//! they differ only in the delivery chain (the prefix hops). The frame
//! walk of such seeds is one shape: the walk must run once per distinct
//! (frame, label state, weight) — K walks — not once per seed (K*K).
//!
//! Rules pinned here:
//! - the endpoint rows stay linear in K (`Endpoint>Global` == K, one row
//!   per guarded store; the rows never multiplied per label state);
//! - the findings and their marks do not change:
//!   every (parameter, reader) pair is one finding, each carrying the
//!   `closed_set` mark of its guard;
//! - the walk work grows linearly in K: doubling K doubles the visited
//!   states, not quadruples them.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::Outcome;
use flow::solve::Solver;
// MinSets comes with the algebra glob above (the solver weight).

const CAT: &str = r#"
kinds = ["t"]

[[class]]
name = "sql"
barrier_types = ["closed_set"]

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "log.Printf"
arg = 1
class = "sql"
accepts = ["t"]
"#;

const S: Class = Class::TypeString;

/// `handler`: an endpoint with K parameters; parameter i passes a copy
/// guarded by the same constant test into the shared global `pkg.g` — K
/// guarded routes, one global fact each, equal weight and equal marks.
/// `readerJ` (K of them): loads the global into the sink — K read rows.
fn build(k: usize) -> Program {
    let mut p = Program::new();
    let f = p.declare("handler");
    let mut b = FuncBuilder::new(f, "handler");
    let mut params = Vec::new();
    for i in 0..k {
        params.push(b.param(i as u32, S));
    }
    let mut eps = Vec::new();
    for i in 0..k as u32 {
        eps.push(i);
    }
    b.endpoint("graphql", &eps);
    let boolean = b.local(Class::TypeBool);
    let c0 = b.constant(&mut p, "a", S);
    let g = b.global(&mut p, "pkg.g", S);
    for pr in &params {
        let w0 = b.local(S);
        b.copy_test_guarded(*pr, w0, boolean, 1, Outcome::True, false, &[c0]);
        b.store(w0, Content::deref(), g);
    }
    b.finish(&mut p);
    for j in 0..k {
        let name = format!("reader{j}");
        let f = p.declare(&name);
        let mut b = FuncBuilder::new(f, &name);
        let g = b.global(&mut p, "pkg.g", S);
        let x = b.local(S);
        b.load(g, Content::deref(), x);
        let fmt = b.constant(&mut p, "%s", S);
        let logfn = p.extern_callee("log.Printf");
        b.call(Disp::Static, static_call(logfn), false, &[fmt, x], &[]);
        b.finish(&mut p);
    }
    p.seal();
    p
}

#[derive(Debug)]
struct Out {
    findings: usize,
    marked: usize,
    states: u64,
    walks: u64,
    seeds: u64,
    endpoint_global_rows: u64,
}

fn run(k: usize) -> Out {
    let mut p = build(k);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let fr = s.frames.get();
    let (rows, _) = s.row_census();
    Out {
        findings: fs.len(),
        marked: fs
            .iter()
            .filter(|f| f.value_types.contains(&"closed_set".to_string()))
            .count(),
        states: fr.states_visited,
        walks: fr.walks_run,
        seeds: fr.seeds,
        endpoint_global_rows: *rows.get("Endpoint>Global").unwrap_or(&0),
    }
}

/// Doubling K doubles the endpoint rows and the findings (with their
/// marks) — and the walk work stays linear in K, not quadratic.
#[test]
fn guard_sites_keep_rows_and_walk_linear() {
    let a = run(4);
    let b = run(8);
    assert_eq!(
        a.endpoint_global_rows, 4,
        "one Endpoint>Global row per guard route: {a:#?}"
    );
    assert_eq!(
        b.endpoint_global_rows,
        2 * a.endpoint_global_rows,
        "endpoint rows grow linearly in K: {a:#?} -> {b:#?}"
    );
    // one finding per reader (the parameters merge into it); each
    // carries the closed_set mark of its guard
    assert_eq!(a.findings, 4, "one finding per reader: {a:#?}");
    assert_eq!(
        b.findings,
        2 * a.findings,
        "findings grow linearly in K: {b:#?}"
    );
    assert_eq!(
        a.marked, a.findings,
        "every finding carries the closed_set mark: {a:#?}"
    );
    assert_eq!(
        b.marked, b.findings,
        "every finding carries the closed_set mark: {b:#?}"
    );
    // The seed input grows quadratically (K facts x K readers); the walk
    // does not: the K seeds of one reader share one shape, one label
    // state and one weight, and the walks of the readers are shared
    // across the facts' groups — doubling K doubles the walks and the
    // visited states, not quadruples them.
    assert_eq!(b.seeds, 4 * a.seeds, "seeds quadratic in K: {a:#?} {b:#?}");
    assert_eq!(b.walks, 2 * a.walks, "walks linear in K: {a:#?} {b:#?}");
    assert_eq!(
        b.states,
        2 * a.states,
        "walk work linear in K: {a:#?} {b:#?}"
    );
}
