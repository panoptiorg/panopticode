//! The openings past the bound make no more nodes.
//!
//! A shape with four sites — bodyless callees that
//! receive closures capturing bodyless call results, an object literal of
//! closure fields — must end, its made nodes must stay inside the bound
//! that the static size of the function gives, and the same shape at
//! another order of the four sites must give equal summaries. Past the
//! bound (here the depth limit), an opening
//! makes no instance: the call of the value runs as its bodyless default
//! at the opening key (the same key as an opening: root, value port with
//! its location, callee), and every finding through it carries the
//! `calls` guess. Two locations of one value each get their own default.
//! The locations are cut at the path limit K, so a value that the input
//! deepens again and again makes no more defaults than the ladder of the
//! cut paths holds, and the nodes of the defaults do not grow with the
//! input.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const O: Class = Class::TypeStructPointer;
const F: Class = Class::TypeFunction;

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "out.query"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "out.sink"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const CAT2: &str = r#"
kinds = ["remote"]

[[source]]
callee = "out.src1"
out = "Return(0)"
kind = "remote"

[[source]]
callee = "out.src2"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "out.sink1"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "out.sink2"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

/// Two handler bodies call the SAME dispatch value, each through its own
/// field pair: hA reads `selfA.dispatchA` and passes its first parameter
/// to the call, and its result goes to the return (the flow continues up
/// to sink1); hB reads `selfB.dispatchB` and passes its second parameter,
/// and sinks the result of its call. The outer dispatch call passes two
/// arguments, ev1 from src1 and ev2 from src2. Past the bound both
/// handlers re-open dispatch, each at its own location, and each source
/// reaches its own sink through the call of dispatch: src1 via hA up to
/// sink1, src2 via hB to sink2. With `rev` the two handlers are built in
/// the other order, so the two arrivals arrive in the other order.
fn two_locs(rev: bool) -> Program {
    let mut p = Program::new();
    let src1 = p.extern_callee("out.src1");
    let src2 = p.extern_callee("out.src2");
    let sink1 = p.extern_callee("out.sink1");
    let sink2 = p.extern_callee("out.sink2");
    let f_handlers = p.field("handlers");
    // with `rev` the B fields are created first, so the two locations
    // swap their place in the key order and the two arrivals arrive in
    // the other order
    let (f_self_a, f_dispatch_a, f_self_b, f_dispatch_b) = if rev {
        (
            p.field("selfA"),
            p.field("dispatchA"),
            p.field("selfB"),
            p.field("dispatchB"),
        )
    } else {
        (
            p.field("selfB"),
            p.field("dispatchB"),
            p.field("selfA"),
            p.field("dispatchA"),
        )
    };
    let _ = rev;
    // dispatch: loads the handler table's element and calls it with both
    // parameters
    let dispatch = p.declare("useThing$dispatch");
    {
        let mut b = FuncBuilder::new(dispatch, "useThing$dispatch");
        let ev = b.param(0, S);
        let ex = b.param(1, S);
        let cap = b.capture_param(2, 0, O);
        let coll = b.local(O);
        let h = b.local(F);
        b.load(cap, f_handlers, coll);
        b.load(coll, Content::element(), h);
        b.call_value(h, &[ev, ex], &[S]);
        b.finish(&mut p);
    }
    // hA: calls dispatch with its first parameter; the result goes to the
    // return, so the flow continues up to sink1
    let h_a = |p: &mut Program| {
        let id = p.declare("useThing$hA");
        let mut b = FuncBuilder::new(id, "useThing$hA");
        let ev = b.param(0, S);
        let _ex = b.param(1, S);
        let cap = b.capture_param(2, 0, O);
        let s = b.local(O);
        let dv = b.local(F);
        b.load(cap, f_self_a, s);
        b.load(s, f_dispatch_a, dv);
        let (_s, r) = b.call_value(dv, &[ev], &[S]);
        let rr = b.ret(0, S);
        b.copy(r[0], rr);
        b.finish(p);
        id
    };
    // hB: calls dispatch with its second parameter; the result goes to
    // sink2 and nowhere else
    let h_b = |p: &mut Program| {
        let id = p.declare("useThing$hB");
        let mut b = FuncBuilder::new(id, "useThing$hB");
        let _ev = b.param(0, S);
        let ex = b.param(1, S);
        let cap = b.capture_param(2, 0, O);
        let s = b.local(O);
        let dv = b.local(F);
        b.load(cap, f_self_b, s);
        b.load(s, f_dispatch_b, dv);
        let (_s, r) = b.call_value(dv, &[ex], &[S]);
        let out = b.local(S);
        b.copy(r[0], out);
        b.call(Disp::Static, static_call(sink2), false, &[out], &[]);
        b.finish(p);
        id
    };
    let (ha, hb) = if rev {
        (h_b(&mut p), h_a(&mut p))
    } else {
        (h_a(&mut p), h_b(&mut p))
    };
    let hs = [ha, hb];
    let _ = rev;
    let mgr = p.declare("useThing$makeManager");
    {
        let mut b = FuncBuilder::new(mgr, "useThing$makeManager");
        let coll = b.param(0, O);
        let s = b.local(O);
        let dv = b.func_ref(dispatch);
        b.store(s, Content::capture(0), dv);
        if rev {
            b.store(dv, f_dispatch_b, s);
            b.store(dv, f_dispatch_a, s);
        } else {
            b.store(dv, f_dispatch_a, s);
            b.store(dv, f_dispatch_b, s);
        }
        b.store(coll, f_handlers, s);
        let r = b.ret(0, O);
        b.copy(s, r);
        b.finish(&mut p);
    }
    let main = p.declare("useThing");
    let mut b = FuncBuilder::new(main, "useThing");
    let m = b.local(O);
    for h in hs {
        let fr = b.func_ref(h);
        b.store(m, Content::capture(0), fr);
        b.store(fr, f_handlers, m);
    }
    let (_s0, mm) = b.call(
        Disp::Static,
        static_call(Callee::Func(mgr)),
        false,
        &[m],
        &[O],
    );
    if rev {
        b.store(mm[0], f_self_b, m);
        b.store(mm[0], f_self_a, m);
    } else {
        b.store(mm[0], f_self_a, m);
        b.store(mm[0], f_self_b, m);
    }
    let (_sa, s1) = b.call(Disp::Static, static_call(src1), false, &[], &[S]);
    let (_sb, s2) = b.call(Disp::Static, static_call(src2), false, &[], &[S]);
    let ev1 = b.local(S);
    b.copy(s1[0], ev1);
    let ev2 = b.local(S);
    b.copy(s2[0], ev2);
    let t1 = b.local(F);
    b.load(m, f_self_a, t1);
    let dv = b.local(F);
    b.load(t1, f_dispatch_a, dv);
    let (_s1, r) = b.call_value(dv, &[ev1, ev2], &[S]);
    let out1 = b.local(S);
    b.copy(r[0], out1);
    b.call(Disp::Static, static_call(sink1), false, &[out1], &[]);
    b.finish(&mut p);
    p
}

