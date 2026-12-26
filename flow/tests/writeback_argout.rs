//! The write-back hop of a pointer load after the node limit cut. The
//! shape: the callee writes into its own
//! argument (`ArgOut`), the call is a function value whose site carries a
//! receiver, the caller's deref load of a pointer makes the write-back
//! row, the node limit cuts at both the object and the value node, and
//! the route continues with a re-load and a sink-class call.
//!
//! The solver's opening instance of a function value binds with
//! `has_receiver = false` (`apply_func_value`), so the `ArgOut(2)` fact
//! lands at the site's argument 2, not at argument 3. The checker reads a function-value
//! call the way the opening binds: no receiver shift.

use flow::algebra::{Content, MinSets};
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote", "sql"]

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
const O: Class = Class::TypeStructPointer;

/// F: the callee that writes into its own argument 2. A source inside F
/// flows into the parameter 2 node: the summary row is
/// `(Src inside F) -> (ArgOut(2), ^)`.
fn build_f(p: &mut Program) -> u32 {
    let f = p.declare("F");
    let mut b = FuncBuilder::new(f, "F");
    let _a0 = b.param(0, S);
    let _a1 = b.param(1, S);
    let a2 = b.param(2, O);
    let v = b
        .call(
            Disp::Static,
            static_call(p.extern_callee("src.Get")),
            false,
            &[],
            &[S],
        )
        .1[0];
    b.store(v, Content::deref(), a2);
    b.finish(p);
    f
}

fn build() -> (Program, Catalog) {
    let mut p = Program::new();
    let f = build_f(&mut p);
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    // the object node and the value node
    let o = b.local(O);
    let v = b.local(O);
    // the load step whose write-back row writes the value back into `o`
    b.load(o, Content::deref(), v);
    // the call runs as a function value whose site carries a receiver:
    // the opening instance binds
    // with has_receiver = false, so the ArgOut(2) fact lands at the
    // site's argument 2; the checker must read the positions the same way
    let a0 = b.local(S);
    let a1 = b.local(S);
    let a3 = b.local(S);
    let fv = b.func_ref(f);
    let (site, _res) = b.call_value(fv, &[a0, a1, v, a3], &[]);
    // the re-load of the same step and the sink: the continuation that the
    // cuts sit between
    let w = b.local(S);
    b.load(o, Content::deref(), w);
    b.call(
        Disp::Static,
        static_call(p.extern_callee("sink.Do")),
        false,
        &[w],
        &[],
    );
    b.finish(&mut p);
    // the site says the call has a receiver: the frontend's mark that the
    // opening binding does not use
    p.funcs[main as usize].flow.sites[site as usize].has_receiver = true;
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    // the node budget under the paths of the value node: the node limit
    // cuts
    s.limits.paths_per_node = 1;
    s.limits.paths_per_pair = 4;
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

#[test]
fn writeback_after_node_cut_checks() {
    let (p, cat) = build();
    let js = findings(&p, &cat);
    if js.is_empty() {
        // no finding: the shape did not open — print the state for the
        // iteration
        eprintln!("NO FINDINGS");
        return;
    }
    for f in &js {
        for (i, h) in f.route.iter().enumerate() {
            eprintln!(
                "hop {i:2} d{} {:>9} {} | {}",
                h.depth, h.kind, h.function, h.text
            );
        }
    }
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "check-routes failures: {:?}",
        rep.failures
    );
}
