use std::path::Path;
use std::{env, fs};

fn main() {
    // Compile the canonical shared protos (single source of truth in ../proto).
    println!("cargo:rerun-if-changed=../proto/cgf.proto");
    println!("cargo:rerun-if-changed=../proto/summary.proto");
    let mut cfg = prost_build::Config::new();
    cfg.compile_protos(&["../proto/cgf.proto", "../proto/summary.proto"], &["../proto"])
        .expect("compile protos");
    build_in_rules(Path::new("../rules"));
}

/// Writes the list of the files in `rules/` with their text: the program needs no files beside it.
fn build_in_rules(folder: &Path) {
    println!("cargo:rerun-if-changed={}", folder.display());
    let mut names: Vec<String> = fs::read_dir(folder)
        .expect("read the folder rules")
        .map(|entry| entry.expect("read the folder rules").file_name())
        .map(|name| name.into_string().expect("a rule file has a readable name"))
        .filter(|name| name.ends_with(".toml") || name.ends_with(".txt"))
        .collect();
    names.sort();
    let mut list = String::from("&[\n");
    for name in names {
        let file = folder.join(&name).canonicalize().expect("find a rule file");
        println!("cargo:rerun-if-changed={}", folder.join(&name).display());
        list += &format!("    ({name:?}, include_str!({file:?})),\n");
    }
    list += "]\n";
    let out = env::var_os("OUT_DIR").expect("cargo sets OUT_DIR");
    fs::write(Path::new(&out).join("rules.rs"), list).expect("write the list of the rules");
}