/// Past the bound, two arrivals at the same (root, callee) with two
/// different locations EACH run as the bodyless default: both findings
/// are there, each tier 2 with the `calls` guess. A limit leaves a guess
/// at every location, it never drops one silently.
#[test]
fn two_locations_past_the_bound_both_reach_the_sink() {
    let mut p = two_locs(false);
    let (js, st, _) = solve_cat(&mut p, 2, CAT2);
    eprintln!(
        "two_locs: findings={} defaulted={} reused={} cut={} instances={} nodes_defaults={}",
        js.len(),
        st.openings_defaulted,
        st.openings_reused,
        st.openings_cut,
        st.instances_made,
        st.nodes_made_by_defaults,
    );
    for f in &js {
        eprintln!(
            "  hops={:?} tier={} guesses={:?}",
            f.route
                .iter()
                .filter_map(|h| h.callee_name.clone())
                .collect::<Vec<_>>(),
            f.tier,
            f.guesses
        );
    }
    // both locations ran as the bodyless default
    assert!(
        st.openings_defaulted >= 2,
        "the second location got no default: defaulted={}",
        st.openings_defaulted
    );
    // both findings are there
    assert_eq!(js.len(), 2, "a finding through a defaulted call is lost");
    for f in &js {
        assert_eq!(f.tier, 2, "a cut turned a guess into tier 1: {f:?}");
        assert!(
            f.guesses.iter().any(|s| s.contains("calls:")),
            "the finding carries no `calls` guess: {f:?}"
        );
    }
    // the two findings go through the two different handlers (the two
    // locations), they are not one finding twice
    let callees: Vec<Vec<_>> = js
        .iter()
        .map(|f| {
            f.route
                .iter()
                .filter_map(|h| h.callee_name.clone())
                .collect::<Vec<_>>()
        })
        .collect();
    assert_ne!(callees[0], callees[1], "the two findings share one route");
}

