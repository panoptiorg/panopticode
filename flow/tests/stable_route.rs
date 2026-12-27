//! The route of a finding is stable across runs.
//!
//! - a hop names its function by the repo-qualified iid of the function
//!   (what the loader keys), not by a program index; the callee by name;
//! - the fields and map keys of a hop's path are names, not table indexes,
//!   with one escaping rule;
//! - a finding alone and the same finding in a run with a second repo are
//!   byte-equal;
//! - two records that share a stable key merge into one record with the
//!   routes kept as alternatives.

use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::{cli, ir, proto};
use prost::Message;
use std::path::PathBuf;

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

[[profile]]
name = "default"

[[profile]]
name = "proved"
max_tier = 1
"#;

/// A package where the source value travels under a field of a type, then
/// under a constant map key, then into a call of a function with a body,
/// whose parameter reaches the sink. The field name and the map key carry
/// the characters the path escaping must survive.
fn route_pkg() -> proto::FlowPackage {
    let mut t = Tables {
        strings: vec![String::new()],
    };
    let src = t.s("src.Get");
    let sink = t.s("sink.Do");
    let helper_callee = t.s("helper");
    let helper2_callee = t.s("helper2");
    let symbol = t.s("p.F");
    let file = t.s("p/f.go");
    let hsymbol = t.s("helper");
    let hfile = t.s("helper/f.go");
    let h2symbol = t.s("helper2");
    let h2file = t.s("helper2/f.go");
    proto::FlowPackage {
        manifest: Some(proto::Manifest {
            language: None,
            schema_version: 1,
            frontend: "test".into(),
            frontend_version: "0".into(),
            facts: vec![
                proto::FactKind::FactTypes as i32,
                proto::FactKind::FactResultComponents as i32,
                proto::FactKind::FactStoreLoad as i32,
                proto::FactKind::FactSame as i32,
                proto::FactKind::FactClears as i32,
                proto::FactKind::FactGuards as i32,
                proto::FactKind::FactConsts as i32,
                proto::FactKind::FactFuncRefs as i32,
                proto::FactKind::FactMapKeys as i32,
                proto::FactKind::FactGlobals as i32,
                proto::FactKind::FactFunctions as i32,
                proto::FactKind::FactCallTargets as i32,
                proto::FactKind::FactEndpoints as i32,
                proto::FactKind::FactStructPointers as i32,
                proto::FactKind::FactDeclTypes as i32,
                proto::FactKind::FactImplements as i32,
            ],
        }),
        package: "p".into(),
        types: vec![String::new(), "T".into()],
        // field 0 is the empty field: table 0 is the empty entry
        fields: vec![
            proto::FieldDef {
                owner_type: 0,
                r#type: 0,
                name: String::new(),
                ..Default::default()
            },
            proto::FieldDef {
                owner_type: 1,
                r#type: 0,
                name: "Da.ta".into(),
                ..Default::default()
            },
        ],
        consts: vec![String::new(), "{weird".into()],
        strings: t.strings,
        // callee 0 is the empty entry: table 0 stands for no callee
        callees: vec![
            proto::Callee::default(),
            proto::Callee {
                iid: "h1".into(),
                symbol: helper_callee,
                receiver_type: 0,
            },
            proto::Callee {
                iid: "h2".into(),
                symbol: helper2_callee,
                receiver_type: 0,
            },
        ],
        functions: vec![
            // p.F: the source value goes under the field of an object, and
            // the object goes to helper
            proto::FlowFunction {
                iid: "f1".into(),
                symbol,
                file,
                line: 1,
                body: proto::BodyState::BodyAnalysed as i32,
                nodes: vec![
                    proto::Node {
                        kind: proto::NodeKind::NodeResult as i32,
                        index: 0,
                        site: 0,
                        type_class: proto::TypeClass::TypeString as i32,
                        ..Default::default()
                    },
                    // the object that holds the field
                    proto::Node {
                        kind: proto::NodeKind::NodeLocal as i32,
                        index: 0,
                        type_class: proto::TypeClass::TypeStructPointer as i32,
                        ..Default::default()
                    },
                ],
                steps: vec![proto::Step {
                    from: 0,
                    to: 1,
                    op: proto::Op::Store as i32,
                    content: Some(proto::Content {
                        c: Some(proto::content::C::Field(1)),
                    }),
                    decl_types: vec![1],
                    line: 3,
                    ..Default::default()
                }],
                sites: vec![
                    proto::Site {
                        callee: src,
                        results: vec![0],
                        line: 2,
                        ..Default::default()
                    },
                    proto::Site {
                        callee: helper_callee,
                        dispatch: proto::Dispatch::Static as i32,
                        targets: vec![1],
                        args: vec![1],
                        line: 7,
                        ..Default::default()
                    },
                ],
                ..Default::default()
            },
            // helper: the value arrives inside the object of parameter 0,
            // is read through the field, and the value goes whole to
            // helper2. The sink row of helper2 then reads the value
            // through the constant map key: both names show up in the
            // call hops' paths, where the escaping rule applies.
            proto::FlowFunction {
                iid: "h1".into(),
                symbol: hsymbol,
                file: hfile,
                line: 1,
                body: proto::BodyState::BodyAnalysed as i32,
                nodes: vec![
                    proto::Node {
                        kind: proto::NodeKind::NodeParam as i32,
                        index: 0,
                        type_class: proto::TypeClass::TypeStructPointer as i32,
                        ..Default::default()
                    },
                    // the value after the field load
                    proto::Node {
                        kind: proto::NodeKind::NodeLocal as i32,
                        index: 0,
                        type_class: proto::TypeClass::TypeString as i32,
                        ..Default::default()
                    },
                    // the object that goes to helper2
                    proto::Node {
                        kind: proto::NodeKind::NodeLocal as i32,
                        index: 1,
                        type_class: proto::TypeClass::TypeStructPointer as i32,
                        ..Default::default()
                    },
                ],
                steps: vec![
                    proto::Step {
                        from: 0,
                        to: 1,
                        op: proto::Op::Load as i32,
                        content: Some(proto::Content {
                            c: Some(proto::content::C::Field(1)),
                        }),
                        decl_types: vec![1],
                        line: 3,
                        ..Default::default()
                    },
                    proto::Step {
                        from: 1,
                        to: 2,
                        op: proto::Op::Copy as i32,
                        line: 4,
                        ..Default::default()
                    },
                ],
                sites: vec![proto::Site {
                    callee: helper2_callee,
                    dispatch: proto::Dispatch::Static as i32,
                    targets: vec![2],
                    args: vec![2],
                    line: 5,
                    ..Default::default()
                }],
                ..Default::default()
            },
            // helper2: the map entry of parameter 0 is the value that
            // reaches the sink
            proto::FlowFunction {
                iid: "h2".into(),
                symbol: h2symbol,
                file: h2file,
                line: 1,
                body: proto::BodyState::BodyAnalysed as i32,
                nodes: vec![
                    proto::Node {
                        kind: proto::NodeKind::NodeParam as i32,
                        index: 0,
                        type_class: proto::TypeClass::TypeStructPointer as i32,
                        ..Default::default()
                    },
                    proto::Node {
                        kind: proto::NodeKind::NodeLocal as i32,
                        index: 0,
                        type_class: proto::TypeClass::TypeString as i32,
                        ..Default::default()
                    },
                ],
                steps: vec![proto::Step {
                    from: 0,
                    to: 1,
                    op: proto::Op::Load as i32,
                    content: Some(proto::Content {
                        c: Some(proto::content::C::MapValueAt(1)),
                    }),
                    line: 3,
                    ..Default::default()
                }],
                sites: vec![proto::Site {
                    callee: sink,
                    args: vec![1],
                    line: 4,
                    ..Default::default()
                }],
                ..Default::default()
            },
        ],
        ..Default::default()
    }
}

