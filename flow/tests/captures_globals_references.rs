//! Mechanisms on hand-built Flow IR: captured variables,
//! global variables, writes into loaded references, catalog field names,
//! the reference rule of `ArgOut`, and the checks of the loader.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto;
use flow::solve::{Finding, Solver};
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

const S: Class = Class::TypeString;

fn source(b: &mut FuncBuilder, p: &mut Program) -> NodeId {
    let c = p.extern_callee("src.Get");
    b.call(Disp::Static, static_call(c), false, &[], &[S]).1[0]
}

fn sink(b: &mut FuncBuilder, p: &mut Program, n: NodeId) {
    let c = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(c), false, &[n], &[]);
}

fn solve(mut prog: Program) -> (Vec<Finding>, Vec<(String, Vec<String>)>) {
    prog.seal();
    let cat = Catalog::parse(CAT, &mut prog).expect("catalog");
    let mut s = Solver::<MinSets>::new(&prog, &cat);
    s.solve_all();
    let rows = prog
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| {
            let r = s.summaries[i]
                .as_ref()
                .map(|x| {
                    x.rows
                        .iter()
                        .map(|r| format!("{:?} -> {:?}", r.in_port, r.out_port))
                        .collect()
                })
                .unwrap_or_default();
            (f.name.clone(), r)
        })
        .collect();
    (s.findings(), rows)
}

// ---- a variable that a closure captures by reference ----

/// `cell` holds the variable; the closure stores its argument into it
/// through the captured pointer; `main` reads the variable after the call.
fn capture_by_reference(passes_source: bool) -> Vec<Finding> {
    let mut p = Program::new();
    let lam = p.declare("lambda");
    let mut lb = FuncBuilder::new(lam, "lambda");
    let v = lb.param(0, S);
    let c = lb.capture_param(1, 0, Class::TypePointer);
    lb.store(v, Content::deref(), c);
    lb.finish(&mut p);
    let main = p.declare("main");
    let mut m = FuncBuilder::new(main, "main");
    let cell = m.local(Class::TypePointer);
    let fr = m.func_ref(lam);
    m.store(cell, Content::capture(0), fr);
    let arg = if passes_source {
        source(&mut m, &mut p)
    } else {
        m.constant(&mut p, "c", S)
    };
    m.call_value(fr, &[arg], &[]);
    let x = m.local(S);
    m.load(cell, Content::deref(), x);
    sink(&mut m, &mut p, x);
    m.finish(&mut p);
    solve(p).0
}

#[test]
fn capture_by_reference_true() {
    let f = capture_by_reference(true);
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1);
}

#[test]
fn capture_by_reference_false() {
    assert!(capture_by_reference(false).is_empty());
}

// ---- global variables ----

/// `set` writes a global, `show` reads a global; no function calls both.
fn globals(same: bool) -> Vec<Finding> {
    let mut p = Program::new();
    let set = p.declare("set");
    let mut sb = FuncBuilder::new(set, "set");
    let v = source(&mut sb, &mut p);
    let g = sb.global(&mut p, "pkg.g", Class::TypePointer);
    sb.store(v, Content::deref(), g);
    sb.finish(&mut p);
    let show = p.declare("show");
    let mut hb = FuncBuilder::new(show, "show");
    let g2 = hb.global(
        &mut p,
        if same { "pkg.g" } else { "pkg.h" },
        Class::TypePointer,
    );
    let x = hb.local(S);
    hb.load(g2, Content::deref(), x);
    sink(&mut hb, &mut p, x);
    hb.finish(&mut p);
    solve(p).0
}

#[test]
fn global_written_in_one_function_and_read_in_another_true() {
    let f = globals(true);
    assert_eq!(f.len(), 1, "{f:#?}");
    let text = f[0].route_text();
    assert!(text.contains("global pkg.g"), "{text}");
    assert!(text.contains("set:") && text.contains("show:"), "{text}");
}

#[test]
fn global_written_in_one_function_and_read_in_another_false() {
    assert!(globals(false).is_empty());
}

