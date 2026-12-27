//! The findings file: string tables, a hop table, positional records, compact
//! JSON. The round trip `write` -> `expand-findings` gives back the bytes of
//! version 1; the tables hold each distinct string and hop once; a file with no
//! findings is still the same object; a stress case of many findings over shared
//! routes shows the share of the tables.

use flow::algebra::Guess;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Hop, HopKind};

const CAT: &str = r#"
kinds = ["remote", "sqli"]

[[source]]
callee = "out.src"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "out.sink"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

fn program() -> Program {
    let mut p = Program::new();
    let src = match p.extern_callee("out.src") {
        Callee::Extern(i) => i,
        _ => unreachable!(),
    };
    let sink = match p.extern_callee("out.sink") {
        Callee::Extern(i) => i,
        _ => unreachable!(),
    };
    let main = p.declare("useThing");
    let mut b = FuncBuilder::new(main, "useThing");
    let v = b.local(Class::TypeString);
    b.call(
        Disp::Static,
        vec![Candidate {
            callee: Callee::Extern(src),
            recv_type: 0,
        }],
        false,
        &[v],
        &[Class::TypeString],
    );
    let o = b.local(Class::TypeString);
    b.copy(v, o);
    b.call(
        Disp::Static,
        vec![Candidate {
            callee: Callee::Extern(sink),
            recv_type: 0,
        }],
        false,
        &[o],
        &[],
    );
    b.finish(&mut p);
    p.seal();
    p
}

fn hop(i: usize) -> Hop {
    Hop {
        kind: if i.is_multiple_of(2) {
            HopKind::Step
        } else {
            HopKind::Call
        },
        func: "useThing".into(),
        fid: u32::MAX,
        depth: i as u32,
        text: format!("hop {i}: the value moves on").into(),
        step: Some(i as u32),
        site: Some(7),
        callee: None,
        input: "Param(0)".into(),
        output: "Return(0)".into(),
        path: if i.is_multiple_of(3) {
            format!("p{i}").into()
        } else {
            "".into()
        },
        rule: if i.is_multiple_of(2) {
            None
        } else {
            Some(("remote".into(), 0))
        },
        arg_res: if i.is_multiple_of(2) {
            None
        } else {
            Some((0, 1))
        },
        cut: None,
        cut_pair: None,
    }
}

fn finding(p: &Program, src_callee: u32, n_hops: usize, cls: &str) -> Finding {
    let g = Guess::Untyped(src_callee);
    Finding {
        owner: 0,
        source_rule: 0,
        source_site: p.site_gid(0, 0),
        source_param: 0,
        sink_rule: 0,
        sink_class: cls.into(),
        sink_site: p.site_gid(0, 0),
        sink_arg: 0,
        kinds: 1,
        tier: 2,
        guesses: vec![g],
        guess_sets: vec![vec![g], vec![Guess::Widened]],
        guess_sets_truncated: false,
        reached_from_entry: true,
        plain: true,
        value_types: Vec::new(),
        position_ok: true,
        origin_fixed: false,
        unreachable_call: false,
        widened_only: false,
        covered_by: None,
        also_sources: Vec::new(),
        alternatives: Vec::new(),
        sink_callees: Vec::new(),
        behind_typed: false,
        route_passes: true,
        remote_result: false,
        callback_result: false,
        route: (0..n_hops).map(hop).map(std::rc::Rc::new).collect(),
    }
}

fn assert_no_duplicates(name: &str, v: &[String]) {
    let mut seen = std::collections::HashSet::new();
    for s in v {
        assert!(seen.insert(s), "{name} holds {s:?} twice");
    }
}

