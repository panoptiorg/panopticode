//! An interface call without a target. A container builds the object by
//! reflection, so the call graph names no implementation. The live types of
//! the program that implement the interface become the targets. An interface
//! over a library gets the method of the library that the catalog names.

use flow::algebra::MinSets;
use flow::catalog::Catalog;
use flow::cli::{self, JFinding};
use flow::implementers::{add_implementers, Census};
use flow::solve::{add_row_only_candidates, Solver};
use flow::{ir, load, proto};
use prost::Message;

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

#[derive(Default)]
struct T {
    strings: Vec<String>,
    types: Vec<String>,
}
impl T {
    fn s(&mut self, x: &str) -> u32 {
        at(&mut self.strings, x)
    }
    fn t(&mut self, x: &str) -> u32 {
        at(&mut self.types, x)
    }
}
fn at(v: &mut Vec<String>, x: &str) -> u32 {
    if v.is_empty() {
        v.push(String::new());
    }
    if let Some(i) = v.iter().position(|s| s == x) {
        return i as u32;
    }
    v.push(x.to_string());
    v.len() as u32 - 1
}

fn node(kind: proto::NodeKind, index: u32, ty: u32) -> proto::Node {
    proto::Node {
        kind: kind as i32,
        index,
        r#type: ty,
        type_class: proto::TypeClass::TypeString as i32,
        ..Default::default()
    }
}

const P: &str = "x.io/g/r/p";

/// `(*T).Save(text)`: gives the text to the sink.
fn save(t: &mut T, iid: &str, ty: &str) -> proto::FlowFunction {
    let tt = t.t(&format!("*{P}.{ty}"));
    let st = t.t("string");
    proto::FlowFunction {
        iid: iid.into(),
        symbol: t.s(&format!("(*{P}.{ty}).Save")),
        file: t.s("p/f.go"),
        line: 10,
        body: proto::BodyState::BodyAnalysed as i32,
        nodes: vec![
            node(proto::NodeKind::NodeReceiver, 0, tt),
            node(proto::NodeKind::NodeParam, 0, st),
        ],
        sites: vec![proto::Site {
            callee: t.s("sink.Do"),
            args: vec![1],
            line: 11,
            ..Default::default()
        }],
        ..Default::default()
    }
}

/// `NewT()`: makes the type.
fn new(t: &mut T, iid: &str, ty: &str) -> proto::FlowFunction {
    let tt = t.t(&format!("*{P}.{ty}"));
    proto::FlowFunction {
        iid: iid.into(),
        symbol: t.s(&format!("{P}.New{ty}")),
        file: t.s("p/f.go"),
        line: 20,
        body: proto::BodyState::BodyAnalysed as i32,
        nodes: vec![node(proto::NodeKind::NodeLocal, 0, tt)],
        ..Default::default()
    }
}

