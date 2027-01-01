//! The command `scan` from the outside. No test needs Go or Node.js: small scripts take the place of `go` and of the
//! frontends, and each frontend copies the prepared facts that lie in the folder of the service.
#![cfg(unix)]

use serde_json::Value;
use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::{CommandExt, ExitStatusExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant};

const GO: &str = r#"#!/bin/sh
case "$1" in
env) printf 'go1.26.0\n\n\nlinux\namd64\n0\n\n' ;;
list)
    [ -f no-modules ] && { echo 'go: example.com/lost@v1.0.0: not found' >&2; exit 1; }
    [ -f slow-modules ] && sleep 300
    cat packages.json ;;
esac
"#;

/// The file `mode` in the folder of the service says how the frontend behaves.
const FRONTEND: &str = r#"#!/bin/sh
echo "$PWD" >> "$TEST_CALLS"
mode=$(cat mode 2>/dev/null)
if [ "$mode" = hang ]; then
    sleep 300 &
    echo "$$ $!" > "$TEST_PIDS.new" && mv "$TEST_PIDS.new" "$TEST_PIDS"
    wait
fi
[ "$mode" = broken ] && { echo 'main.go:3:1: undefined: total' >&2; exit 1; }
[ "$mode" = old ] && { echo 'error: unknown flag: --flow-ir' >&2; exit 2; }
git status --porcelain
while [ $# -gt 0 ]; do
    [ "$1" = --flow-ir ] && out=$2
    shift
done
mkdir -p "$out" && cp facts/*.pb "$out"
[ "$mode" = alone ] && exit 3
exit 0
"#;

/// The frontend for TypeScript: `facts <folder> --out <folder>`.
const TS_FRONTEND: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 'pc-fe-ts 1.0.0'; exit 0; }
[ "$1" = facts ] && [ "$3" = --out ] || { echo "error: unknown command '$1'" >&2; exit 2; }
echo "$2" >> "$TEST_CALLS"
echo "options: $NODE_OPTIONS, more: $5 $6"
[ "$(cat "$2/mode" 2>/dev/null)" = broken ] && { echo 'src/a.ts(3,1): cannot read this' >&2; exit 1; }
[ "$(cat "$2/mode" 2>/dev/null)" = typo ] && echo "src/a.ts:4:1: syntax error: ')' expected."
mkdir -p "$4" && cp "$2"/facts/*.pb "$4"
"#;

const RULES: &str = r#"
[[sink]]
callee = "(*database/sql.DB).ExecContext"
arg = 2
class = "sql"
"#;

fn git(folder: &Path, args: &str) {
    let done = Command::new("git")
        .args(args.split(' '))
        .current_dir(folder)
        .status()
        .unwrap();
    assert!(done.success(), "git {args}");
}

fn make_repository(folder: &Path) {
    git(folder, "init --quiet");
    git(folder, "-c advice.addEmbeddedRepo=false add .");
    let commit = "-c user.name=t -c user.email=t@example.com commit --quiet -m x";
    git(folder, commit);
}

/// A folder with the scripts, the services and the results of one test.
struct Place(PathBuf);

impl Place {
    fn new(test: &str) -> Place {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("scan-{test}"));
        let _ = fs::remove_dir_all(&root);
        for folder in ["bin", "temp"] {
            fs::create_dir_all(root.join(folder)).unwrap();
        }
        let place = Place(root.canonicalize().unwrap());
        for (name, text) in [("go", GO), ("pc-fe", FRONTEND), ("pc-fe-ts", TS_FRONTEND)] {
            let file = place.path("bin").join(name);
            fs::write(&file, text).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        fs::write(place.path("rules.toml"), RULES).unwrap();
        place
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    /// A service with prepared facts.
    fn service(&self, name: &str) -> PathBuf {
        self.service_with(name, "httpapi")
    }

    /// A service with the facts of this folder in `testdata/flow`.
    fn service_with(&self, name: &str, facts: &str) -> PathBuf {
        let folder = self.path("code").join(name);
        fs::create_dir_all(folder.join("facts")).unwrap();
        let facts = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../testdata/flow")
            .join(facts);
        for file in fs::read_dir(facts).unwrap() {
            let file = file.unwrap();
            fs::copy(file.path(), folder.join("facts").join(file.file_name())).unwrap();
        }
        fs::write(folder.join("go.mod"), "module example.com/httpapi\n").unwrap();
        let package = r#"{"ImportPath": "example.com/httpapi", "GoFiles": ["main.go"], "Module": {"Path": "example.com/httpapi"}}"#;
        fs::write(folder.join("packages.json"), package).unwrap();
        folder
    }

    /// A TypeScript project with prepared facts and installed packages.
    fn project(&self, name: &str) -> PathBuf {
        let folder = self.service(name);
        for file in ["go.mod", "packages.json"] {
            fs::remove_file(folder.join(file)).unwrap();
        }
        fs::write(folder.join("package.json"), "{}\n").unwrap();
        fs::write(folder.join("package-lock.json"), "{}\n").unwrap();
        fs::create_dir_all(folder.join("src")).unwrap();
        fs::write(folder.join("src/a.ts"), "export const a = 1;\n").unwrap();
        fs::create_dir_all(folder.join("node_modules")).unwrap();
        fs::write(folder.join("node_modules/.package-lock.json"), "{}\n").unwrap();
        fs::write(folder.join(".gitignore"), "node_modules\n*.gen.ts\n").unwrap();
        folder
    }

    /// Makes a repository out of all services when there is none, and a commit of all files.
    fn commit(&self) {
        make_repository(&self.path("code"));
    }

    fn command(&self, args: &[&str]) -> Command {
        self.command_to(&self.path("results"), args)
    }

    /// `scan` with another folder for the results.
    fn command_to(&self, results: &Path, args: &[&str]) -> Command {
        let mut path = self.path("bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());
        let mut command = Command::new(env!("CARGO_BIN_EXE_panopticode"));
        command
            .arg("scan")
            .args(args)
            .arg("--results")
            .arg(results)
            .arg("--rules")
            .arg(self.path("rules.toml"))
            .env("PATH", path)
            .env("TMPDIR", self.path("temp"))
            .env("TEST_CALLS", self.path("calls"))
            .env("TEST_PIDS", self.path("pids"))
            // the folder of the tests can be in a repository, and it is no part of a test
            .env("GIT_CEILING_DIRECTORIES", &self.0)
            .env_remove("PANOPTI_GO_FRONTEND")
            .env_remove("PANOPTI_TS_FRONTEND")
            .env_remove("NODE_OPTIONS")
            .env_remove("PANOPTI_RESULTS")
            .current_dir(self.path("code"));
        command
    }

    fn scan(&self, args: &[&str]) -> Output {
        self.command(args).output().unwrap()
    }

    fn links(&self) -> String {
        let mut command = Command::new(env!("CARGO_BIN_EXE_panopticode"));
        command.arg("links").arg("--results");
        let o = command.arg(self.path("results")).output().unwrap();
        assert!(o.status.success(), "{}", errors(&o));
        String::from_utf8(o.stdout).unwrap()
    }

    /// How often a frontend ran.
    fn calls(&self) -> usize {
        fs::read_to_string(self.path("calls"))
            .unwrap_or_default()
            .lines()
            .count()
    }

    fn json(&self, file: &str) -> Value {
        serde_json::from_slice(&fs::read(self.path("results").join(file)).unwrap()).unwrap()
    }

    /// The files of a result with their bytes, without the log.
    fn result(&self, service: &str) -> BTreeMap<String, Vec<u8>> {
        fs::read_dir(self.path("results").join(service))
            .unwrap()
            .map(|e| e.unwrap())
            .filter(|e| e.path().is_file())
            .map(|e| {
                (
                    e.file_name().into_string().unwrap(),
                    fs::read(e.path()).unwrap(),
                )
            })
            .collect()
    }

    fn temp_is_empty(&self) -> bool {
        fs::read_dir(self.path("temp")).unwrap().next().is_none()
    }
}

fn errors(o: &Output) -> String {
    String::from_utf8_lossy(&o.stderr).into_owned()
}

fn unpacked(packed: &[u8]) -> String {
    let mut text = String::new();
    flate2::read::GzDecoder::new(packed)
        .read_to_string(&mut text)
        .unwrap();
    text
}

#[test]
fn a_frontend_that_is_too_old_says_so() {
    let place = Place::new("old-frontend");
    fs::write(place.service("one").join("mode"), "old").unwrap();
    place.commit();
    let o = place.scan(&["one"]);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    let message = errors(&o);
    assert!(message.contains("is older than version 1.0.0"), "{message}");
    assert!(message.contains("pc-fe@latest"), "{message}");
    assert!(!message.contains("go build"), "{message}");
}

#[test]
fn writes_all_files_of_a_result() {
    let place = Place::new("files");
    place.service("orders");
    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let result = place.result("orders");
    let names: Vec<&str> = result
        .keys()
        .map(String::as_str)
        .filter(|n| *n != ".lock")
        .collect();
    assert_eq!(
        names,
        [
            "answers.json.gz",
            "methods.json",
            "routes.json.gz",
            "scan.json"
        ]
    );
    assert!(
        unpacked(&result["routes.json.gz"]).starts_with(r#"{"format":"flow-findings","version":3"#)
    );
    let note = place.json("orders/scan.json");
    assert_eq!(note["service"], "orders");
    assert_eq!(note["level"], "all values");
    assert_eq!(note["frontend"]["packages"], 1);
    assert!(note["routes"].as_u64().unwrap() > 0, "{note}");
    assert!(errors(&o).contains("orders: "), "{}", errors(&o));
    assert!(place.temp_is_empty());
    assert!(!place.path("results/orders/.new").exists());
}

#[test]
fn keeps_the_facts_and_the_rules_on_request() {
    let place = Place::new("keep");
    place.service("orders");
    assert_eq!(place.scan(&["orders", "--keep"]).status.code(), Some(0));
    assert!(place
        .path("results/orders/facts/example.com_httpapi.pb")
        .is_file());
    let rules = fs::read_dir(place.path("results/orders/rules")).unwrap();
    let names: Vec<String> = rules
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(
        names.iter().any(|n| n.ends_with("-rules.toml")),
        "{names:?}"
    );
}

#[test]
fn an_unchanged_commit_is_not_scanned_again() {
    let place = Place::new("unchanged");
    let folder = place.service("orders");
    place.commit();
    let scan = |more: &[&str]| {
        // the results lie in the repository here: they are no change of the code
        let results = Path::new("panopti-results");
        let mut command = place.command_to(results, &[&["orders"], more].concat());
        let o = command.output().unwrap();
        assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
        errors(&o)
    };
    assert!(!scan(&[]).contains("unchanged"));
    let mut git = Command::new("git");
    git.args(["status", "--porcelain"]);
    let changed = git.current_dir(place.path("code")).output().unwrap();
    assert_eq!(String::from_utf8(changed.stdout).unwrap(), "");
    assert!(scan(&[]).contains("unchanged"));
    assert_eq!(place.calls(), 1);
    scan(&["--force"]);
    assert_eq!(place.calls(), 2);
    fs::write(place.path("rules.toml"), format!("{RULES}\n# new\n")).unwrap();
    scan(&[]);
    assert_eq!(place.calls(), 3);
    fs::write(folder.join("main.go"), "package main\n").unwrap();
    scan(&[]);
    scan(&[]);
    assert_eq!(place.calls(), 5);
    // the note says that the files are not those of the commit
    let note = || -> Value {
        let file = place.path("code/panopti-results/orders/scan.json");
        serde_json::from_slice(&fs::read(file).unwrap()).unwrap()
    };
    assert_eq!(note()["changed"], true);
    place.commit();
    scan(&[]);
    assert_eq!(note().get("changed"), None);
    // this file is no Go code, so the lines of the commit are right
    fs::write(folder.join("notes.txt"), "text").unwrap();
    scan(&[]);
    assert_eq!(note().get("changed"), None);
}

#[test]
fn a_change_of_ignored_generated_code_is_scanned() {
    let place = Place::new("ignored");
    let folder = place.service("orders");
    fs::write(place.path("code/.gitignore"), "*.pb.go\n*.txt\n").unwrap();
    fs::write(folder.join("orders.pb.go"), "package orders\n").unwrap();
    place.commit();
    let scan = |calls: usize| {
        assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
        assert_eq!(place.calls(), calls);
    };
    scan(1);
    scan(1);
    fs::write(folder.join("orders.pb.go"), "package orders // new\n").unwrap();
    scan(2);
    scan(2);
    // Go does not read this one
    fs::write(folder.join("notes.txt"), "text").unwrap();
    scan(2);
    // the user told git not to look at this one
    let git = |args: &[&str]| {
        let done = Command::new("git").args(args).current_dir(&folder).status();
        assert!(done.unwrap().success(), "{args:?}");
    };
    fs::write(folder.join("local.go"), "package orders\n").unwrap();
    git(&["add", "local.go"]);
    place.commit();
    scan(3);
    scan(3);
    git(&["update-index", "--skip-worktree", "local.go"]);
    fs::write(folder.join("local.go"), "package orders // new\n").unwrap();
    scan(4);
    scan(4);
    // a module cache in the repository is no code of the service
    let module = place.path("code/.cache/example.com/log@v1.2.0");
    fs::create_dir_all(&module).unwrap();
    fs::write(module.join("log.go"), "package log\n").unwrap();
    fs::write(place.path("code/.git/info/exclude"), ".cache\n").unwrap();
    scan(4);
}

#[test]
fn code_of_another_repository_is_always_scanned() {
    for is_ignored in [true, false] {
        let place = Place::new(&format!("nested-{is_ignored}"));
        let folder = place.service("orders");
        let library = place.path("code/log");
        fs::create_dir_all(&library).unwrap();
        fs::write(library.join("go.mod"), "module example.com/log\n").unwrap();
        let go_mod = "module example.com/httpapi\nreplace example.com/log => ../log\n";
        fs::write(folder.join("go.mod"), go_mod).unwrap();
        make_repository(&library);
        if is_ignored {
            fs::write(place.path("code/.gitignore"), "/log\n").unwrap();
        }
        place.commit();
        for calls in 1..3 {
            assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
            assert_eq!(place.calls(), calls);
        }
        // a changed Go file in a submodule is not the one of the commit
        fs::write(library.join("log.go"), "package log\n").unwrap();
        assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
        let changed = &place.json("orders/scan.json")["changed"];
        assert_eq!(changed.as_bool().unwrap_or(false), !is_ignored);
        // no Go code of this service uses the library any more
        fs::write(folder.join("go.mod"), "module example.com/httpapi\n").unwrap();
        fs::remove_file(library.join("log.go")).unwrap();
        place.commit();
        for _ in 0..2 {
            assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
            assert_eq!(place.calls(), 4);
        }
    }
}

#[test]
fn a_failed_scan_keeps_the_old_result() {
    let place = Place::new("failed");
    let folder = place.service("orders");
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let old = place.result("orders");
    let cases: [(&str, &[&str], &str); 4] = [
        ("broken", &[], "undefined: total"),
        ("", &["--memory-mb", "1"], "memory limit"),
        (
            "hang",
            &["--minutes", "0.05"],
            "the frontend reached the time limit",
        ),
        ("modules", &[], "example.com/lost@v1.0.0"),
    ];
    for (mode, more, reason) in cases {
        fs::write(folder.join("mode"), mode).unwrap();
        if mode == "modules" {
            fs::write(folder.join("no-modules"), "").unwrap();
        }
        let o = place.scan(&[&["orders"], more].concat());
        assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
        assert!(errors(&o).contains(reason), "{}", errors(&o));
        assert!(
            errors(&o).contains("The older result stays"),
            "{}",
            errors(&o)
        );
        let note = place.json("orders/failed.json");
        assert!(note["reason"].as_str().unwrap().contains(reason), "{note}");
        let mut now = place.result("orders");
        now.remove("failed.json");
        assert_eq!(now, old, "{reason}");
        assert!(place.temp_is_empty());
    }
    fs::remove_file(folder.join("no-modules")).unwrap();
    fs::write(folder.join("slow-modules"), "").unwrap();
    let o = place.scan(&["orders", "--minutes", "0.05"]);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    assert!(errors(&o).contains("go mod download"), "{}", errors(&o));
    fs::remove_file(folder.join("slow-modules")).unwrap();
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    assert!(!place.path("results/orders/failed.json").exists());
}

#[test]
fn a_signal_ends_all_programs_and_keeps_the_old_result() {
    let place = Place::new("signal");
    let folder = place.service("orders");
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let old = place.result("orders");
    fs::write(folder.join("mode"), "hang").unwrap();
    for signal in [libc::SIGINT, libc::SIGTERM] {
        let mut scan = place.command(&["orders"]);
        // the tests can run in the background of a shell, and there the signal is ignored
        let listen = move || {
            unsafe { libc::signal(signal, libc::SIG_DFL) };
            Ok(())
        };
        unsafe { scan.pre_exec(listen) };
        let mut scan = scan.stderr(Stdio::null()).spawn().unwrap();
        wait_until("the frontend runs", || place.path("pids").is_file());
        let pids = fs::read_to_string(place.path("pids")).unwrap();
        fs::remove_file(place.path("pids")).unwrap();
        unsafe { libc::kill(scan.id() as libc::pid_t, signal) };
        assert_eq!(scan.wait().unwrap().signal(), Some(signal));
        for pid in pids.split_whitespace() {
            let pid: libc::pid_t = pid.parse().unwrap();
            wait_until(
                "the programs are gone",
                || unsafe { libc::kill(pid, 0) } != 0,
            );
        }
        assert_eq!(place.result("orders"), old);
        assert!(!place.path("results/orders/.new").exists());
        assert!(place.temp_is_empty());
    }
}

fn wait_until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(
            start.elapsed() < Duration::from_secs(60),
            "not in time: {what}"
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
fn a_service_without_contracts_gets_a_warning() {
    let place = Place::new("alone");
    let folder = place.service("orders");
    fs::write(folder.join("mode"), "alone").unwrap();
    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(0));
    let words = "has no API method and calls no other service";
    assert!(errors(&o).contains(words), "{}", errors(&o));
}

#[test]
fn a_service_with_no_package_to_read_says_why() {
    let place = Place::new("left-out");
    let folder = place.service("orders");
    let file = folder.join("packages.json");
    let package = fs::read_to_string(&file).unwrap();
    let mocks = package.replacen("example.com/httpapi", "example.com/httpapi/mocks", 1);
    fs::write(&file, &mocks).unwrap();
    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(4));
    assert!(errors(&o).contains("are left out"), "{}", errors(&o));
    // one of two packages is left out
    fs::write(&file, package + &mocks).unwrap();
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let note = place.json("orders/scan.json");
    assert_eq!(note["frontend"]["packages"], 1);
    assert_eq!(note["frontend"]["left_out"], 1);
}

#[test]
fn a_named_class_fails_the_run() {
    let place = Place::new("fail-on");
    place.service("orders");
    assert_eq!(
        place.scan(&["orders", "--fail-on", "sql"]).status.code(),
        Some(3)
    );
    assert_eq!(
        place.scan(&["orders", "--fail-on", "exec"]).status.code(),
        Some(0)
    );
}

#[test]
fn a_link_to_a_folder_gives_the_service_its_name() {
    let place = Place::new("link");
    place.service("orders");
    std::os::unix::fs::symlink(place.path("code/orders"), place.path("code/shop-orders")).unwrap();
    assert_eq!(place.scan(&["shop-orders"]).status.code(), Some(0));
    assert_eq!(
        place.json("shop-orders/scan.json")["service"],
        "shop-orders"
    );
}

#[test]
fn a_cheaper_level_says_what_is_missing() {
    let place = Place::new("level");
    place.service("orders");
    let missing = "routes to services that are not scanned";
    let o = place.scan(&["orders", "--level", "3"]);
    assert_eq!(o.status.code(), Some(0));
    let text = String::from_utf8_lossy(&o.stdout);
    assert!(text.contains(missing), "{text}");
    // the other formats are for programs
    let o = place.scan(&["orders", "--level", "3", "--format", "json"]);
    assert!(errors(&o).contains(missing), "{}", errors(&o));
    assert!(serde_json::from_slice::<Value>(&o.stdout).is_ok());
    let level = place.json("orders/scan.json")["level"].clone();
    assert_eq!(level, "requests, only calls to scanned services");
}

#[test]
fn a_service_that_never_fits_tries_all_levels() {
    let place = Place::new("all-levels");
    place.service("orders");
    let o = place.scan(&["orders", "--memory-mb", "1"]);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    let note = place.json("orders/failed.json");
    let runs = note["engine"].as_array().unwrap();
    let levels: Vec<&str> = runs.iter().map(|r| r["level"].as_str().unwrap()).collect();
    assert_eq!(
        levels[..2],
        ["all values", "all values, less work"],
        "{note}"
    );
    assert_eq!(levels.last(), Some(&"requests, small limits"), "{note}");
}

#[test]
fn one_service_without_a_result_does_not_stop_the_others() {
    let place = Place::new("many");
    place.service("orders");
    let broken = place.service("billing");
    place.service("mailer");
    fs::write(broken.join("mode"), "broken").unwrap();
    let all = ["orders", "billing", "mailer", "--jobs", "3"];
    let o = place.scan(&all);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    for service in ["orders", "mailer"] {
        assert!(place
            .path("results")
            .join(service)
            .join("scan.json")
            .is_file());
    }
    assert!(place.path("results/billing/failed.json").is_file());
    assert!(!place.path("results/billing/scan.json").exists());

    // a program that reads the routes must see that a service has no answer
    let o = place.scan(&[&all[..], &["--format", "json"]].concat());
    let routes: Value = serde_json::from_slice(&o.stdout).unwrap();
    assert_eq!(routes["no_result"][0]["name"], "billing");
    let reason = routes["no_result"][0]["reason"].as_str().unwrap();
    assert!(reason.contains("undefined: total"), "{reason}");
    assert_eq!(routes["services"].as_array().unwrap().len(), 2);
}

#[test]
fn services_that_call_each_other_are_joined() {
    let place = Place::new("joined");
    place.service_with("orders", "orders");
    place.service_with("billing", "billing");
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let alone = place.json("orders/scan.json")["routes"].as_u64().unwrap();
    fs::remove_dir_all(place.path("results")).unwrap();
    fs::write(place.path("calls"), "").unwrap();

    let o = place.scan(&["orders", "billing"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    assert!(
        errors(&o).contains("round 2: new links for orders"),
        "{}",
        errors(&o)
    );
    // both services once, then only the one that calls the other
    assert_eq!(place.calls(), 3);
    assert!(place.path("results/.links/calls/orders.toml").is_file());
    assert!(place.json("orders/scan.json")["routes"].as_u64().unwrap() > alone);
    let routes = unpacked(&place.result("orders")["routes.json.gz"]);
    assert!(
        routes.contains("BillingService"),
        "no route goes into the other service"
    );

    // the links are there from the start now
    let again = place.scan(&["orders", "billing"]);
    assert!(!errors(&again).contains("round 2"), "{}", errors(&again));
    assert_eq!(again.stdout, o.stdout);
}

#[test]
fn a_service_scanned_alone_is_joined_with_the_results_that_exist() {
    let place = Place::new("joined-alone");
    place.service_with("orders", "orders");
    place.service_with("billing", "billing");
    place.commit();
    assert_eq!(place.scan(&["billing"]).status.code(), Some(0));

    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let routes = unpacked(&place.result("orders")["routes.json.gz"]);
    assert!(
        routes.contains("BillingService"),
        "no route goes into the other service"
    );
    // each service once: the links are made between the two programs
    assert_eq!(place.calls(), 2);
    let links = fs::read(place.path("results/.links/calls/orders.toml")).unwrap();

    // both ways to scan find nothing to do now
    for services in [&["orders"][..], &["orders", "billing"]] {
        let o = place.scan(services);
        assert!(errors(&o).contains("unchanged"), "{}", errors(&o));
        assert_eq!(place.calls(), 2, "{services:?}");
    }
    let same = fs::read(place.path("results/.links/calls/orders.toml")).unwrap();
    assert_eq!(same, links);
}

#[test]
fn a_scan_can_leave_the_join_of_the_other_services_for_later() {
    let place = Place::new("join-later");
    place.service_with("orders", "orders");
    place.service_with("billing", "billing");
    place.commit();
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let before = fs::read(place.path("results/.links/outside/orders.toml")).unwrap();

    let o = place.scan(&["billing", "--join-later"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    assert!(!errors(&o).contains("scan them again"), "{}", errors(&o));
    let after = fs::read(place.path("results/.links/outside/orders.toml")).unwrap();
    assert_eq!(after, before);
    assert!(place
        .links()
        .contains("Scan these 1 services again: orders"));

    // its own links are there, and the join finds them up to date
    let o = place.scan(&["orders", "--join-later"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let routes = unpacked(&place.result("orders")["routes.json.gz"]);
    assert!(
        routes.contains("BillingService"),
        "no route goes into the other service"
    );
    assert!(place.links().contains("No service needs a new scan."));
}

#[test]
fn many_services_with_a_later_join_are_joined_with_the_results_that_are_there() {
    let place = Place::new("join-later-many");
    place.service_with("orders", "orders");
    place.service_with("billing", "billing");
    place.commit();
    let o = place.scan(&["billing", "orders", "--join-later"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    assert_eq!(place.calls(), 2);
    let routes = unpacked(&place.result("orders")["routes.json.gz"]);
    assert!(
        routes.contains("BillingService"),
        "no route goes into the other service"
    );
}

#[test]
fn a_new_server_names_the_services_that_call_it() {
    let place = Place::new("new-server");
    place.service_with("orders", "orders");
    place.service_with("billing", "billing");
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let o = place.scan(&["billing"]);
    assert!(
        errors(&o).contains("the links of these services changed too, scan them again: orders"),
        "{}",
        errors(&o)
    );

    // `orders` still needs a scan, also when the links of it are written
    for _ in 0..2 {
        assert!(place
            .links()
            .contains("Scan these 1 services again: orders"));
    }
    let o = place.scan(&["billing"]);
    assert!(
        errors(&o).contains("scan them again: orders"),
        "{}",
        errors(&o)
    );
    let o = place.scan(&["orders"]);
    assert!(!errors(&o).contains("scan them again"), "{}", errors(&o));
    assert!(place.links().contains("No service needs a new scan."));

    // a scan without a result would have none again
    fs::remove_dir_all(place.path("results/billing")).unwrap();
    assert!(place.links().contains("again: orders"));
    assert!(place.links().contains("again: orders"));
    fs::write(place.path("code/orders/mode"), "broken").unwrap();
    assert!(errors(&place.scan(&["orders"])).contains("undefined: total"));
    assert!(place.links().contains("No service needs a new scan."));
}

#[test]
fn wrong_input_stops_before_the_first_scan() {
    let place = Place::new("input");
    place.service("orders");
    fs::create_dir_all(place.path("code/empty")).unwrap();
    fs::create_dir_all(place.path("code/other/orders")).unwrap();
    fs::write(
        place.path("code/other/orders/go.mod"),
        "module example.com/x\n",
    )
    .unwrap();
    fs::write(place.path("wrong.toml"), "[[sink]]\ncalle = \"x\"\n").unwrap();
    let wrong = place.path("wrong.toml").display().to_string();
    fs::create_dir_all(place.path("code/upper/Orders")).unwrap();
    fs::write(place.path("code/upper/Orders/go.mod"), "module y\n").unwrap();
    let cases: [(&[&str], &str); 11] = [
        (&["orders", "empty"], "has no go.mod file"),
        // some file systems have only one folder for these two
        (&["orders", "upper/Orders"], "have the same name"),
        (
            &["orders", "--memory-mb", "0"],
            "--memory-mb: give a number over 0",
        ),
        (&["orders", "nowhere"], "cannot open the folder nowhere"),
        (&["orders", "other/orders"], "have the same name"),
        (
            &["orders", "empty", "--name", "x"],
            "--name works only with one folder",
        ),
        (&["orders", "--name", "a/b"], "is no name for a service"),
        (
            &["orders", "--go-frontend", "no-such-frontend"],
            "go install github.com/panoptiorg/panoptife-go",
        ),
        (
            &["orders", "--language", "typescript"],
            "has no package.json or tsconfig.json file",
        ),
        (&["orders", "--rules", &wrong], "wrong.toml"),
        (
            &["orders", "--leave-out", "("],
            "--leave-out is no regular expression",
        ),
    ];
    for (args, message) in cases {
        let o = place.scan(args);
        assert_eq!(o.status.code(), Some(1), "{args:?}: {}", errors(&o));
        assert!(errors(&o).contains(message), "{args:?}: {}", errors(&o));
    }
    let o = place.scan(&["orders", "--fail-on", "sqls"]);
    assert_eq!(o.status.code(), Some(2));
    assert!(
        errors(&o).contains("unknown class \"sqls\""),
        "{}",
        errors(&o)
    );
    assert_eq!(place.calls(), 0);

    let mut command = place.command(&["orders"]);
    let only_git = place.path("only-frontend");
    fs::create_dir_all(&only_git).unwrap();
    fs::copy(place.path("bin/pc-fe"), only_git.join("pc-fe")).unwrap();
    let o = command.env("PATH", &only_git).output().unwrap();
    assert!(errors(&o).contains("no program `go`"), "{}", errors(&o));
}

#[test]
fn a_results_folder_that_cannot_be_written_is_an_error() {
    let place = Place::new("unwritable");
    place.service("orders");
    fs::write(place.path("results"), "a file").unwrap();
    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(1));
    assert!(
        errors(&o).contains("Choose another one with --results"),
        "{}",
        errors(&o)
    );
}

/// All files below a folder with their contents; a link has the path that it names.
fn files(folder: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut all = BTreeMap::new();
    for entry in fs::read_dir(folder).unwrap() {
        let path = entry.unwrap().path();
        if path.is_symlink() {
            let target = fs::read_link(&path).unwrap();
            all.insert(path, target.into_os_string().into_encoded_bytes());
        } else if path.is_dir() {
            all.extend(files(&path));
        } else {
            all.insert(path.clone(), fs::read(path).unwrap());
        }
    }
    all
}

#[test]
fn a_folder_with_other_files_is_no_place_for_a_result() {
    let place = Place::new("foreign");
    let folder = place.service("orders");
    // the names that a scan writes
    for name in ["log", "rules", "facts"] {
        fs::create_dir_all(folder.join(name)).unwrap();
        fs::write(folder.join(name).join("log.go"), "package log\n").unwrap();
    }
    fs::write(folder.join("methods.json"), "{}").unwrap();
    let before = files(&folder);
    for more in [&[][..], &["--keep"]] {
        // the result of the service `orders` has the place of its code
        let mut scan = place.command_to(Path::new("."), &[&["orders"], more].concat());
        let o = scan.output().unwrap();
        assert_ne!(o.status.code(), Some(0));
        assert!(
            errors(&o).contains("has files that no scan wrote"),
            "{}",
            errors(&o)
        );
        assert_eq!(files(&folder), before);
    }
    // an empty file with the name of the lock changes nothing
    fs::write(folder.join(".lock"), "").unwrap();
    let mut scan = place.command_to(Path::new("."), &["orders"]);
    assert_ne!(scan.output().unwrap().status.code(), Some(0));
    assert!(folder.join("log/log.go").is_file());
}

#[test]
fn a_scan_that_was_stopped_at_its_start_does_not_block_the_next_one() {
    let place = Place::new("stopped");
    place.service("orders");
    let folder = place.path("results/orders");
    fs::create_dir_all(folder.join("log")).unwrap();
    fs::create_dir_all(folder.join(".new")).unwrap();
    fs::write(folder.join(".lock"), "").unwrap();
    fs::write(folder.join("log/engine.txt"), "text").unwrap();
    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
}

#[test]
fn a_link_in_the_results_leads_nowhere() {
    use std::os::unix::fs::symlink;
    // a repository from somebody else can have prepared results
    let place = Place::new("links");
    place.service_with("orders", "orders");
    let precious = place.path("precious");
    fs::create_dir_all(precious.join("folder")).unwrap();
    fs::write(precious.join("notes.txt"), "do not lose this").unwrap();
    let before = files(&precious);
    let results = place.path("results");
    let service = results.join("orders");
    let cases: [(&str, &Path, &str); 5] = [
        ("the results folder", &results, "folder"),
        ("the folder of the service", &service, "folder"),
        ("the lock", &service.join(".lock"), "notes.txt"),
        ("the folder of all links", &results.join(".links"), "folder"),
        ("one kind of links", &results.join(".links/calls"), "folder"),
    ];
    for (what, link, target) in cases {
        assert_eq!(place.scan(&["orders"]).status.code(), Some(0), "{what}");
        if link.is_dir() {
            fs::remove_dir_all(link).unwrap();
        } else {
            fs::remove_file(link).unwrap();
        }
        symlink(precious.join(target), link).unwrap();
        let o = place.scan(&["orders", "--force"]);
        assert_ne!(o.status.code(), Some(0), "{what}: {}", errors(&o));
        assert!(
            errors(&o).contains("symbolic link"),
            "{what}: {}",
            errors(&o)
        );
        assert_eq!(files(&precious), before, "{what}");
        fs::remove_file(link).unwrap();
    }
    // a file that a scan writes again is a new file
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    for file in [
        "orders/scan.json",
        "orders/routes.json.gz",
        "orders/methods.json",
    ] {
        fs::remove_file(results.join(file)).unwrap();
        symlink(precious.join("notes.txt"), results.join(file)).unwrap();
    }
    fs::remove_dir_all(service.join("log")).unwrap();
    symlink(precious.join("folder"), service.join("log")).unwrap();
    let _ = place.scan(&["orders", "--force"]);
    assert_eq!(files(&precious), before);
}

#[test]
fn another_service_with_the_same_name_replaces_no_result() {
    let place = Place::new("same-name");
    place.service("orders");
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let old = place.result("orders");
    let other = place.service("other/orders");
    let o = place.scan(&["other/orders"]);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    assert!(errors(&o).contains("--name"), "{}", errors(&o));
    assert_eq!(place.result("orders"), old);
    let o = place.scan(&["other/orders", "--name", "orders2"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    // the folder of a service can move
    fs::remove_dir_all(place.path("code/orders")).unwrap();
    fs::rename(&other, place.path("code/orders")).unwrap();
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    // the same folder is in a repository now
    place.commit();
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    // and the service moves inside of it
    fs::create_dir_all(place.path("code/services")).unwrap();
    fs::rename(
        place.path("code/orders"),
        place.path("code/services/orders"),
    )
    .unwrap();
    let o = place.scan(&["services/orders"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
}

#[test]
fn a_service_can_get_its_own_repository() {
    let place = Place::new("own-repository");
    let service = place.service("orders");
    place.commit();
    git(
        &place.path("code"),
        "remote add origin https://example.com/team/all.git",
    );
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    make_repository(&service);
    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    // and it can be a part of the other repository again
    fs::remove_dir_all(service.join(".git")).unwrap();
    let o = place.scan(&["orders"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
}

#[test]
fn git_starts_no_program_of_the_repository() {
    let place = Place::new("hostile");
    place.service("orders");
    place.commit();
    let spy = place.path("spy");
    let script = place.path("bin/spy.sh");
    fs::write(&script, format!("#!/bin/sh\ntouch {}\n", spy.display())).unwrap();
    fs::set_permissions(&script, fs::Permissions::from_mode(0o755)).unwrap();
    let hooks = place.path("code/.git/hooks");
    fs::create_dir_all(&hooks).unwrap();
    fs::copy(&script, hooks.join("post-index-change")).unwrap();
    let set = Command::new("git")
        .args(["config", "core.fsmonitor"])
        .arg(&script)
        .current_dir(place.path("code"))
        .status()
        .unwrap();
    assert!(set.success());
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    assert!(!spy.exists());
}

#[test]
fn a_typescript_project_is_scanned_with_its_own_frontend_and_rules() {
    let place = Place::new("ts");
    let folder = place.project("web");
    // the prepared facts are from Go code
    let starts = Path::new(env!("CARGO_MANIFEST_DIR")).join("../rules/go/starts.toml");
    let o = place.scan(&[
        "web",
        "--keep",
        "--memory-mb",
        "900",
        "--leave-out",
        "^@acme/",
        "--rules",
        starts.to_str().unwrap(),
    ]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    let note = place.json("web/scan.json");
    assert_eq!(note["language"], "typescript");
    assert!(note["routes"].as_u64().unwrap() > 0, "{note}");
    assert_eq!(note.get("missing_packages"), None);
    let classes = note["classes"].as_array().unwrap();
    // only the rules for TypeScript have this class
    assert!(classes.contains(&"html".into()));
    let log = fs::read_to_string(place.path("results/web/log/frontend.txt")).unwrap();
    let options = "options: --max-old-space-size=900, more: --leave-out ^@acme/";
    assert!(log.contains(options), "{log}");
    let rules = fs::read_dir(place.path("results/web/rules")).unwrap();
    let names: Vec<String> = rules
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    assert!(names.iter().any(|n| n.ends_with("-globals.toml")));
    assert!(!names.iter().any(|n| n.ends_with("-go-std.toml")));
    // a tsconfig.json is sufficient
    fs::rename(folder.join("package.json"), folder.join("tsconfig.json")).unwrap();
    assert_eq!(place.scan(&["web"]).status.code(), Some(0));
    assert_eq!(place.calls(), 2);
}

#[test]
fn one_call_scans_services_of_both_languages() {
    let place = Place::new("both");
    place.service("orders");
    place.project("web");
    let o = place.scan(&["orders", "web", "--jobs", "2"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    assert_eq!(place.json("orders/scan.json")["language"], "go");
    assert_eq!(place.json("web/scan.json")["language"], "typescript");
    // a class of one of the languages is no typo
    let o = place.scan(&["orders", "web", "--fail-on", "html,queue"]);
    assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
    // a frontend is only necessary for its own language
    fs::remove_file(place.path("bin/pc-fe-ts")).unwrap();
    assert_eq!(place.scan(&["orders"]).status.code(), Some(0));
    let o = place.scan(&["web", "--ts-frontend", "no-such-frontend"]);
    assert_eq!(o.status.code(), Some(1));
    let message = "See https://github.com/panoptiorg/panoptife-ts#install";
    assert!(errors(&o).contains(message), "{}", errors(&o));
}

#[test]
fn an_option_names_the_language_of_a_folder_with_both() {
    let place = Place::new("language");
    let folder = place.service("orders");
    fs::write(folder.join("package.json"), "{}\n").unwrap();
    for (more, language) in [
        (&[][..], "go"),
        (&["--language", "typescript"], "typescript"),
        (&["--language", "go"], "go"),
    ] {
        let o = place.scan(&[&["orders"], more].concat());
        assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
        assert_eq!(place.json("orders/scan.json")["language"], language);
    }
}

#[test]
fn a_typescript_frontend_that_fails_says_why() {
    let place = Place::new("ts-broken");
    let folder = place.project("web");
    fs::write(folder.join("mode"), "broken").unwrap();
    let o = place.scan(&["web"]);
    assert_eq!(o.status.code(), Some(4), "{}", errors(&o));
    let message = errors(&o);
    assert!(
        message.contains("stopped with exit code 1") && message.contains("cannot read this"),
        "{message}"
    );
    assert!(!message.contains("go build"), "{message}");

    let frontend = place.path("bin/pc-fe-ts");
    let old = "[ \"$1\" = --version ] || { echo \"error: unknown command '$1'\" >&2; exit 2; }";
    fs::write(&frontend, format!("#!/bin/sh\n{old}\n")).unwrap();
    let message = errors(&place.scan(&["web"]));
    assert!(message.contains("needs a newer one"), "{message}");
    fs::write(&frontend, "#!/bin/sh\necho 'no node' >&2\nexit 127\n").unwrap();
    let message = errors(&place.scan(&["web"]));
    assert!(
        message.contains("no node") && message.contains("Node.js 22"),
        "{message}"
    );
}

#[test]
fn a_typescript_project_is_scanned_again_after_a_change() {
    let place = Place::new("ts-unchanged");
    // the program on the PATH is a link into its package
    let package = place.path("package");
    fs::create_dir_all(package.join("bin")).unwrap();
    fs::create_dir_all(package.join("dist")).unwrap();
    let script = package.join("bin/pc-fe-ts");
    fs::rename(place.path("bin/pc-fe-ts"), &script).unwrap();
    std::os::unix::fs::symlink(&script, place.path("bin/pc-fe-ts")).unwrap();

    let folder = place.project("web");
    place.commit();
    let scan = |calls: usize, what: &str| {
        // the second scan finds nothing to do
        for _ in 0..2 {
            // the results are JSON files that git ignores: they are no change of the code
            let mut command = place.command_to(Path::new("panopti-results"), &["web"]);
            let o = command.output().unwrap();
            assert_eq!(o.status.code(), Some(0), "{what}: {}", errors(&o));
            assert_eq!(place.calls(), calls, "{what}: {}", errors(&o));
        }
    };
    let change = |file: &str| fs::write(folder.join(file), "// new\n").unwrap();
    scan(1, "the first one");
    change("node_modules/.package-lock.json");
    scan(2, "other packages are installed");
    fs::create_dir_all(place.path("code/node_modules")).unwrap();
    fs::write(place.path("code/node_modules/.modules.yaml"), "a: 1\n").unwrap();
    fs::write(place.path("code/.git/info/exclude"), "/node_modules\n").unwrap();
    scan(3, "packages in the folder above");
    change("src/api.gen.ts");
    scan(4, "generated code that git ignores");
    change("node_modules/a.ts");
    scan(4, "a file of a package");
    fs::write(package.join("dist/cli.js"), "// new\n").unwrap();
    scan(5, "another frontend");
    change("src/a.ts");
    place.commit();
    scan(6, "a commit");
    // without a commit, each scan reads the files
    change("src/a.ts");
    fs::write(folder.join("src/a.ts"), "export const a = 2;\n").unwrap();
    for calls in [7, 8] {
        let mut command = place.command_to(Path::new("panopti-results"), &["web"]);
        assert_eq!(command.output().unwrap().status.code(), Some(0));
        assert_eq!(place.calls(), calls);
    }
}

#[test]
fn a_file_with_a_syntax_error_has_its_name_in_the_answer() {
    let place = Place::new("ts-typo");
    let folder = place.project("web");
    fs::write(folder.join("mode"), "typo").unwrap();
    place.commit();
    let sentence = "1 file has a syntax error, so routes through it can be missing: src/a.ts:4.";
    // also when nothing is scanned
    for _ in 0..2 {
        let o = place.scan(&["web"]);
        assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
        let text = String::from_utf8_lossy(&o.stdout).into_owned();
        assert_eq!(text.matches(sentence).count(), 1, "{text}");
    }
    let note = place.json("web/scan.json");
    assert_eq!(note["broken_files"], serde_json::json!(["src/a.ts:4"]));
}

#[test]
fn a_project_without_its_packages_gets_a_warning() {
    let place = Place::new("ts-packages");
    let folder = place.project("web");
    fs::remove_dir_all(folder.join("node_modules")).unwrap();
    // nothing is missing when the project needs no package
    let o = place.scan(&["web"]);
    assert!(!errors(&o).contains("npm ci"), "{}", errors(&o));
    let needs = r#"{"dependencies": {"express": "^4.21.0"}}"#;
    fs::write(folder.join("package.json"), needs).unwrap();
    place.commit();
    // also when nothing is scanned
    for _ in 0..2 {
        let o = place.scan(&["web"]);
        assert_eq!(o.status.code(), Some(0), "{}", errors(&o));
        let warning = "Run `npm ci --ignore-scripts` in its folder";
        assert_eq!(errors(&o).matches(warning).count(), 1, "{}", errors(&o));
        let note = place.json("web/scan.json");
        assert_eq!(note["missing_packages"], "npm ci --ignore-scripts");
    }
    assert_eq!(place.calls(), 2);
    fs::create_dir(folder.join("node_modules")).unwrap();
    let o = place.scan(&["web"]);
    assert!(!errors(&o).contains("npm ci"), "{}", errors(&o));
    assert_eq!(place.calls(), 3);
}