// ---- a write into a loaded reference ----

/// `y = x.items` (a map), `y[k] = src`, then `z = x.items`, read `z[k]`
/// or, in the FALSE case, `x.other`.
fn write_into_loaded_map(reads_items: bool) -> Vec<Finding> {
    let mut p = Program::new();
    let items = p.field("items");
    let other = p.field("other");
    let main = p.declare("main");
    let mut m = FuncBuilder::new(main, "main");
    let x = m.local(Class::TypeStruct);
    let y = m.local(Class::TypeMap);
    m.load(x, items, y);
    let v = source(&mut m, &mut p);
    m.store(v, Content::map_value(), y);
    let z = m.local(Class::TypeMap);
    m.load(x, if reads_items { items } else { other }, z);
    let w = m.local(S);
    m.load(z, Content::map_value(), w);
    sink(&mut m, &mut p, w);
    m.finish(&mut p);
    solve(p).0
}

#[test]
fn write_into_loaded_map_true() {
    let f = write_into_loaded_map(true);
    assert_eq!(f.len(), 1);
    assert!(
        f[0].route_text().contains("write back"),
        "{}",
        f[0].route_text()
    );
}

#[test]
fn write_into_loaded_map_false() {
    assert!(write_into_loaded_map(false).is_empty());
}

/// A string loaded from a field is a copy: a write into it does not go back.
#[test]
fn write_into_loaded_string_does_not_go_back() {
    let mut p = Program::new();
    let name = p.field("name");
    let main = p.declare("main");
    let mut m = FuncBuilder::new(main, "main");
    let x = m.local(Class::TypeStruct);
    let y = m.local(S);
    m.load(x, name, y);
    let v = source(&mut m, &mut p);
    let c = m.local(S);
    m.copy(v, c);
    // a store into a string node is not a content write that returns
    m.store(v, Content::element(), y);
    let z = m.local(S);
    m.load(x, name, z);
    sink(&mut m, &mut p, z);
    m.finish(&mut p);
    assert!(solve(p).0.is_empty());
}

// ---- ArgOut: which parameters the caller sees written ----

fn arg_out_rows(class: Class) -> Vec<String> {
    let mut p = Program::new();
    let f = p.declare("f");
    let mut b = FuncBuilder::new(f, "f");
    let target = b.param(0, class);
    let v = b.param(1, S);
    b.store(v, Content::deref(), target);
    b.finish(&mut p);
    let rows = solve(p).1;
    rows.into_iter().find(|(n, _)| n == "f").unwrap().1
}

#[test]
fn arg_out_for_reference_classes_true() {
    for c in [
        Class::TypePointer,
        Class::TypeCollection,
        Class::TypeMap,
        Class::TypeStruct,
    ] {
        let rows = arg_out_rows(c);
        assert!(
            rows.iter().any(|r| r.contains("ArgOut(0)")),
            "{c:?}: {rows:?}"
        );
    }
}

#[test]
fn arg_out_for_value_classes_false() {
    for c in [Class::TypeString, Class::TypeNumber, Class::TypeBool] {
        let rows = arg_out_rows(c);
        assert!(
            !rows.iter().any(|r| r.contains("ArgOut(0)")),
            "{c:?}: {rows:?}"
        );
    }
}

// ---- catalog: field names from the field table ----

