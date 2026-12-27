//! The bound on the open call ports of one function summary. A wiring
//! function takes more function-value parameters than the bound, stores
//! each in a local and calls it; every call of a value under a parameter
//! is a direct open call port of the summary. Over the bound the port is
//! cut once: the row still goes up, but with the guess that the function
//! calls the value at the value's position, so a finding through a cut
//! port is tier 2 and names the callee, while a finding through a port
//! under the bound stays tier 1 with no guess.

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
const F: Class = Class::TypeFunction;

/// hook_i: it hands its capture (the tainted value) to the sink.
fn add_hook(p: &mut Program, name: &str) -> u32 {
    let lam = p.declare(name);
    let mut lb = FuncBuilder::new(lam, name);
    let cap = lb.capture_param(2, 0, S);
    let sk = p.extern_callee("sink.Do");
    lb.call(Disp::Static, static_call(sk), false, &[cap], &[]);
    lb.finish(p);
    lam
}

/// Wiring(f0, f1, f2, f3, x): for each f_i (in `order`), v = f_i; v(x).
fn add_wiring(p: &mut Program, order: &[usize]) -> u32 {
    let id = p.declare("Wiring");
    let mut b = FuncBuilder::new(id, "Wiring");
    let fs: Vec<_> = (0..4).map(|i| b.param(i, F)).collect();
    let x = b.param(4, S);
    for &i in order {
        let v = b.local(F);
        b.copy(fs[i], v);
        b.call_value(v, &[x], &[]);
    }
    b.finish(p);
    id
}

/// Entry: x from the source, four hooks that capture x, one call of
/// Wiring that passes all of them.
fn build() -> Program {
    build_in_order(&[0, 1, 2, 3])
}

fn build_in_order(order: &[usize]) -> Program {
    let mut p = Program::new();
    let wiring = add_wiring(&mut p, order);
    let lams: Vec<_> = (0..4)
        .map(|i| add_hook(&mut p, &format!("main${i}")))
        .collect();

    let entry = p.declare("True");
    let mut eb = FuncBuilder::new(entry, "True");
    let x = eb
        .call(
            Disp::Static,
            static_call(p.extern_callee("src.Get")),
            false,
            &[],
            &[S],
        )
        .1[0];
    let refs: Vec<_> = lams.iter().map(|&l| eb.func_ref(l)).collect();
    for (&r, &l) in refs.iter().zip(lams.iter()) {
        eb.store(x, Content::capture(0), l);
        let _ = r;
    }
    let args: Vec<NodeId> = order.iter().map(|&i| refs[i]).collect();
    eb.call(
        Disp::Static,
        static_call(Callee::Func(wiring)),
        false,
        &[args[0], args[1], args[2], args[3], x],
        &[],
    );
    eb.finish(&mut p);
    p
}

struct Out {
    js: Vec<flow::cli::JFinding>,
    open_ports: u64,
    open_max: u64,
    open_max_fn: String,
    cut: u64,
}

fn solve(p: &mut Program, bound: usize) -> Out {
    p.seal();
    let cat = Catalog::parse(CAT, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    s.limits.open_ports_per_function = bound;
    s.solve_all();
    let out = Out {
        js: flow::cli::findings_json(p, &cat, &s.findings()),
        open_ports: s.stats.open_ports,
        open_max: s.stats.open_ports_max_per_function,
        open_max_fn: s.stats.open_ports_max_function.clone(),
        cut: s.stats.open_ports_cut,
    };
    for j in &out.js {
        eprintln!("FINDING {j:#?}");
    }
    out
}

#[test]
fn bound_cuts_the_open_ports_over_the_limit() {
    let mut p = build();
    let out = solve(&mut p, 2);
    // four direct open ports, bound two: the set is over the bound, so
    // EVERY open port carries the guess — all ports or none.
    assert_eq!(out.cut, 4, "cut");
    assert_eq!(out.js.len(), 4, "{:#?}", out.js);
    for j in &out.js {
        assert_eq!(j.tier, 2, "{:#?}", out.js);
        assert!(
            j.guesses
                .iter()
                .any(|g| g.contains("calls:") && g.contains("Wiring")),
            "{:#?}",
            out.js
        );
    }
}

/// The bound is a state of the set of open ports, not of the order of
/// arrival: the same wiring function with its calls in the reverse order
/// gives the same summary rows, the same guesses included.
#[test]
fn two_arrival_orders_give_equal_summaries() {
    let summary = |order: &[usize]| -> Vec<String> {
        let mut p = build_in_order(order);
        p.seal();
        let cat = Catalog::parse(CAT, &mut p).expect("catalog");
        let wi = p.funcs.iter().position(|f| f.name == "Wiring").unwrap();
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.limits.open_ports_per_function = 2;
        s.solve_all();
        let s = s.summaries[wi].as_ref().expect("wiring summary");
        s.rows
            .iter()
            .map(|r| {
                format!(
                    "{:?}|{:?}|{:?}|{:?}|{:?}",
                    r.in_port,
                    r.in_path,
                    r.out_port,
                    r.out_path,
                    r.groups
                        .iter()
                        .map(|g| g.w.cheapest().to_vec())
                        .collect::<Vec<_>>()
                )
            })
            .collect()
    };
    let a = summary(&[0, 1, 2, 3]);
    let b = summary(&[3, 2, 1, 0]);
    assert_eq!(a, b, "summaries must not depend on the order of arrival");
}

/// Without the bound (the default is high) all four ports stay open and
/// every finding is tier 1 with no guess.
#[test]
fn default_bound_keeps_all_ports_open() {
    let mut p = build();
    let out = solve(&mut p, usize::MAX);
    assert_eq!(out.cut, 0, "cut");
    assert_eq!(out.open_ports, 4, "open_ports");
    assert_eq!(out.open_max, 4, "open_max");
    assert_eq!(out.open_max_fn, "Wiring", "open_max_fn");
    assert_eq!(out.js.len(), 4, "{:#?}", out.js);
    for j in &out.js {
        assert_eq!(j.tier, 1, "{:#?}", out.js);
        assert!(j.guesses.is_empty(), "{:#?}", out.js);
    }
}