#[test]
fn round_trip_and_tables() {
    let dir = std::env::temp_dir();
    let mut p = program();
    let src_callee = match p.extern_callee("out.src") {
        Callee::Extern(i) => i,
        _ => unreachable!(),
    };
    let cat = {
        let mut q = p.clone();
        Catalog::parse(CAT, &mut q).expect("catalog")
    };
    // repeated files, functions and hops: every finding points at the
    // same ones, so the tables hold each once
    let fs = vec![
        finding(&p, src_callee, 6, "sql"),
        finding(&p, src_callee, 6, "sql"),
        finding(&p, src_callee, 9, "sqli"),
    ];

    // (a) round trip: write the version 2 file, expand it, and the bytes
    // are the version 1 array the eager conversion produced.
    let path = dir.join("o2_round_trip.json");
    let path = path.to_str().unwrap().to_string();
    flow::cli::write_findings_json(&path, &p, &cat, &fs).expect("write");
    let text = std::fs::read_to_string(&path).expect("read back");
    assert!(
        text.starts_with(&format!(
            "{{\"format\":\"flow-findings\",\"version\":{},",
            flow::cli::FINDINGS_VERSION
        )),
        "the file is not the compact findings object"
    );
    let doc: flow::cli::V2Doc = serde_json::from_str(&text).expect("parse v2");
    let v1 = flow::cli::v2_to_v1_findings(&doc).expect("expand");
    let mut expanded = serde_json::to_vec_pretty(&v1).expect("serde");
    expanded.push(b'\n');
    let eager = flow::cli::findings_json(&p, &cat, &fs);
    let mut eager_bytes = serde_json::to_vec_pretty(&eager).expect("serde");
    eager_bytes.push(b'\n');
    assert_eq!(
        expanded, eager_bytes,
        "expand-findings is not byte-identical"
    );

    // (b) the tables hold each distinct string once; the field-name
    // headers are the order the reader knows; the route of a finding is
    // a list of indices inside the hop table.
    assert_no_duplicates("files", &doc.files);
    assert_no_duplicates("functions", &doc.functions);
    assert_no_duplicates("strings", &doc.strings);
    assert_eq!(doc.files.len(), 1, "one distinct file");
    assert_eq!(
        doc.functions.len(),
        1,
        "the function and the meet function coincide"
    );
    assert_eq!(doc.hop_fields, flow::cli::HOP_FIELDS.to_vec());
    assert_eq!(doc.finding_fields, flow::cli::FINDING_FIELDS.to_vec());
    assert_eq!(doc.source_fields, flow::cli::SOURCE_FIELDS.to_vec());
    assert_eq!(doc.sink_fields, flow::cli::SINK_FIELDS.to_vec());
    // the routes of the first two findings coincide, the third is longer:
    // 9 distinct hops of 21 hop instances
    assert_eq!(
        doc.hops.len(),
        9,
        "the hop table holds each distinct hop once"
    );
    for f in &doc.findings {
        assert!((f.0 .1 as usize) < doc.files.len(), "source file index");
        assert!(
            (f.0 .3 as usize) < doc.functions.len(),
            "source function index"
        );
        assert!((f.3 as usize) < doc.functions.len(), "meet_function index");
        for i in &f.11 {
            assert!((*i as usize) < doc.hops.len(), "route hop index");
        }
    }
    // the two same-route findings share every hop index
    assert_eq!(doc.findings[0].11, doc.findings[1].11);

    // (c) the expanded findings hold the same values as the eager form
    for (a, b) in v1.iter().zip(eager.iter()) {
        assert_eq!(a, b, "the expanded finding differs");
    }
}

#[test]
fn zero_findings() {
    let dir = std::env::temp_dir();
    let p = program();
    let cat = {
        let mut q = p.clone();
        Catalog::parse(CAT, &mut q).expect("catalog")
    };
    let path = dir.join("o2_zero.json");
    let path = path.to_str().unwrap().to_string();
    flow::cli::write_findings_json(&path, &p, &cat, &[]).expect("write");
    let text = std::fs::read_to_string(&path).expect("read back");
    let doc: flow::cli::V2Doc = serde_json::from_str(&text).expect("parse v2");
    assert!(doc.files.is_empty());
    assert!(doc.functions.is_empty());
    assert!(doc.strings.is_empty());
    assert!(doc.hops.is_empty());
    assert!(doc.findings.is_empty());
    // the expanded form of no findings is the empty array
    let v1 = flow::cli::v2_to_v1_findings(&doc).expect("expand");
    let mut expanded = serde_json::to_vec_pretty(&v1).expect("serde");
    expanded.push(b'\n');
    assert_eq!(expanded, b"[]\n");
}