#[test]
fn catalog_field_names_use_the_owner_and_the_wire() {
    let mut p = Program::new();
    let a = p.field_def("a.T", "Name", "json:name");
    let b = p.field_def("b.U", "Name", "pb:2");
    assert_ne!(a, b);
    // the same (owner, name) is one field
    assert_eq!(a, p.field_def("a.T", "Name", ""));
    // a bare name that two types share is an error that names both
    let text = |path: &str| {
        format!(
            "kinds = [\"r\"]\n[[sink]]\ncallee = \"x.F\"\narg = 0\npath = \"{path}\"\nclass = \"c\"\naccepts = [\"r\"]\n"
        )
    };
    let err = Catalog::parse(&text("Name"), &mut p).unwrap_err();
    assert!(
        err.contains("ambiguous") && err.contains("a.T#Name") && err.contains("b.U#Name"),
        "{err}"
    );
    let ok = Catalog::parse(&text("<b.U#Name>"), &mut p).unwrap();
    assert_eq!(ok.sinks[0].path.items(), &[b]);
    let w = Catalog::parse(&text("<@json:name>"), &mut p).unwrap();
    assert_eq!(w.sinks[0].path.items(), &[a]);
    // a field that no code has is a new field and matches nothing
    let n = Catalog::parse(&text("<a.T#Missing>"), &mut p).unwrap();
    assert!(n.sinks[0].path.items()[0] != a && n.sinks[0].path.items()[0] != b);
    // a bare name that one type has
    let only = p.field_def("c.V", "Unique", "");
    let o = Catalog::parse(&text("Unique"), &mut p).unwrap();
    assert_eq!(o.sinks[0].path.items(), &[only]);
}

// ---- the loader ----

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flow-captures-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn all_facts() -> Vec<i32> {
    (1..=15).collect()
}

fn manifest(facts: Vec<i32>) -> proto::Manifest {
    proto::Manifest {
        language: None,
        schema_version: 1,
        frontend: "test".into(),
        frontend_version: "0".into(),
        facts,
    }
}

/// The string table and the callee table of a package under construction.
#[derive(Default)]
struct Tables {
    strings: Vec<String>,
    callees: Vec<proto::Callee>,
}

impl Tables {
    fn new() -> Tables {
        Tables {
            strings: vec![String::new()],
            callees: vec![proto::Callee::default()],
        }
    }
    fn s(&mut self, text: &str) -> u32 {
        if let Some(i) = self.strings.iter().position(|x| x == text) {
            return i as u32;
        }
        self.strings.push(text.to_string());
        (self.strings.len() - 1) as u32
    }
    fn callee(&mut self, iid: &str, symbol: &str, receiver_type: u32) -> u32 {
        let symbol = self.s(symbol);
        self.callees.push(proto::Callee {
            iid: iid.into(),
            symbol,
            receiver_type,
        });
        (self.callees.len() - 1) as u32
    }
    fn function(&mut self, iid: &str, symbol: &str, body: proto::BodyState) -> proto::FlowFunction {
        proto::FlowFunction {
            iid: iid.into(),
            symbol: self.s(symbol),
            body: body as i32,
            ..Default::default()
        }
    }
}

/// Write one package and load it.
fn load_package(tag: &str, pkg: proto::FlowPackage) -> Result<Program, String> {
    let d = temp_dir(tag);
    std::fs::create_dir_all(&d).unwrap();
    std::fs::write(d.join("p.pb"), pkg.encode_to_vec()).unwrap();
    let r = flow::load::load(&d).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    r
}

fn package(facts: Vec<i32>, t: Tables, fs: Vec<proto::FlowFunction>) -> proto::FlowPackage {
    proto::FlowPackage {
        manifest: Some(manifest(facts)),
        package: "p".into(),
        types: vec![String::new()],
        consts: vec![String::new()],
        strings: t.strings,
        callees: t.callees,
        functions: fs,
        ..Default::default()
    }
}

#[test]
fn loader_reads_a_package_and_keeps_body_none() {
    let mut t = Tables::new();
    let mut f = t.function("0a", "p.F", proto::BodyState::BodyNone);
    f.file = t.s("p/f.go");
    f.line = 7;
    f.nodes.push(proto::Node::default());
    let prog = load_package("ok", package(all_facts(), t, vec![f])).unwrap();
    assert_eq!(prog.funcs.len(), 1);
    assert_eq!(prog.funcs[0].name, "p.F");
    assert_eq!(prog.funcs[0].file, "p/f.go");
    assert_eq!(prog.funcs[0].line, 7);
    assert!(!prog.funcs[0].has_body());
}

