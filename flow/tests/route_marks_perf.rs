//! The cost of check-routes on many findings with long routes. The routes
//! name every field and map key by name (the stable form), so the checker
//! resolves a name per hop; the program holds many fields and constants, so
//! a linear scan per name shows. The report prints the time; the run stays
//! the same byte for byte.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::check;
use flow::cli;
use flow::ir;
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

const MAINS: u32 = 600;
const FILLER: u32 = 15000;

/// MAINS functions, each with a source value that flows through its own
/// helper into the sink. The helper loads its own field and stores under
/// its own constant map key before it calls the sink, so the call hops of
/// the route carry a field token and a map-key token. The program holds
/// many fields and constants (the tables of a real extraction), so a
/// linear scan per name shows.
fn many_routes_prog() -> ir::Program {
    let mut p = ir::Program::new();
    // the sink callee reads the value under one shared map key
    let shared_key = p.constant("shared-key-{q}");
    let deep = p.declare("deep");
    let mut db = ir::FuncBuilder::new(deep, "deep");
    let dp = db.param(0, ir::Class::TypeString);
    let dloaded = db.local(ir::Class::TypeString);
    db.load(
        dp,
        flow::algebra::Content::map_value_at(shared_key),
        dloaded,
    );
    let sk = p.extern_callee("sink.Do");
    db.call(
        ir::Disp::Static,
        ir::static_call(sk),
        false,
        &[dloaded],
        &[],
    );
    db.finish(&mut p);
    let dc = ir::Callee::Func(deep);

    for k in 0..MAINS {
        // two helpers per main: each loads its own field and stores under
        // the next, so the call hops of the route carry field tokens, and
        // the last one stores under the shared map key
        let h2name = format!("helper{k}b");
        let h2 = p.declare(&h2name);
        let mut h2b = ir::FuncBuilder::new(h2, &h2name);
        let h2p = h2b.param(0, ir::Class::TypeString);
        let f2 = p.field(&format!("field{k}b"));
        let l2 = h2b.local(ir::Class::TypeString);
        h2b.load(h2p, f2, l2);
        let s2 = h2b.local(ir::Class::TypeString);
        h2b.store(l2, flow::algebra::Content::map_value_at(shared_key), s2);
        h2b.call(ir::Disp::Static, ir::static_call(dc), false, &[s2], &[]);
        h2b.finish(&mut p);

        let h1name = format!("helper{k}a");
        let h1 = p.declare(&h1name);
        let mut h1b = ir::FuncBuilder::new(h1, &h1name);
        let h1p = h1b.param(0, ir::Class::TypeString);
        let f1 = p.field(&format!("field{k}a"));
        let l1 = h1b.local(ir::Class::TypeString);
        h1b.load(h1p, f1, l1);
        let s1 = h1b.local(ir::Class::TypeString);
        h1b.store(l1, f2, s1);
        h1b.call(
            ir::Disp::Static,
            ir::static_call(ir::Callee::Func(h2)),
            false,
            &[s1],
            &[],
        );
        h1b.finish(&mut p);

        let name = format!("main{k}");
        let g = p.declare(&name);
        let mut b = ir::FuncBuilder::new(g, &name);
        let src = p.extern_callee("src.Get");
        let x = b
            .call(
                ir::Disp::Static,
                ir::static_call(src),
                false,
                &[],
                &[ir::Class::TypeString],
            )
            .1[0];
        b.call(
            ir::Disp::Static,
            ir::static_call(ir::Callee::Func(h1)),
            false,
            &[x],
            &[],
        );
        b.finish(&mut p);
    }
    // the field and constant tables of a real extraction: thousands of
    // entries, most of them on no route. A linear scan per name shows at
    // this scale, an index does not.
    for k in 0..FILLER {
        let _ = p.field(&format!("filler-field{k}"));
        let _ = p.constant(&format!("filler-const-{k}"));
    }
    p.seal();
    p
}

#[test]
fn check_routes_cost_is_indexed() {
    let mut p = many_routes_prog();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), MAINS as usize, "one finding per function");
    let hops: usize = js.iter().map(|j| j.route.len()).sum();
    eprintln!("findings {} hops {}", js.len(), hops);
    assert!(hops > MAINS as usize * 4, "the routes are long");

    let t0 = std::time::Instant::now();
    let r = check::check_routes(&p, &cat, &js);
    let t = t0.elapsed();
    eprintln!("check_routes took {t:?} for {hops} hops");
    assert!(
        r.failures.is_empty(),
        "the routes check: {:?}",
        r.failures.first()
    );

    // the report must not move while the cost is indexed: the failures,
    // the mark-mismatch lines and both counts stay byte for byte
    let mut out = format!(
        "failures {}\nmark mismatches: {} (records {})\n",
        r.failures.len(),
        r.mark_mismatches.len(),
        r.mark_mismatch_records
    );
    for f in &r.failures {
        out.push_str(&format!("FAIL {}\n", f.reason));
    }
    for l in &r.mark_mismatches {
        out.push_str(&format!("{l}\n"));
    }
    let expected = include_str!("route_marks_perf.expected");
    if std::env::var("RM1B_WRITE").is_ok() {
        std::fs::write(
            format!(
                "{}/tests/route_marks_perf.expected",
                env!("CARGO_MANIFEST_DIR")
            ),
            &out,
        )
        .unwrap();
        eprintln!("wrote the expected report");
        return;
    }
    assert_eq!(out, expected, "the check-routes report changed");
}