/// Many findings whose routes are drawn
/// from a small pool of distinct hops. In version 1 every finding writes
/// its 40 hops in full; in version 2 it writes 40 indices, and the 300
/// distinct hops stand once in the hop table.
#[test]
fn shared_routes_stress() {
    let dir = std::env::temp_dir();
    let mut p = program();
    let src_callee = match p.extern_callee("out.src") {
        Callee::Extern(i) => i,
        _ => unreachable!(),
    };
    let cat = {
        let mut q = p.clone();
        Catalog::parse(CAT, &mut q).expect("catalog")
    };

    // 300 distinct hops: distinct texts, steps, depths, paths and rules
    let pool: Vec<Hop> = (0..300)
        .map(|k| Hop {
            kind: if k % 2 == 0 {
                HopKind::Step
            } else {
                HopKind::Call
            },
            func: "useThing".into(),
            fid: u32::MAX,
            depth: k as u32,
            text: format!("hop {k}: the value moves through position {k}").into(),
            step: Some(k as u32),
            site: Some(k as u32),
            callee: None,
            input: "Param(0)".into(),
            output: "Return(0)".into(),
            path: if k % 3 == 0 {
                format!("p{k}").into()
            } else {
                "".into()
            },
            rule: if k % 2 == 0 {
                None
            } else {
                Some(("remote".into(), (k % 4) as u32))
            },
            arg_res: if k % 2 == 0 {
                None
            } else {
                Some(((k % 3) as u32, (k % 5) as u32))
            },
            cut: None,
            cut_pair: None,
        })
        .collect();

    // 5,000 findings, 40 hops each, drawn deterministically from the pool
    let fs: Vec<Finding> = (0..5_000)
        .map(|j| {
            let g = Guess::Untyped(src_callee);
            Finding {
                owner: 0,
                source_rule: 0,
                source_site: p.site_gid(0, 0),
                source_param: 0,
                sink_rule: 0,
                sink_class: "sql".into(),
                sink_site: p.site_gid(0, 0),
                sink_arg: 0,
                kinds: 1,
                tier: 2,
                guesses: vec![g],
                guess_sets: vec![vec![g]],
                guess_sets_truncated: false,
                reached_from_entry: true,
                plain: true,
                value_types: Vec::new(),
                position_ok: true,
                origin_fixed: false,
                unreachable_call: false,
                widened_only: false,
                covered_by: None,
                also_sources: Vec::new(),
                alternatives: Vec::new(),
                sink_callees: Vec::new(),
                behind_typed: false,
                route_passes: true,
                remote_result: false,
                callback_result: false,
                route: (0..40)
                    .map(|i| std::rc::Rc::new(pool[(7 * j + 13 * i) % 300].clone()))
                    .collect(),
            }
        })
        .collect();

    // v1 bytes: the eager conversion as one pretty array
    let eager = flow::cli::findings_json(&p, &cat, &fs);
    let mut v1 = serde_json::to_vec_pretty(&eager).expect("serde");
    v1.push(b'\n');

    // v2 bytes: the compact file with the tables
    let path = dir.join("o2_stress.json");
    let path = path.to_str().unwrap().to_string();
    let (_ser, _file, v2, _peak) =
        flow::cli::write_findings_json(&path, &p, &cat, &fs).expect("write");

    let ratio = v1.len() as f64 / v2 as f64;
    let doc: flow::cli::V2Doc =
        serde_json::from_str(&std::fs::read_to_string(&path).expect("read back")).expect("parse");
    eprintln!(
        "stress: v1={} v2={v2} ratio={ratio:.1} hops_distinct={} (of {} instances) \
         files={} functions={} strings={}",
        v1.len(),
        doc.hops.len(),
        5_000 * 40,
        doc.files.len(),
        doc.functions.len(),
        doc.strings.len()
    );
    assert_eq!(doc.hops.len(), 300, "each pool hop stands once");
    assert!(ratio >= 5.0, "the shared-route ratio {ratio:.1} is under 5");

    // the stress file still expands to the version 1 bytes
    let v1_back = flow::cli::v2_to_v1_findings(&doc).expect("expand");
    let mut expanded = serde_json::to_vec_pretty(&v1_back).expect("serde");
    expanded.push(b'\n');
    assert_eq!(expanded, v1, "the stress file does not expand to v1");
}