/// FACT_UNUSED_ARGS is a known fact: a package that states it and carries
/// an unused_args table loads, and the table changes nothing in the program.
#[test]
fn loader_accepts_unused_args_and_ignores_the_table() {
    let mut t = Tables::new();
    let f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    let symbol = t.s("p.Stub");
    let mut facts = all_facts();
    facts.push(proto::FactKind::FactUnusedArgs as i32);
    let mut pkg = package(facts, t, vec![f]);
    pkg.unused_args.push(proto::UnusedArgs {
        symbol,
        args: vec![1, 2],
    });
    let prog = load_package("unused-args", pkg).unwrap();
    assert_eq!(prog.funcs.len(), 1);
    assert_eq!(prog.funcs[0].name, "p.F");
}

#[test]
fn loader_names_an_unknown_fact_kind() {
    let mut t = Tables::new();
    let f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    let mut facts = all_facts();
    facts.push(99);
    let e = load_package("kind", package(facts, t, vec![f])).unwrap_err();
    assert!(e.contains("unknown fact kind") && e.contains("99"), "{e}");
}

#[test]
fn loader_refuses_a_manifest_without_a_needed_fact_kind() {
    for kind in [
        proto::FactKind::FactClears,
        proto::FactKind::FactFunctions,
        proto::FactKind::FactCallTargets,
        proto::FactKind::FactEndpoints,
        proto::FactKind::FactStructPointers,
        proto::FactKind::FactImplements,
    ] {
        let mut t = Tables::new();
        let f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
        let mut facts = all_facts();
        facts.retain(|k| *k != kind as i32);
        let e = load_package("missing", package(facts, t, vec![f])).unwrap_err();
        assert!(e.contains(kind.as_str_name()), "{kind:?}: {e}");
    }
}

#[test]
fn loader_checks_that_steps_and_sites_name_nodes_that_exist() {
    // a step to a node that does not exist
    let mut t = Tables::new();
    let mut f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    f.nodes.push(proto::Node::default());
    f.steps.push(proto::Step {
        from: 0,
        to: 7,
        ..Default::default()
    });
    let e = load_package("step", package(all_facts(), t, vec![f])).unwrap_err();
    assert!(e.contains("step 0 to") && e.contains("refers to 7"), "{e}");
    // a call whose argument does not exist
    let mut t = Tables::new();
    let mut g = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    g.nodes.push(proto::Node::default());
    g.sites.push(proto::Site {
        args: vec![3],
        ..Default::default()
    });
    let e = load_package("site", package(all_facts(), t, vec![g])).unwrap_err();
    assert!(e.contains("site 0 argument"), "{e}");
}

#[test]
fn loader_checks_the_string_and_callee_indexes() {
    // a symbol, a callee name and a target that the tables do not have
    let mut t = Tables::new();
    let mut f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    f.file = 40;
    let e = load_package("file", package(all_facts(), t, vec![f])).unwrap_err();
    assert!(e.contains("file") && e.contains("refers to 40"), "{e}");
    let mut t = Tables::new();
    let mut f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    f.sites.push(proto::Site {
        callee: 9,
        ..Default::default()
    });
    let e = load_package("callee", package(all_facts(), t, vec![f])).unwrap_err();
    assert!(e.contains("site 0 callee"), "{e}");
    let mut t = Tables::new();
    let mut f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    f.sites.push(proto::Site {
        targets: vec![5],
        ..Default::default()
    });
    let e = load_package("target", package(all_facts(), t, vec![f])).unwrap_err();
    assert!(e.contains("site 0 target"), "{e}");
    // the callee that stands for no callee is not a target
    let mut t = Tables::new();
    let mut f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    f.sites.push(proto::Site {
        targets: vec![0],
        ..Default::default()
    });
    let e = load_package("target0", package(all_facts(), t, vec![f])).unwrap_err();
    assert!(e.contains("target 0"), "{e}");
}