struct Tables {
    strings: Vec<String>,
}

impl Tables {
    fn s(&mut self, text: &str) -> u32 {
        if let Some(i) = self.strings.iter().position(|s| s == text) {
            return i as u32;
        }
        self.strings.push(text.to_string());
        (self.strings.len() - 1) as u32
    }
}

fn repo(tag: &str, name: &str, p: proto::FlowPackage) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("flow-sroute-{tag}-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("p.pb"), p.encode_to_vec()).unwrap();
    d
}

fn cat_file(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flow-sroute-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("cat.toml");
    std::fs::write(&p, CAT).unwrap();
    p
}

fn run_flow(args: Vec<String>) -> i32 {
    cli::run(args)
}

/// The findings of repo A alone and repo A inside the run with
/// repo B are byte-equal, route included: the hop names its function by the
/// repo-qualified iid, the callee by name, and the path by field and map-key
/// names. check-routes passes on both files.
#[test]
fn a_finding_is_byte_equal_alone_and_in_a_joint_run() {
    let pkg = route_pkg();
    let a = repo("sroute-a", "repo-a", pkg.clone());
    let b = repo("sroute-b", "repo-b", pkg);
    let cat = cat_file("sroute");
    let cat_s = cat.to_str().unwrap().to_string();
    let out_a = std::env::temp_dir().join(format!("flow-sroute-a-{}.json", std::process::id()));
    let out_j = std::env::temp_dir().join(format!("flow-sroute-j-{}.json", std::process::id()));
    let (out_a, out_j) = (
        out_a.to_str().unwrap().to_string(),
        out_j.to_str().unwrap().to_string(),
    );

    let rc = run_flow(vec![
        "run".into(),
        "--settings".into(),
        "bare".into(),
        "--flow-ir".into(),
        a.to_str().unwrap().into(),
        "--catalog".into(),
        cat_s.clone(),
        "--out".into(),
        out_a.clone(),
    ]);
    assert_eq!(rc, 0, "the single-repo run exits 0");
    let rc = run_flow(vec![
        "run".into(),
        "--settings".into(),
        "bare".into(),
        "--flow-ir".into(),
        a.to_str().unwrap().into(),
        "--flow-ir".into(),
        b.to_str().unwrap().into(),
        "--catalog".into(),
        cat_s.clone(),
        "--out".into(),
        out_j.clone(),
    ]);
    assert_eq!(rc, 0, "the joint run exits 0");

    let fa = findings_of(&out_a);
    let fj = findings_of(&out_j);
    let a_only: Vec<&JFinding> = fa.iter().filter(|f| f.repo == "repo-a").collect();
    let a_joint: Vec<&JFinding> = fj.iter().filter(|f| f.repo == "repo-a").collect();
    assert!(!a_only.is_empty(), "repo a has findings: {fa:#?}");
    assert_eq!(
        a_only.len(),
        a_joint.len(),
        "the joint run keeps repo a's findings"
    );
    for (x, y) in a_only.iter().zip(&a_joint) {
        assert_eq!(
            serde_json::to_string(x).unwrap(),
            serde_json::to_string(y).unwrap(),
            "the finding of key {} is byte-equal alone and in the joint run",
            x.key
        );
    }
    // the route carries the stable names: a call hop with the callee by
    // name, the function by repo-qualified iid, and the paths with the
    // field and the map key by name
    let f = a_only[0];
    let calls: Vec<&cli::JHop> = f.route.iter().filter(|h| h.kind == "call").collect();
    assert!(!calls.is_empty(), "the route has a call hop");
    assert_eq!(
        calls[0].iid,
        "repo-a\u{1}f1".to_string(),
        "the hop names its function by iid"
    );
    assert_eq!(
        calls[0].callee_name.as_deref(),
        Some("repo-a\u{1}h1"),
        "the callee is named by the repo-qualified iid"
    );
    assert!(
        calls[0].path.contains("fT%2EDa%2Eta"),
        "the call path names the field with the escape rule: {}",
        calls[0].path
    );
    let paths: String = calls
        .iter()
        .map(|c| c.path.as_str())
        .collect::<Vec<_>>()
        .join("|");
    assert!(
        paths.contains("{k%7Bweird"),
        "a call hop path names the map key with the escape rule: {paths}",
    );

    // check-routes passes on both files
    for out in [&out_a, &out_j] {
        let rc = run_flow(vec![
            "check-routes".into(),
            "--flow-ir".into(),
            a.to_str().unwrap().into(),
            "--flow-ir".into(),
            b.to_str().unwrap().into(),
            "--catalog".into(),
            cat_s.clone(),
            "--findings".into(),
            out.clone(),
        ]);
        assert_eq!(rc, 0, "check-routes passes on {out}");
    }

    for p in [PathBuf::from(&out_a), PathBuf::from(&out_j)] {
        let _ = std::fs::remove_file(p);
    }
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
    let _ = std::fs::remove_dir_all(cat.parent().unwrap());
}

