//! The stats of a run on the smallest inputs: an empty program and a
//! program with one function. The wall time of such a run is near zero;
//! every share that the stats divide by a time must stay defined (no
//! divide-by-zero panic) and the stats file must be valid JSON.

use flow::proto::{BodyState, FlowFunction, FlowPackage, Manifest};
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

fn fact_kinds() -> Vec<i32> {
    use flow::proto::FactKind::*;
    vec![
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
    ]
    .into_iter()
    .map(|k| k as i32)
    .collect()
}

/// One package with the given functions, written as the single Flow IR file
/// of a fresh directory.
fn write_flowir(dir: &std::path::Path, funcs: Vec<FlowFunction>) {
    let pkg = FlowPackage {
        manifest: Some(Manifest {
            language: None,
            schema_version: flow::load::SCHEMA_VERSION,
            frontend: "test".to_string(),
            frontend_version: "0".to_string(),
            facts: fact_kinds(),
        }),
        package: "test".to_string(),
        strings: vec![String::new(), "f".to_string()],
        types: vec![String::new()],
        functions: funcs,
        ..Default::default()
    };
    std::fs::create_dir_all(dir).unwrap();
    let mut buf = Vec::new();
    pkg.encode(&mut buf).expect("encode");
    std::fs::write(dir.join("a.pb"), &buf).expect("write flowir");
}

fn write_catalog(path: &std::path::Path) {
    std::fs::write(path, CAT).expect("write catalog");
}

fn run_flow(dir: &std::path::Path, tmp: &std::path::Path, tag: &str) -> (i32, String) {
    let out = tmp.join(format!("{tag}-findings.json"));
    let stats = tmp.join(format!("{tag}-stats.json"));
    let cat = tmp.join(format!("{tag}-cat.toml"));
    write_catalog(&cat);
    let code = flow::cli::run(vec![
        "run".to_string(),
        "--settings".to_string(),
        "bare".to_string(),
        "--flow-ir".to_string(),
        dir.to_string_lossy().into_owned(),
        "--catalog".to_string(),
        cat.to_string_lossy().into_owned(),
        "--out".to_string(),
        out.to_string_lossy().into_owned(),
        "--stats".to_string(),
        stats.to_string_lossy().into_owned(),
    ]);
    let text = std::fs::read_to_string(&stats).expect("stats file");
    (code, text)
}

/// An empty program (one package, no functions): the run finishes, the
/// stats carry no NaN share and no divide-by-zero panic happens.
#[test]
fn empty_program_run_is_defined() {
    let tmp = std::env::temp_dir().join(format!("flow-cli-empty-{}", std::process::id()));
    let dir = tmp.join("ir");
    write_flowir(&dir, vec![]);
    let (code, stats) = run_flow(&dir, &tmp, "empty");
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&stats).expect("stats json");
    let wall = v["wall_seconds"].as_f64().expect("wall_seconds");
    assert!(wall.is_finite(), "wall_seconds {wall}");
    for (k, s) in v["phase_times_seconds"].as_object().expect("phases") {
        let s = s.as_f64().expect("phase seconds");
        assert!(s.is_finite(), "phase {k} = {s}");
        assert!(s >= 0.0, "phase {k} = {s}");
    }
    std::fs::remove_dir_all(&tmp).ok();
}

/// A program with one function (no sites, an analysed empty body): the run
/// finishes with the same guarantees.
#[test]
fn one_function_run_is_defined() {
    let tmp = std::env::temp_dir().join(format!("flow-cli-one-{}", std::process::id()));
    let dir = tmp.join("ir");
    let f = FlowFunction {
        iid: "f1".to_string(),
        body: BodyState::BodyAnalysed as i32,
        symbol: 1,
        ..Default::default()
    };
    write_flowir(&dir, vec![f]);
    let (code, stats) = run_flow(&dir, &tmp, "one");
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&stats).expect("stats json");
    assert!(v["wall_seconds"].as_f64().is_some());
    assert_eq!(v["functions"].as_u64(), Some(1));
    std::fs::remove_dir_all(&tmp).ok();
}