#[test]
fn loader_refuses_a_store_with_a_clear() {
    let mut t = Tables::new();
    let mut f = t.function("0a", "p.F", proto::BodyState::BodyAnalysed);
    f.nodes.push(proto::Node::default());
    f.nodes.push(proto::Node::default());
    let deref = proto::Content {
        c: Some(proto::content::C::Deref(true)),
    };
    f.steps.push(proto::Step {
        from: 0,
        to: 1,
        op: proto::Op::Store as i32,
        content: Some(deref),
        clear: Some(deref),
        ..Default::default()
    });
    let e = load_package("storeclear", package(all_facts(), t, vec![f.clone()])).unwrap_err();
    assert!(e.contains("step 0 is a store with a clear"), "{e}");
    // a copy with a clear is still read
    f.steps[0].op = proto::Op::Copy as i32;
    f.steps[0].content = None;
    let mut t = Tables::new();
    f.symbol = t.s("p.F");
    load_package("copyclear", package(all_facts(), t, vec![f])).unwrap();
}

#[test]
fn loader_resolves_call_targets_and_receiver_types() {
    // main calls `p.T.M` by iid; the call also names a target that no
    // package has a record of
    let mut t = Tables::new();
    let mut main = t.function("01", "p.main", proto::BodyState::BodyAnalysed);
    main.nodes.push(proto::Node::default());
    let t_m = t.callee("02", "p.T.M", 1);
    let u_m = t.callee("", "other.U.M", 0);
    main.sites.push(proto::Site {
        args: vec![0],
        has_receiver: true,
        dispatch: proto::Dispatch::Interface as i32,
        callee: t.s("p.I.M"),
        targets: vec![t_m, u_m],
        ..Default::default()
    });
    let callee = t.function("02", "p.T.M", proto::BodyState::BodyAnalysed);
    let mut pkg = package(all_facts(), t, vec![main, callee]);
    pkg.types = vec![String::new(), "*p.T".into()];
    let prog = load_package("targets", pkg).unwrap();
    let main = &prog.funcs[0];
    let c = &main.sites[0].candidates;
    assert_eq!(c.len(), 2);
    assert!(matches!(c[0].callee, Callee::Func(1)));
    assert_eq!(prog.types[c[0].recv_type as usize], "p.T");
    assert_eq!(prog.callee_name(c[1].callee), "other.U.M");
    assert_eq!(main.sites[0].interface_method.as_deref(), Some("p.I.M"));
    // the receiver type of a method is known by its symbol
    let ty = prog.receiver_type("p.T.M").expect("receiver type");
    assert_eq!(prog.types[ty as usize], "p.T");
    assert_eq!(prog.receiver_type("other.U.M"), None);
}

#[test]
fn loader_uses_the_callee_name_when_a_site_has_no_target() {
    let mut t = Tables::new();
    let mut main = t.function("01", "p.main", proto::BodyState::BodyAnalysed);
    main.nodes.push(proto::Node::default());
    main.sites.push(proto::Site {
        args: vec![0],
        callee: t.s("lib.Do"),
        ..Default::default()
    });
    let prog = load_package("nocand", package(all_facts(), t, vec![main])).unwrap();
    let c = &prog.funcs[0].sites[0].candidates;
    assert_eq!(c.len(), 1);
    assert_eq!(prog.callee_name(c[0].callee), "lib.Do");
}

#[test]
fn loader_reads_endpoints_and_derives_captures() {
    let mut t = Tables::new();
    let mut main = t.function("01", "p.main", proto::BodyState::BodyAnalysed);
    main.endpoints.push(proto::Endpoint {
        closed: Vec::new(),
        kind: t.s("grpc"),
        contract: t.s("c1"),
        params: vec![1],
        ..Default::default()
    });
    let prog = load_package("endpoint", package(all_facts(), t, vec![main])).unwrap();
    assert_eq!(prog.funcs[0].endpoints.len(), 1);
    assert_eq!(prog.funcs[0].endpoints[0].kind, "grpc");
    assert_eq!(prog.funcs[0].endpoints[0].contract, "c1");
    assert_eq!(prog.funcs[0].endpoints[0].params, vec![1]);
}