/// A small program: p.F calls src.Get, copies the value once, and
/// passes it to sink.Do. The two call sites and the step give the program
/// the gids that a finding names.
fn unit_prog() -> (ir::Program, u32, u32, u32) {
    let mut prog = ir::Program::new();
    let g = prog.declare("p.F");
    let mut b = ir::FuncBuilder::new(g, "p.F");
    let src = prog.extern_callee("src.Get");
    let (_src_site, res) = b.call(
        ir::Disp::Static,
        ir::static_call(src),
        false,
        &[],
        &[ir::Class::TypeString],
    );
    let x = b.local(ir::Class::TypeString);
    b.copy(res[0], x);
    let sink = prog.extern_callee("sink.Do");
    let (sink_site, _) = b.call(ir::Disp::Static, ir::static_call(sink), false, &[x], &[]);
    b.finish(&mut prog);
    prog.seal();
    (prog, g, _src_site, sink_site)
}

/// Two findings with the same stable key but different routes
/// merge into one record: the primary is the best route, the others stand
/// as alternatives, and nothing is dropped.
#[test]
fn two_routes_to_one_sink_merge_into_one_record_with_alternatives() {
    let (mut prog, g, src_site, sink_site) = unit_prog();
    let cat = Catalog::parse(CAT, &mut prog).expect("catalog");
    let route = |n: u32| -> Vec<flow::solve::Hop> {
        (0..n)
            .map(|i| flow::solve::Hop {
                kind: flow::solve::HopKind::Step,
                func: "p.F".into(),
                fid: g,
                depth: 0,
                text: format!("copy n0 -> n{i}").into(),
                step: Some(0),
                site: None,
                callee: None,
                input: "".into(),
                output: "".into(),
                path: "".into(),
                rule: None,
                arg_res: None,
                cut: None,
                cut_pair: None,
            })
            .collect()
    };
    let mk = |tier: u8, widened: bool, _guesses: usize, n: u32| flow::solve::Finding {
        owner: 0,
        source_rule: 0,
        source_site: prog.site_gid(g, src_site),
        source_param: 0,
        sink_rule: 0,
        sink_class: "sql".into(),
        sink_site: prog.site_gid(g, sink_site),
        sink_arg: 0,
        kinds: 1,
        tier,
        guesses: Vec::new(),
        guess_sets: Vec::new(),
        guess_sets_truncated: false,
        reached_from_entry: true,
        plain: true,
        value_types: Vec::new(),
        position_ok: true,
        origin_fixed: false,
        unreachable_call: false,
        behind_typed: false,
        sink_callees: vec!["sink.Do".into()],
        route_passes: true,
        remote_result: false,
        callback_result: false,
        widened_only: widened,
        covered_by: None,
        also_sources: Vec::new(),
        route: route(n).into_iter().map(std::rc::Rc::new).collect(),
        alternatives: Vec::new(),
    };
    // one non-widened route with more hops, one widened with fewer: the
    // non-widened one is the primary (not widened_only beats shorter)
    let non_widened = mk(2, false, 1, 3);
    let widened = mk(2, true, 0, 2);
    let merged = flow::solve::merge_by_stable_key(&prog, &cat, vec![widened, non_widened.clone()]);
    assert_eq!(merged.len(), 1, "the two records merge into one");
    let m = &merged[0];
    assert!(
        !m.widened_only,
        "the merged record keeps the non-widened route"
    );
    assert_eq!(m.route.len(), 3, "the primary route is the non-widened one");
    assert_eq!(
        m.alternatives.len(),
        1,
        "the widened route is an alternative"
    );
    assert!(
        m.alternatives[0].widened_only,
        "the alternative is marked widened"
    );
    assert_eq!(m.alternatives[0].route.len(), 2, "nothing is dropped");

    // the choice does not depend on the input order
    let swapped =
        flow::solve::merge_by_stable_key(&prog, &cat, vec![non_widened.clone(), mk(2, true, 0, 2)]);
    assert_eq!(
        serde_json::to_string(&cli::findings_json(&prog, &cat, &merged)).unwrap(),
        serde_json::to_string(&cli::findings_json(&prog, &cat, &swapped)).unwrap(),
        "the merge does not depend on the order of the records"
    );

    // a route without a guess that cannot run does not hide the guess of the
    // route that can
    let dead = flow::solve::Finding {
        unreachable_call: true,
        ..mk(1, false, 0, 2)
    };
    let live = flow::solve::Finding {
        guesses: vec![flow::algebra::Guess::Widened],
        ..mk(2, false, 1, 3)
    };
    let both = flow::solve::merge_by_stable_key(&prog, &cat, vec![dead, live]);
    assert_eq!(
        (
            both[0].tier,
            both[0].unreachable_call,
            both[0].alternatives.len()
        ),
        (2, false, 1)
    );

    // a profile that rejects widened_only keeps the key: one route of the
    // record is not widened
    let j = &cli::findings_json(&prog, &cat, &merged)[0];
    // both routes are tier 2: the default view shows tier 1 only, so the
    // record goes to `guessed`
    assert!(
        !cli::profile_keeps(&cat, j, "default"),
        "both routes are tier 2: not in default"
    );
    assert!(
        cli::profile_keeps(&cat, j, "guessed"),
        "the tier-2 record goes to guessed"
    );
    assert!(
        cli::profile_keeps(&cat, j, "all"),
        "the record passes the all profile"
    );
    // tier 2 findings fail a max_tier 1 profile here: both routes are tier 2
    assert!(
        !cli::profile_keeps(&cat, j, "proved"),
        "both routes are tier 2"
    );
}

