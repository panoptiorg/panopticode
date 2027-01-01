//! `panopticode ask`, on the made-up results of three services: `orders` calls `billing`, and `ledger` was not finished.

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

const BUY: &str = "(*acme.com/orders/app.Server).Buy";
const SAVE: &str = "acme.com/orders/app.save";
const CHARGE: &str = "(*acme.com/billing/app.Server).Charge";
const GUESS: &str = "dispatch: acme.com/billing/app.Store.Put has many implementations";

const SERVER_GO: &str = r#"package app

import "log"

func (s *Server) Buy(ctx context.Context, r *pb.Order) (*pb.Reply, error) {
	if r.GetID() != "" {
		save(r.GetID())
	}
	return s.billing.Charge(ctx, &pb.ChargeRequest{Payer: r.GetEmail()})
}

func save(id string) {
	log.Print(id)
}

func other() {}
"#;

/// The key of a contract, the same on both sides of a call.
fn key(contract: &str) -> String {
    let mut hash = Sha256::new();
    for part in ["", "", contract, "grpc"] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part);
    }
    hex::encode(hash.finalize())
}

/// Writes the findings of one service in the form of the engine.
#[derive(Default)]
struct Findings {
    tables: [Vec<String>; 3],
    hops: Vec<Value>,
    findings: Vec<Value>,
}

const FILES: usize = 0;
const FUNCTIONS: usize = 1;
const STRINGS: usize = 2;

type At<'a> = (&'a str, &'a str, u32);

impl Findings {
    fn number(&mut self, table: usize, text: &str) -> usize {
        let table = &mut self.tables[table];
        table.iter().position(|t| t == text).unwrap_or_else(|| {
            table.push(text.to_string());
            table.len() - 1
        })
    }