/// The same shape with the two handlers built in the other order — the
/// two arrivals arrive in the other order: equal findings and equal
/// summaries. The result is a function of the set, not of the order.
#[test]
fn two_locations_in_the_other_order_give_equal_findings() {
    let mut p1 = two_locs(false);
    let (js1, st1, rows1) = solve_cat(&mut p1, 2, CAT2);
    let mut p2 = two_locs(true);
    let (js2, st2, rows2) = solve_cat(&mut p2, 2, CAT2);
    eprintln!(
        "order a: findings={} defaulted={}; order b: findings={} defaulted={}",
        js1.len(),
        st1.openings_defaulted,
        js2.len(),
        st2.openings_defaulted,
    );
    let key = |js: &Vec<flow::cli::JFinding>| {
        let mut v: Vec<String> = js
            .iter()
            .map(|f| {
                format!(
                    "{} {:?} {} {:?}",
                    f.tier,
                    f.route
                        .iter()
                        .filter_map(|h| h.callee_name.clone())
                        .collect::<Vec<_>>(),
                    f.kinds.len(),
                    f.guesses
                )
            })
            .collect();
        v.sort();
        v
    };
    assert_eq!(key(&js1), key(&js2), "the findings changed with the order");
    assert_eq!(rows1, rows2, "the summaries changed with the order");
}

/// `() => a`: returns the captured bodyless call result.
fn add_passthrough_closure(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let v = b.capture_param(0, 0, O);
    let r = b.ret(0, O);
    b.copy(v, r);
    b.finish(p);
    id
}

/// `() => a.x`: loads a field of the captured result.
fn add_load_closure(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let v = b.capture_param(0, 0, O);
    let t = b.local(S);
    b.load(v, p.field("x"), t);
    let r = b.ret(0, S);
    b.copy(t, r);
    b.finish(p);
    id
}

/// `() => ({ q1, p, params })`: the getter of site 24 — it stores its
/// captures under fields of the result object and calls the accessor it
/// captured.
fn add_getter_closure(p: &mut Program, name: &str, ncap: usize) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let obj = b.local(O);
    for k in 0..ncap {
        let c = b.capture_param(0, k as u32, if k % 3 == 2 { O } else { S });
        let f = p.field(&format!("a{k}"));
        b.store(c, f, obj);
    }
    let cap = b.capture_param(0, 0, O);
    let t = b.local(O);
    b.load(cap, p.field("b0"), t);
    b.call_value(t, &[], &[S]);
    let r = b.ret(0, O);
    b.copy(obj, r);
    b.finish(p);
    id
}

/// `() => params.v`: the accessor that the closures call.
fn add_accessor(p: &mut Program, name: &str) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let v = b.param(0, O);
    let t = b.local(S);
    b.load(v, p.field("v"), t);
    let r = b.ret(0, S);
    b.copy(t, r);
    b.finish(p);
    id
}