/// (item 5e) check-routes checks every route of a record, the alternatives
/// included.
#[test]
fn check_routes_checks_the_alternatives_of_a_record() {
    use flow::check;
    let (mut prog, g, src_site, sink_site) = unit_prog();
    let cat = Catalog::parse(CAT, &mut prog).expect("catalog");
    // a good route: the source model hop, the copy step, the sink model hop
    let hops = |step: u32| -> Vec<cli::JHop> {
        vec![
            cli::JHop {
                kind: "model".into(),
                rule_kind: "source".into(),
                rule_index: 0,
                site: Some(src_site),
                fid: g,
                function: "p.F".into(),
                line: 2,
                text: "model source src.Get".into(),
                ..Default::default()
            },
            cli::JHop {
                kind: "step".into(),
                step: Some(step),
                fid: g,
                function: "p.F".into(),
                text: "copy n0 -> n1".into(),
                ..Default::default()
            },
            cli::JHop {
                kind: "model".into(),
                rule_kind: "sink".into(),
                rule_index: 0,
                site: Some(sink_site),
                fid: g,
                function: "p.F".into(),
                line: 4,
                text: "model sink sink.Do".into(),
                ..Default::default()
            },
        ]
    };
    let alt = |route: Vec<cli::JHop>| cli::JAlt {
        tier: 2,
        route,
        guesses: Vec::new(),
        guess_callees: Vec::new(),
        guess_sets: Vec::new(),
        guess_sets_truncated: false,
        guess_set_callees: Vec::new(),
        reached_from_entry: true,
        plain: true,
        value_types: Vec::new(),
        position_ok: true,
        origin_fixed: false,
        unreachable_call: false,
        widened_only: false,
        route_marks: Vec::new(),
    };
    let f = |alternatives: Vec<cli::JAlt>| JFinding {
        source: cli::JSource {
            rule: "src.Get".into(),
            file: "p/f.go".into(),
            line: 2,
            function: "p.F".into(),
        },
        sink: cli::JSink {
            rule: "sink.Do".into(),
            class: "sql".into(),
            file: "p/f.go".into(),
            line: 4,
            function: "p.F".into(),
            arg: 0,
        },
        kinds: vec!["remote".into()],
        meet_function: "p.F".into(),
        tier: 2,
        guesses: Vec::new(),
        guess_callees: Vec::new(),
        guess_sets: Vec::new(),
        guess_sets_truncated: false,
        reached_from_entry: true,
        plain: true,
        value_types: Vec::new(),
        position_ok: true,
        origin_fixed: false,
        unreachable_call: false,
        route_marks: Vec::new(),
        guess_set_callees: Vec::new(),
        sink_callees: vec!["sink.Do".into()],
        widened_only: false,
        covered_by: None,
        also_sources: Vec::new(),
        route: hops(0),
        repo: String::new(),
        key: String::new(),
        alternatives,
    };
    // a good route with no alternative passes
    let ok = f(vec![]);
    let r = check::check_routes(&prog, &cat, &[ok]);
    assert!(
        r.failures.is_empty(),
        "the good route passes: {:?}",
        r.failures
    );
    // a bad alternative is a failure of the record
    let bad = f(vec![alt(hops(99))]);
    let r = check::check_routes(&prog, &cat, &[bad]);
    assert_eq!(r.failures.len(), 1, "a bad alternative fails the record");
    assert!(
        r.failures[0].contains("alternative 0"),
        "the failure names the alternative: {}",
        r.failures[0]
    );
    // a bad primary and a good alternative: the record still fails
    let mut bad_primary = f(vec![alt(hops(0))]);
    bad_primary.route = hops(99);
    let r = check::check_routes(&prog, &cat, &[bad_primary]);
    assert_eq!(r.failures.len(), 1, "a bad primary fails the record");
    assert!(!r.failures[0].contains("alternative"), "{}", r.failures[0]);
}

fn findings_of(path: &str) -> Vec<JFinding> {
    let text = std::fs::read_to_string(path).unwrap();
    let doc = cli::parse_v2_doc(&text).expect("the findings file parses");
    cli::v2_to_v1_findings(&doc).expect("the findings resolve")
}