    /// `steps`: (function, file, line) and the text of each step. The first one is the source, the last one the sink.
    fn add(
        &mut self,
        source: &str,
        sink: &str,
        class: &str,
        steps: &[(At, &str)],
        guesses: &[&str],
    ) {
        let mut route = Vec::new();
        for ((function, file, line), text) in steps {
            let (step, text) = (self.number(STRINGS, "step"), self.number(STRINGS, text));
            let (function, file) = (self.number(FUNCTIONS, function), self.number(FILES, file));
            let hop = json!([
                0, step, function, 0, file, line, text, null, null, null, 0, 0, 0, 0, 0, 0, 0
            ]);
            route.push(self.hops.len());
            self.hops.push(hop);
        }
        let (first, last) = (steps[0].0, steps[steps.len() - 1].0);
        let rule = self.number(STRINGS, source);
        let source = json!([
            rule,
            self.number(FILES, first.1),
            first.2,
            self.number(FUNCTIONS, first.0)
        ]);
        let (rule, class) = (self.number(STRINGS, sink), self.number(STRINGS, class));
        let sink = json!([
            rule,
            class,
            self.number(FILES, last.1),
            last.2,
            self.number(FUNCTIONS, last.0),
            0
        ]);
        let tier = if guesses.is_empty() { 1 } else { 2 };
        let guesses: Vec<usize> = guesses.iter().map(|g| self.number(STRINGS, g)).collect();
        self.findings.push(json!([
            source,
            sink,
            [],
            0,
            tier,
            guesses,
            [],
            [],
            false,
            true,
            [],
            route,
            true,
            [],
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

    fn write(&self, folder: &Path) {
        let doc = json!({
            "format": flow::cli::FINDINGS_FORMAT, "version": flow::cli::FINDINGS_VERSION,
            "files": self.tables[FILES], "functions": self.tables[FUNCTIONS], "strings": self.tables[STRINGS],
            "hop_fields": flow::cli::HOP_FIELDS, "hops": self.hops,
            "finding_fields": flow::cli::FINDING_FIELDS, "source_fields": flow::cli::SOURCE_FIELDS,
            "sink_fields": flow::cli::SINK_FIELDS, "alt_fields": [], "alts": [], "findings": self.findings,
        });
        let file = std::fs::File::create(folder.join("routes.json.gz")).unwrap();
        let mut file = flate2::write::GzEncoder::new(file, flate2::Compression::fast());
        file.write_all(doc.to_string().as_bytes()).unwrap();
        file.finish().unwrap();
    }
}

/// A folder with results, and a git repository with the code of `orders`.
struct Shop {
    folder: PathBuf,
}

impl Drop for Shop {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

impl Shop {
    fn new(name: &str) -> Shop {
        let folder =
            std::env::temp_dir().join(format!("panopticode-ask-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let shop = Shop { folder };
        std::fs::create_dir_all(shop.repo().join("app")).unwrap();
        shop.git(&["init", "-q"]);
        // many repositories hide generated files in a diff: this must not hide a change
        std::fs::write(shop.repo().join(".gitattributes"), "*.go -diff\n").unwrap();
        let commit = shop.commit(SERVER_GO);
        shop.orders(&commit);
        shop.billing();
        std::fs::create_dir_all(shop.results().join("ledger")).unwrap();
        shop
    }

    fn results(&self) -> PathBuf {
        self.folder.join("results")
    }

    fn repo(&self) -> PathBuf {
        self.folder.join("repo")
    }

    fn git(&self, arguments: &[&str]) -> String {
        let mut git = Command::new("git");
        git.arg("-C").arg(self.repo()).args([
            "-c",
            "user.name=a",
            "-c",
            "user.email=a@example.com",
        ]);
        let done = git
            .args(["-c", "commit.gpgsign=false"])
            .args(arguments)
            .output()
            .unwrap();
        assert!(
            done.status.success(),
            "{}",
            String::from_utf8_lossy(&done.stderr)
        );
        String::from_utf8(done.stdout).unwrap().trim().to_string()
    }

    fn commit(&self, server_go: &str) -> String {
        std::fs::write(self.repo().join("app/server.go"), server_go).unwrap();
        let test = format!("package app\n\nfunc TestBuy() {{ {} }}\n", server_go.len());
        std::fs::write(self.repo().join("app/server_test.go"), test).unwrap();
        self.git(&["add", "."]);
        self.git(&["commit", "-qm", "x"]);
        self.git(&["rev-parse", "HEAD"])
    }

    fn write(&self, service: &str, methods: Value, scan: Value, findings: &Findings) {
        let folder = self.results().join(service);
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("methods.json"), methods.to_string()).unwrap();
        std::fs::write(folder.join("scan.json"), scan.to_string()).unwrap();
        findings.write(&folder);
    }

    fn orders(&self, commit: &str) {
        let methods = json!({
            "entries": [
                {"func": BUY, "file": "app/server.go", "line": 5, "kind": "grpc", "contract": key("pb.Orders/Buy"),
                 "params": [[1, "*acme.com/pb.Order"]]},
                {"func": "acme.com/orders/app.health", "file": "app/http.go", "line": 8, "kind": "http",
                 "contract": "h1", "params": []}],
            "clients": [{"callee": "pb.Billing/Charge", "func": BUY, "file": "app/server.go", "line": 9, "remote": true,
                         "args": ["context.Context", "*acme.com/pb.ChargeRequest"]}],
            "fields": {"acme.com/pb.Order": {"ID": "1", "Email": "2"}},
            "types": {"acme.com/pb.Order": {"ID": "string", "Email": "string"}}});
        let mut f = Findings::default();
        let (id, email) = (
            "endpoint grpc @ facme%2ecom/pb%2eOrder%23ID",
            "endpoint grpc @ facme%2ecom/pb%2eOrder%23Email",
        );
        let start = (BUY, "app/server.go", 5);
        f.add(
            id,
            "log.Print",
            "log",
            &[
                (start, "the request"),
                ((BUY, "app/server.go", 7), "call save"),
                ((SAVE, "app/server.go", 13), "log.Print"),
            ],
            &[],
        );
        f.add(
            email,
            "charge",
            "rpc|pb.Billing/Charge|1|Payer",
            &[
                (start, "the request"),
                ((BUY, "app/server.go", 9), "the field Payer"),
            ],
            &[],
        );
        f.add(
            "(net/http.Header).Get",
            "log.Print",
            "log",
            &[
                (("acme.com/orders/app.health", "app/http.go", 9), "read"),
                (
                    ("acme.com/orders/app.health", "app/http.go", 10),
                    "log.Print",
                ),
            ],
            &[],
        );
        self.write(
            "orders",
            methods,
            json!({"service": "orders", "commit": commit, "level": "all values"}),
            &f,
        );
    }

    fn billing(&self) {
        let methods = json!({
            "entries": [{"func": CHARGE, "file": "app/charge.go", "line": 4, "kind": "grpc",
                         "contract": key("pb.Billing/Charge"), "params": [[1, "*acme.com/pb.ChargeRequest"]]}],
            "fields": {"acme.com/pb.ChargeRequest": {"Payer": "1", "Note": "2"}},
            "types": {"acme.com/pb.ChargeRequest": {"Payer": "string", "Note": "string"}}});
        let mut f = Findings::default();
        let payer = "endpoint grpc @ facme%2ecom/pb%2eChargeRequest%23Payer";
        let start = (CHARGE, "app/charge.go", 4);
        f.add(
            payer,
            "log.Printf",
            "log",
            &[
                (start, "the request"),
                ((CHARGE, "app/charge.go", 6), "log.Printf"),
            ],
            &[],
        );
        f.add(
            payer,
            "(*database/sql.DB).Exec",
            "sql",
            &[
                (start, "the request"),
                ((CHARGE, "app/charge.go", 8), "Exec"),
            ],
            &[GUESS],
        );
        let bank = "rpc|bank.Bank/Pay|3|Account";
        f.add(
            payer,
            "pay",
            bank,
            &[
                (start, "the request"),
                ((CHARGE, "app/charge.go", 9), "the field Account"),
            ],
            &[],
        );
        self.write(
            "billing",
            methods,
            json!({"service": "billing", "level": "requests, small limits"}),
            &f,
        );
    }

    fn ask(&self, arguments: &[&str]) -> Output {
        let mut program = Command::new(env!("CARGO_BIN_EXE_panopticode"));
        program
            .arg("ask")
            .env("PANOPTI_RESULTS", self.results())
            .args(arguments)
            .output()
            .unwrap()
    }

    fn text(&self, arguments: &[&str]) -> String {
        let done = self.ask(arguments);
        assert!(
            done.status.success(),
            "{arguments:?}: {}",
            String::from_utf8_lossy(&done.stderr)
        );
        String::from_utf8(done.stdout).unwrap()
    }

    fn json(&self, arguments: &[&str]) -> Value {
        serde_json::from_str(&self.text(&[arguments, &["--json"]].concat())).unwrap()
    }

    fn error(&self, arguments: &[&str]) -> (Option<i32>, String) {
        let done = self.ask(arguments);
        (done.status.code(), String::from_utf8(done.stderr).unwrap())
    }
}

#[track_caller]
fn has(text: &str, part: &str) {
    assert!(text.contains(part), "`{part}` is not in:\n{text}");
}

#[test]
fn starts_lists_each_way_into_the_service() {
    let shop = Shop::new("starts");
    let text = shop.text(&["starts", "orders"]);
    has(&text, "- `app.Server.Buy`: 2 strong routes, 0 with a guess");
    has(
        &text,
        "the value of `http.Header.Get`, read in `app.health`: 1 strong route",
    );
    // a handler from which no data arrives at an end is there too
    has(
        &text,
        "the HTTP request of `app.health`: 0 strong routes, 0 with a guess",
    );
    assert_eq!(shop.json(&["starts", "orders"])["starts"][0]["strong"], 2);
}

#[test]
fn api_shows_where_the_data_of_a_method_goes() {
    let shop = Shop::new("api");
    let text = shop.text(&["api", "orders", "buy"]);
    has(&text, "**2 strong routes, 0 with a guess.**");
    has(
        &text,
        "1. sure: `ID` of `app.Server.Buy` -> log line (text) `app/server.go:13`, 3 steps",
    );
    has(
        &text,
        "field of pb.Billing/Charge field Payer `app/server.go:9`",
    );
    assert!(!text.contains("no other scanned service"));
    has(&text, "this answer is no proof");
    let answer = shop.json(&["api", "orders", "Buy", "--kinds", "call"]);
    assert_eq!(answer["strong"].as_array().unwrap().len(), 1);
    assert_eq!(answer["strong"][0]["end"]["scanned"], true);
    // a call that leaves the scanned services
    has(
        &shop.text(&["api", "billing", "Charge"]),
        "bank.Bank/Pay field Account; no other scanned service has this method",
    );
}

#[test]
fn routes_with_a_guess_need_an_option() {
    let shop = Shop::new("guesses");
    let text = shop.text(&["api", "billing", "Charge"]);
    has(
        &text,
        "**2 strong routes, 1 with a guess (use --guesses to see them).**",
    );
    has(&text, "billing is too large for a full scan");
    assert!(!text.contains("app/charge.go:8"));
    let text = shop.text(&["api", "billing", "Charge", "--guesses"]);
    has(
        &text,
        "guess: `Payer` of `app.Server.Charge` -> text of an SQL statement `app/charge.go:8`",
    );
    has(
        &text,
        "guess: dispatch: app.Store.Put has many implementations",
    );
    // the question `why` shows the guess, because it asks for this place
    has(
        &shop.text(&["why", "billing", "Charge", "charge.go:8"]),
        "Check this first",
    );
}

#[test]
fn place_finds_the_methods_of_a_line() {
    let shop = Shop::new("place");
    has(
        &shop.text(&["place", "orders", "server.go:13"]),
        "`ID` of `app.Server.Buy`",
    );
    let nothing = shop.text(&["place", "orders", "app/server.go:6"]);
    has(&nothing, "**0 strong routes");
    has(
        &nothing,
        "Other lines of this file have one: `app/server.go:9`, `app/server.go:13`",
    );
    has(
        &shop.text(&["place", "orders", "erver.go:13"]),
        "No route ends in a file `erver.go`",
    );
}

#[test]
fn why_shows_the_code_of_each_step() {
    let shop = Shop::new("why");
    let repo = shop.repo();
    let repo = repo.to_str().unwrap();
    // the code is from the scanned commit, not from the files as they are now
    std::fs::write(shop.repo().join("app/server.go"), "package app\n").unwrap();
    let text = shop.text(&[
        "why",
        "orders",
        "Buy",
        "server.go:9",
        "--code",
        "--repo",
        repo,
    ]);
    has(
        &text,
        "   2. `app/server.go:9` app.Server.Buy: the field Payer",
    );
    has(
        &text,
        "> `return s.billing.Charge(ctx, &pb.ChargeRequest{Payer: r.GetEmail()})`",
    );
    let text = shop.text(&["api", "orders", "Buy", "--steps", "--code", "--repo", repo]);
    has(&text, "> `log.Print(id)`");
    let (code, error) = shop.error(&["why", "orders", "Buy", "server.go:9", "--code"]);
    assert_eq!(code, Some(1));
    has(&error, "--repo");
}

#[test]
fn change_finds_the_routes_through_the_changed_functions() {
    let shop = Shop::new("change");
    let repo = shop.repo();
    let repo = repo.to_str().unwrap();
    shop.commit(&SERVER_GO.replace("log.Print(id)", "log.Print(\"new\", id)"));
    for change in ["HEAD~1..HEAD", "HEAD~1...", "HEAD"] {
        let answer = shop.json(&["change", "orders", change, "--repo", repo]);
        assert_eq!(
            answer["change"]["functions"],
            json!([{"file": "app/server.go", "function": "save"}]),
            "{change}"
        );
        assert_eq!(answer["change"]["files"], 1);
        assert_eq!(answer["strong"].as_array().unwrap().len(), 1);
        assert_eq!(answer["strong"][0]["uses_changed_line"], true);
    }
    has(
        &shop.text(&["change", "orders", "HEAD", "--repo", repo]),
        "Changed: 1 function in 1 Go file.",
    );
    // a change of a function without a route
    shop.commit(&SERVER_GO.replace("func other() {}", "func other() { println() }"));
    let answer = shop.json(&["change", "orders", "HEAD~1..HEAD", "--repo", repo]);
    assert_eq!(answer["change"]["functions"].as_array().unwrap().len(), 2);
    let (code, error) = shop.error(&["change", "orders", "--repo", repo, "--", "--output=x..HEAD"]);
    assert_eq!(code, Some(1));
    has(&error, "is no name of a commit");
}

#[test]
fn from_follows_the_data_into_the_next_service() {
    let shop = Shop::new("from");
    let text = shop.text(&["from", "orders", "Buy"]);
    has(&text, "**orders.Buy: the data goes to 3 places, 1 of them is a request that no other scanned service answers.**");
    has(
        &text,
        "1. sure: `ID` -> log line (text) of `orders` `app/server.go:13`",
    );
    has(&text, "sure: `Email` → field Payer of `billing.Charge` -> log line (text) of `billing` `app/charge.go:6`");
    has(
        &text,
        "field `Account` of `bank.Bank/Pay`, request in `billing`",
    );
    assert_eq!(
        shop.json(&["from", "orders", "Buy", "ID"])["places"]
            .as_array()
            .unwrap()
            .len(),
        1
    );
    assert_eq!(
        shop.json(&["from", "orders", "Buy", "--guesses"])["places"]
            .as_array()
            .unwrap()
            .len(),
        4
    );
    has(
        &shop.text(&["from", "orders", "Buy", "Emial"]),
        "No route begins at the field `Emial` of this method. Similar names: Email.",
    );
}

#[test]
fn into_finds_the_methods_of_other_services() {
    let shop = Shop::new("into");
    let answer = shop.json(&["into", "billing", "app/charge.go:6"]);
    let methods: Vec<_> = answer["methods"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| (&m["service"], &m["fields"][0]))
        .collect();
    assert_eq!(
        methods,
        [
            (&json!("billing"), &json!("Payer")),
            (&json!("orders"), &json!("Email"))
        ]
    );
    has(
        &shop.text(&["borders"]),
        "1. sure: `Email` of `orders.Buy` → field Payer of `billing.Charge` -> `app/charge.go:6`",
    );
    has(&shop.text(&["borders", "sql"]), "**0 routes cross");
}

#[test]
fn borders_gives_one_answer_for_each_kind() {
    let shop = Shop::new("border-kinds");
    for (options, between) in [(&["--json"][..], ""), (&[][..], "\n")] {
        let answer = |kinds: &[&str]| shop.text(&[&["borders"][..], kinds, options].concat());
        assert_eq!(
            answer(&["log", "sql"]),
            [answer(&["log"]), answer(&["sql"])].join(between)
        );
    }
    // a wrong kind gives no half answer
    let done = shop.ask(&["borders", "log", "logs"]);
    assert_eq!((done.status.code(), done.stdout.len()), (Some(2), 0));
}

#[test]
fn path_shows_the_steps_of_each_service() {
    let shop = Shop::new("path");
    let text = shop.text(&["path", "orders", "Buy", "billing", "charge.go:8"]);
    has(
        &text,
        "**guess: `orders.Buy` to `billing` `charge.go:8`, through 2 services**",
    );
    has(
        &text,
        "The value goes into the field `Payer` of the request `billing.Charge`.",
    );
    has(&text, "   2. `app/charge.go:8` app.Server.Charge: Exec");
    has(
        &shop.text(&["path", "orders", "Buy", "billing", "charge.go:7"]),
        "**No way from",
    );
}

#[test]
fn a_wrong_name_gives_the_names_that_are_near() {
    let shop = Shop::new("names");
    let (code, error) = shop.error(&["api", "order", "Buy"]);
    assert_eq!(code, Some(1));
    has(&error, "Similar names: orders");
    has(
        &shop.error(&["api", "orders", "Byu"]).1,
        "has no API method `Byu`. Similar names: Buy",
    );
    has(
        &shop.error(&["from", "orders", "Bay"]).1,
        "Similar names: Buy",
    );
    let (code, error) = shop.error(&["api", "orders", "Buy", "--kinds", "logs"]);
    assert_eq!(code, Some(2));
    has(&error, "there is no kind of place `logs`");
    has(&error, "exec");
    has(
        &shop.error(&["place", "orders", "server.go:x"]).1,
        "write FILE:LINE",
    );
}

#[test]
fn a_service_without_a_result_is_not_a_service_without_routes() {
    let shop = Shop::new("no-result");
    let (code, error) = shop.error(&["api", "ledger", "Add"]);
    assert_eq!(code, Some(4));
    has(&error, "its scan did not finish");
    assert_eq!(
        shop.error(&["path", "orders", "Buy", "ledger", "a.go:1"]).0,
        Some(4)
    );
}

#[test]
fn each_kind_of_the_rules_is_known_without_a_route() {
    let shop = Shop::new("kinds");
    for kind in [
        "sql", "exec", "file", "http", "queue", "search", "log", "cache", "call",
    ] {
        shop.text(&["api", "orders", "Buy", "--kinds", kind]);
        shop.text(&["starts", "orders", "--kinds", kind]);
        shop.text(&["from", "orders", "Buy", "--kinds", kind]);
        // a call is the border itself
        if kind != "call" {
            shop.text(&["borders", kind]);
        }
    }
    // a kind of the own rules of a scan
    let file = shop.results().join("orders/scan.json");
    let mut note: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    let args = ["api", "orders", "Buy", "--kinds", "mail"];
    assert_eq!(shop.error(&args).0, Some(2));
    note["classes"] = json!(["mail"]);
    std::fs::write(&file, note.to_string()).unwrap();
    shop.text(&args);
    shop.text(&["borders", "mail"]);
}

#[test]
fn a_question_without_a_kind_refuses_kinds() {
    let shop = Shop::new("no-kinds");
    let (code, error) = shop.error(&["borders", "sql", "--kinds", "log"]);
    assert_eq!(code, Some(2));
    has(&error, "`ask borders sql`");
    for args in [
        &["into", "billing", "Charge", "--kinds", "log"][..],
        &[
            "path", "orders", "Buy", "billing", "a.go:1", "--kinds", "log",
        ],
    ] {
        assert_eq!(shop.error(args).0, Some(2), "{args:?}");
    }
}

#[test]
fn without_a_scan_the_answer_says_what_to_do() {
    let shop = Shop::new("no-scan");
    std::fs::remove_dir_all(shop.results()).unwrap();
    for args in [
        &["api", "orders", "Buy"][..],
        &["starts", "orders"],
        &["from", "orders", "Buy"],
        &["borders", "sql"],
    ] {
        let (code, error) = shop.error(args);
        assert_ne!(code, Some(0), "{args:?}");
        has(&error, "First scan a service: `panopticode scan <folder>`");
    }
}

#[test]
fn a_result_without_the_methods_is_damaged() {
    let shop = Shop::new("damaged");
    std::fs::remove_file(shop.results().join("orders/methods.json")).unwrap();
    let (code, error) = shop.error(&["api", "orders", "Buy"]);
    assert_eq!(code, Some(4));
    has(&error, "methods.json is missing. Scan the service again");
    let (_, error) = shop.error(&["from", "billing", "Charge"]);
    has(&error, "methods.json is missing. Scan the service again");
}

#[test]
fn a_scan_of_changed_files_shows_the_files_as_they_are_now() {
    let shop = Shop::new("changed");
    let file = shop.results().join("orders/scan.json");
    let mut note: Value = serde_json::from_slice(&std::fs::read(&file).unwrap()).unwrap();
    note["changed"] = json!(true);
    std::fs::write(&file, note.to_string()).unwrap();
    // the scan read these lines, and the commit has other ones
    let now = SERVER_GO.replace("log.Print(id)", "log.Print(id + suffix)");
    assert_ne!(now, SERVER_GO);
    std::fs::write(shop.repo().join("app/server.go"), now).unwrap();
    let repo = shop.repo();
    let repo = repo.to_str().unwrap();
    let text = shop.text(&["api", "orders", "Buy", "--steps", "--code", "--repo", repo]);
    has(&text, "> `log.Print(id + suffix)`");
    has(&text, "changes that are not in a commit");
    assert_eq!(shop.json(&["api", "orders", "Buy"])["changed"], true);
    let first = shop.git(&["rev-parse", "HEAD"]);
    let head = shop.commit(&SERVER_GO.replace("log.Print(id)", "log.Print(id, 1)"));
    let text = shop.text(&[
        "change",
        "orders",
        &format!("{first}..{head}"),
        "--repo",
        repo,
    ]);
    has(
        &text,
        "with changes that are not in it, not the new version",
    );
}

/// Two versions of one method are two methods: `v1.Users/Get` logs the name, `v2.Users/Get` does not.
#[test]
fn a_name_tells_the_version_of_a_method() {
    let shop = Shop::new("versions");
    let first = "(*acme.com/users/one.Server).Get";
    let second = "(*acme.com/users/two.Server).Get";
    let entry = |function: &str, version: &str| {
        json!({"func": function, "file": "app/get.go", "line": 4, "kind": "grpc",
               "contract": format!("/users.{version}.Users/Get"), "params": [[1, "*acme.com/pb.GetRequest"]]})
    };
    let mut f = Findings::default();
    f.add(
        "endpoint grpc @ facme%2ecom/pb%2eGetRequest%23Name",
        "log.Print",
        "log",
        &[
            ((first, "app/get.go", 4), "the request"),
            ((first, "app/get.go", 6), "log.Print"),
        ],
        &[],
    );
    shop.write(
        "users",
        json!({"entries": [entry(first, "v1"), entry(second, "v2")],
               "fields": {"acme.com/pb.GetRequest": {"Name": "1"}}}),
        json!({"service": "users", "level": "all values"}),
        &f,
    );
    let routes = |method: &str| {
        let answer = shop.json(&["api", "users", method]);
        answer["strong"].as_array().unwrap().len()
    };
    for name in ["users.v1.Users/Get", "/users.v1.Users/Get", "v1.Users.Get"] {
        assert_eq!(routes(name), 1, "{name}");
    }
    assert_eq!(routes("users.v2.Users/Get"), 0);
    // a name that both have gives both, and the answer names them
    let text = shop.text(&["api", "users", "Get"]);
    has(&text, "one.Server.Get (grpc, `app/get.go:4`); ");
    has(&text, "two.Server.Get (grpc, `app/get.go:4`)");
    has(&text, "**1 strong route, 0 with a guess.**");
    let text = shop.text(&["from", "users", "Get"]);
    has(
        &text,
        "More than one method has this name: `one.Server.Get`, `two.Server.Get`.",
    );
}

/// A type of the service can stand around another one with the same method. They are two methods with one contract.
#[test]
fn two_types_with_one_contract_are_two_methods() {
    let shop = Shop::new("two-types");
    let outer = "(*acme.com/users/app.log).Get";
    let inner = "(*acme.com/users/app.server).Get";
    let entry = |function: &str, line: u32| {
        json!({"func": function, "file": "app/get.go", "line": line, "kind": "grpc",
               "contract": "/users.v1.Log/Get", "params": [[1, "*acme.com/pb.GetRequest"]]})
    };
    let mut f = Findings::default();
    let request = "endpoint grpc @ facme%2ecom/pb%2eGetRequest%23Name";
    for (function, line, end) in [(outer, 4, 5), (outer, 4, 9), (inner, 8, 9)] {
        let start = ((function, "app/get.go", line), "the request");
        let end = ((function, "app/get.go", end), "log.Print");
        f.add(request, "log.Print", "log", &[start, end], &[]);
    }
    shop.write(
        "users",
        json!({"entries": [entry(outer, 4), entry(inner, 8)],
               "fields": {"acme.com/pb.GetRequest": {"Name": "1"}}}),
        json!({"service": "users", "level": "all values"}),
        &f,
    );
    // `log.Get` is also the end of `users.v1.Log/Get`, the name of both
    let to_all = shop.text(&["from", "users", "log.Get"]);
    has(
        &to_all,
        "More than one method has this name: `app.log.Get`, `server.Get`.",
    );
    let places = |method: &str| {
        let answer = shop.json(&["from", "users", method]);
        answer["places"].as_array().unwrap().len()
    };
    assert_eq!((places("app.log.Get"), places("server.Get")), (2, 1));
    let into = shop.text(&["into", "users", "get.go:5"]);
    has(&into, "1 API method brings data here");
    has(&into, "`users.app.log.Get`");
    let path = shop.text(&["path", "users", "server.Get", "users", "get.go:5"]);
    has(&path, "No way from");
    // the answers write the service before the method, and each question can have it
    for method in ["server.Get", "users.server.Get", "users.app.server.Get"] {
        let strong = |question: &[&str]| {
            let answer = shop.json(question);
            answer["strong"].as_array().unwrap().len()
        };
        assert_eq!(strong(&["api", "users", method]), 1, "{method}");
        assert_eq!(strong(&["why", "users", method, "get.go:9"]), 1, "{method}");
        assert_eq!(places(method), 1, "{method}");
    }
    let (_, error) = shop.error(&["from", "users", "Put"]);
    has(&error, "has no API method `Put`");
    has(&error, "It has 2 methods");
}

/// A step says which service gives the value back. A library function in the line of the call is no service.
#[test]
fn a_value_comes_back_from_the_service_of_the_step() {
    let shop = Shop::new("comes-back");
    let show = "(*acme.com/shop/front.Server).Show";
    let call = |callee: &str| {
        json!({"callee": callee, "func": show, "file": "front/show.go", "line": 9, "remote": true,
               "args": ["context.Context", "*acme.com/pb.ChargeRequest"]})
    };
    let mut f = Findings::default();
    let through = ["pb.Billing/Charge", "(net/http.Request).FormValue"];
    for (function, end) in through.iter().zip([10, 11]) {
        let step = format!("model summary {function} (site 3, line 9)");
        let route = [
            ((show, "front/show.go", 8), "the request"),
            ((show, "front/show.go", 9), step.as_str()),
            ((show, "front/show.go", end), "log.Print"),
        ];
        f.add("endpoint http", "log.Print", "log", &route, &[]);
    }
    let entry = json!({"func": show, "file": "front/show.go", "line": 8, "kind": "http", "contract": "", "params": []});
    shop.write(
        "front",
        json!({"entries": [entry], "clients": [call("pb.Billing/Charge")]}),
        json!({"service": "front", "level": "all values"}),
        &f,
    );
    let text = |line: &str| shop.text(&["why", "front", "Show", line]);
    let words = "The value comes back in the answer or in the error text of `billing.Charge`";
    has(&text("show.go:10"), words);
    let other = text("show.go:11");
    has(&other, "goes through (http.Request).FormValue");
    assert!(!other.contains("comes back"), "{other}");
}

const CART_TS: &str = r#"export class Cart {
  add(id: string) {
    if (id !== '') {
      console.log(id);
    }
  }
}
"#;

#[test]
fn the_code_of_a_typescript_project() {
    let shop = Shop::new("typescript");
    let repo = shop.repo();
    std::fs::create_dir_all(repo.join("web/src")).unwrap();
    std::fs::write(repo.join("web/src/cart.ts"), CART_TS).unwrap();
    std::fs::write(repo.join("web/src/cart.test.ts"), CART_TS).unwrap();
    let commit = shop.commit(SERVER_GO);
    let (add, file) = ("src/cart.ts:Cart.add", "src/cart.ts");
    let methods = json!({"entries": [
        {"func": add, "file": file, "line": 2, "kind": "http", "contract": "w1", "params": []}]});
    let scan =
        json!({"service": "web", "commit": commit, "folder": "web/", "language": "typescript"});
    let mut f = Findings::default();
    f.add(
        "endpoint http",
        "console.log",
        "log",
        &[
            ((add, file, 2), "the request"),
            ((add, file, 4), "console.log"),
        ],
        &[],
    );
    shop.write("web", methods, scan, &f);
    let repo = repo.to_str().unwrap();
    let text = shop.text(&[
        "place",
        "web",
        "cart.ts:4",
        "--steps",
        "--code",
        "--repo",
        repo,
    ]);
    has(&text, "> `console.log(id);`");
    has(&text, "if (id !== '') {");
    has(&text, "cart.ts:Cart.add");

    std::fs::write(
        shop.repo().join("web/src/cart.ts"),
        CART_TS.replace("(id);", "(id, 1);"),
    )
    .unwrap();
    std::fs::write(shop.repo().join("web/src/cart.test.ts"), "// new\n").unwrap();
    shop.commit(SERVER_GO);
    let answer = shop.json(&["change", "web", "HEAD", "--repo", repo]);
    assert_eq!(
        answer["change"]["functions"],
        json!([{"file": file, "function": "Cart.add"}])
    );
    assert_eq!(answer["strong"][0]["uses_changed_line"], true);
    has(
        &shop.text(&["change", "web", "HEAD", "--repo", repo]),
        "Changed: 1 function in 1 TypeScript file.",
    );
}

const SERVER_TS: &str = r#"import { save } from './save';

app.post('/users', async (req, res) => {
  await save(req.body);
});
"#;
const SAVE_TS: &str = r#"export async function save(user) {
  await db.query(`INSERT INTO users VALUES ('${user.name}')`);
}
"#;

#[test]
fn a_handler_without_a_name_is_known_by_its_address() {
    let shop = Shop::new("address");
    let repo = shop.repo();
    std::fs::create_dir_all(repo.join("web/src")).unwrap();
    std::fs::write(repo.join("web/src/server.ts"), SERVER_TS).unwrap();
    std::fs::write(repo.join("web/src/save.ts"), SAVE_TS).unwrap();
    let commit = shop.commit(SERVER_GO);
    let (handler, server) = ("src/server.ts:$1", "src/server.ts");
    let (save, file) = ("src/save.ts:save", "src/save.ts");
    let methods = json!({"entries": [
        {"func": handler, "file": server, "line": 3, "kind": "http", "contract": "http:POST /users", "params": [[0, ""]]},
        {"func": "src/page.ts:default", "file": "src/page.ts", "line": 1, "kind": "page", "contract": "page:/", "params": []},
        {"func": "src/routes/a/[id]/+server.ts:GET", "file": "src/routes/a/[id]/+server.ts", "line": 1, "kind": "http",
         "contract": "http:GET /a/{}", "params": [[0, ""]]}]});
    let scan =
        json!({"service": "web", "commit": commit, "folder": "web/", "language": "typescript"});
    let mut f = Findings::default();
    f.add(
        "endpoint http",
        "pg.Client.query",
        "sql",
        &[
            ((handler, server, 4), "load object.body"),
            ((save, file, 2), "load object.name"),
            ((save, file, 2), "model sink pg.Client.query"),
        ],
        &[],
    );
    let folder = "src/routes/a/[id]/+server.ts";
    f.add(
        "endpoint http",
        "pg.Client.query",
        "sql",
        &[
            (
                ("src/routes/a/[id]/+server.ts:GET", folder, 2),
                "load object.params",
            ),
            (
                ("src/routes/a/[id]/+server.ts:GET", folder, 3),
                "model sink pg.Client.query",
            ),
        ],
        &[],
    );
    shop.write("web", methods, scan, &f);

    let starts = shop.text(&["starts", "web"]);
    // a folder with brackets
    has(
        &starts,
        "the HTTP request `GET /a/{}` of `+server.ts:GET`: 1 strong route",
    );
    let answer = shop.json(&["api", "web", "GET /a/:id"]);
    assert_eq!(answer["strong"].as_array().unwrap().len(), 1);
    has(
        &starts,
        "the HTTP request `POST /users` of `server.ts:$1`: 1 strong route",
    );
    has(
        &starts,
        "the input `page /` of `page.ts:default`: 0 strong routes",
    );
    for name in [
        "POST /users",
        "/users",
        "server.ts:$1",
        "src/server.ts:$1",
        "web.POST /users",
    ] {
        let answer = shop.json(&["api", "web", name]);
        let routes = answer["strong"].as_array().unwrap();
        assert_eq!(routes.len(), 1, "{name}");
        assert_eq!(routes[0]["start"]["addresses"], json!(["POST /users"]));
        assert_eq!(answer.get("about"), None);
    }
    for name in ["/", "page /"] {
        has(
            &shop.text(&["api", "web", name]),
            "Method: page.ts:default (page /, `src/page.ts:1`)",
        );
    }
    // a part of the address is no name
    has(
        &shop.error(&["api", "web", "users"]).1,
        "no API method `users`",
    );
    // the function that the handler calls has a name
    for name in ["save", "save.ts:save", "src/save.ts:save"] {
        let text = shop.text(&["why", "web", name, "save.ts:2"]);
        has(
            &text,
            "Method: server.ts:$1 (http POST /users, `src/server.ts:3`)",
        );
        has(&text, "No request comes in at");
        has(&text, "save.ts:save: reads name; ends in pg.Client.query");
    }
    has(
        &shop.text(&["from", "web", "/users"]),
        "**web.POST /users: the data goes to 1 place.**",
    );
    let (code, error) = shop.error(&["api", "web", "server.ts:nothing"]);
    assert_eq!(code, Some(1));
    has(&error, "`panopticode ask starts web` lists them");

    // a change of the handler: it is found by its lines
    std::fs::write(
        repo.join("web/src/server.ts"),
        SERVER_TS.replace("req.body", "req.body.user"),
    )
    .unwrap();
    shop.commit(SERVER_GO);
    let answer = shop.json(&["change", "web", "HEAD", "--repo", repo.to_str().unwrap()]);
    assert_eq!(
        answer["change"]["functions"],
        json!([{"file": server, "function": "line 3"}])
    );
    assert_eq!(answer["strong"][0]["uses_changed_line"], true);
}
