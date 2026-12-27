// End-to-end checks of `links`: made-up results of a few Go services, and the rule files that join them.
use flate2::write::GzEncoder;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;

const BILLING: &str = "acme.com/shop/billing/pkg/billing_v1";
const CHARGE: &str = "billing_v1.Billing/Charge";
const HANDLER: &str = "(*acme.com/shop/billing/internal/app.Server).Charge";

/// The join key of a contract, as the Go frontend writes it.
fn key(name: &str) -> String {
    let mut hash = Sha256::new();
    for part in ["", "", name, "grpc"] {
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
    }
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// The messages of `Charge`, in the package `package`.
fn messages(package: &str) -> Value {
    json!({
        format!("{package}.ChargeRequest"): {"Account": "1", "Note": "2", "Method": ""},
        format!("{package}.ChargeRequest_Card"): {"Card": "3"},
        format!("{package}.ChargeResponse"): {"Receipt": "1"},
    })
}

/// A service that calls `callee` with a `ChargeRequest` of the package `package`.
fn caller(callee: &str, package: &str) -> Value {
    json!({
        "clients": [{"callee": callee, "args": ["context.Context", format!("*{package}.ChargeRequest")]}],
        "answer_types": {callee: format!("*{package}.ChargeResponse")},
        "fields": messages(package),
    })
}

fn server() -> Value {
    json!({
        "entries": [{"func": HANDLER, "kind": "grpc", "contract": key(CHARGE),
                     "params": [[1, format!("*{BILLING}.ChargeRequest")]]}],
        "fields": messages(BILLING),
    })
}

/// The path of the engine to a field of a message of the server.
fn at(message: &str, field: &str) -> String {
    format!(
        "f{}%23{field}",
        format!("{BILLING}.{message}").replace('.', "%2E")
    )
}

/// The answer table of the server: the account comes back in the receipt, the note in the text of the error.
fn server_answers() -> Vec<Value> {
    let row = |input: String, result: u32, out: String, guesses: &[&str]| {
        json!({"contract": key(CHARGE), "function": HANDLER, "param": 1, "in": input, "result": result,
               "out": out, "keeps": true, "guesses": guesses, "types": []})
    };
    vec![
        json!({"contract": key(CHARGE), "function": HANDLER}),
        row(
            at("ChargeRequest", "Account"),
            0,
            at("ChargeResponse", "Receipt"),
            &[],
        ),
        row(
            at("ChargeRequest", "Note"),
            1,
            "e".into(),
            &["widened: a limit cut a path"],
        ),
    ]
}

struct Results(PathBuf);

impl Results {
    fn new(test: &str) -> Results {
        let dir =
            std::env::temp_dir().join(format!("panopticode-links-{}-{test}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Results(dir)
    }

    fn service(&self, name: &str, methods: Value) -> &Self {
        std::fs::create_dir_all(self.0.join(name)).unwrap();
        std::fs::write(self.0.join(name).join("methods.json"), methods.to_string()).unwrap();
        self
    }

    fn answers(&self, name: &str, lines: &[Value]) -> &Self {
        let file = std::fs::File::create(self.0.join(name).join("answers.json.gz")).unwrap();
        let mut packed = GzEncoder::new(file, flate2::Compression::fast());
        for line in lines {
            writeln!(packed, "{line}").unwrap();
        }
        packed.finish().unwrap();
        self
    }

    fn links(&self) -> String {
        let out = Command::new(env!("CARGO_BIN_EXE_panopticode"))
            .args(["links", "--results"])
            .arg(&self.0)
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout).unwrap()
    }

    /// The rule file of a service, or "" when it has none. A file that is there must be valid TOML.
    fn rules(&self, kind: &str, service: &str) -> String {
        let file = self
            .0
            .join(".links")
            .join(kind)
            .join(format!("{service}.toml"));
        let Ok(text) = std::fs::read_to_string(&file) else {
            return String::new();
        };
        toml::from_str::<toml::Table>(&text).unwrap_or_else(|e| panic!("{}: {e}", file.display()));
        text
    }
}

impl Drop for Results {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn sinks(rules: &str) -> Vec<String> {
    let table: toml::Table = toml::from_str(rules).unwrap();
    let rows = table
        .get("sink")
        .and_then(|s| s.as_array())
        .cloned()
        .unwrap_or_default();
    rows.iter()
        .map(|r| r["class"].as_str().unwrap().to_string())
        .collect()
}

fn charge_sinks() -> Vec<String> {
    ["1|Account", "2|Note", "3|Card"]
        .map(|f| format!("rpc|{CHARGE}|{f}"))
        .to_vec()
}

#[test]
fn each_field_of_a_request_is_an_end_of_routes() {
    let r = Results::new("client");
    let callee = format!("({BILLING}.BillingClient).Charge");
    r.service("billing", server())
        .service("checkout", caller(&callee, BILLING));
    let said = r.links();

    let calls = r.rules("calls", "checkout");
    assert_eq!(sinks(&calls), charge_sinks());
    assert!(calls.contains(&format!(
        "callee = \"{callee}\"\narg = 2\npath = \"<{BILLING}.ChargeRequest#Method>.<{BILLING}.ChargeRequest_Card#Card>\""
    )));
    assert_eq!(r.rules("outside", "checkout"), "");
    assert_eq!(r.rules("calls", "billing"), "");
    assert!(
        said.contains("calls between scanned services: 1 services, 1 calls, 3 fields"),
        "{said}"
    );
    assert!(
        said.contains("Scan these 1 services again: checkout"),
        "{said}"
    );

    assert!(r.links().contains("No service needs a new scan."));
}

/// A gateway has the method itself, and hands its requests on to the service behind it.
#[test]
fn a_gateway_calls_a_method_that_it_has_itself() {
    let r = Results::new("gateway");
    let callee = format!("({BILLING}.BillingClient).Charge");
    let mut gateway = caller(&callee, BILLING);
    gateway["entries"] = server()["entries"].clone();
    r.service("gateway", gateway);
    r.links();
    assert_eq!(sinks(&r.rules("outside", "gateway")), charge_sinks());
    assert_eq!(r.rules("calls", "gateway"), "");

    r.service("billing", server());
    r.links();
    assert_eq!(r.rules("outside", "gateway"), "");
    assert_eq!(sinks(&r.rules("calls", "gateway")), charge_sinks());
}

#[test]
fn the_type_of_the_request_names_the_call_of_an_own_interface() {
    let r = Results::new("interface");
    r.service("billing", server()).service(
        "portal",
        caller(
            "(acme.com/shop/portal/internal/ports.Payments).Charge",
            BILLING,
        ),
    );
    r.links();
    // no client says the name of the contract: it carries the key of the server
    let unnamed = format!("rpc|h.{}.billing_v1/Charge|1|Account", key(CHARGE));
    assert_eq!(sinks(&r.rules("calls", "portal"))[0], unnamed);

    // a generated client of the same contract in another service says the name
    r.service(
        "checkout",
        caller(&format!("({BILLING}.BillingClient).Charge"), BILLING),
    );
    r.links();
    assert_eq!(sinks(&r.rules("calls", "portal")), charge_sinks());
}

#[test]
fn a_library_with_a_copy_of_the_generated_code_names_the_service_by_its_path() {
    let r = Results::new("copy");
    let copy = "acme.com/shop/paylib/pkg/billing/billing_v1";
    let other = "acme.com/shop/paylib/pkg/refunds/billing_v1";
    r.service("billing", server())
        .service(
            "checkout",
            caller(&format!("({BILLING}.BillingClient).Charge"), BILLING),
        )
        .service(
            "mobile",
            caller(
                "(acme.com/shop/mobile/internal/ports.Payments).Charge",
                copy,
            ),
        )
        .service(
            "kiosk",
            caller(
                "(acme.com/shop/kiosk/internal/ports.Payments).Charge",
                other,
            ),
        );
    r.links();
    assert_eq!(sinks(&r.rules("calls", "mobile")), charge_sinks());
    assert_eq!(r.rules("calls", "kiosk"), "");
}

#[test]
fn a_call_to_a_service_without_results_ends_outside() {
    let r = Results::new("outside");
    let callee = format!("({BILLING}.BillingClient).Charge");
    r.service("checkout", caller(&callee, BILLING));
    r.links();
    assert_eq!(sinks(&r.rules("outside", "checkout")), charge_sinks());
    assert_eq!(r.rules("calls", "checkout"), "");

    // with results of the server the call is inside, and the old file goes away
    r.service("billing", server());
    assert!(r.links().contains("Scan these 1 services again: checkout"));
    assert_eq!(r.rules("outside", "checkout"), "");
    assert_eq!(sinks(&r.rules("calls", "checkout")), charge_sinks());
}

#[test]
fn an_answer_and_an_error_text_come_back() {
    let r = Results::new("answers");
    let callee = format!("({BILLING}.BillingClient).Charge");
    r.service("billing", server())
        .answers("billing", &server_answers())
        .service("checkout", caller(&callee, BILLING));
    r.links();
    let want = format!(
        "[[summary]]\ncallee = \"{callee}\"\nfrom = \"Arg(2).<{BILLING}.ChargeRequest#Account>\"\n\
         to = \"Return(0).<{BILLING}.ChargeResponse#Receipt>\"\nflow = \"value\"\nguessed = false\n\n\
         [[summary]]\ncallee = \"{callee}\"\nfrom = \"Arg(2).<{BILLING}.ChargeRequest#Note>\"\n\
         to = \"Return(1)\"\nflow = \"taint\"\nguessed = true\n"
    );
    assert_eq!(r.rules("answers", "checkout"), want);
}

#[test]
fn a_server_that_gives_nothing_back_makes_the_call_neutral() {
    let r = Results::new("neutral");
    let callee = format!("({BILLING}.BillingClient).Charge");
    r.service("billing", server())
        .answers("billing", &server_answers()[..1])
        .service("checkout", caller(&callee, BILLING));
    r.links();
    assert_eq!(
        r.rules("answers", "checkout"),
        format!("[[neutral]]\ncallee = \"{callee}\"\n")
    );
}

const USERS: &str = "acme.com/api/users/v1";
const PAYMENTS: &str = "acme.com/api/payments/v1";

/// A server that gives its method by the full name: the package of the proto file, the service and the method.
fn full_server(package: &str, contract: &str) -> Value {
    json!({
        "entries": [{"func": "(*acme.com/server.Server).Handle", "kind": "grpc", "contract": contract,
                     "params": [[1, format!("*{package}.Request")]]}],
        "fields": {format!("{package}.Request"): {"Name": "1"}, format!("{package}.Reply"): {"Text": "1"}},
    })
}

/// A call of the method `contract`. `more`: the facts that a call through a stream has.
fn full_call(package: &str, callee: &str, contract: &str, more: Value) -> Value {
    let mut call = json!({"callee": callee, "name": contract, "remote": true,
                          "args": ["context.Context", format!("*{package}.Request")]});
    let fields = call.as_object_mut().unwrap();
    fields.extend(more.as_object().unwrap().clone());
    json!({
        "clients": [call],
        "answer_types": {callee: format!("*{package}.Reply")},
        "fields": {format!("{package}.Request"): {"Name": "1"}, format!("{package}.Reply"): {"Text": "1"}},
    })
}

/// The packages of two services can have one name in Go, and the methods and messages in them too.
#[test]
fn a_full_name_joins_a_call_only_with_its_own_service() {
    let r = Results::new("full");
    r.service("users", full_server(USERS, "/acme.users.v1.Admin/Purge"))
        .service(
            "payments",
            full_server(PAYMENTS, "/acme.payments.v1.Admin/Purge"),
        )
        .service(
            "desk",
            full_call(
                PAYMENTS,
                &format!("({PAYMENTS}.AdminClient).Purge"),
                "/acme.payments.v1.Admin/Purge",
                json!({}),
            ),
        )
        // the server of this method is not here, and `Purge` of the other packages is another method
        .service(
            "night",
            full_call(
                "acme.com/api/mail/v1",
                "(acme.com/api/mail/v1.AdminClient).Purge",
                "/acme.mail.v1.Admin/Purge",
                json!({}),
            ),
        );
    r.links();
    assert_eq!(
        sinks(&r.rules("calls", "desk")),
        ["rpc|/acme.payments.v1.Admin/Purge|1|Name"]
    );
    assert_eq!(r.rules("outside", "desk"), "");
    assert_eq!(r.rules("calls", "night"), "");
    assert_eq!(
        sinks(&r.rules("outside", "night")),
        ["rpc|/acme.mail.v1.Admin/Purge|1|Name"]
    );
}

/// The answers of a stream come through the stream: from the call that opens it, or into the stream that gets a message.
#[test]
fn an_answer_through_a_stream_is_a_message_of_the_stream() {
    let r = Results::new("stream");
    let contract = "/acme.users.v1.Chat/Talk";
    let field = |message: &str, name: &str| {
        format!(
            "f{}%23{name}",
            format!("{USERS}.{message}").replace('.', "%2E")
        )
    };
    let answer = json!({"contract": contract, "function": "(*acme.com/server.Server).Handle", "param": 1,
        "in": field("Request", "Name"), "result": 0, "out": field("Reply", "Text"), "keeps": true,
        "guesses": [], "types": []});
    let stream = format!("*{USERS}.Reply");
    let open = format!("({USERS}.ChatClient).Talk");
    let send = "(google.golang.org/grpc.BidiStreamingClient[Request, Reply]).Send";
    r.service("chat", full_server(USERS, contract))
        .answers("chat", &[answer])
        .service(
            "web",
            full_call(USERS, &open, contract, json!({"stream": stream})),
        )
        .service(
            "app",
            full_call(
                USERS,
                send,
                contract,
                json!({"stream": stream, "sends": true, "args": [format!("*{USERS}.Request")]}),
            ),
        );
    r.links();
    let row = |callee: &str, from: u32, to: &str| {
        format!(
            "[[summary]]\ncallee = \"{callee}\"\nfrom = \"Arg({from}).<{USERS}.Request#Name>\"\n\
             to = \"{to}.<google.golang.org/grpc.ClientStream#Recv>.<{USERS}.Reply#Text>\"\n\
             flow = \"value\"\nguessed = false\n"
        )
    };
    assert_eq!(r.rules("answers", "web"), row(&open, 2, "Return(0)"));
    // many methods can have one type of a stream: the name of the call tells the method
    let named = format!("{send} to {contract}");
    assert_eq!(r.rules("answers", "app"), row(&named, 1, "ArgOut(0)"));
    let calls: toml::Table = toml::from_str(&r.rules("calls", "app")).unwrap();
    assert_eq!(calls["sink"][0]["callee"].as_str(), Some(named.as_str()));
}

#[test]
fn a_broken_result_names_the_file() {
    let r = Results::new("broken");
    std::fs::create_dir_all(r.0.join("billing")).unwrap();
    std::fs::write(Path::new(&r.0).join("billing/methods.json"), "{").unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_panopticode"))
        .args(["links", "--results"])
        .arg(&r.0)
        .output()
        .unwrap();
    assert_eq!(out.status.code(), Some(1));
    let said = String::from_utf8_lossy(&out.stderr).into_owned();
    assert!(
        said.contains("billing/methods.json. Scan the service again"),
        "{said}"
    );
}
