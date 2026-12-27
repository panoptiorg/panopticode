//! The derivation arena does not grow with finished work. The derivations
//! of one solve are built in an arena of that solve; at the export only what
//! the kept rows and members reach is copied into the long-lived arena, with
//! the ids mapped. After a component the long-lived arena holds exactly the
//! derivations that the final summaries of its functions reach.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const CAT: &str = r#"
kinds = ["remote"]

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

/// A recursive component of three functions; `f` has the base case, so the
/// fixpoint needs three rounds. `main` hands the source value in and takes
/// the result to the sink.
fn build_recursive() -> Program {
    let mut p = Program::new();
    let sk = p.extern_callee("sink.Do");
    let f = p.declare("f");
    let g = p.declare("g");
    let h = p.declare("h");
    {
        let mut b = FuncBuilder::new(f, "f");
        let x = b.param(0, Class::TypeString);
        let r = b.ret(0, Class::TypeString);
        b.copy(x, r);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(g)),
                false,
                &[x],
                &[Class::TypeString],
            )
            .1[0];
        b.copy(res, r);
        b.finish(&mut p);
    }
    {
        let mut b = FuncBuilder::new(g, "g");
        let x = b.param(0, Class::TypeString);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(h)),
                false,
                &[x],
                &[Class::TypeString],
            )
            .1[0];
        let r = b.ret(0, Class::TypeString);
        b.copy(res, r);
        b.finish(&mut p);
    }
    {
        let mut b = FuncBuilder::new(h, "h");
        let x = b.param(0, Class::TypeString);
        let res = b
            .call(
                Disp::Static,
                static_call(Callee::Func(f)),
                false,
                &[x],
                &[Class::TypeString],
            )
            .1[0];
        let r = b.ret(0, Class::TypeString);
        b.copy(res, r);
        b.finish(&mut p);
    }
    let main = p.declare("main");
    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b
        .call(
            Disp::Static,
            static_call(src),
            false,
            &[],
            &[Class::TypeString],
        )
        .1[0];
    let res = b
        .call(
            Disp::Static,
            static_call(Callee::Func(f)),
            false,
            &[v],
            &[Class::TypeString],
        )
        .1[0];
    b.call(Disp::Static, static_call(sk), false, &[res], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

/// Every derivation that a summary keeps, directly or through the `prev`
/// chain or the side reference of a call.
fn reachable<W: Weight>(s: &Solver<W>) -> std::collections::BTreeSet<u32> {
    let mut seen = std::collections::BTreeSet::new();
    let mut stack: Vec<DerivId> = Vec::new();
    for sum in s.summaries.iter().flatten() {
        for r in &sum.rows {
            for g in &r.groups {
                stack.push(g.proof);
                if g.via != DerivId::NONE {
                    stack.push(g.via);
                }
            }
        }
        for fr in sum.frames.values() {
            for run in &fr.runs {
                for g in run.groups.iter() {
                    stack.push(g.proof);
                    if g.via != DerivId::NONE {
                        stack.push(g.via);
                    }
                }
            }
        }
    }
    while let Some(id) = stack.pop() {
        if id == DerivId::NONE || !seen.insert(id.0) {
            continue;
        }
        let d = s.arena.get(id);
        stack.push(d.prev);
        if let flow::solve::How::Call { via, .. } = &d.how {
            if *via != DerivId::NONE {
                stack.push(*via);
            }
        }
    }
    seen
}

#[test]
fn the_arena_holds_exactly_what_the_summaries_reach() {
    let mut p = build_recursive();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.record_rounds = true;
    let made0 = flow::probe::count_of(flow::probe::Event::DerivAlloc);
    s.solve_all();
    let made = (flow::probe::count_of(flow::probe::Event::DerivAlloc) - made0) as usize;
    // the component took more than two rounds: at least one round replaced
    // summaries of the round before, whose derivations are garbage now
    let rounds: Vec<_> = s
        .round_log
        .iter()
        .map(|l| (l.round, l.rows_changed))
        .collect();
    eprintln!("rounds: {rounds:?}");
    assert!(rounds.len() >= 3, "the component needs three rounds");
    let reach = reachable(&s);
    eprintln!("arena {} reachable {}", s.arena.len(), reach.len());
    assert_eq!(
        s.arena.len(),
        reach.len(),
        "the long-lived arena holds exactly the derivations that the final summaries reach"
    );
    assert!(
        made > reach.len(),
        "the test only means something if the solves made more derivations than the summaries keep: made {made}, kept {}",
        reach.len()
    );
    // the routes of the findings are built from the same derivations and
    // pass the checker
    let js = flow::cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 1, "{js:#?}");
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(rep.failures.is_empty(), "{:?}", rep.failures);
}

/// A second solve of the same program makes the arena grow by nothing: the
/// copies of the derivations that the summaries keep intern to the ids they
/// have already.
#[test]
fn a_second_solver_grows_nothing_beyond_its_own_work() {
    let mut p = build_recursive();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let a1 = s.arena.len();
    let mut s2 = Solver::<MinSets>::new(&p, &cat);
    s2.solve_all();
    let a2 = s2.arena.len();
    assert_eq!(a1, a2, "the same work, the same arena");
}
