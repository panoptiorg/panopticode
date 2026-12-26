//! The scale law of the constructor wiring (the `app.New` shape): one
//! constructor wires ~100 components, every component passes its own field
//! of the config onward. The members of the sink frames stay at the level
//! of the sink sites: one sink site is a handful of members, not one member
//! per row key of the compositions.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::SinkMember;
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

const P: Class = Class::TypeStructPointer;

/// A component: it reads its own field of the config and returns the value,
/// and it writes the config through (a pass-through of the struct), so the
/// constructor's summary of the call carries rows both to the result and
/// back into the argument.
fn add_component(p: &mut Program, name: &str, k: usize) -> u32 {
    let f = p.declare(name);
    let mut b = FuncBuilder::new(f, name);
    let cfg = b.param(0, P);
    let r = b.ret(0, P);
    let fld = p.field(&format!("f{k}"));
    let out = p.field(&format!("o{k}"));
    let t = b.local(P);
    b.load(cfg, fld, t);
    b.copy(t, r);
    // the config passes through: the callee writes the same value into
    // another field of the argument (the write-back row)
    let w = b.local(P);
    b.copy(cfg, w);
    b.store(w, out, cfg);
    b.finish(p);
    f
}

/// The constructor: one source into `n` component calls, every result into
/// the one sink. The wiring shape of `app.New`.
fn build(n: usize) -> Program {
    let mut p = Program::new();
    for k in 0..n {
        add_component(&mut p, &format!("comp{k}"), k);
    }
    let app = p.declare("app");
    let mut b = FuncBuilder::new(app, "app");
    let src = p.extern_callee("src.Get");
    let x = b.call(Disp::Static, static_call(src), false, &[], &[P]).1[0];
    for k in 0..n {
        let c = p.extern_callee(&format!("comp{k}"));
        let r = b.call(Disp::Static, static_call(c), false, &[x], &[P]).1[0];
        let sk = p.extern_callee("sink.Do");
        b.call(Disp::Static, static_call(sk), false, &[r], &[]);
    }
    b.finish(&mut p);
    p.seal();
    p
}

/// Members per concrete sink site in the constructor's summary: the count
/// of (frame, member) pairs whose member names the site.
fn members_per_site(p: &Program, s: &Solver<MinSets>, name: &str) -> (usize, usize) {
    let i = p.funcs.iter().position(|f| f.name == name).unwrap();
    let sum = s.summaries[i].as_ref().expect("the constructor is solved");
    let mut per_site: std::collections::BTreeMap<u32, usize> = std::collections::BTreeMap::new();
    let mut total = 0;
    for fr in sum.frames.values() {
        for m in fr.members() {
            if let SinkMember::Local { site, .. } = m {
                *per_site.entry(*site).or_default() += 1;
                total += 1;
            }
        }
    }
    let max = per_site.values().copied().max().unwrap_or(0);
    (total, max)
}

#[test]
fn members_stay_at_the_sink_sites() {
    let p = build(100);
    let cat = Catalog::parse(CAT, &mut p.clone()).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let (total, max_per_site) = members_per_site(&p, &s, "app");
    // one sink site per component call: 100 sites. The members per site
    // must stay at the level of the site, not grow with the row keys of
    // the compositions.
    assert!(
        max_per_site <= 8,
        "one sink site holds {max_per_site} members (total {total}); \
         the members must stay per sink site, not per row key"
    );
}
