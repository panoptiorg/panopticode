//! The command `diff` from the outside. No test needs Go or Node.js: the results are made up, or small scripts take the place of
//! `go` and of the frontend, and the frontend copies the prepared facts that lie in the folder of the service.
#![cfg(unix)]

use serde_json::{json, Value};
use std::fs;
use std::io::Write;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

/// A folder for one test.
struct Place(PathBuf);

impl Place {
    fn new(test: &str) -> Place {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("diff-{test}"));
        let _ = fs::remove_dir_all(&root);
        for folder in ["bin", "temp", "code"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        Place(root.canonicalize().unwrap())
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// Runs `panopticode diff` in the folder `code`.
    fn diff(&self, args: &[&str]) -> Output {
        let mut path = self.path("bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());
        Command::new(env!("CARGO_BIN_EXE_panopticode"))
            .arg("diff")
            .args(args)
            .env("PATH", path)
            .env("TMPDIR", self.path("temp"))
            .env("TEST_CALLS", self.path("calls"))
            .env_remove("PANOPTI_GO_FRONTEND")
            .env_remove("PANOPTI_TS_FRONTEND")
            .env_remove("PANOPTI_RESULTS")
            .current_dir(self.path("code"))
            .output()
            .unwrap()
    }

    /// Runs `git` in the folder `code`, without the settings of the user.
    fn git(&self, args: &[&str]) -> String {
        let done = Command::new("git")
            .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .current_dir(self.path("code"))
            .output()
            .unwrap();
        assert!(done.status.success(), "git {args:?}: {}", errors(&done));
        text(&done)
    }
}

fn text(o: &Output) -> String {
    String::from_utf8_lossy(&o.stdout).into_owned()
}

fn errors(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn json_of(o: &Output) -> Value {
    serde_json::from_slice(&o.stdout).unwrap_or_else(|e| panic!("{e}: {}{}", text(o), errors(o)))
}

// ---- made-up results

/// One route: the field of the request, the class of the sink, its function, its line, and a guess.
struct Way {
    field: &'static str,
    class: &'static str,
    function: &'static str,
    line: u32,
    guess: &'static str,
    /// A check or a conversion on the way makes the data harmless for this place
    checked: bool,
}

const fn way(field: &'static str, class: &'static str, function: &'static str, line: u32) -> Way {
    Way {
        field,
        class,
        function,
        line,
        guess: "",
        checked: false,
    }
}

const GUESS: &str = "dispatch: acme.com/orders/app.Store.Put has many implementations";
const BUY: &str = "(*acme.com/orders/app.Server).Buy";

/// Writes a result of the service `orders`, which has one method `Buy` with the fields `ID` and `Email`.
fn write_result(folder: &Path, ways: &[Way]) {
    let entries = json!([{"func": BUY, "file": "app/server.go", "line": 5, "kind": "grpc", "contract": "c1",
                          "params": [[1, "*a.Order"]]}]);
    write_result_from(folder, entries, BUY, ways);
}

/// The same with other methods. The routes start at the function `start`; `field: ""` stands for its whole input.
fn write_result_from(folder: &Path, entries: Value, start: &str, ways: &[Way]) {
    fs::create_dir_all(folder).unwrap();
    let methods = json!({
        "entries": entries,
        "fields": {"a.Order": {"ID": "1", "Email": "2"}},
        "types": {"a.Order": {"ID": "string", "Email": "string"}}});
    fs::write(folder.join("methods.json"), methods.to_string()).unwrap();
    let scan =
        json!({"service": "orders", "level": "all values", "classes": ["log", "sql", "file"]});
    fs::write(folder.join("scan.json"), scan.to_string()).unwrap();

    let mut strings: Vec<String> = Vec::new();
    let mut functions = vec![start.to_string()];
    let number = |table: &mut Vec<String>, text: &str| {
        table.iter().position(|t| t == text).unwrap_or_else(|| {
            table.push(text.to_string());
            table.len() - 1
        })
    };
    let (mut hops, mut findings) = (Vec::new(), Vec::new());
    for way in ways {
        let source = match way.field {
            "" => "endpoint http".to_string(),
            field => format!("endpoint grpc @ fa%2eOrder%23{field}"),
        };
        let source = number(&mut strings, &source);
        let rule = number(&mut strings, &format!("rule of {}", way.class));
        let class = number(&mut strings, way.class);
        let (step, what) = (number(&mut strings, "step"), number(&mut strings, "x"));
        let function = number(
            &mut functions,
            &format!("acme.com/orders/app.{}", way.function),
        );
        let guesses = match way.guess {
            "" => Vec::new(),
            guess => vec![number(&mut strings, guess)],
        };
        let checks = match way.checked {
            true => vec![number(&mut strings, "file_name")],
            false => Vec::new(),
        };
        let first = hops.len();
        for (function, file, line) in [(0, 0, 5), (function, 1, way.line)] {
            hops.push(json!([
                0, step, function, 0, file, line, what, null, null, null, 0, 0, 0, 0, 0, 0, 0
            ]));
        }
        findings.push(json!([
            [source, 0, 5, 0],
            [rule, class, 1, way.line, function, 0],
            [],
            0,
            if guesses.is_empty() { 1 } else { 2 },
            guesses,
            [],
            [],
            false,
            true,
            [],
            [first, first + 1],
            !way.checked,
            checks,
            true,
            false,
            false,
            null,
            [],
            [],
            0,
            0,
            [],
            false,
            []
        ]));
    }
    let doc = json!({
        "format": flow::cli::FINDINGS_FORMAT, "version": flow::cli::FINDINGS_VERSION,
        "files": ["app/server.go", "app/store.go"], "functions": functions, "strings": strings,
        "hop_fields": flow::cli::HOP_FIELDS, "hops": hops,
        "finding_fields": flow::cli::FINDING_FIELDS, "source_fields": flow::cli::SOURCE_FIELDS,
        "sink_fields": flow::cli::SINK_FIELDS, "alt_fields": [], "alts": [], "findings": findings,
    });
    let file = fs::File::create(folder.join("routes.json.gz")).unwrap();
    let mut file = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
    file.write_all(doc.to_string().as_bytes()).unwrap();
    file.finish().unwrap();
}

/// Compares two made-up results and gives the numbers: new, gone, moved, more, fewer, same.
fn counts(place: &Place, old: &[Way], new: &[Way], args: &[&str]) -> [u64; 6] {
    write_result(&place.path("code/old"), old);
    write_result(&place.path("code/new"), new);
    let o = place.diff(&[&["old", "new", "--format", "json"], args].concat());
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let counts = json_of(&o)["services"][0]["counts"].clone();
    ["new", "gone", "moved", "more", "fewer", "same"].map(|name| counts[name].as_u64().unwrap())
}

#[test]
fn a_flow_is_new_gone_moved_or_the_same() {
    let place = Place::new("kinds");
    let id = way("ID", "log", "save", 9);
    // only the line moved
    assert_eq!(
        counts(&place, &[id], &[way("ID", "log", "save", 30)], &[]),
        [0, 0, 0, 0, 0, 1]
    );
    // another field, another kind of place
    let old = [way("ID", "log", "save", 9), way("ID", "file", "save", 11)];
    let new = [way("Email", "log", "save", 9), way("ID", "sql", "save", 11)];
    assert_eq!(counts(&place, &old, &new, &[]), [2, 2, 0, 0, 0, 0]);
    // the code moved to another function
    let old = [way("ID", "sql", "save", 9)];
    let new = [way("ID", "sql", "store", 40)];
    assert_eq!(counts(&place, &old, &new, &[]), [0, 0, 1, 0, 0, 0]);
    // one more line of the log is no new flow, one more query is one
    let old = [way("ID", "log", "save", 9), way("ID", "sql", "save", 10)];
    let new = [
        way("ID", "log", "save", 9),
        way("ID", "log", "store", 40),
        way("ID", "sql", "save", 10),
        way("ID", "sql", "store", 41),
    ];
    assert_eq!(counts(&place, &old, &new, &[]), [1, 0, 0, 1, 0, 2]);
    assert_eq!(counts(&place, &new, &old, &[]), [0, 1, 0, 0, 1, 2]);
}

/// The frontend for TypeScript numbers the functions without a name: one more handler gives other numbers to the rest.
#[test]
fn a_new_handler_does_not_move_the_flows_of_the_others() {
    let place = Place::new("handlers");
    let handler = |number: u32, address: &str| {
        json!({"func": format!("src/server.ts:${number}"), "file": "src/server.ts", "line": number * 4,
               "kind": "http", "contract": address, "params": [[0, ""]]})
    };
    let ways = [way("", "sql", "find", 9)];
    let write = |name: &str, entries: Value, start: &str| {
        write_result_from(&place.path(&format!("code/{name}")), entries, start, &ways);
    };
    let list = "http:GET /list";
    write("old", json!([handler(1, list)]), "src/server.ts:$1");
    let entries = json!([handler(1, "http:GET /new"), handler(2, list)]);
    write("same", entries.clone(), "src/server.ts:$2");
    write("other", entries, "src/server.ts:$1");

    let o = place.diff(&["old", "same"]);
    assert!(text(&o).contains("no data flow changed"), "{}", text(&o));
    // the handler with the old number is another one now
    let o = place.diff(&["old", "other"]);
    let report = text(&o);
    for part in [
        "New flows: 1. Gone: 1.",
        "1. the HTTP request `GET /new` of `server.ts:$1` -> text of an SQL statement",
        "1. the HTTP request `GET /list` of `server.ts:$1` -> text of an SQL statement",
    ] {
        assert!(report.contains(part), "no {part:?} in:\n{report}");
    }
}

#[test]
fn a_guess_on_one_side_is_no_difference() {
    let place = Place::new("guesses");
    let guessed = || {
        [Way {
            guess: GUESS,
            ..way("ID", "sql", "save", 9)
        }]
    };
    let sure = [way("ID", "sql", "save", 9)];
    assert_eq!(counts(&place, &guessed(), &sure, &[]), [0; 6]);
    assert_eq!(counts(&place, &sure, &guessed(), &[]), [0; 6]);
    assert_eq!(counts(&place, &[], &guessed(), &[]), [0; 6]);
    assert_eq!(
        counts(&place, &[], &guessed(), &["--guesses"]),
        [1, 0, 0, 0, 0, 0]
    );
    // the guess was at another place: the flow moved
    let elsewhere = [way("ID", "sql", "store", 40)];
    assert_eq!(
        counts(&place, &guessed(), &elsewhere, &[]),
        [0, 0, 1, 0, 0, 0]
    );
}

const fn checked(way: Way) -> Way {
    Way {
        checked: true,
        ..way
    }
}

#[test]
fn a_flow_without_its_check_is_new() {
    let place = Place::new("lost-check");
    let open = |line| way("ID", "file", "save", line);
    let moved = || way("ID", "file", "store", 40);
    // at the same place, and at another one
    assert_eq!(
        counts(&place, &[checked(open(9))], &[open(9)], &[]),
        [1, 0, 0, 0, 0, 0]
    );
    assert_eq!(
        counts(&place, &[checked(open(9))], &[moved()], &[]),
        [1, 0, 0, 0, 0, 0]
    );
    // a new check makes no flow new or gone
    assert_eq!(
        counts(&place, &[open(9)], &[checked(open(9))], &[]),
        [0, 0, 0, 0, 0, 1]
    );
    assert_eq!(
        counts(&place, &[open(9)], &[checked(moved())], &[]),
        [0, 0, 1, 0, 0, 0]
    );
    // one of two places has no check: it is the new one, also when the other one is nearer
    let old = [checked(open(9))];
    let new = [checked(open(9)), open(12)];
    assert_eq!(counts(&place, &old, &new, &[]), [1, 0, 0, 0, 0, 1]);
    let new = [open(9), checked(open(12))];
    assert_eq!(counts(&place, &old, &new, &[]), [1, 0, 0, 0, 0, 1]);
    // the flow without a check was there before
    let old = [checked(open(9)), open(12)];
    let new = [open(5), checked(open(20))];
    assert_eq!(counts(&place, &old, &new, &[]), [0, 0, 0, 0, 0, 2]);
    assert_eq!(counts(&place, &old, &[open(12)], &[]), [0, 0, 0, 0, 1, 1]);
    // an open flow finds the open one of two places that the code left
    let old = [
        checked(way("ID", "file", "a", 9)),
        way("ID", "file", "b", 12),
    ];
    let new = [
        way("ID", "file", "c", 9),
        checked(way("ID", "file", "d", 12)),
    ];
    assert_eq!(counts(&place, &old, &new, &[]), [0, 0, 2, 0, 0, 0]);
    // the log had the field only as a number, and has its text now
    let old = [checked(way("ID", "log", "save", 9))];
    let new = [
        checked(way("ID", "log", "save", 9)),
        way("ID", "log", "store", 40),
    ];
    assert_eq!(counts(&place, &old, &new, &[]), [1, 0, 0, 0, 0, 1]);
    // before, the flow with the check was a guess
    let guessed = Way {
        guess: GUESS,
        ..checked(open(9))
    };
    assert_eq!(
        counts(&place, &[guessed], &[open(9)], &[]),
        [1, 0, 0, 0, 0, 0]
    );
}

#[test]
fn a_flow_without_its_check_fails_the_run() {
    let place = Place::new("lost-check-report");
    let old = way("ID", "file", "save", 9);
    write_result(&place.path("code/old"), &[checked(old)]);
    let new = way("ID", "file", "save", 9);
    write_result(&place.path("code/new"), &[new]);
    let o = place.diff(&["old", "new", "--fail-on", "file"]);
    assert_eq!(o.status.code(), Some(3), "{}", text(&o));
    let report = text(&o);
    assert!(report.contains("New flows: 1. Gone: 0."), "{report}");
    let line = "   - no check any more: before the change, a check or a conversion on the way made the data harmless for this place (`file_name`)\n";
    assert!(report.contains(line), "{report}");

    let json = json_of(&place.diff(&["old", "new", "--format", "json"]));
    let flow = &json["services"][0]["new"][0];
    assert_eq!(flow["checks_before"], json!(["file_name"]));
    let sarif = json_of(&place.diff(&["old", "new", "--format", "sarif"]));
    assert_eq!(sarif["runs"][0]["results"][0]["ruleId"], "file");
}

#[test]
fn a_report_counts_the_new_flows_that_it_does_not_show() {
    let place = Place::new("hidden-guesses");
    let guessed = || Way {
        guess: GUESS,
        ..way("ID", "sql", "save", 9)
    };
    write_result(&place.path("code/old"), &[way("ID", "log", "save", 3)]);
    write_result(
        &place.path("code/new"),
        &[way("ID", "log", "save", 3), guessed()],
    );
    let report = text(&place.diff(&["old", "new"]));
    assert_eq!(report, "orders: no data flow changed (1 flow is the same). 1 new flow with a guess is not shown, use --guesses.\n");
    let json = json_of(&place.diff(&["old", "new", "--format", "json"]));
    assert_eq!(json["services"][0]["counts"]["new_with_a_guess"], 1);
    let report = text(&place.diff(&["old", "new", "--guesses"]));
    assert!(report.contains("New flows: 1."), "{report}");
    assert!(!report.contains("not shown"), "{report}");

    // the same number is in the notes of a report
    write_result(
        &place.path("code/new"),
        &[way("Email", "sql", "save", 30), guessed()],
    );
    let report = text(&place.diff(&["old", "new"]));
    assert!(
        report.contains("1 new flow with a guess is not shown, use --guesses."),
        "{report}"
    );
}

#[test]
fn only_new_flows_fail_the_run_and_are_sarif_results() {
    let place = Place::new("fail-on");
    write_result(&place.path("code/old"), &[way("ID", "log", "save", 9)]);
    let new = [
        way("ID", "log", "save", 9),
        way("ID", "sql", "save", 10),
        Way {
            checked: true,
            ..way("Email", "file", "save", 11)
        },
    ];
    write_result(&place.path("code/new"), &new);
    let code = |classes: &str| {
        let o = place.diff(&["old", "new", "--fail-on", classes]);
        o.status.code()
    };
    assert_eq!(code("sql"), Some(3));
    assert_eq!(code("any"), Some(3));
    assert_eq!(code("log"), Some(0), "the flow to the log is not new");
    assert_eq!(code("file"), Some(0), "a check lets no text pass");
    assert_eq!(code("sqll"), Some(2));

    let sarif = json_of(&place.diff(&["old", "new", "--format", "sarif"]));
    let results = sarif["runs"][0]["results"].as_array().unwrap();
    let rules: Vec<_> = results.iter().map(|r| r["ruleId"].as_str()).collect();
    assert_eq!(rules, [Some("sql"), Some("file")]);
    assert!(results.iter().all(|r| r["baselineState"] == "new"));

    let report = text(&place.diff(&["old", "new"]));
    assert!(report.contains("New flows: 2. Gone: 0."), "{report}");
    assert!(report
        .contains("a check or a conversion on the way makes the data harmless for this place"));
}

#[test]
fn a_side_without_a_result_is_not_an_empty_answer() {
    let place = Place::new("no-result");
    write_result(
        &place.path("code/old/orders"),
        &[way("ID", "log", "save", 9)],
    );
    fs::create_dir_all(place.path("code/new/orders")).unwrap();
    fs::write(place.path("code/new/orders/failed.json"), "{}").unwrap();
    for args in [["old", "new"], ["old/orders", "new/orders"]] {
        let o = place.diff(&args);
        assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
        assert_eq!(
            text(&o),
            "orders: no result for the code after the change. Nothing is known about the flows.\n"
        );
    }
    let o = place.diff(&["old", "new", "--format", "json"]);
    assert_eq!(json_of(&o)["services"][0]["no_result"][0]["side"], "after");
    let o = place.diff(&["old", "new", "--format", "sarif"]);
    assert_eq!(json_of(&o)["runs"], json!([]));
}

#[test]
fn many_services_have_one_report_each() {
    let place = Place::new("many");
    let log = [way("ID", "log", "save", 9)];
    for folder in ["old/orders", "new/orders", "old/gone", "new/added"] {
        write_result(&place.path("code").join(folder), &log);
    }
    let o = place.diff(&["old", "new"]);
    assert_eq!(o.status.code(), Some(0));
    // nothing changed: one line
    assert_eq!(
        text(&o),
        "orders: no data flow changed (1 flow is the same).\n\n\
         Only in old, not compared: gone.\n\n\
         Only in new, not compared: added.\n"
    );
    let report = json_of(&place.diff(&["old", "new", "--format", "json"]));
    assert_eq!(report["only_before"], json!(["gone"]));
    assert_eq!(report["only_after"], json!(["added"]));
}

#[test]
fn wrong_arguments_say_what_to_do() {
    let place = Place::new("wrong");
    write_result(&place.path("code/old"), &[]);
    fs::write(place.path("code/go.mod"), "module example.com/x\n").unwrap();
    fs::create_dir_all(place.path("code/empty")).unwrap();
    for (args, message) in [
        (["old", "empty"], "is the result of one service"),
        (["empty", "old"], "is the result of one service"),
        (["empty", "main"], "is no service and no result"),
    ] {
        let o = place.diff(&args);
        assert_eq!(o.status.code(), Some(1), "{args:?}");
        assert!(errors(&o).contains(message), "{args:?}: {}", errors(&o));
    }
}

// ---- a change in a git repository

const GO: &str = r#"#!/bin/sh
case "$1" in
env) printf 'go1.26.0\n\n\nlinux\namd64\n0\n\n' ;;
list) cat packages.json ;;
esac
"#;

/// Writes the facts of the version of the code in this folder.
const FRONTEND: &str = r#"#!/bin/sh
echo "$PWD" >> "$TEST_CALLS"
[ -f broken ] && { echo 'server.go:3:1: undefined: total' >&2; exit 1; }
while [ $# -gt 0 ]; do
    [ "$1" = --flow-ir ] && out=$2
    shift
done
mkdir -p "$out" && cp facts/*.pb "$out"
"#;

fn repository_file(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join(name)
}

fn copy_files(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for file in fs::read_dir(from).unwrap() {
        let file = file.unwrap();
        if file.path().is_file() {
            fs::copy(file.path(), to.join(file.file_name())).unwrap();
        }
    }
}

/// The service `orders` of the example in a repository: `main`, and the branch `change` with the patch.
fn shop(test: &str) -> Place {
    let place = Place::new(test);
    for (name, text) in [("go", GO), ("pc-fe", FRONTEND)] {
        let file = place.path("bin").join(name);
        fs::write(&file, text).unwrap();
        fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let orders = place.path("code/orders");
    copy_files(&repository_file("examples/shop/orders"), &orders);
    copy_files(
        &repository_file("testdata/flow/orders"),
        &orders.join("facts"),
    );
    let package = r#"{"ImportPath": "example.com/shop/orders", "GoFiles": ["server.go"], "Module": {"Path": "example.com/shop/orders"}}"#;
    fs::write(orders.join("packages.json"), package).unwrap();
    // go.mod names this folder of the repository
    copy_files(
        &repository_file("examples/shop/api"),
        &place.path("code/api"),
    );
    // an archive would not have this file
    fs::write(
        place.path("code/.gitattributes"),
        "packages.json export-ignore\n",
    )
    .unwrap();
    place.git(&["init", "--quiet", "--initial-branch=main"]);
    place.git(&["add", "."]);
    place.git(&["commit", "--quiet", "-m", "the shop"]);
    place.git(&["checkout", "--quiet", "-b", "change"]);
    change_files(&place);
    place.git(&["commit", "--quiet", "-am", "log the customer"]);
    place
}

fn change_files(place: &Place) {
    let patch = repository_file("examples/shop/change.patch");
    place.git(&["apply", patch.to_str().unwrap()]);
    copy_files(
        &repository_file("testdata/flow/diff/orders"),
        &place.path("code/orders/facts"),
    );
}

/// The state of the repository that a comparison must not change.
fn state(place: &Place) -> (String, String, Vec<u8>) {
    (
        place.git(&["status", "--porcelain", "--branch"]),
        place.git(&["for-each-ref"]) + &place.git(&["worktree", "list"]),
        fs::read(place.path("code/.git/index")).unwrap(),
    )
}

fn assert_shows_the_patch(report: &str) {
    for part in [
        "**New flows: 1. Gone: 1. Moved: 0.",
        "Changed: 2 functions in 1 Go file.",
        "`CustomerEmail` of `orders.Server.CreateOrder` -> log line `server.go:85` (a step is on a changed line)",
        "changed line `server.go:85`: `s.logger.InfoContext(ctx, \"charging customer\"",
        "`Pickup.PointId` of `orders.Server.CreateOrder` -> log line `server.go:103` (a step is in a changed function)",
    ] {
        assert!(report.contains(part), "no {part:?} in:\n{report}");
    }
}

#[test]
fn a_change_of_two_commits() {
    let place = shop("commits");
    // the work of others on main is no part of the change
    place.git(&["checkout", "--quiet", "main"]);
    fs::write(place.path("code/orders/other.go"), "package orders\n").unwrap();
    place.git(&["add", "."]);
    place.git(&["commit", "--quiet", "-m", "other"]);
    let results = place.path("results");
    let results = results.to_str().unwrap();
    let args = ["orders", "main..change", "--results", results];
    let before = state(&place);
    let o = place.diff(&args);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    assert_shows_the_patch(&text(&o));
    assert!(state(&place) == before, "the repository changed");
    assert!(fs::read_dir(place.path("temp")).unwrap().next().is_none());

    // the results of a commit are used again
    let calls = || {
        fs::read_to_string(place.path("calls"))
            .unwrap()
            .lines()
            .count()
    };
    assert_eq!(calls(), 2);
    let base = place.git(&["merge-base", "main", "change"]);
    let kept = format!("results/.at/{}/orders/routes.json.gz", base.trim());
    assert!(place.path(&kept).is_file());
    assert_eq!(text(&place.diff(&args)), text(&o));
    assert_eq!(calls(), 2);

    let same = place.diff(&["orders", "main..main", "--results", results]);
    assert_eq!(same.status.code(), Some(0));
    assert!(text(&same).starts_with("orders: no data flow changed."));
    assert_eq!(calls(), 2);
}

#[test]
fn files_without_a_commit_are_compared_too() {
    let place = shop("files");
    place.git(&["checkout", "--quiet", "main"]);
    change_files(&place);
    fs::write(
        place.path("code/orders/new.go"),
        "package orders\n\nfunc added() {}\n",
    )
    .unwrap();
    // the results are in the repository, as without --results
    let o = place.diff(&["orders", "HEAD"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let report = text(&o).replace("3 functions in 2 Go files", "2 functions in 1 Go file");
    assert!(report.contains("After: the files as they are now."));
    assert_shows_the_patch(&report);
    // git does not show the results
    let mut git = Command::new("git");
    git.args(["status", "--porcelain", "--untracked-files=all"]);
    let changed = git.current_dir(place.path("code")).output().unwrap();
    assert!(place.path("code/panopti-results/.at").is_dir());
    assert!(
        !text(&changed).contains("panopti-results"),
        "{}",
        text(&changed)
    );
}

#[test]
fn a_change_that_the_base_already_has_is_empty() {
    let place = shop("contained");
    // somebody exchanged the two sides
    let o = place.diff(&["orders", "change..main"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let words = text(&o);
    assert!(words.contains("nothing to compare"), "{words}");
    assert!(words.contains("exchange the two sides"), "{words}");
    let o = place.diff(&["orders", "change..main", "--format", "json"]);
    let note = json_of(&o)["services"][0]["notes"][0].to_string();
    assert!(note.contains("nothing was scanned"), "{note}");
    // the same commit two times is no mistake of this kind
    let o = place.diff(&["orders", "change..change"]);
    assert!(text(&o).contains("no data flow changed"), "{}", text(&o));
    assert!(!place.path("calls").exists());
}

#[test]
fn services_in_folders_with_the_same_name_can_follow_each_other() {
    let place = shop("same-name");
    // a second service in another folder, and later the first one moves
    for (from, to) in [("orders", "team/orders"), ("team/orders", "moved/orders")] {
        let to = place.path("code").join(to);
        copy_files(&place.path("code").join(from), &to);
        copy_files(
            &place.path("code").join(from).join("facts"),
            &to.join("facts"),
        );
    }
    let go_mod = place.path("code/team/orders/go.mod");
    for file in [&go_mod, &place.path("code/moved/orders/go.mod")] {
        let text = fs::read_to_string(file).unwrap();
        fs::write(file, text.replace("=> ../", "=> ../../")).unwrap();
    }
    place.git(&["add", "."]);
    place.git(&["commit", "--quiet", "-m", "more services"]);
    for folder in ["orders", "team/orders", "moved/orders", "orders"] {
        let o = place.diff(&[folder, "HEAD"]);
        assert_eq!(o.status.code(), Some(0), "{folder}: {}", errors(&o));
    }
    let calls = fs::read_to_string(place.path("calls")).unwrap();
    // each comparison scans both versions of its own folder
    let of = |folder: &str| calls.lines().filter(|l| l.ends_with(folder)).count();
    assert_eq!((of("/team/orders"), of("/moved/orders")), (2, 2), "{calls}");
    assert_eq!(calls.lines().count(), 8, "{calls}");
}

#[test]
fn a_link_in_the_results_leads_nowhere() {
    let place = shop("links");
    let precious = place.path("precious");
    let base = place.git(&["rev-parse", "main"]);
    let old = [precious.join("project"), precious.join(base.trim())];
    for folder in &old {
        fs::create_dir_all(folder).unwrap();
        fs::write(folder.join("notes.txt"), "mine").unwrap();
        let long_ago = std::time::SystemTime::now() - Duration::from_secs(365 * 24 * 3600);
        fs::File::open(folder)
            .unwrap()
            .set_modified(long_ago)
            .unwrap();
    }
    let results = place.path("code/panopti-results");
    let version = format!(".at/{}", base.trim());
    for link in [".at", &version] {
        let _ = fs::remove_dir_all(&results);
        let link = results.join(link);
        fs::create_dir_all(link.parent().unwrap()).unwrap();
        std::os::unix::fs::symlink(&precious, &link).unwrap();
        let o = place.diff(&["orders", "main..change"]);
        assert_eq!(o.status.code(), Some(1), "{}", errors(&o));
        assert!(errors(&o).contains("is a symbolic link"), "{}", errors(&o));
        assert_eq!(fs::read_dir(&precious).unwrap().count(), 2);
        assert!(old.iter().all(|f| f.join("notes.txt").is_file()));
    }
    assert!(!place.path("calls").exists());
}

#[test]
fn a_version_that_does_not_build_has_no_answer() {
    let place = shop("broken");
    fs::write(place.path("code/orders/broken"), "").unwrap();
    let o = place.diff(&["orders", "main"]);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    assert_eq!(
        text(&o),
        "orders: no result for the code after the change. Nothing is known about the flows.\n"
    );
    assert!(errors(&o).contains("undefined: total"), "{}", errors(&o));
}

#[test]
fn a_missing_commit_says_how_to_get_it() {
    let place = shop("missing");
    let o = place.diff(&["orders", "origin/release..change"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        errors(&o).contains("`git fetch origin release:refs/remotes/origin/release`"),
        "{}",
        errors(&o)
    );
    let o = place.diff(&["orders", "release..change"]);
    assert!(
        errors(&o).contains("and write `origin/release`"),
        "{}",
        errors(&o)
    );
    let o = place.diff(&["orders", "1234567..change"]);
    assert!(
        errors(&o).contains("`git fetch origin 1234567`"),
        "{}",
        errors(&o)
    );

    let code = place.path("code");
    fs::rename(&code, place.path("origin")).unwrap();
    let origin = format!("file://{}", place.path("origin").display());
    fs::create_dir_all(&code).unwrap();
    place.git(&[
        "clone",
        "--quiet",
        "--depth=1",
        "--branch=change",
        &origin,
        ".",
    ]);
    let change = ["orders", "origin/main..change"];
    let o = place.diff(&change);
    assert_eq!(o.status.code(), Some(1));
    let fetch = "git fetch --unshallow origin main:refs/remotes/origin/main";
    assert!(errors(&o).contains(fetch), "{}", errors(&o));
    // the command is sufficient
    let arguments: Vec<&str> = fetch.split(' ').skip(1).collect();
    place.git(&arguments);
    let o = place.diff(&change);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
}

#[test]
fn a_new_service_has_nothing_to_compare_with() {
    let place = shop("new-service");
    let code = place.path("code");
    let mut copy = Command::new("cp");
    copy.arg("-r")
        .arg(code.join("orders"))
        .arg(code.join("mailer"));
    assert!(copy.status().unwrap().success());
    let o = place.diff(&["mailer", "main"]);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    assert_eq!(
        text(&o),
        "mailer: no result for the code before the change. Nothing is known about the flows.\n"
    );
    assert!(
        errors(&o).contains("has no go.mod file in the folder `mailer`"),
        "{}",
        errors(&o)
    );
}

/// The frontend for TypeScript copies the prepared facts, and writes down which packages and which library it sees.
const TS_FRONTEND: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 'pc-fe-ts 1.0.0'; exit 0; }
echo "$(cat "$2/node_modules/lodash/index.d.ts") $(cat "$2/node_modules/@acme/lib/index.ts")" >> "$TEST_CALLS"
mkdir -p "$4" && cp "$2"/facts/*.pb "$4"
"#;

#[test]
fn a_change_of_a_typescript_project() {
    let place = Place::new("ts");
    let frontend = place.path("bin/pc-fe-ts");
    fs::write(&frontend, TS_FRONTEND).unwrap();
    fs::set_permissions(&frontend, fs::Permissions::from_mode(0o755)).unwrap();
    let web = place.path("code/web");
    fs::create_dir_all(web.join("src")).unwrap();
    fs::create_dir_all(place.path("code/lib")).unwrap();
    copy_files(&repository_file("testdata/flow/orders"), &web.join("facts"));
    fs::write(web.join("package.json"), "{}\n").unwrap();
    fs::write(place.path("code/package-lock.json"), "{}\n").unwrap();
    fs::write(place.path("code/lib/index.ts"), "old\n").unwrap();
    let code = |text: &str| format!("export function save(id: string) {{\n  {text}\n}}\n");
    fs::write(web.join("src/a.ts"), code("log(1);")).unwrap();
    fs::write(place.path("code/.gitignore"), "node_modules\n").unwrap();
    // the packages are in no commit, and one of them is a link to code of the repository
    fs::create_dir_all(web.join("node_modules/lodash")).unwrap();
    fs::create_dir_all(web.join("node_modules/@acme")).unwrap();
    fs::write(web.join("node_modules/lodash/index.d.ts"), "types\n").unwrap();
    std::os::unix::fs::symlink("../../../lib", web.join("node_modules/@acme/lib")).unwrap();
    place.git(&["init", "--quiet", "--initial-branch=main"]);
    place.git(&["add", "."]);
    place.git(&["commit", "--quiet", "-m", "the project"]);
    copy_files(
        &repository_file("testdata/flow/diff/orders"),
        &web.join("facts"),
    );
    fs::write(web.join("src/a.ts"), code("log(2);")).unwrap();
    fs::write(place.path("code/lib/index.ts"), "new\n").unwrap();
    place.git(&["commit", "--quiet", "-am", "a change"]);
    let before = state(&place);
    // the prepared facts are from Go code with this logger
    let rules = ["starts", "sinks-log"].map(|name| {
        let file = repository_file(&format!("rules/go/{name}.toml"));
        format!("--rules={}", file.display())
    });
    let diff = |change: &str| place.diff(&["web", change, &rules[0], &rules[1]]);

    let o = diff("HEAD~1..HEAD");
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let report = text(&o);
    for part in [
        "New flows: 1. Gone: 1.",
        "Changed: 1 function in 1 TypeScript file.",
    ] {
        assert!(report.contains(part), "no {part:?} in:\n{report}");
    }
    let calls = fs::read_to_string(place.path("calls")).unwrap();
    let mut calls: Vec<&str> = calls.lines().collect();
    calls.sort();
    assert_eq!(calls, ["types new", "types old"]);
    assert_eq!(state(&place).0, before.0);
    assert!(web.join("node_modules/lodash/index.d.ts").is_file());

    // the results of the versions are used again, also for a comparison with the files as they are now
    let o = diff("HEAD~1..HEAD");
    assert_eq!(o.status.code(), Some(0));
    assert_eq!(
        errors(&o).matches("is used again").count(),
        2,
        "{}",
        errors(&o)
    );
    // both versions have the packages that are installed now
    let other_packages = "the change has another `package-lock.json`";
    assert!(!errors(&o).contains(other_packages), "{}", errors(&o));
    fs::write(place.path("code/package-lock.json"), "{ }\n").unwrap();
    fs::write(web.join("src/b.ts"), code("log(3);")).unwrap();
    let o = diff("HEAD~1");
    assert!(errors(&o).contains(other_packages), "{}", errors(&o));
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    assert!(
        text(&o).contains("Changed: 2 functions in 2 TypeScript files."),
        "{}",
        text(&o)
    );
}

#[test]
fn a_folder_with_both_languages_is_compared_in_the_named_one() {
    let place = shop("language");
    let frontend = place.path("bin/pc-fe-ts");
    fs::write(&frontend, TS_FRONTEND).unwrap();
    fs::set_permissions(&frontend, fs::Permissions::from_mode(0o755)).unwrap();
    let args = ["orders", "main..change", "--language", "typescript"];
    let o = place.diff(&args);
    assert_eq!(o.status.code(), Some(1), "{}", errors(&o));
    assert!(
        errors(&o).contains("it is no TypeScript service"),
        "{}",
        errors(&o)
    );
    // the first version has no package.json yet
    fs::write(place.path("code/orders/package.json"), "{}\n").unwrap();
    place.git(&["add", "."]);
    place.git(&["commit", "--quiet", "-m", "pages"]);
    let o = place.diff(&args);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    let message = "has no package.json or tsconfig.json file in the folder `orders`";
    assert!(errors(&o).contains(message), "{}", errors(&o));
    // Go is still the language without the option
    let o = place.diff(&["orders", "main..change"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    assert!(text(&o).contains("Go file"), "{}", text(&o));
}