#[test]
fn loader_reads_the_implements_relation() {
    let mut t = Tables::new();
    let f = t.function("01", "p.main", proto::BodyState::BodyAnalysed);
    let iface = t.s("io.Writer");
    let mut pkg = package(all_facts(), t, vec![f]);
    pkg.types = vec![String::new(), "*bytes.Buffer".into()];
    pkg.implements.push(proto::Implements { r#type: 1, iface });
    let prog = load_package("implements", pkg.clone()).unwrap();
    let ty = prog.types.iter().position(|t| t == "bytes.Buffer").unwrap() as u32;
    assert_eq!(
        prog.interfaces_of(ty).collect::<Vec<_>>(),
        vec!["io.Writer"]
    );
    // a type with no entry satisfies nothing
    assert_eq!(prog.interfaces_of(0).count(), 0);
    // an entry that names a type or a string that the package lacks
    pkg.implements[0].iface = 50;
    assert!(load_package("implements-bad", pkg).is_err());
}

#[test]
fn two_packages_with_equal_functions_keep_one_and_differing_ones_are_refused() {
    // The same function in two packages with different string tables.
    let make = |pad: bool, symbol: &str| {
        let mut t = Tables::new();
        if pad {
            t.s("padding that shifts the indexes");
        }
        let mut f = t.function("0a", symbol, proto::BodyState::BodyAnalysed);
        f.nodes.push(proto::Node::default());
        f.sites.push(proto::Site {
            args: vec![0],
            callee: t.s("lib.Do"),
            ..Default::default()
        });
        package(all_facts(), t, vec![f])
    };
    let d = temp_dir("dup");
    std::fs::write(d.join("a.pb"), make(false, "p.F").encode_to_vec()).unwrap();
    std::fs::write(d.join("b.pb"), make(true, "p.F").encode_to_vec()).unwrap();
    let prog = flow::load::load(&d).unwrap();
    assert_eq!(prog.funcs.len(), 1);
    assert_eq!(prog.duplicate_functions, 1);
    std::fs::write(d.join("b.pb"), make(true, "p.G").encode_to_vec()).unwrap();
    let e = flow::load::load(&d).unwrap_err().to_string();
    assert!(e.contains("two different"), "{e}");
    let _ = std::fs::remove_dir_all(&d);
}

// ---- the route checker ----

/// `id(x) = x`, `main: y = id(src()); sink(y.f)` with a store before: the
/// route goes through a call and a store and a load.
fn routed() -> (Program, Catalog, Vec<flow::cli::JFinding>) {
    let mut p = Program::new();
    let f = p.field("f");
    let idf = p.declare("id");
    let mut ib = FuncBuilder::new(idf, "id");
    let x = ib.param(0, Class::TypeStruct);
    let r = ib.ret(0, Class::TypeStruct);
    ib.copy(x, r);
    ib.finish(&mut p);
    let main = p.declare("main");
    let mut m = FuncBuilder::new(main, "main");
    let v = source(&mut m, &mut p);
    let o = m.local(Class::TypeStruct);
    m.store(v, f, o);
    let (_, res) = m.call(
        Disp::Static,
        static_call(Callee::Func(idf)),
        false,
        &[o],
        &[Class::TypeStruct],
    );
    let out = m.local(S);
    m.load(res[0], f, out);
    sink(&mut m, &mut p, out);
    m.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).unwrap();
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    let js = flow::cli::findings_json(&p, &cat, &fs);
    (p, cat, js)
}

#[test]
fn route_checker_accepts_the_route_of_a_finding() {
    let (p, cat, js) = routed();
    assert_eq!(js.len(), 1);
    assert!(js[0].route.iter().any(|h| h.kind == "call"));
    let r = flow::check::check_routes(&p, &cat, &js);
    assert!(r.failures.is_empty(), "{:?}", r.failures);
    assert_eq!(r.findings, 1);
    assert!(r.hops >= 6, "{}", r.hops);
}

#[test]
fn route_checker_rejects_a_hop_that_does_not_connect() {
    let (p, cat, mut js) = routed();
    // point the load at the store step: the hops no longer connect
    let load = js[0]
        .route
        .iter()
        .position(|h| h.kind == "step" && h.text.starts_with("load"))
        .unwrap();
    let store = js[0]
        .route
        .iter()
        .find(|h| h.kind == "step" && h.text.starts_with("store"))
        .unwrap()
        .step;
    js[0].route[load].step = store;
    let r = flow::check::check_routes(&p, &cat, &js);
    assert_eq!(r.failures.len(), 1, "{:?}", r.failures);
}

#[test]
fn route_checker_rejects_a_path_that_cannot_compose() {
    let (p, cat, js) = routed();
    // drop the store hop: the load then reads a field of a whole value, which
    // is allowed, but a load of another field after the store is not
    let mut p2 = p.clone();
    let other = p2.field("other");
    let main = p2.funcs.iter().position(|f| f.name == "main").unwrap();
    let step = p2.funcs[main]
        .flow
        .steps
        .iter()
        .position(|s| s.op() == flow::proto::Op::Load)
        .unwrap();
    p2.funcs[main].flow.steps[step].content = Some(flow::ir::proto_content(other));
    let r = flow::check::check_routes(&p2, &cat, &js);
    assert_eq!(r.failures.len(), 1, "{:?}", r.failures);
}

// ---- endpoints are a rule of the catalog ----

const ENDPOINT_CAT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

const ENDPOINT_PATH_CAT: &str = r#"
kinds = ["remote"]

[[source]]
endpoint = "grpc"
path = "Name"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]
"#;

