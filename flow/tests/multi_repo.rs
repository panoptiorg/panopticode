//! Several Flow IR repositories in one run.
//!
//! - one `--flow-ir` dir is one repo, and the repo id comes from the dir;
//! - several dirs load into one program: two repos that collide on a
//!   function iid stay apart, and a function of repo A never gets repo B's
//!   body;
//! - the finding key is stable across runs: no run-local index, the repo id
//!   is part of it; two repos with no call between them loaded together give
//!   the union of the two single runs, and the dir order changes nothing;
//! - readers accept the findings files of the writer before the repo id and
//!   key fields.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::solve::Solver;
use flow::{cli, ir, load, proto};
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
"#;

/// One package whose `p.F` calls `src.Get` and passes the result (or a
/// constant) to `sink.Do`. `pad` shifts the string table so two packages
/// name the same symbol with different indexes.
fn pkg(flows: bool, pad: usize) -> proto::FlowPackage {
    let mut t = Tables {
        strings: vec![String::new()],
    };
    for _ in 0..pad {
        t.s("padding that shifts the indexes");
    }
    let src = t.s("src.Get");
    let sink = t.s("sink.Do");
    let symbol = t.s("p.F");
    let file = t.s("p/f.go");
    // node 0: the result of the source call; node 1: a constant
    let nodes = vec![
        proto::Node {
            kind: proto::NodeKind::NodeResult as i32,
            index: 0,
            site: 0,
            type_class: proto::TypeClass::TypeString as i32,
            ..Default::default()
        },
        proto::Node {
            kind: proto::NodeKind::NodeConst as i32,
            const_text: 1,
            type_class: proto::TypeClass::TypeString as i32,
            ..Default::default()
        },
    ];
    let sites = vec![
        proto::Site {
            callee: src,
            results: vec![0],
            line: 3,
            ..Default::default()
        },
        proto::Site {
            callee: sink,
            args: vec![if flows { 0 } else { 1 }],
            line: 4,
            ..Default::default()
        },
    ];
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
                proto::FactKind::FactImplements as i32,
            ],
        }),
        package: "p".into(),
        types: vec![String::new()],
        consts: vec![String::new(), "k".into()],
        strings: t.strings,
        functions: vec![proto::FlowFunction {
            iid: "f1".into(),
            symbol,
            file,
            line: 1,
            body: proto::BodyState::BodyAnalysed as i32,
            nodes,
            sites,
            ..Default::default()
        }],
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

/// A directory whose base name is the repo id, with one package in it.
fn repo(tag: &str, name: &str, p: proto::FlowPackage) -> PathBuf {
    let d = std::env::temp_dir()
        .join(format!("flow-xrepo-{tag}-{}", std::process::id()))
        .join(name);
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("p.pb"), p.encode_to_vec()).unwrap();
    d
}

fn solve(prog: &ir::Program) -> Vec<JFinding> {
    let mut empty = ir::Program::new();
    let cat = Catalog::parse(CAT, &mut empty).expect("catalog");
    let mut s = Solver::<MinSets>::new(prog, &cat);
    s.solve_all();
    let mut js = cli::findings_json(prog, &cat, &s.findings());
    js.sort_by(|a, b| a.key.cmp(&b.key));
    js
}

/// The fields of a finding that do not depend on the run (the route text
/// embeds run-local table indexes, so it is not compared across runs), as
/// one JSON string.
fn stable(f: &JFinding) -> String {
    serde_json::to_string(&(
        &f.key,
        &f.repo,
        &f.source,
        &f.sink,
        &f.kinds,
        &f.meet_function,
        f.tier,
        &f.guesses,
        &f.sink_callees,
        f.plain,
        &f.value_types,
        f.position_ok,
        f.origin_fixed,
        f.reached_from_entry,
    ))
    .unwrap()
}

fn cat_file(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("flow-xrepo-{tag}-{}", std::process::id()));
    std::fs::create_dir_all(&d).unwrap();
    let p = d.join("cat.toml");
    std::fs::write(&p, CAT).unwrap();
    p
}

