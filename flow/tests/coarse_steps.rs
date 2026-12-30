//! A function that crosses the facts bound is solved with smaller limits
//! before it is defaulted (`Solver::coarse_steps`). A function that carries
//! many fields through many places has more facts than the bound allows, but
//! its sinks must stay visible: the smaller limits cut the paths, the cut
//! rows carry the `widened` guess, and the body is not dropped.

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

const S: Class = Class::TypeString;

/// `fill(o)` puts one source value into `fields` fields of `o`. `big` reads
/// the object, copies it `copies` times, and sends the last field of the last
/// copy to a sink inside its own body.
fn program(fields: usize, copies: usize, reverse: bool) -> Program {
    let mut p = Program::new();
    let big = p.declare("big");
    let src = p.extern_callee("src.Get");
    let sk = p.extern_callee("sink.Do");
    let mut b = FuncBuilder::new(big, "big");
    let first = b.local(Class::TypeStruct);
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let names: Vec<String> = (0..fields).map(|k| format!("T#f{k}")).collect();
    let fs: Vec<Content> = names.iter().map(|n| p.field(n)).collect();
    for f in &fs {
        b.store(v, *f, first);
    }
    let all: Vec<u32> = std::iter::once(first)
        .chain((0..copies).map(|_| b.local(Class::TypeStruct)))
        .collect();
    let mut steps: Vec<(u32, u32)> = all.windows(2).map(|w| (w[0], w[1])).collect();
    if reverse {
        steps.reverse();
    }
    for (x, y) in steps {
        b.copy(x, y);
    }
    let x = b.local(S);
    b.load(*all.last().unwrap(), fs[fields - 1], x);
    b.call(Disp::Static, static_call(sk), false, &[x], &[]);
    b.finish(&mut p);
    p.seal();
    p
}

struct Out {
    /// guesses of the findings that lie completely inside `big`
    inside: Vec<Vec<String>>,
    defaulted: u64,
    coarse: u64,
}

fn solve(fields: usize, copies: usize, reverse: bool, facts: u64, steps: bool) -> Out {
    let mut p = program(fields, copies, reverse);
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_node = 256;
    s.limits.paths_per_pair = 4096;
    s.limits.rows_per_function = 65536;
    s.limits.facts_per_static = facts;
    s.coarse_steps = steps;
    s.solve_all();
    let found = s.findings();
    let j = flow::cli::findings_json(&p, &cat, &found);
    Out {
        inside: j
            .iter()
            .filter(|f| f.meet_function == "big")
            .map(|f| f.guesses.clone())
            .collect(),
        defaulted: s.stats.functions_defaulted_by_bound,
        coarse: s.stats.functions_solved_coarse,
    }
}

/// Without the steps the finding inside the body is lost. With them it is
/// there, and it says that a limit cut a path.
#[test]
fn a_crossing_function_keeps_its_sinks() {
    let off = solve(200, 20, false, 16, false);
    assert_eq!(
        (off.defaulted, off.inside.len()),
        (1, 0),
        "the body is dropped"
    );
    let on = solve(200, 20, false, 16, true);
    assert_eq!((on.defaulted, on.coarse), (0, 1), "one step was enough");
    assert_eq!(on.inside.len(), 1, "the sink inside the body is visible");
    assert!(
        on.inside.iter().flatten().any(|g| g.starts_with("widened")),
        "a finding over a cut path names the cut: {:?}",
        on.inside
    );
}

/// The order of the copies in the body changes nothing.
#[test]
fn the_step_does_not_depend_on_the_order() {
    let a = solve(200, 20, false, 16, true);
    let b = solve(200, 20, true, 16, true);
    assert_eq!((a.inside, a.coarse), (b.inside, b.coarse));
}

/// A function under the bound is not touched.
#[test]
fn a_healthy_function_is_not_touched() {
    for steps in [false, true] {
        let o = solve(20, 3, false, 256, steps);
        assert_eq!((o.defaulted, o.coarse), (0, 0));
        assert_eq!(
            o.inside,
            vec![Vec::<String>::new()],
            "exact and without a guess"
        );
    }
}

/// When every step crosses the bound, the function is defaulted as before.
#[test]
fn over_the_last_step_the_function_is_defaulted() {
    let o = solve(200, 20, false, 0, true);
    assert_eq!((o.defaulted, o.coarse, o.inside.len()), (1, 0, 0));
}

/// The rows and the coarse solves of a run with this bound of the work.
/// `loose`: the language has free arguments, like TypeScript.
fn solve_with_work(work: u64, loose: bool, name: &str) -> (Vec<Vec<String>>, u64, u64) {
    let mut p = program(200, 20, false);
    if loose {
        p.set_language(Language {
            free_arguments: true,
            ..Default::default()
        });
    }
    let library = loose && name.starts_with("node_modules/");
    let at = p.funcs.iter().position(|f| f.name == "big").unwrap();
    p.funcs[at].name = name.to_string();
    p.funcs[at].is_library = library;
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.limits.paths_per_node = 256;
    s.limits.paths_per_pair = 4096;
    s.limits.rows_per_function = 65536;
    s.limits.facts_per_static = 1_000_000;
    match loose {
        true => s.limits.work_per_solve = work,
        false => s.limits.work_per_group = work,
    }
    s.coarse_steps = true;
    s.solve_all();
    let found = s.findings();
    let j = flow::cli::findings_json(&p, &cat, &found);
    (
        j.iter().map(|f| f.guesses.clone()).collect(),
        s.stats.functions_solved_coarse,
        s.stats.functions_defaulted_by_bound,
    )
}

/// The work alone never takes the body of a function away: the last step has
/// no bound for it. A Go program has another bound, and the same steps.
#[test]
fn a_solve_with_too_much_work_gets_smaller_limits() {
    let exact = (vec![Vec::<String>::new()], 0, 0);
    for loose in [true, false] {
        let (found, coarse, defaulted) = solve_with_work(1, loose, "big");
        assert_eq!((coarse, defaulted, found.len()), (1, 0, 1), "{found:?}");
        assert_eq!(solve_with_work(0, loose, "big"), exact, "no bound");
    }
}

/// A function of an installed package has smaller limits from the start: here
/// a path is cut, and the finding says so.
#[test]
fn a_function_of_a_package_has_smaller_limits() {
    let of = |loose, name| solve_with_work(0, loose, name).0;
    let package = "node_modules/a/index.js:big";
    let cut = of(true, package);
    assert!(
        cut.iter().flatten().any(|g| g.starts_with("widened")),
        "{cut:?}"
    );
    assert_eq!(of(true, "src/a.ts:big"), vec![Vec::<String>::new()]);
    assert_eq!(of(false, package), vec![Vec::<String>::new()]);
}