/// `handler(req)` is an entry of transport `kind`; it sinks the field `read`
/// of the request.
fn handler(cat: &str, kind: &str, read: &str) -> Vec<Finding> {
    let mut p = Program::new();
    let id = p.declare("handler");
    let mut b = FuncBuilder::new(id, "handler");
    let req = b.param(0, Class::TypeStructPointer);
    b.endpoint(kind, &[0]);
    let f = p.field(read);
    let out = b.local(S);
    b.load(req, f, out);
    sink(&mut b, &mut p, out);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    s.findings()
}

#[test]
fn endpoint_rule_makes_the_whole_parameter_a_source_true() {
    let f = handler(ENDPOINT_CAT, "grpc", "Name");
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1);
    let g = handler(ENDPOINT_CAT, "grpc", "Id");
    assert_eq!(g.len(), 1, "the whole request is the source: any field");
}

#[test]
fn endpoint_rule_needs_the_kind_of_the_entry_false() {
    assert!(handler(ENDPOINT_CAT, "http", "Name").is_empty());
}

#[test]
fn endpoint_rule_with_a_path_names_one_part() {
    assert_eq!(handler(ENDPOINT_PATH_CAT, "grpc", "Name").len(), 1);
    assert!(handler(ENDPOINT_PATH_CAT, "grpc", "Id").is_empty());
}

// ---- a catalog row on an interface method ----