/// The four-site shape. `order` picks the order in which the four sites
/// (the getter, the runtime object, the tracker object, the effect
/// closure) appear in the body.
fn four_site(order: [usize; 4], nfields: usize) -> Program {
    let mut p = Program::new();
    let query = p.extern_callee("out.query");
    let prefs = p.extern_callee("out.prefs");
    let derived = p.extern_callee("out.derivedBy");
    let runtime = p.extern_callee("out.runtime");
    let tracker = p.extern_callee("out.tracker");
    let effect = p.extern_callee("out.effect");
    let sink = p.extern_callee("out.sink");

    let acc = add_accessor(&mut p, "useThing$acc");
    let clo_a = add_getter_closure(&mut p, "useThing$cloA", 6);
    let clo_r1 = add_passthrough_closure(&mut p, "useThing$cloR1");
    let clo_r2 = add_load_closure(&mut p, "useThing$cloR2");
    let clo_t = add_load_closure(&mut p, "useThing$cloT");
    let clo_e = add_getter_closure(&mut p, "useThing$cloE", 4);
    let clo_fs: Vec<u32> = (0..nfields)
        .map(|i| add_passthrough_closure(&mut p, &format!("useThing$cloF{i}")))
        .collect();

    let main = p.declare("useThing");
    let mut b = FuncBuilder::new(main, "useThing");
    let params = b.param(0, O);
    let fid = b.func_ref(acc);
    b.store(fid, p.field("id"), params);

    // the two sites before the four: q1 = query({q: params}), p = prefs()
    let lit1 = b.local(O);
    b.store(params, p.field("q"), lit1);
    let (_s1, q1) = b.call(Disp::Static, static_call(query), false, &[lit1], &[S]);
    let (_s2, pv) = b.call(Disp::Static, static_call(prefs), false, &[], &[S]);

    // the pieces of the four sites, each built by its own closure
    let mut done = [false; 4];
    for pos in order {
        match pos {
            0 => {
                // site 24: a = derivedBy(() => ({q1, p, params}))
                let fa = b.func_ref(clo_a);
                b.store(q1[0], Content::capture(0), fa);
                b.store(pv[0], Content::capture(1), fa);
                b.store(params, Content::capture(2), fa);
                for k in 3..6 {
                    let t = b.local(S);
                    b.copy(pv[0], t);
                    b.store(t, Content::capture(k as u32), fa);
                }
                b.call(Disp::Static, static_call(derived), false, &[fa], &[O]);
                done[0] = true;
            }
            1 => {
                // site 30: rt = runtime({ getA, life, id, ... }) — an
                // object literal whose fields are closures that capture
                // the site-24 result
                let av = q1[0];
                let fr1 = b.func_ref(clo_r1);
                b.store(av, Content::capture(0), fr1);
                let fr2 = b.func_ref(clo_r2);
                b.store(av, Content::capture(0), fr2);
                let lit30 = b.local(O);
                b.store(fr1, p.field("getA"), lit30);
                b.store(fr2, p.field("life"), lit30);
                b.store(params, p.field("id"), lit30);
                for (j, cf) in clo_fs.iter().enumerate() {
                    let fr = b.func_ref(*cf);
                    b.store(av, Content::capture(0), fr);
                    b.store(fr, p.field(&format!("f{j}")), lit30);
                }
                b.call(Disp::Static, static_call(runtime), false, &[lit30], &[O]);
                done[1] = true;
            }
            2 => {
                // site 31: tr = tracker({ ticker: params, calc: () => rt })
                let rv = q1[0];
                let fr3 = b.func_ref(clo_t);
                b.store(rv, Content::capture(0), fr3);
                let lit31 = b.local(O);
                b.store(params, p.field("ticker"), lit31);
                b.store(fr3, p.field("calc"), lit31);
                b.call(Disp::Static, static_call(tracker), false, &[lit31], &[O]);
                done[2] = true;
            }
            3 => {
                // site 32: effect(() => { tr; rt; p; params.id() })
                let tv = q1[0];
                let rv = pv[0];
                let fe = b.func_ref(clo_e);
                b.store(tv, Content::capture(0), fe);
                b.store(rv, Content::capture(1), fe);
                b.store(pv[0], Content::capture(2), fe);
                b.store(params, Content::capture(3), fe);
                b.call(Disp::Static, static_call(effect), false, &[fe], &[]);
                done[3] = true;
            }
            _ => unreachable!(),
        }
    }
    let _ = done;
    // the read that the sink watches: the request data reaches a field read
    let t = b.local(S);
    b.load(params, p.field("id"), t);
    b.call(Disp::Static, static_call(sink), false, &[t], &[]);
    b.finish(&mut p);
    p
}

