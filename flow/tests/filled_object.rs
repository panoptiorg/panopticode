//! A call can fill a place that holds more objects, one after the other. The
//! function that makes this call can be without any step of its own. The engine
//! runs on such a program and finds its three logs. (The text of the guess has
//! its own test in `overwrites.rs`: here another route needs less.)

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::Command;

const OPTIONS: &[&str] = &[
    "by-field",
    "object-writes",
    "typed-paths",
    "exact-callbacks",
    "overwrites",
    "shared-results",
];

#[test]
fn a_caller_without_a_step() {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/filled-object");
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("filled-object.json");
    let run = Command::new(env!("CARGO_BIN_EXE_flow"))
        .args(["run", "--settings", "bare", "--flow-ir"])
        .arg(data.join("facts"))
        .arg("--catalog")
        .arg(data.join("catalog.toml"))
        .arg("--out")
        .arg(&out)
        .args(
            OPTIONS
                .iter()
                .flat_map(|o| [format!("--{o}"), "on".to_string()]),
        )
        .output()
        .expect("the engine runs");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let text = std::fs::read_to_string(&out).expect("the findings");
    let doc = serde_json::from_str(&text).expect("the format is right");
    let found = flow::cli::v2_to_v1_findings(&doc).expect("the format is right");
    let lines: BTreeSet<u32> = found.iter().map(|f| f.sink.line).collect();
    assert_eq!(lines, [87, 96, 112].into());
}