/// Two repos with no call between them, loaded together, give the union
/// of the two single runs; the keys are the single-run keys (the repo id is
/// part of the key and the dir keeps its name).
#[test]
fn two_repos_without_calls_load_to_the_union_of_the_single_runs() {
    let a = repo("a", "repo-a", pkg(true, 0));
    let b = repo("b", "repo-b", pkg(true, 5));
    let pa = load::load(&a).expect("repo a loads");
    let pb = load::load(&b).expect("repo b loads");
    let pj = load::load_repos(&[("repo-a".into(), a.clone()), ("repo-b".into(), b.clone())])
        .expect("both repos load");

    let fa = solve(&pa);
    let fb = solve(&pb);
    let fj = solve(&pj);
    assert_eq!(fa.len(), 1, "{fa:#?}");
    assert_eq!(fb.len(), 1, "{fb:#?}");
    assert_eq!(fj.len(), 2, "{fj:#?}");

    // every single run finding is in the joint run, under the same key
    for single in [&fa, &fb] {
        for f in single {
            let hit = fj.iter().find(|g| g.key == f.key);
            assert!(
                hit.is_some(),
                "key {} of a single run is in the joint run",
                f.key
            );
            assert_eq!(
                stable(hit.unwrap()),
                stable(f),
                "the joint finding of key {} equals the single-run finding",
                f.key
            );
        }
    }
    // and the key carries the repo id
    for f in &fj {
        assert!(f.key.starts_with(&f.repo), "{} vs {}", f.key, f.repo);
    }
    let repos: Vec<&str> = fj.iter().map(|f| f.repo.as_str()).collect();
    assert!(
        repos.contains(&"repo-a") && repos.contains(&"repo-b"),
        "{repos:?}"
    );
    // the two single-run keys differ (the repo id is part of the key)
    assert_ne!(fa[0].key, fb[0].key);
    for d in [&a, &b] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// The same inputs with the dirs in the other order: the same key set
/// and the same findings.
#[test]
fn the_dir_order_changes_nothing() {
    let a = repo("ord-a", "repo-a", pkg(true, 0));
    let b = repo("ord-b", "repo-b", pkg(true, 5));
    let p1 = load::load_repos(&[("repo-a".into(), a.clone()), ("repo-b".into(), b.clone())])
        .expect("loads");
    let p2 = load::load_repos(&[("repo-b".into(), b.clone()), ("repo-a".into(), a.clone())])
        .expect("loads");
    let f1 = solve(&p1);
    let f2 = solve(&p2);
    assert_eq!(f1, f2, "the findings do not depend on the dir order");
    for d in [&a, &b] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// Two repos that both define a function with the same symbol and iid
/// keep their own bodies: the findings say which repo each one came from.
#[test]
fn two_repos_with_the_same_function_symbol_and_iid_keep_their_own_bodies() {
    let a = repo("col-a", "repo-a", pkg(true, 0));
    let b = repo("col-b", "repo-b", pkg(false, 0));
    let pj = load::load_repos(&[("repo-a".into(), a.clone()), ("repo-b".into(), b.clone())])
        .expect("loads");
    assert_eq!(pj.funcs.len(), 2, "the two functions are distinct: {pj:#?}");
    assert_ne!(pj.funcs[0].iid, pj.funcs[1].iid, "the iids stay apart");
    let fa = load::load(&a).unwrap();
    let fb = load::load(&b).unwrap();
    let only_a = solve(&fa);
    let only_b = solve(&fb);
    let joint = solve(&pj);
    assert_eq!(only_a.len(), 1, "{only_a:#?}");
    assert_eq!(only_b.len(), 0, "{only_b:#?}");
    assert_eq!(joint.len(), 1, "{joint:#?}");
    assert_eq!(joint[0].repo, "repo-a", "the finding comes from repo a");
    assert_eq!(stable(&joint[0]), stable(&only_a[0]));

    // the other way round: repo b's body now flows
    let a2 = repo("col-a2", "repo-a", pkg(false, 0));
    let b2 = repo("col-b2", "repo-b", pkg(true, 0));
    let pj2 =
        load::load_repos(&[("repo-a".into(), a2.clone()), ("repo-b".into(), b2.clone())]).unwrap();
    let joint2 = solve(&pj2);
    assert_eq!(joint2.len(), 1, "{joint2:#?}");
    assert_eq!(joint2[0].repo, "repo-b", "the finding comes from repo b");
    for d in [&a, &b, &a2, &b2] {
        let _ = std::fs::remove_dir_all(d);
    }
}

/// The repo id comes from the dir: the base name, or the `repo-id` file
/// when the dir states one.
#[test]
fn the_repo_id_comes_from_the_dir() {
    let a = repo("id-a", "tmp-name-1234", pkg(true, 0));
    let p = load::load(&a).unwrap();
    let f = solve(&p);
    assert_eq!(f[0].repo, "tmp-name-1234", "{f:#?}");
    std::fs::write(a.join("repo-id"), "canonical-name\n").unwrap();
    let p = load::load(&a).unwrap();
    let f = solve(&p);
    assert_eq!(f[0].repo, "canonical-name", "{f:#?}");
    // an empty repo-id file is refused
    std::fs::write(a.join("repo-id"), "   \n").unwrap();
    assert!(load::load(&a).is_err(), "an empty repo-id file is an error");
    let _ = std::fs::remove_dir_all(&a);
}

/// Two dirs that claim the same repo id are refused; the same dir twice is
/// loaded once.
#[test]
fn duplicate_repo_ids_are_refused_and_a_repeated_dir_is_loaded_once() {
    let a = repo("dup-a", "repo-a", pkg(true, 0));
    let b = repo("dup-b", "repo-a", pkg(true, 5));
    let e = load::load_repos(&[("repo-a".into(), a.clone()), ("repo-a".into(), b.clone())])
        .unwrap_err()
        .to_string();
    assert!(e.contains("repo-a"), "{e}");
    let p = load::load_repos(&[("repo-a".into(), a.clone()), ("repo-a".into(), a.clone())])
        .expect("the same dir twice is one repo");
    assert_eq!(p.funcs.len(), 1, "{p:#?}");
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
}

/// The CLI takes `--flow-ir` more than once and writes the repo id and the
/// key into the findings; a findings file of the writer before the two
/// fields still reads (check-routes and select).
#[test]
fn the_cli_joins_dirs_and_reads_the_files_of_the_writer_before_the_new_fields() {
    let a = repo("cli-a", "repo-a", pkg(true, 0));
    let b = repo("cli-b", "repo-b", pkg(true, 5));
    let cat = cat_file("cli");
    let out = std::env::temp_dir().join(format!("flow-xrepo-cli-out-{}.json", std::process::id()));
    let out = out.to_str().unwrap().to_string();
    let cat_s = cat.to_str().unwrap().to_string();
    let rc = cli::run(vec![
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
        out.clone(),
    ]);
    assert_eq!(rc, 0, "the run exits 0");
    let text = std::fs::read_to_string(&out).unwrap();
    let doc: cli::V2Doc = serde_json::from_str(&text).unwrap();
    assert_eq!(doc.findings.len(), 2, "{doc:#?}");
    for f in &doc.findings {
        let repo = doc.strings[f.20 as usize].clone();
        let key = doc.strings[f.21 as usize].clone();
        assert!(!repo.is_empty() && key.starts_with(&repo), "{repo} {key}");
    }
    // a file without the two fields (the writer before them) reads: the
    // records are padded, select and check-routes work on it
    let mut old = serde_json::from_str::<serde_json::Value>(&text).unwrap();
    old["finding_fields"].as_array_mut().unwrap().truncate(20);
    for f in old["findings"].as_array_mut().unwrap() {
        f.as_array_mut().unwrap().truncate(20);
    }
    let old_path =
        std::env::temp_dir().join(format!("flow-xrepo-cli-old-{}.json", std::process::id()));
    std::fs::write(&old_path, serde_json::to_string_pretty(&old).unwrap()).unwrap();
    let sel = std::env::temp_dir().join(format!("flow-xrepo-cli-sel-{}.json", std::process::id()));
    let rc = cli::run(vec![
        "select".into(),
        "--in".into(),
        old_path.to_str().unwrap().into(),
        "--profile".into(),
        "default".into(),
        "--catalog".into(),
        cat_s.clone(),
        "--out".into(),
        sel.to_str().unwrap().into(),
    ]);
    assert_eq!(rc, 0, "select reads the old file");
    let sel_text = std::fs::read_to_string(&sel).unwrap();
    let doc: cli::V2Doc = serde_json::from_str(&sel_text).unwrap();
    assert_eq!(doc.finding_fields.len(), 25, "{doc:#?}");
    for f in &doc.findings {
        assert_eq!(
            doc.strings[f.20 as usize], "",
            "the repo of an old file is empty"
        );
        assert_eq!(
            doc.strings[f.21 as usize], "",
            "the key of an old file is empty"
        );
    }
    let rc = cli::run(vec![
        "check-routes".into(),
        "--flow-ir".into(),
        a.to_str().unwrap().into(),
        "--flow-ir".into(),
        b.to_str().unwrap().into(),
        "--catalog".into(),
        cat_s,
        "--findings".into(),
        old_path.to_str().unwrap().into(),
    ]);
    assert_eq!(rc, 0, "check-routes reads the old file");
    for p in [PathBuf::from(&out), old_path, sel] {
        let _ = std::fs::remove_file(p);
    }
    let _ = std::fs::remove_dir_all(&a);
    let _ = std::fs::remove_dir_all(&b);
    let _ = std::fs::remove_dir_all(cat.parent().unwrap());
}

/// Closed dispatch is relative to each repo's mains (`Site.closed`,
/// FACT_CLOSED_DISPATCH): one package loaded from two repos, its dispatch
/// site closed in repo A and open in repo B, both with empty targets. Repo
/// A: the site has no candidate and makes no finding. Repo B: the extern
/// fallback stands and its finding stays. Each repo keeps its own
/// body and its own site bit.
#[test]
fn the_closed_dispatch_of_one_repo_leaves_the_other_whole() {
    const CAT: &str = r#"
kinds = ["t"]

[[source]]
endpoint = "graphql"
kind = "t"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["t"]
"#;
    let facts: Vec<i32> = (1..=15).chain([26]).collect();
    let strings = vec![
        String::new(),
        "p.main".into(),
        "p/m.go".into(),
        "mid.Step".into(),
        "sink.Do".into(),
        "graphql".into(),
    ];
    let mk = |closed: bool| {
        let mut f = proto::FlowFunction {
            iid: "0a".into(),
            symbol: 1,
            file: 2,
            line: 1,
            body: proto::BodyState::BodyAnalysed as i32,
            ..Default::default()
        };
        // node 0: the entry parameter (the source), node 1: the result of
        // the dispatch site, node 2: the local the sink reads
        f.nodes.push(proto::Node {
            kind: proto::NodeKind::NodeParam as i32,
            index: 0,
            ..Default::default()
        });
        f.nodes.push(proto::Node::default());
        f.nodes.push(proto::Node::default());
        f.endpoints.push(proto::Endpoint {
            kind: 5, // "graphql"
            params: vec![0],
            ..Default::default()
        });
        f.sites.push(proto::Site {
            cgf_site: 0,
            kind: proto::SiteKind::SiteCall as i32,
            dispatch: proto::Dispatch::Static as i32,
            callee: 3, // "mid.Step": the extern fallback of an open site
            args: vec![0],
            results: vec![1],
            closed,
            ..Default::default()
        });
        f.steps.push(proto::Step {
            from: 1,
            to: 2,
            op: proto::Op::Copy as i32,
            ..Default::default()
        });
        f.sites.push(proto::Site {
            cgf_site: 1,
            kind: proto::SiteKind::SiteCall as i32,
            dispatch: proto::Dispatch::Static as i32,
            callee: 4, // "sink.Do"
            args: vec![2],
            ..Default::default()
        });
        proto::FlowPackage {
            manifest: Some(proto::Manifest {
                language: None,
                schema_version: 1,
                frontend: "test".into(),
                frontend_version: "0".into(),
                facts: facts.clone(),
            }),
            package: "p".into(),
            types: vec![String::new()],
            consts: vec![String::new()],
            strings: strings.clone(),
            functions: vec![f],
            ..Default::default()
        }
    };
    let a = repo("xrepo-closed-a", "repo-a", mk(true));
    let b = repo("xrepo-closed-b", "repo-b", mk(false));
    let p = load::load_repos(&[
        ("repo-a".to_string(), a.clone()),
        ("repo-b".to_string(), b.clone()),
    ])
    .expect("loads");
    assert_eq!(p.funcs.len(), 2, "each repo keeps its own function");
    // the sites: repo A closed with no targets — no candidate; repo B open
    // with no targets — the extern fallback by symbol
    let (fa, fb) = if p.repo_name(p.funcs[0].repo) == "repo-a" {
        (&p.funcs[0], &p.funcs[1])
    } else {
        (&p.funcs[1], &p.funcs[0])
    };
    assert!(
        fa.sites[0].candidates.is_empty(),
        "the closed site of repo A has no candidate: {fa:#?}"
    );
    assert_eq!(
        fb.sites[0].candidates.len(),
        1,
        "the open site of repo B keeps the extern fallback: {fb:#?}"
    );
    // the finding: only repo B has one, and each repo keeps its own body
    let mut empty = ir::Program::new();
    let cat = Catalog::parse(CAT, &mut empty).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let js = cli::findings_json(&p, &cat, &s.findings());
    assert_eq!(js.len(), 1, "only repo B finds: {js:#?}");
    assert_eq!(js[0].repo, "repo-b", "{js:#?}");
    assert_eq!(js[0].meet_function, "p.main", "{js:#?}");
    let rep = flow::check::check_routes(&p, &cat, &js);
    assert!(rep.failures.is_empty(), "routes: {:?}", rep.failures);
    assert!(rep.mark_mismatches.is_empty(), "{:#?}", rep.mark_mismatches);
    for p in [a, b] {
        let _ = std::fs::remove_dir_all(p.parent().unwrap());
    }
}
