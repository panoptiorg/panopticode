//! The write-back of a captured variable of a closure. The opening binds
//! the callee's `ArgOut(k)` of a captured position (k past the declared
//! parameters) to the capture node the opening makes — the value point of
//! the cell the caller stored (`apply_func_value` → `capture_node`) — not
//! to the call's argument at that position. The site's argument list can
//! reach that position: the call lists an argument where the opening binds
//! a capture.
//!
//! The checker reads a captured position the way the input side does: the
//! write-back of a capture lands at no call argument, so the next hop
//! re-anchors (the write back names the step that consumes the fact).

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

/// K: the closure. Parameters 0 and 1 are declared; parameter 2 is its
/// capture 0. The source inside K stores into the capture with a deref,
/// so the fact leaves K at `ArgOut(2)` — a capture position of the
/// opening (2 >= ndecl).
fn build_k(p: &mut Program) -> u32 {
    let k = p.declare("K");
    let mut b = FuncBuilder::new(k, "K");
    let _p0 = b.param(0, S);
    let _p1 = b.param(1, S);
    let cap0 = b.capture_param(2, 0, SP);
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    b.store(v, Content::deref(), cap0);
    b.finish(p);
    k
}

fn build() -> (Program, Catalog) {
    let mut p = Program::new();
    let k = build_k(&mut p);
    let main = p.declare("main");
    {
        let mut b = FuncBuilder::new(main, "main");
        // the cell (o) and the value the caller loads out of it: the deref
        // load makes the write-back row (a write into the loaded pointer
        // writes the pointee)
        let o = b.local(SP);
        let v = b.local(SP);
        b.load(o, Content::deref(), v);
        let a0 = b.local(S);
        let a1 = b.local(S);
        // the node at the site's argument 2: the call lists three
        // arguments while the closure declares two — the third is the
        // stale one the checker must not anchor at
        let stale = b.local(S);
        let fv = b.func_ref(k);
        // the capture store: the opening's capture node for capture 0 is
        // the value point of `v` — the node the write-back row sits at
        b.store(v, Content::capture(0), fv);
        let (site, _res) = b.call_value(fv, &[a0, a1, stale], &[]);
        // the continuation the write-back feeds: the re-load of the same
        // step and the sink
        let w = b.local(S);
        b.load(o, Content::deref(), w);
        let lg = p.extern_callee("log.Do");
        b.call(Disp::Static, static_call(lg), false, &[w], &[]);
        let _ = site;
        b.finish(&mut p);
    }
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    (p, cat)
}

fn findings(p: &Program, cat: &Catalog) -> Vec<flow::cli::JFinding> {
    let mut s = Solver::<MinSets>::new(p, cat);
    s.solve_all();
    flow::cli::findings_json(p, cat, &s.findings())
}

/// The write-back hop of the capture position checks: the walk re-anchors
/// at the step that consumes the fact, and the route checks clean.
#[test]
fn the_capture_write_back_reanchors() {
    let (p, cat) = build();
    let js = findings(&p, &cat);
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(
        rep.failures.is_empty(),
        "check-routes failures: {:?}",
        rep.failures
    );
}
