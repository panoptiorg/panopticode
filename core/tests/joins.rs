//! Services that call each other over HTTP, GraphQL and Kafka: `scan` joins them, and the questions go over the border.
//! The facts are made by hand, so no test needs a frontend.
#![cfg(unix)]

mod facts;

use facts::{Facts, Function};
use serde_json::Value;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

const GO: &str = r#"#!/bin/sh
case "$1" in
env) printf 'go1.26.0\n\n\nlinux\namd64\n0\n\n' ;;
list) echo '{"ImportPath": "example.com/a", "GoFiles": ["main.go"], "Module": {"Path": "example.com/a"}}' ;;
esac
"#;

const GO_FRONTEND: &str = r#"#!/bin/sh
while [ $# -gt 0 ]; do
    [ "$1" = --flow-ir ] && out=$2
    shift
done
mkdir -p "$out" && cp facts/*.pb "$out"
"#;

const TS_FRONTEND: &str = r#"#!/bin/sh
[ "$1" = --version ] && { echo 'pc-fe-ts 1.0.0'; exit 0; }
mkdir -p "$4" && cp "$2"/facts/*.pb "$4"
"#;

/// The services and the results of one test.
struct System(PathBuf);

impl System {
    fn new(test: &str) -> System {
        let root = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("joins-{test}"));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("bin")).unwrap();
        for (name, text) in [
            ("go", GO),
            ("pc-fe", GO_FRONTEND),
            ("pc-fe-ts", TS_FRONTEND),
        ] {
            let file = root.join("bin").join(name);
            fs::write(&file, text).unwrap();
            fs::set_permissions(&file, fs::Permissions::from_mode(0o755)).unwrap();
        }
        System(root)
    }

    fn service(&self, name: &str, language: &str, facts: &Facts) -> &Self {
        let folder = self.0.join(name);
        facts.write(&folder.join("facts"));
        let file = match language {
            "go" => "go.mod",
            _ => "package.json",
        };
        fs::write(folder.join(file), "{}\n").unwrap();
        self
    }

    /// A Go service with the facts that the frontend wrote for a folder of `testdata/flow/requests`.
    fn go_service(&self, name: &str) -> &Self {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("../testdata/flow/requests");
        let to = self.0.join(name);
        fs::create_dir_all(to.join("facts")).unwrap();
        for file in fs::read_dir(from.join(name)).unwrap() {
            let file = file.unwrap();
            fs::copy(file.path(), to.join("facts").join(file.file_name())).unwrap();
        }
        fs::write(to.join("go.mod"), "").unwrap();
        self
    }

    fn run(&self, args: &[&str]) -> String {
        let mut path = self.0.join("bin").into_os_string();
        path.push(":");
        path.push(std::env::var_os("PATH").unwrap());
        let out = Command::new(env!("CARGO_BIN_EXE_panopticode"))
            .args(args)
            .args(["--results", "results"])
            .env("PATH", path)
            .env("GIT_CEILING_DIRECTORIES", &self.0)
            .env_remove("PANOPTI_GO_FRONTEND")
            .env_remove("PANOPTI_TS_FRONTEND")
            .env_remove("PANOPTI_RESULTS")
            .current_dir(&self.0)
            .output()
            .unwrap();
        let errors = String::from_utf8_lossy(&out.stderr);
        assert_eq!(out.status.code(), Some(0), "{args:?}: {errors}");
        String::from_utf8(out.stdout).unwrap()
    }

    fn scan(&self, services: &[&str]) -> &Self {
        self.run(&[&["scan"], services].concat());
        self
    }

    /// The data that arrives at a line: `sure web.save body.note`, or with the kinds of the guesses
    /// `guess(address) web.save body.note`.
    fn reach(&self, service: &str, line: &str) -> Vec<String> {
        let args = ["ask", "into", service, line, "--guesses", "--json"];
        let answer: Value = serde_json::from_str(&self.run(&args)).unwrap();
        let texts = |v: &Value| -> Vec<String> {
            let items = v.as_array().unwrap().iter();
            items.map(|i| i.as_str().unwrap().to_string()).collect()
        };
        let line = |from: &Value| {
            let mut kinds = texts(&from["guesses"]);
            kinds
                .iter_mut()
                .for_each(|g| g.truncate(g.find(':').unwrap()));
            kinds.dedup();
            let guesses = match kinds.is_empty() {
                true => String::new(),
                false => format!("({})", kinds.join(",")),
            };
            format!(
                "{}{guesses} {}.{} {}",
                from["level"].as_str().unwrap(),
                from["service"].as_str().unwrap(),
                from["method"].as_str().unwrap(),
                texts(&from["fields"]).join(","),
            )
        };
        answer["methods"]
            .as_array()
            .unwrap()
            .iter()
            .map(line)
            .collect()
    }
}

/// `app.post(contract, (req, res) => …)`: the parameter 0 is the request, and `res` the answer.
fn handler<'f>(facts: &'f mut Facts, name: &str, line: u32, contract: &str) -> Function<'f> {
    let mut f = facts.function(name, line, 2);
    let parts = ["body", "query", "params"].map(|field| {
        let place = if field == "params" { "path" } else { field };
        f.facts.owned("object", (0, &[field], place, &[]))
    });
    f.entry("http", contract, &[0], parts.to_vec());
    f
}

/// `POST /save` with the fields `note` and `id`, which sends them on: `fetch(address, {body: JSON.stringify({text, id})})`.
fn page(contract: &str) -> Facts {
    page_at("", contract)
}

/// The same, and the code says the host of the address.
fn page_at(host: &str, contract: &str) -> Facts {
    let mut web = Facts::new("ts");
    let mut f = handler(&mut web, "src/page.ts:save", 1, "http:POST /save");
    let (note, id) = (f.load(0, &["body", "note"]), f.load(0, &["body", "id"]));
    let sent = f.object(&[("text", note), ("id", id)]);
    let text = f.call("JSON.stringify", 2, &[sent]);
    let (address, options) = (f.object(&[]), f.object(&[("body", text)]));
    f.call("fetch", 2, &[address, options, sent]);
    let parts = vec![
        f.facts.part((1, &["body"], "body", &[])),
        f.facts.owned("object", (2, &[], "body", &[])),
    ];
    f.sends(contract, parts);
    f.host(host);
    f.end();
    web
}

/// `web` with a page and with the route itself.
fn own_api(host: &str) -> Facts {
    let mut both = page_at(host, ORDERS);
    let mut f = handler(&mut both, "src/api.ts:create", 1, ORDERS);
    let text = f.load(0, &["body", "text"]);
    f.call("console.log", 3, &[text]);
    f.end();
    both
}

/// `POST /orders/{}`: writes `body.text` into the log, and not `body.id`.
fn orders(contract: &str) -> Facts {
    let mut api = Facts::new("ts");
    let mut f = handler(&mut api, "src/api.ts:create", 1, contract);
    let text = f.load(0, &["body", "text"]);
    f.load(0, &["body", "id"]);
    f.call("console.log", 3, &[text]);
    f.end();
    api
}

const ORDERS: &str = "http:POST /orders/{}";

#[test]
fn only_the_field_that_the_server_logs_goes_there() {
    let s = System::new("fields");
    s.service("web", "ts", &page(ORDERS));
    s.service("orders", "ts", &orders(ORDERS));
    s.scan(&["web", "orders"]);
    let own = "sure orders.create body.text";
    assert_eq!(
        s.reach("orders", "src/api.ts:3"),
        [own, "sure web.save body.note"]
    );
}

#[test]
fn another_method_or_address_is_no_join() {
    let own = "sure orders.create body.text";
    for contract in [
        "http:PUT /orders/{}",
        "http:POST /orders",
        "http:POST /order/{}",
    ] {
        let s = System::new("mismatch");
        s.service("web", "ts", &page(contract));
        s.service("orders", "ts", &orders(ORDERS));
        s.scan(&["web", "orders"]);
        assert_eq!(s.reach("orders", "src/api.ts:3"), [own], "{contract}");
    }
}

#[test]
fn an_address_that_is_not_known_is_a_guess() {
    let own = "sure orders.create body.text";
    let joined = "guess(address) web.save body.note";
    for (contract, route, wanted) in [
        // the base address is from the environment
        (
            "http:POST /{}/shop/orders/{}",
            "http:POST /shop/orders/{}",
            Some(joined),
        ),
        (
            "http:POST /{}/shop/orders/{}",
            "http:POST /v1/shop/orders/{}",
            Some(joined),
        ),
        // one constant part is too little
        ("http:POST /{}/orders/{}", ORDERS, None),
        ("http:* /orders/{}", ORDERS, Some(joined)),
        // the route takes all methods, and a value stands in the place of a parameter
        (
            "http:POST /orders/new",
            "http:* /orders/{}",
            Some("sure web.save body.note"),
        ),
    ] {
        let s = System::new("address");
        s.service("web", "ts", &page(contract));
        s.service("orders", "ts", &orders(route));
        s.scan(&["web", "orders"]);
        let wanted: Vec<&str> = std::iter::once(own).chain(wanted).collect();
        assert_eq!(
            s.reach("orders", "src/api.ts:3"),
            wanted,
            "{contract} {route}"
        );
    }
}

#[test]
fn a_service_calls_its_own_api_when_no_other_service_has_it() {
    let own = "sure web.create body.text";
    let s = System::new("own");
    for (host, wanted) in [
        ("/", "sure web.save body.note"),
        ("web:3000", "sure web.save body.note"),
        ("", "guess(address) web.save body.note"),
        ("localhost:3000", "guess(address) web.save body.note"),
        ("api.acme.test", "guess(address) web.save body.note"),
    ] {
        s.service("web", "ts", &own_api(host)).scan(&["web"]);
        assert_eq!(s.reach("web", "src/api.ts:3"), [own, wanted], "{host}");
    }
    s.service("web", "ts", &own_api(""));
    // with another service the first one is a gateway
    s.service("orders", "ts", &orders(ORDERS))
        .scan(&["orders", "web"]);
    assert_eq!(s.reach("web", "src/api.ts:3"), [own]);
    let joined = "sure web.save body.note";
    assert_eq!(
        s.reach("orders", "src/api.ts:3"),
        ["sure orders.create body.text", joined]
    );
}

#[test]
fn the_host_of_an_address_says_the_service() {
    let own = "sure orders.create body.text";
    let (sure, guess) = (
        "sure web.save body.note",
        "guess(address) web.save body.note",
    );
    for (host, orders_gets, archive_gets) in [
        ("orders:8080", Some(sure), None),
        ("orders.shop.svc:8080", Some(sure), None),
        ("archive", None, Some(sure)),
        ("api.acme.test", Some(guess), Some(guess)),
        ("", Some(sure), Some(sure)),
        // the page is a part of `web`, which does not have the route
        ("/", Some(sure), Some(sure)),
    ] {
        let s = System::new("host");
        s.service("web", "ts", &page_at(host, ORDERS));
        s.service("orders", "ts", &orders(ORDERS));
        s.service("archive", "ts", &orders(ORDERS));
        s.scan(&["web", "orders", "archive"]);
        let wanted = |own, joined: Option<&'static str>| -> Vec<&str> {
            std::iter::once(own).chain(joined).collect()
        };
        assert_eq!(
            s.reach("orders", "src/api.ts:3"),
            wanted(own, orders_gets),
            "{host}"
        );
        let own = "sure archive.create body.text";
        assert_eq!(
            s.reach("archive", "src/api.ts:3"),
            wanted(own, archive_gets),
            "{host}"
        );
    }
    // the page of a service with the route asks this service, also when another one has the route too
    let s = System::new("host-own");
    s.service("web", "ts", &own_api("/"));
    s.service("orders", "ts", &orders(ORDERS));
    s.scan(&["web", "orders"]);
    assert_eq!(
        s.reach("web", "src/api.ts:3"),
        ["sure web.create body.text", sure]
    );
    assert_eq!(s.reach("orders", "src/api.ts:3"), [own]);
}

/// The code reads the address from a setting, and the name of the setting has the name of the service.
#[test]
fn the_name_of_a_setting_can_say_the_service() {
    let own = "sure orders.create body.text";
    let guess = Some("guess(address) web.save body.note");
    for (host, contract, wanted) in [
        ("{ORDERS_URL}", "http:POST /{}/orders/{}", guess),
        ("{config.ordersApi}", "http:POST /{}/orders/{}", guess),
        ("{ORDERS_URL}", "http:POST /{}/notes/{}", None),
        ("{SHOP_URL}", "http:POST /{}/orders/{}", None),
        // two services have this name
        ("{ARCHIVE_URL}", "http:POST /{}/orders/{}", None),
        // the whole address is known: the name takes nothing away
        ("{ORDERS_URL}", ORDERS, Some("sure web.save body.note")),
    ] {
        let s = System::new("setting");
        s.service("web", "ts", &page_at(host, contract));
        s.service("orders", "ts", &orders(ORDERS));
        s.service("archive", "ts", &orders(ORDERS));
        s.service("archive-api", "ts", &orders(ORDERS));
        s.scan(&["web", "orders", "archive", "archive-api"]);
        let wanted: Vec<&str> = std::iter::once(own).chain(wanted).collect();
        assert_eq!(
            s.reach("orders", "src/api.ts:3"),
            wanted,
            "{host} {contract}"
        );
    }
}

/// The operation has two fields, so one call has two contracts. The resolver is in Go: its arguments are its parameters.
#[test]
fn a_graphql_field_gets_its_own_arguments() {
    let (create, find) = ("graphql:Mutation.createUser", "graphql:Mutation.touch");
    let mut web = Facts::new("ts");
    let mut f = handler(&mut web, "src/page.ts:save", 1, "http:POST /save");
    let (name, mail) = (f.load(0, &["body", "name"]), f.load(0, &["body", "mail"]));
    let id = f.load(0, &["query", "id"]);
    let input = f.object(&[("name", name), ("email", mail)]);
    let variables = f.object(&[("user", input), ("id", id)]);
    f.call("client.mutate", 2, &[variables]);
    let mut parts = vec![
        f.facts.owned("object", (0, &["user"], "args", &["input"])),
        f.facts.owned("object", (0, &["id"], "args", &["id"])),
    ];
    parts[1].contract = f.facts.text(find);
    f.sends(create, parts);
    f.end();

    let mut users = Facts::new("go");
    users.wire("a.NewUser#Name", "json:name", "string");
    users.wire("a.NewUser#Email", "json:email", "string");
    for (name, line, contract, argument, ty, field) in [
        (
            "a.CreateUser",
            10,
            create,
            "input",
            "*a.NewUser",
            &["a.NewUser#Email"][..],
        ),
        ("a.Touch", 20, find, "id", "string", &[]),
    ] {
        let mut f = users.function(name, line, 3);
        let part = f.facts.owned(ty, (2, &[], "args", &[argument]));
        f.entry("graphql", contract, &[2], vec![part]);
        let value = f.load(2, field);
        f.call("log.Print", line + 1, &[value]);
        f.end();
    }
    let s = System::new("graphql");
    s.service("web", "ts", &web).service("users", "go", &users);
    s.scan(&["web", "users"]);
    assert_eq!(
        s.reach("users", "a.CreateUser:11"),
        [
            "sure users.CreateUser args.input.email",
            "sure web.save body.mail"
        ]
    );
    assert_eq!(
        s.reach("users", "a.Touch:21"),
        ["sure users.Touch args.id", "sure web.save query.id"]
    );
}

#[test]
fn a_message_goes_through_a_topic_to_a_handler_and_to_a_call() {
    let mut orders = Facts::new("ts");
    let mut f = handler(&mut orders, "src/a.ts:create", 1, "http:POST /orders");
    let (note, id) = (f.load(0, &["body", "note"]), f.load(0, &["body", "id"]));
    f.call("(*example.com/queue.Writer).Write", 2, &[note, id]);
    let parts = vec![
        f.facts.part((0, &[], "value", &[])),
        f.facts.part((1, &[], "key", &[])),
    ];
    f.sends("kafka:orders", parts);
    f.end();

    let mut mailer = Facts::new("go");
    let mut f = mailer.function("m.Handle", 1, 2);
    let parts = vec![
        f.facts.part((1, &["q.Message#Value"], "value", &[])),
        f.facts.part((1, &["q.Message#Key"], "key", &[])),
    ];
    f.entry("kafka", "kafka:orders", &[1], parts);
    let value = f.load(1, &["q.Message#Value"]);
    f.call("log.Print", 3, &[value]);
    f.end();
    let mut f = mailer.function("m.Read", 10, 1);
    let message = f.call("(*example.com/queue.Reader).Read", 11, &[0]);
    let parts = vec![f.facts.part((0, &[], "value", &[]))];
    f.sends("kafka:orders", Vec::new());
    f.gets(parts);
    f.call("log.Print", 13, &[message]);
    f.end();

    let rules = r#"
[[source]]
endpoint = "kafka"

[[source]]
callee = "(*example.com/queue.Reader).Read"
out = "Return(0)"
"#;
    let s = System::new("kafka");
    fs::write(s.0.join("rules.toml"), rules).unwrap();
    s.service("orders", "ts", &orders)
        .service("mailer", "go", &mailer);
    s.scan(&["orders", "mailer", "--rules", "rules.toml"]);
    assert_eq!(
        s.reach("mailer", "m.Handle:3"),
        ["sure mailer.Handle value", "sure orders.create body.note"]
    );
    assert_eq!(
        s.reach("mailer", "m.Read:13"),
        ["sure mailer.Read value", "sure orders.create body.note"]
    );
}

/// `POST /save` sends a request with this function, and prints the field `data.text` of the answer.
fn asks(function: &str) -> Facts {
    let mut web = Facts::new("ts");
    let mut f = handler(&mut web, "src/page.ts:save", 1, "http:POST /save");
    let (note, id) = (f.load(0, &["body", "note"]), f.load(0, &["body", "id"]));
    let sent = f.object(&[("text", note), ("id", id)]);
    let result = f.call(function, 2, &[sent]);
    let part = f.facts.owned("object", (0, &[], "body", &[]));
    f.sends(ORDERS, vec![part]);
    let part = f.facts.owned("object", (0, &["data"], "body", &[]));
    f.gets(vec![part]);
    let text = f.load(result, &["data", "text"]);
    f.call("console.log", 9, &[text]);
    f.end();
    web
}

/// The answer has the field `text` from `body.text`, and `id` from `body.id`.
#[test]
fn the_answer_comes_back_by_field() {
    let mut api = Facts::new("ts");
    let mut f = handler(&mut api, "src/api.ts:create", 1, ORDERS);
    let (text, id) = (f.load(0, &["body", "text"]), f.load(0, &["body", "id"]));
    let answer = f.object(&[("text", text), ("id", id)]);
    f.gives(answer);
    f.end();
    let s = System::new("answer");
    s.service("web", "ts", &asks("fetch"));
    s.service("orders", "ts", &api).scan(&["web", "orders"]);
    assert_eq!(s.reach("web", "src/page.ts:9"), ["sure web.save body.note"]);
}

#[test]
fn an_answer_without_data_of_the_request_brings_nothing_back() {
    let s = System::new("empty-answer");
    s.service("web", "ts", &asks("fetch"));
    s.service("orders", "ts", &orders(ORDERS))
        .scan(&["web", "orders"]);
    assert_eq!(s.reach("web", "src/page.ts:9"), [""; 0]);
}

/// The first handler answers with a library, so what comes back is not known. The second one gives nothing back. No rule
/// knows the function that sends the request.
#[test]
fn an_answer_that_is_not_known_stays_a_guess() {
    for (is_known, wanted) in [
        (false, &["guess(assumed) web.save body.id,body.note"][..]),
        (true, &[]),
    ] {
        let mut api = Facts::new("ts");
        let mut f = handler(&mut api, "src/api.ts:create", 1, ORDERS);
        if !is_known {
            let unknown = f.facts.part((1, &[], "", &[]));
            f.answers(unknown);
        }
        f.end();
        let s = System::new("unknown-answer");
        s.service("web", "ts", &asks("example.send"));
        s.service("orders", "ts", &api).scan(&["web", "orders"]);
        assert_eq!(s.reach("web", "src/page.ts:9"), wanted);
    }
}

/// A handler can also write the answer into a parameter.
#[test]
fn a_handler_writes_its_answer_into_a_parameter() {
    let mut api = Facts::new("ts");
    let mut f = handler(&mut api, "src/api.ts:create", 1, ORDERS);
    let text = f.load(0, &["body", "text"]);
    f.put(1, "sent", text);
    let part = f.facts.owned("object", (1, &["sent"], "body", &["text"]));
    f.answers(part);
    f.end();
    let s = System::new("answer-param");
    s.service("web", "ts", &asks("fetch"));
    s.service("orders", "ts", &api).scan(&["web", "orders"]);
    assert_eq!(s.reach("web", "src/page.ts:9"), ["sure web.save body.note"]);
}

// The tests below read facts of real Go code: see testdata/flow/README.md.

#[test]
fn go_calls_go_over_http() {
    let s = System::new("go-go");
    s.go_service("web")
        .go_service("notes")
        .scan(&["web", "notes"]);
    assert_eq!(
        s.reach("notes", "main.go:32"),
        ["sure notes.Raw body", "sure web.Post body,query"]
    );
    // the base address is from the environment
    assert_eq!(
        s.reach("notes", "main.go:26"),
        [
            "sure notes.Create body",
            "guess(address) web.Save body,query"
        ]
    );
    // the answer comes back
    assert_eq!(
        s.reach("web", "main.go:45"),
        ["guess(remote) web.Save body,query"]
    );
}

/// The Go handler reads the body as a text, so each field of it goes into the log.
#[test]
fn typescript_calls_go_over_http() {
    let s = System::new("ts-go");
    s.service("page", "ts", &page("http:POST /post"))
        .go_service("notes");
    s.scan(&["page", "notes"]);
    assert_eq!(
        s.reach("notes", "main.go:32"),
        ["sure notes.Raw body", "sure page.save body.id,body.note"]
    );
}

/// The Go client writes a struct as JSON: its tags are the names that the TypeScript handler reads.
#[test]
fn go_calls_typescript_over_http() {
    for (field, wanted) in [("text", Some("sure web.Post body,query")), ("author", None)] {
        let mut api = Facts::new("ts");
        let mut f = handler(&mut api, "src/api.ts:create", 1, "http:POST /post");
        let value = f.load(0, &["body", field]);
        f.call("console.log", 3, &[value]);
        f.end();
        let s = System::new("go-ts");
        s.go_service("web")
            .service("api", "ts", &api)
            .scan(&["web", "api"]);
        let own = format!("sure api.create body.{field}");
        let wanted: Vec<&str> = std::iter::once(own.as_str()).chain(wanted).collect();
        assert_eq!(s.reach("api", "src/api.ts:3"), wanted);
    }
}

#[test]
fn typescript_calls_a_go_resolver_over_graphql() {
    let mut web = Facts::new("ts");
    let mut f = handler(&mut web, "src/page.ts:save", 1, "http:POST /save");
    let (name, notes) = (f.load(0, &["body", "name"]), f.load(0, &["body", "notes"]));
    let input = f.object(&[("name", name), ("notes", notes)]);
    let variables = f.object(&[("input", input)]);
    f.call("client.mutate", 2, &[variables]);
    let part = f.facts.owned("object", (0, &["input"], "args", &["input"]));
    f.sends("graphql:Mutation.create", vec![part]);
    f.end();
    let s = System::new("ts-gqlgen");
    s.service("web", "ts", &web)
        .go_service("users")
        .scan(&["web", "users"]);
    let from_web = |line: &str| {
        let mut all = s.reach("users", line);
        all.retain(|m| m.contains("web."));
        all
    };
    assert_eq!(
        from_web("resolver/resolver.go:25"),
        ["sure web.save body.name"]
    );
    assert_eq!(
        from_web("resolver/labels.go:48"),
        ["sure web.save body.notes"]
    );
    // another field of the schema
    assert_eq!(from_web("resolver/resolver.go:44"), [""; 0]);
}

/// The handler sends the key and the value, and the other service prints a part of the value.
#[test]
fn go_sends_messages_to_go() {
    let s = System::new("go-kafka");
    s.go_service("orders")
        .go_service("mailer")
        .scan(&["orders", "mailer"]);
    assert_eq!(
        s.reach("mailer", "main.go:29"),
        [
            "sure mailer.read value",
            "sure orders.create body,path,query"
        ]
    );
    let shown = s.run(&["scan", "mailer"]);
    let start = "value of kafka-go.Reader.ReadMessage, read in mailer.read";
    assert!(shown.contains(start), "{shown}");
}

/// Two fields that arrive at one place in the other service are both in the answer.
#[test]
fn from_names_each_field_that_arrives() {
    let s = System::new("from");
    s.service("page", "ts", &page("http:POST /post"))
        .go_service("notes");
    s.scan(&["page", "notes"]);
    let answer: Value =
        serde_json::from_str(&s.run(&["ask", "from", "page", "save", "--json"])).unwrap();
    let places = answer["places"].as_array().unwrap();
    let there = places
        .iter()
        .find(|p| p["end"]["service"] == "notes")
        .unwrap();
    assert_eq!(there["fields"], serde_json::json!(["body.id", "body.note"]));
}

#[test]
fn a_method_has_the_name_of_its_contract() {
    let s = System::new("names");
    s.go_service("notes")
        .go_service("users")
        .scan(&["notes", "users"]);
    for (service, name, method) in [
        ("notes", "http:POST /users/{}/notes", "notes.Create"),
        ("notes", "POST /users/{}/notes", "notes.Create"),
        ("users", "Mutation.create", "mutationResolver.Create"),
    ] {
        let shown = s.run(&["ask", "api", service, name]);
        assert!(shown.contains(method), "{name}: {shown}");
    }
}