fn interface_call(cat: &str, method: Option<&str>) -> Vec<Finding> {
    let mut p = Program::new();
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let v = source(&mut b, &mut p);
    let c = p.extern_callee("(*p.Impl).Write");
    let recv = b.local(Class::TypeInterface);
    let (site, res) = b.call(Disp::Interface, static_call(c), true, &[recv, v], &[S]);
    if let Some(m) = method {
        b.set_interface_method(site, m);
    }
    sink(&mut b, &mut p, res[0]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(cat, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    s.findings()
}

const IFACE_CAT: &str = r#"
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

[[summary]]
callee = "(p.Writer).Write"
from = "Arg(1)"
to = "Return(0)"
flow = "value"
"#;

#[test]
fn row_on_the_interface_method_applies_to_a_candidate_without_body_true() {
    let f = interface_call(IFACE_CAT, Some("(p.Writer).Write"));
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1, "a model row, no guess");
}

#[test]
fn row_on_the_interface_method_needs_the_call_to_name_it_false() {
    // the site does not name the interface method: the row does not apply,
    // and the typed default gives a tier 2 finding
    let f = interface_call(IFACE_CAT, None);
    assert!(f.iter().all(|x| x.tier == 2), "{f:?}");
}

// ---- a struct value does not export writes on its own fields ----

/// `fill(p, v)`: with `behind`, `p.f` is a pointer and `v` is stored into
/// what it points to; else `v` is stored into the field `f` of `p`. `main`
/// reads the field after the call.
fn fill(param: Class, behind: bool) -> Vec<Finding> {
    let mut p = Program::new();
    let f = p.field("f");
    let fill = p.declare("fill");
    let mut fb = FuncBuilder::new(fill, "fill");
    let pr = fb.param(0, param);
    let v = fb.param(1, S);
    if behind {
        let q = fb.local(Class::TypePointer);
        fb.load(pr, f, q);
        fb.store(v, Content::deref(), q);
    } else {
        fb.store(v, f, pr);
    }
    fb.finish(&mut p);
    let main = p.declare("main");
    let mut m = FuncBuilder::new(main, "main");
    let src = source(&mut m, &mut p);
    let obj = m.local(param);
    m.call(
        Disp::Static,
        static_call(Callee::Func(fill)),
        false,
        &[obj, src],
        &[],
    );
    let out = m.local(S);
    if behind {
        let q = m.local(Class::TypePointer);
        m.load(obj, f, q);
        m.load(q, Content::deref(), out);
    } else {
        m.load(obj, f, out);
    }
    sink(&mut m, &mut p, out);
    m.finish(&mut p);
    solve(p).0
}

#[test]
fn struct_pointer_exports_a_write_on_its_field_true() {
    assert_eq!(fill(Class::TypeStructPointer, false).len(), 1);
}

#[test]
fn struct_value_does_not_export_a_write_on_its_field_false() {
    assert!(fill(Class::TypeStruct, false).is_empty());
}

#[test]
fn struct_value_exports_a_write_behind_a_pointer_it_holds_true() {
    assert_eq!(fill(Class::TypeStruct, true).len(), 1);
}

/// The frontend keeps an endpoint with an EMPTY parameter list. Such a
/// program loads without error, and the endpoint makes no source and no
/// finding; another endpoint of the same function WITH a parameter still
/// makes its finding.
#[test]
fn an_endpoint_without_parameters_makes_no_source() {
    // the loader keeps the endpoint with empty params
    let mut t = Tables::new();
    let mut main = t.function("01", "p.h", proto::BodyState::BodyAnalysed);
    main.endpoints.push(proto::Endpoint {
        closed: Vec::new(),
        kind: t.s("grpc"),
        contract: t.s("c1"),
        params: vec![],
        ..Default::default()
    });
    main.endpoints.push(proto::Endpoint {
        closed: Vec::new(),
        kind: t.s("grpc"),
        contract: t.s("c2"),
        params: vec![1],
        ..Default::default()
    });
    let prog = load_package("endpoint-empty", package(all_facts(), t, vec![main])).unwrap();
    assert_eq!(prog.funcs[0].endpoints.len(), 2);
    assert!(prog.funcs[0].endpoints[0].params.is_empty());
    assert_eq!(prog.funcs[0].endpoints[1].params, vec![1]);

    // the solve: the empty endpoint gives no source, the endpoint with a
    // parameter still makes its finding
    let mut p = Program::new();
    let id = p.declare("handler");
    let mut b = FuncBuilder::new(id, "handler");
    let req = b.param(0, Class::TypeStructPointer);
    b.endpoint("grpc", &[]);
    b.endpoint("grpc", &[0]);
    let f = p.field("Name");
    let out = b.local(S);
    b.load(req, f, out);
    sink(&mut b, &mut p, out);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(ENDPOINT_CAT, &mut p).expect("catalog");
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    let fs = s.findings();
    assert_eq!(fs.len(), 1, "only the endpoint with a parameter: {fs:#?}");
}