/// `F` reads the source and calls `Store.Save`; `main` hands the named
/// constructors to a container. `load_too`: the program also calls
/// `Store.Load`, which no type has.
fn program(named: &[&str], load_too: bool) -> proto::FlowPackage {
    let mut t = T::default();
    t.s("");
    t.t("");
    let (st, iface) = (t.t("string"), t.t(&format!("{P}.Store")));
    let stand_in = t.s(&format!("({P}.Store).Save"));
    let load = t.s(&format!("({P}.Store).Load"));
    let mut sites = vec![
        proto::Site {
            callee: t.s("src.Get"),
            results: vec![1],
            line: 3,
            ..Default::default()
        },
        proto::Site {
            dispatch: proto::Dispatch::Interface as i32,
            callee: stand_in,
            has_receiver: true,
            args: vec![0, 1],
            targets: vec![1],
            line: 4,
            ..Default::default()
        },
    ];
    if load_too {
        sites.push(proto::Site {
            dispatch: proto::Dispatch::Interface as i32,
            callee: load,
            has_receiver: true,
            args: vec![0],
            line: 5,
            ..Default::default()
        });
    }
    let f = proto::FlowFunction {
        iid: "f".into(),
        symbol: t.s(&format!("{P}.F")),
        file: t.s("p/f.go"),
        line: 1,
        body: proto::BodyState::BodyAnalysed as i32,
        nodes: vec![
            node(proto::NodeKind::NodeParam, 0, iface),
            node(proto::NodeKind::NodeResult, 0, st),
        ],
        sites,
        ..Default::default()
    };
    let main = proto::FlowFunction {
        iid: "main".into(),
        symbol: t.s(&format!("{P}.main")),
        file: t.s("p/f.go"),
        line: 30,
        body: proto::BodyState::BodyAnalysed as i32,
        nodes: named
            .iter()
            .map(|n| proto::Node {
                kind: proto::NodeKind::NodeFuncRef as i32,
                func: n.to_string(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    };
    // the entry of the program: main starts F
    let mut main = main;
    main.nodes.push(proto::Node {
        kind: proto::NodeKind::NodeFuncRef as i32,
        func: "f".into(),
        ..Default::default()
    });
    let functions = vec![
        f,
        save(&mut t, "real-save", "real"),
        new(&mut t, "new-real", "real"),
        save(&mut t, "mock-save", "MockStore"),
        new(&mut t, "new-mock", "MockStore"),
        main,
    ];
    use proto::FactKind::*;
    let facts = [
        FactTypes,
        FactResultComponents,
        FactStoreLoad,
        FactSame,
        FactClears,
        FactGuards,
        FactConsts,
        FactFuncRefs,
        FactMapKeys,
        FactGlobals,
        FactFunctions,
        FactCallTargets,
        FactEndpoints,
        FactStructPointers,
        FactImplements,
    ];
    proto::FlowPackage {
        manifest: Some(proto::Manifest {
            language: None,
            schema_version: 1,
            frontend: "test".into(),
            frontend_version: "0".into(),
            facts: facts.iter().map(|f| *f as i32).collect(),
        }),
        package: P.into(),
        types: t.types,
        consts: vec![String::new()],
        strings: t.strings,
        callees: vec![
            proto::Callee::default(),
            proto::Callee {
                iid: "stand-in".into(),
                symbol: stand_in,
                receiver_type: 0,
            },
        ],
        functions,
        ..Default::default()
    }
}

fn run(tag: &str, p: proto::FlowPackage, on: bool) -> (Census, Vec<JFinding>) {
    run_with(tag, p, on.then_some((64, 4096)), CAT)
}

fn run_with(
    tag: &str,
    p: proto::FlowPackage,
    limits: Option<(usize, usize)>,
    cat: &str,
) -> (Census, Vec<JFinding>) {
    let d = std::env::temp_dir()
        .join(format!("flow-impl-{tag}-{}", std::process::id()))
        .join("repo-a");
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("p.pb"), p.encode_to_vec()).unwrap();
    let mut prog = load::load(&d).expect("loads");
    let cat = Catalog::parse(cat, &mut ir::Program::new()).expect("catalog");
    let c = limits
        .map(|(most, total)| add_implementers(&mut prog, &cat, most, total))
        .unwrap_or_default();
    let _ = add_row_only_candidates(&mut prog, &cat);
    let mut s = Solver::<MinSets>::new(&prog, &cat);
    s.solve_all();
    let js = cli::findings_json(&prog, &cat, &s.findings());
    let _ = std::fs::remove_dir_all(d.parent().unwrap());
    (c, js)
}

#[test]
fn without_the_step_the_sink_behind_the_interface_is_not_seen() {
    let (_, js) = run("off", program(&["new-real"], false), false);
    assert!(js.is_empty(), "{js:#?}");
}

#[test]
fn one_live_type_is_the_target_and_the_call_is_no_guess() {
    let (c, js) = run("one", program(&["new-real"], false), true);
    assert_eq!((c.sites, c.one, c.several, c.none), (1, 1, 0, 0), "{c:?}");
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "{:#?}", js[0]);
}

#[test]
fn two_live_types_are_two_guesses() {
    let (c, js) = run("two", program(&["new-real", "new-mock"], false), true);
    assert_eq!((c.sites, c.one, c.several), (1, 0, 1), "{c:?}");
    assert!(!js.is_empty() && js.iter().all(|j| j.tier == 2), "{js:#?}");
}

#[test]
fn a_type_that_lacks_a_called_method_is_no_target() {
    let (c, js) = run("lacks", program(&["new-real"], true), true);
    assert_eq!((c.sites, c.none), (2, 2), "{c:?}");
    assert!(js.is_empty(), "{js:#?}");
}

#[test]
fn a_call_that_nothing_reaches_stays_as_it_is() {
    let mut p = program(&["new-real"], false);
    p.functions
        .iter_mut()
        .find(|f| f.iid == "main")
        .unwrap()
        .nodes
        .clear();
    let (c, _) = run("unreached", p, true);
    assert_eq!(c.sites, 0, "{c:?}");
}

/// `F` calls `Db.Query(text)`, an interface of the program; its result is a
/// type of a library, and the catalog has `Query` of this library.
#[test]
fn a_narrow_interface_over_a_library_gets_the_rows_of_the_library() {
    let cat = |lib: &str| {
        format!("{CAT}\n[[neutral]]\ncallee = \"(*{lib}/pool.Pool).Save\"\n[[sink]]\ncallee = \"(*{lib}/pool.Pool).Save\"\narg = 1\nclass = \"sql\"\naccepts = [\"remote\"]\n")
    };
    let mut p = program(&[], false);
    let ty = p.types.len() as u32;
    p.types.push("*lib.io/db/pgx/v5.Rows".into());
    let f = p.functions.iter_mut().find(|f| f.iid == "f").unwrap();
    f.nodes.push(node(proto::NodeKind::NodeResult, 0, ty));
    f.sites[1].results = vec![f.nodes.len() as u32 - 1];
    let (c, js) = run_with(
        "library",
        p.clone(),
        Some((64, 4096)),
        &cat("lib.io/db/pgx/v5"),
    );
    assert_eq!((c.sites, c.library, c.none), (1, 1, 0), "{c:?}");
    assert_eq!(js.len(), 1, "{js:#?}");
    assert_eq!(js[0].tier, 1, "{:#?}", js[0]);
    // another major version is another library
    let (c, _) = run_with("version", p, Some((64, 4096)), &cat("lib.io/db/pgx/v4"));
    assert_eq!((c.library, c.none), (0, 1), "{c:?}");
}

/// Over the number of types for one call, a method still gets its targets
/// when all its calls together stay under the total.
#[test]
fn many_types_are_fine_for_few_calls() {
    let p = || program(&["new-real", "new-mock"], false);
    let (c, js) = run_with("few", p(), Some((1, 2)), CAT);
    assert_eq!((c.several, c.over), (1, 0), "{c:?}");
    assert!(!js.is_empty() && js.iter().all(|j| j.tier == 2), "{js:#?}");
    let (c, js) = run_with("over", p(), Some((1, 1)), CAT);
    assert_eq!((c.several, c.over), (0, 1), "{c:?}");
    assert!(js.is_empty(), "{js:#?}");
}
