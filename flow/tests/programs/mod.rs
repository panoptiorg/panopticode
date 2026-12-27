//! Small programs in Go and TypeScript with their facts, for the tests that need whole programs:
//! `tests/data/checks`. A comment on each logged value says what comes to the
//! log.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU32, Ordering};

const OPTIONS: &[&str] = &[
    "by-field",
    "outside-callers",
    "coarse-steps",
    "implementers",
    "exact-callbacks",
    "object-writes",
    "typed-paths",
    "function-places",
    "struct-paths",
    "overwrites",
    "silent-services",
];

/// One finding of a program.
#[allow(dead_code)]
#[derive(Debug)]
pub struct Found {
    pub line: u32,
    pub class: String,
    /// Does free text come?
    pub plain: bool,
    pub guesses: usize,
}

/// The findings of a program with these options on, and with these limits.
pub fn findings(program: &str, more: &[&str], limits: &str) -> Vec<Found> {
    let data = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data/checks");
    // the tests of one file run at the same time
    static RUNS: AtomicU32 = AtomicU32::new(0);
    let run = RUNS.fetch_add(1, Ordering::Relaxed);
    let name = format!(
        "{}-{}-{run}.json",
        program.replace('/', "-"),
        std::process::id()
    );
    let out = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(name);
    let options = OPTIONS
        .iter()
        .chain(more)
        .flat_map(|o| [format!("--{o}"), "on".to_string()]);
    let run = Command::new(env!("CARGO_BIN_EXE_flow"))
        .args(["run", "--settings", "bare"])
        .arg("--flow-ir")
        .arg(data.join(program))
        .arg("--catalog")
        .arg(data.join("catalog.toml"))
        .arg("--out")
        .arg(&out)
        .args(options)
        .args(["--limits", limits])
        .output()
        .expect("the engine runs");
    assert!(
        run.status.success(),
        "{}",
        String::from_utf8_lossy(&run.stderr)
    );
    let full = out.with_extension("full.json");
    let expand = Command::new(env!("CARGO_BIN_EXE_flow"))
        .arg("expand-findings")
        .arg("--in")
        .arg(&out)
        .arg("--out")
        .arg(&full)
        .status();
    assert!(expand.expect("the engine runs").success());
    let text = std::fs::read_to_string(&full).expect("the findings");
    let all: Vec<serde_json::Value> = serde_json::from_str(&text).expect("JSON");
    for file in [&out, &full] {
        std::fs::remove_file(file).expect("the file of this run");
    }
    let finding = |f: &serde_json::Value| {
        let sink = &f["sink"];
        Some(Found {
            line: sink["line"].as_u64()? as u32,
            class: sink["class"].as_str()?.to_string(),
            plain: f["plain"].as_bool().unwrap_or(false),
            guesses: f["guesses"].as_array().map_or(0, |g| g.len()),
        })
    };
    all.iter()
        .map(|f| finding(f).expect("a line and a class"))
        .collect()
}

/// The logged values of a program with the expected answer: the line, does
/// free text come?
pub fn expected(program: &str) -> Vec<(u32, bool)> {
    let folder = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data/checks")
        .join(program);
    let read = |file| std::fs::read_to_string(folder.join(file));
    let text = read("main.go.txt")
        .or_else(|_| read("main.ts.txt"))
        .expect("the program");
    let mut out = Vec::new();
    for (i, line) in text.lines().enumerate() {
        let Some((code, says)) = line.split_once(" // ") else {
            continue;
        };
        let Some((n, says)) = says.split_once(": ") else {
            continue;
        };
        if (code.contains("Log(") || code.contains(" log(")) && n.parse::<usize>().is_ok() {
            assert_eq!(
                n,
                (i + 1).to_string(),
                "{program}: the comment names another line"
            );
            out.push((i as u32 + 1, says.starts_with("text")));
        }
    }
    assert!(!out.is_empty(), "{program}");
    out
}