type SolveOut = (
    Vec<flow::cli::JFinding>,
    flow::solve::Stats,
    std::collections::BTreeMap<String, u64>,
);

fn solve(p: &mut Program, depth: usize) -> SolveOut {
    solve_cat(p, depth, CAT)
}

fn solve_cat(p: &mut Program, depth: usize, cat_text: &str) -> SolveOut {
    p.seal();
    let cat = Catalog::parse(cat_text, p).expect("catalog");
    let mut s = Solver::<MinSets>::new(p, &cat);
    s.limits.opening_depth = depth;
    s.solve_all();
    let st = s.stats.clone();
    let (rows_by_ports, _) = s.row_census();
    let fs = s.findings().to_vec();
    drop(s);
    let js = flow::cli::findings_json(p, &cat, &fs);
    (js, st, rows_by_ports)
}

/// The four-site shape ends, and its made nodes stay inside a bound that
/// the static size of the function gives.
#[test]
fn a_four_site_shape_ends_under_the_bound() {
    let mut p = four_site([0, 1, 2, 3], 4);
    let t0 = std::time::Instant::now();
    let (js, st, _) = solve(&mut p, 32);
    let dt = t0.elapsed();
    eprintln!(
        "four_site: {dt:?} findings={} openings={} reused={} defaulted={} guard={} depth_max={} nodes_by_openings={} nodes_by_defaults={} instances={} applies={} facts={}",
        js.len(),
        st.openings,
        st.openings_reused,
        st.openings_defaulted,
        st.open_node_guard,
        st.opening_depth_max,
        st.nodes_made_by_openings,
        st.nodes_made_by_defaults,
        st.instances_made,
        st.local_applies,
        st.local_facts,
    );
    assert!(dt.as_secs_f64() < 2.0, "the solve took {dt:?}");
    // the bound: the made nodes of the openings stay two small hundreds —
    // the shape makes about one opening per (value, place) that the four
    // sites wire, and each opening copies the static parts of one closure
    assert!(
        st.nodes_made_by_openings < 2048,
        "the openings made {} nodes",
        st.nodes_made_by_openings
    );
    // the bodyless defaults make a fixed number of nodes per key; here
    // nothing is defaulted, so none at all
    assert!(
        st.nodes_made_by_defaults < 512,
        "the defaults made {} nodes",
        st.nodes_made_by_defaults
    );
}

/// The same shape with the four sites in another order gives equal
/// summaries: the findings and the row census do not change.
#[test]
fn four_sites_in_another_order_give_equal_summaries() {
    let mut p1 = four_site([0, 1, 2, 3], 4);
    let (js1, st1, rows1) = solve(&mut p1, 32);
    let mut p2 = four_site([2, 0, 3, 1], 4);
    let (js2, st2, rows2) = solve(&mut p2, 32);
    eprintln!(
        "order a: findings={} openings={} nodes={} applies={}; order b: findings={} openings={} nodes={} applies={}",
        js1.len(),
        st1.openings,
        st1.nodes_made_by_openings,
        st1.local_applies,
        js2.len(),
        st2.openings,
        st2.nodes_made_by_openings,
        st2.local_applies,
    );
    let key = |js: &Vec<flow::cli::JFinding>| {
        let mut v: Vec<String> = js
            .iter()
            .map(|f| {
                format!(
                    "{} {} {} {:?}",
                    f.tier,
                    f.meet_function,
                    f.kinds.len(),
                    f.guesses
                )
            })
            .collect();
        v.sort();
        v
    };
    assert_eq!(key(&js1), key(&js2), "the findings changed with the order");
    assert_eq!(rows1, rows2, "the summaries changed with the order");
}

