//! The `prefix` of a DERIVE CONCAT step is an index into its package's const
//! table. A run of several packages merges the tables, so the loader maps the
//! index into the program's table, as it does for the constants of a content.
//! An index outside the package's table is a load error that names the step.

use flow::proto;
use prost::Message as _;

fn manifest() -> proto::Manifest {
    proto::Manifest {
        language: None,
        schema_version: 1,
        frontend: "test".into(),
        frontend_version: "0".into(),
        facts: (1..=20).collect(),
    }
}

/// One package with one function: node 0 -> node 1 by a DERIVE CONCAT step
/// whose part is 1 and whose prefix is the const `prefix_text`. `pad` adds
/// other constants before it, so the index of the prefix differs per package.
fn package(name: &str, pad: &[&str], prefix_text: &str) -> proto::FlowPackage {
    let mut consts = vec![String::new()];
    consts.extend(pad.iter().map(|s| s.to_string()));
    consts.push(prefix_text.to_string());
    let prefix = (consts.len() - 1) as u32;
    let strings = vec![String::new(), format!("{name}.F"), format!("{name}/f.ts")];
    let mut f = proto::FlowFunction {
        iid: format!("{name}-0"),
        symbol: 1,
        file: 2,
        line: 1,
        body: proto::BodyState::BodyAnalysed as i32,
        ..Default::default()
    };
    f.nodes.push(proto::Node::default());
    f.nodes.push(proto::Node::default());
    f.steps.push(proto::Step {
        from: 0,
        to: 1,
        op: proto::Op::Derive as i32,
        how: proto::DeriveHow::DeriveConcat as i32,
        part: 1,
        prefix,
        prefix_exact: true,
        ..Default::default()
    });
    proto::FlowPackage {
        manifest: Some(manifest()),
        package: name.into(),
        types: vec![String::new()],
        consts,
        strings,
        functions: vec![f],
        ..Default::default()
    }
}

fn temp_dir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("flow-prefix-{tag}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

#[test]
fn a_the_prefix_of_each_package_reads_its_own_text() {
    let d = temp_dir("two");
    let a = package("a", &["x", "y", "z"], "/a?next=");
    let b = package("b", &[], "/b#");
    std::fs::write(d.join("a.pb"), a.encode_to_vec()).unwrap();
    std::fs::write(d.join("b.pb"), b.encode_to_vec()).unwrap();
    let prog = flow::load::load(&d).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    let prog = prog.expect("two packages load");
    let mut seen = Vec::new();
    for f in &prog.funcs {
        for s in &f.flow.steps {
            if s.part > 0 {
                seen.push(prog.consts[s.prefix as usize].clone());
            }
        }
    }
    seen.sort();
    assert_eq!(seen, vec!["/a?next=".to_string(), "/b#".to_string()]);
}

#[test]
fn a_prefix_index_outside_the_table_is_a_load_error() {
    let d = temp_dir("bad");
    let mut a = package("a", &[], "/a?");
    a.functions[0].steps[0].prefix = 9;
    std::fs::write(d.join("a.pb"), a.encode_to_vec()).unwrap();
    let r = flow::load::load(&d).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    let e = r.expect_err("a bad prefix index is a load error");
    assert!(e.contains("step 0 prefix"), "the error names the step: {e}");
}

/// FACT_TEXT_FREE_TYPES (21): a manifest that states it makes the loader
/// read `text_free_types`, remap the indices into the program's table and
/// set the flag; an index outside the package's type table is a load
/// error. A manifest without the fact states nothing: the flag stays off.
#[test]
fn the_text_free_types_read_and_remap() {
    let d = temp_dir("tf");
    let mut a = package("a", &["decimal.Dec", "uuid.UUID"], "/a?");
    a.types = vec![String::new(), "decimal.Dec".into(), "uuid.UUID".into()];
    a.manifest.as_mut().unwrap().facts.push(21);
    a.text_free_types = vec![1]; // "decimal.Dec" in the package's table
    std::fs::write(d.join("a.pb"), a.encode_to_vec()).unwrap();
    let prog = flow::load::load(&d).map_err(|e| e.to_string());
    let mut prog = prog.expect("the fact loads");
    assert!(prog.has_text_free_types, "the fact is stated");
    let dec = prog.type_id("decimal.Dec");
    let uid = prog.type_id("uuid.UUID");
    assert!(
        prog.text_free_types.contains(&dec),
        "the remapped index is in the set: {:?} (dec {dec}, uuid {uid})",
        prog.text_free_types
    );
    assert!(
        !prog.text_free_types.contains(&uid),
        "only the stated types are text-free"
    );
    // an index outside the table is a load error
    let mut b = package("b", &[], "/b?");
    b.manifest.as_mut().unwrap().facts.push(21);
    b.text_free_types = vec![7];
    std::fs::write(d.join("b.pb"), b.encode_to_vec()).unwrap();
    let r = flow::load::load(&d).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    let e = r.expect_err("a bad index is a load error");
    assert!(
        e.contains("text_free_types"),
        "the error names the fact: {e}"
    );
}

#[test]
fn without_the_fact_no_type_is_text_free() {
    let d = temp_dir("notf");
    let mut a = package("a", &["decimal.Dec"], "/a?");
    a.text_free_types = vec![1]; // stated in the field, absent from the manifest
    std::fs::write(d.join("a.pb"), a.encode_to_vec()).unwrap();
    let prog = flow::load::load(&d).map_err(|e| e.to_string());
    let _ = std::fs::remove_dir_all(&d);
    let prog = prog.expect("loads");
    assert!(!prog.has_text_free_types, "no fact, no text-free types");
    assert!(prog.text_free_types.is_empty());
}
