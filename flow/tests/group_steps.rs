//! Functions that call each other are solved again with smaller limits when
//! they need too much work.

mod small;
use flow::algebra::MinSets;
use flow::ir::*;
use flow::solve::Solver;
use small::*;

/// `names` call each other in a ring, and the first one has data in a field of
/// its result. `main` shows the field.
fn ring(names: &[&str], free_arguments: bool) -> Program {
    let mut p = Program::new();
    p.set_language(Language {
        free_arguments,
        ..Language::default()
    });
    let field = part(&mut p, "text");
    let ids: Vec<u32> = names.iter().map(|n| p.declare(n)).collect();
    for (i, name) in names.iter().enumerate() {
        let mut b = FuncBuilder::new(ids[i], name);
        let (x, r) = (b.param(0, P), b.ret(0, P));
        let next = own(&mut b, ids[(i + 1) % ids.len()], &[x], &[P])[0];
        b.copy(next, r);
        b.copy(x, r);
        if i == 0 {
            let (o, s) = (b.local(P), data(&mut p, &mut b));
            b.store(s, field, o);
            b.copy(o, r);
        }
        b.finish(&mut p);
    }
    add(&mut p, "main", |p, b| {
        let o = b.local(P);
        let r = own(b, ids[ids.len() - 1], &[o], &[P])[0];
        let x = b.local(S);
        b.load(r, field, x);
        show(p, b, "one.Do", x);
    });
    p.seal();
    p
}

/// The number of times that the limits became smaller, and the number of
/// findings, when a group may do `work`.
fn solve(mut p: Program, work: u64, coarse_steps: bool) -> (u64, usize) {
    let cat = flow::catalog::Catalog::parse(RULES, &mut p).unwrap();
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.work_per_group = work;
    s.coarse_steps = coarse_steps;
    let limits = (s.limits.paths_per_node, s.limits.rows_per_function);
    s.solve_all();
    assert_eq!(
        (s.limits.paths_per_node, s.limits.rows_per_function),
        limits,
        "for the next group"
    );
    (s.stats.scc_coarse_steps, s.findings().len())
}

#[test]
fn a_group_with_too_much_work_gets_smaller_limits_and_keeps_its_findings() {
    assert_eq!(solve(ring(&["a", "b"], true), 1, true), (2, 1));
}

#[test]
fn a_group_that_does_not_need_much_work_keeps_the_limits() {
    assert_eq!(solve(ring(&["a", "b"], true), 1_000_000, true), (0, 1));
}

#[test]
fn a_language_with_exact_arguments_has_no_such_steps() {
    assert_eq!(solve(ring(&["a", "b"], false), 1, true).0, 0);
}

#[test]
fn without_coarse_steps_the_limits_stay() {
    assert_eq!(solve(ring(&["a", "b"], true), 1, false).0, 0);
}

#[test]
fn a_function_that_calls_only_itself_is_no_group() {
    assert_eq!(solve(ring(&["a"], true), 1, true).0, 0);
}