/// The port of the reproducing shape: a handler table where every
/// handler dispatches into the table again (`self.dispatch(ev)`), so
/// each opening deepens the next one by one, and the event value flows
/// through every level. With the source at the event and the sink on
/// the outer dispatch call, the findings cross the calls that the
/// bound turned into defaults.
fn demo(nh: usize) -> Program {
    let mut p = Program::new();
    let src = p.extern_callee("out.query");
    let sink = p.extern_callee("out.sink");
    let f_handlers = p.field("handlers");
    let f_dispatch = p.field("dispatch");
    let f_self = p.field("self");
    // dispatch: loads the handler table's element and calls it
    let dispatch = p.declare("useThing$dispatch");
    {
        let mut b = FuncBuilder::new(dispatch, "useThing$dispatch");
        let ev = b.param(0, S);
        let cap = b.capture_param(1, 0, O);
        let coll = b.local(O);
        let h = b.local(F);
        b.load(cap, f_handlers, coll);
        b.load(coll, Content::element(), h);
        b.call_value(h, &[ev], &[S]);
        b.finish(&mut p);
    }
    let hs: Vec<u32> = (0..nh)
        .map(|i| {
            let id = p.declare(&format!("useThing$h{i}"));
            let mut b = FuncBuilder::new(id, &format!("useThing$h{i}"));
            let ev = b.param(0, S);
            let cap = b.capture_param(1, 0, O);
            let s = b.local(O);
            let dv = b.local(F);
            b.load(cap, f_self, s);
            b.load(s, f_dispatch, dv);
            b.call_value(dv, &[ev], &[S]);
            b.finish(&mut p);
            id
        })
        .collect();
    let mgr = p.declare("useThing$makeManager");
    {
        let mut b = FuncBuilder::new(mgr, "useThing$makeManager");
        let coll = b.param(0, O);
        let s = b.local(O);
        let dv = b.func_ref(dispatch);
        b.store(s, Content::capture(0), dv);
        b.store(dv, f_dispatch, s);
        b.store(coll, f_handlers, s);
        let r = b.ret(0, O);
        b.copy(s, r);
        b.finish(&mut p);
    }
    let main = p.declare("useThing");
    let mut b = FuncBuilder::new(main, "useThing");
    let _params = b.param(0, O);
    let m = b.local(O);
    for h in hs.iter() {
        let fr = b.func_ref(*h);
        b.store(m, Content::capture(0), fr);
        b.store(fr, f_handlers, m);
    }
    let (_s0, mm) = b.call(
        Disp::Static,
        static_call(Callee::Func(mgr)),
        false,
        &[m],
        &[O],
    );
    b.store(mm[0], f_self, m);
    // the event comes from the source; the outer dispatch result goes
    // to the sink
    let (_ss, sv) = b.call(Disp::Static, static_call(src), false, &[], &[S]);
    let ev = b.local(S);
    b.copy(sv[0], ev);
    let t1 = b.local(F);
    b.load(m, f_self, t1);
    let dv = b.local(F);
    b.load(t1, f_dispatch, dv);
    let (_s1, r) = b.call_value(dv, &[ev], &[S]);
    let out = b.local(S);
    b.copy(r[0], out);
    b.call(Disp::Static, static_call(sink), false, &[out], &[]);
    b.finish(&mut p);
    p
}

#[test]
fn past_the_bound_no_instance_is_made() {
    let mut p = demo(4);
    let (js, st, _) = solve(&mut p, 2);
    eprintln!(
        "demo d=2: openings={} reused={} cut={} defaulted={} guard={} nodes={} instances={} findings={}",
        st.openings,
        st.openings_reused,
        st.openings_cut,
        st.openings_defaulted,
        st.open_node_guard,
        st.nodes_made_by_openings,
        st.instances_made,
        js.len(),
    );
    for f in &js {
        eprintln!("  tier={} guesses={:?}", f.tier, f.guesses);
    }
    // the bound cut the openings and the calls past it ran as the
    // bodyless default
    assert!(st.openings_cut > 0, "no opening was cut by the bound");
    assert!(st.openings_defaulted > 0, "no call ran as a default");
    // past the bound no instance is made: the instances stay at the
    // openings below the bound and the static calls of the shape
    assert!(
        st.instances_made <= 10,
        "the openings past the bound made instances: {}",
        st.instances_made
    );
    // every finding of this solve goes through guessed calls: a cut
    // never turns a guess into tier 1
    assert!(!js.is_empty(), "the shape made no finding");
    for f in &js {
        assert_eq!(f.tier, 2, "a cut turned a guess into tier 1: {f:?}");
        assert!(
            !f.guesses.is_empty(),
            "a finding without guesses got through the cut"
        );
    }
}

/// One closure carried one field deeper each turn into the SAME argument:
/// `main` stores the closure of `g` into `o`, runs an N-step chain that
/// stores the value one field deeper each turn and comes back into `o`,
/// and a self-store on `o` deepens the arrivals further. One bodyless
/// callee (declared, never built: BodyNone, no catalog row) receives `o`:
/// the same (root, callee) sees arrivals whose locations grow — `f`,
/// `f.f`, `f.f.f`, ... — until the path limit K cuts them and the open
/// form swallows the rest.
fn deep_chain(n: usize) -> Program {
    let mut p = Program::new();
    let f = p.field("f");
    // `g`: a closure with a body (the identity of its argument)
    let g = p.declare("useThing$g");
    {
        let mut b = FuncBuilder::new(g, "useThing$g");
        let x = b.param(0, S);
        let r = b.ret(0, S);
        b.copy(x, r);
        b.finish(&mut p);
    }
    let run = p.declare("useThing$run");
    let main = p.declare("useThing");
    let mut b = FuncBuilder::new(main, "useThing");
    let fv = b.func_ref(g);
    let o = b.local(F);
    b.store(fv, f, o); // the closure sits in the argument under `f`
    let mut x = o;
    for _ in 0..n {
        let y = b.local(F);
        b.store(x, f, y); // one field deeper each turn
        x = y;
    }
    b.store(x, f, o); // the deep value lands in the argument again
    b.store(o, f, o); // the argument deepens under its own field
    b.call(
        Disp::Static,
        static_call(Callee::Func(run)),
        false,
        &[o],
        &[F],
    );
    b.finish(&mut p);
    p
}

/// The defaults past the bound stay bounded when the location grows: the
/// arrivals of one (root, callee) carry locations cut at K, so their
/// number stops at the ladder `f`, `f.f`, `f.f.f`, `f.f.f.f`,
/// `f.f.f.f.*` — five — whatever the input loop makes.
#[test]
fn growing_locations_past_the_bound_stop_at_the_path_limit() {
    let mut counts = Vec::new();
    for n in [8usize, 64] {
        let mut p = deep_chain(n);
        let (js, st, _) = solve_cat(&mut p, 0, "");
        eprintln!(
            "chain n={n}: openings={} reused={} defaulted={} cut={} instances={} nodes_defaults={} nodes_openings={} findings={}",
            st.openings,
            st.openings_reused,
            st.openings_defaulted,
            st.openings_cut,
            st.instances_made,
            st.nodes_made_by_defaults,
            st.nodes_made_by_openings,
            js.len(),
        );
        // one instance of the bodyless callee (one call site): every
        // arrival lands on the same (root, callee)
        assert_eq!(st.instances_made, 1, "the shape made extra instances");
        // every opening is past the bound and runs as a default
        assert_eq!(
            st.openings, st.openings_defaulted,
            "an opening below the bound"
        );
        // the locations are the ladder cut at K: five keys, whatever N
        assert_eq!(
            st.openings_defaulted, 5,
            "the defaults grew past the locations cut at K"
        );
        // each defaulted key makes the same fixed set of nodes
        assert_eq!(
            st.nodes_made_by_defaults, 10,
            "the nodes made by the defaults grew with the input loop"
        );
        counts.push((st.openings_defaulted, st.nodes_made_by_defaults));
    }
    assert_eq!(
        counts[0], counts[1],
        "the defaults or their nodes grew with the input loop"
    );
}
