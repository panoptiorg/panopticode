//! A sink counts at its call: when a callee has a sink rule of a class, its
//! body gives no second finding of this class.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::settings::Settings;
use flow::solve::Solver;

const TEXT: Class = Class::TypeString;
const OBJECT: Class = Class::TypeStructPointer;
const ACME: &str = "(example.com/acme/log.Logger).Info";
const ZAP: &str = "(*go.uber.org/zap.Logger).Info";

const HEAD: &str = r#"
[[source]]
endpoint = "grpc"

[[class]]
name = "log"

[[class]]
name = "log_data"
sinks_of = "log"
"#;

fn rules(sinks: &[(&str, &str)]) -> String {
    let row = |(callee, class): &(&str, &str)| {
        format!("\n[[sink]]\ncallee = \"{callee}\"\narg = 1\nclass = \"{class}\"\n")
    };
    HEAD.to_string() + &sinks.iter().map(row).collect::<String>()
}

/// A method `name(receiver, text)` that gives its text to each of these
/// methods, in this order.
fn method(p: &mut Program, name: &str, calls: &[Callee]) -> u32 {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let object = b.receiver(OBJECT);
    let text = b.param(0, TEXT);
    for &c in calls {
        b.call(Disp::Static, static_call(c), true, &[object, text], &[]);
    }
    b.finish(p);
    id
}

/// `func handle(request) { <the targets>(request) }`: one call.
fn handler(p: &mut Program, how: Disp, targets: &[Callee]) {
    let id = p.declare("handle");
    let mut b = FuncBuilder::new(id, "handle");
    let request = b.param(0, TEXT);
    b.endpoint("grpc", &[0]);
    let object = b.local(OBJECT);
    let to = targets
        .iter()
        .map(|&callee| Candidate {
            callee,
            recv_type: 0,
        })
        .collect();
    b.call(how, to, true, &[object, request], &[]);
    b.finish(p);
}

/// The class of each finding, and the function that has the line of its sink.
/// The product and the bare settings find the same.
fn found(p: &mut Program, rules: &str) -> Vec<String> {
    p.seal();
    let cat = Catalog::parse(rules, p).expect("rules");
    let [product, bare] = [Settings::product(), Settings::bare()].map(|settings| {
        let mut s = Solver::<MinSets>::new(p, &cat);
        s.limits = settings.limits;
        s.solve_all();
        let all = flow::cli::findings_json(p, &cat, &s.findings());
        let checked = flow::check::check_routes(p, &cat, &all);
        assert!(checked.failures.is_empty(), "{:?}", checked.failures);
        let mut out: Vec<String> = all
            .iter()
            .map(|f| format!("{} in {}", f.sink.class, f.sink.function))
            .collect();
        out.sort();
        out
    });
    assert_eq!(product, bare);
    product
}

/// `handle` calls the logger of acme, and its body calls the one of zap.
fn logger_of_a_library(sinks: &[(&str, &str)]) -> Vec<String> {
    let mut p = Program::new();
    let zap = p.extern_callee(ZAP);
    let acme = method(&mut p, ACME, &[zap]);
    handler(&mut p, Disp::Static, &[Callee::Func(acme)]);
    found(&mut p, &rules(sinks))
}

#[test]
fn a_logger_that_calls_another_logger_gives_one_finding() {
    let both = logger_of_a_library(&[(ACME, "log"), (ZAP, "log")]);
    assert_eq!(both, ["log in handle", "log_data in handle"]);
}

#[test]
fn a_wrapper_without_a_rule_changes_nothing() {
    let inner = logger_of_a_library(&[(ZAP, "log")]);
    assert_eq!(
        inner,
        [format!("log in {ACME}"), format!("log_data in {ACME}")]
    );
}

#[test]
fn a_sink_of_another_class_in_the_body_stays() {
    let two = logger_of_a_library(&[(ACME, "log"), (ZAP, "sql")]);
    assert_eq!(
        two,
        [
            "log in handle".to_string(),
            "log_data in handle".into(),
            format!("sql in {ACME}")
        ]
    );
}

/// The rule of the callee reports to `log_data` only, and the one in its body
/// to `log` too: the finding of `log` must not go away.
#[test]
fn a_class_that_the_call_does_not_report_stays() {
    let found = logger_of_a_library(&[(ACME, "log_data"), (ZAP, "log")]);
    assert!(
        found.contains(&"log_data in handle".to_string()),
        "{found:?}"
    );
    assert!(found.contains(&format!("log in {ACME}")), "{found:?}");
}

/// The rule of the callee takes only one kind of data.
#[test]
fn a_kind_that_the_call_does_not_report_stays() {
    let rules = |kinds_of_acme: &str| {
        format!(
            r#"
kinds = ["body", "header"]

[[source]]
endpoint = "grpc"
kinds = ["body", "header"]

[[sink]]
callee = "{ACME}"
arg = 1
class = "log"
accepts = [{kinds_of_acme}]

[[sink]]
callee = "{ZAP}"
arg = 1
class = "log"
accepts = ["body", "header"]
"#
        )
    };
    let run = |kinds: &str| {
        let mut p = Program::new();
        let zap = p.extern_callee(ZAP);
        let acme = method(&mut p, ACME, &[zap]);
        handler(&mut p, Disp::Static, &[Callee::Func(acme)]);
        p.seal();
        let cat = Catalog::parse(&rules(kinds), &mut p).expect("rules");
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.solve_all();
        let all = flow::cli::findings_json(&p, &cat, &s.findings());
        let mut out: Vec<String> = all
            .iter()
            .map(|f| format!("{} in {}", f.kinds.join(","), f.sink.function))
            .collect();
        out.sort();
        out
    };
    assert_eq!(run(r#""body", "header""#), ["body,header in handle"]);
    assert_eq!(
        run(r#""body""#),
        ["body in handle".to_string(), format!("header in {ACME}")]
    );
}

/// A call through an interface: each target says for itself where its sink is.
#[test]
fn each_target_of_an_interface_call_decides_for_itself() {
    let mut p = Program::new();
    let zap = p.extern_callee(ZAP);
    let with_rule = method(&mut p, ACME, &[zap]);
    let without = method(&mut p, "(example.com/acme/audit.Writer).Info", &[zap]);
    handler(
        &mut p,
        Disp::Interface,
        &[Callee::Func(with_rule), Callee::Func(without)],
    );
    let found = found(&mut p, &rules(&[(ACME, "sql"), (ZAP, "sql")]));
    assert_eq!(
        found,
        [
            "sql in (example.com/acme/audit.Writer).Info",
            "sql in handle"
        ]
    );
}

/// `Info` calls itself, and it calls zap. A request that comes to `Info` is
/// logged at the call of `Info`; a request that `Info` gets as an entry is
/// logged where its body gives it away.
#[test]
fn a_function_that_calls_itself_has_its_own_sinks() {
    let program = |entry: bool| {
        let mut p = Program::new();
        let zap = p.extern_callee(ZAP);
        let id = p.declare(ACME);
        let mut b = FuncBuilder::new(id, ACME);
        let object = b.receiver(OBJECT);
        let text = b.param(0, TEXT);
        if entry {
            b.endpoint("grpc", &[0]);
        }
        b.call(
            Disp::Static,
            static_call(Callee::Func(id)),
            true,
            &[object, text],
            &[],
        );
        b.call(Disp::Static, static_call(zap), true, &[object, text], &[]);
        b.finish(&mut p);
        if !entry {
            handler(&mut p, Disp::Static, &[Callee::Func(id)]);
        }
        p
    };
    let rules = rules(&[(ACME, "sql"), (ZAP, "sql")]);
    assert_eq!(found(&mut program(false), &rules), ["sql in handle"]);
    let own = format!("sql in {ACME}");
    // the call of itself and the call of zap: two lines
    assert_eq!(found(&mut program(true), &rules), [own.clone(), own]);
}

/// `func (l Lazy) Info(text func() string) { zap.Info(text()) }`, called with a
/// closure that holds the request: the argument holds the request already. The
/// closure still runs, so what its own body gives to a sink stays.
#[test]
fn the_request_in_a_closure_counts_at_the_call_too() {
    let mut p = Program::new();
    let zap = p.extern_callee(ZAP);
    let lazy = p.declare(ACME);
    let mut b = FuncBuilder::new(lazy, ACME);
    let object = b.receiver(OBJECT);
    let make = b.param(0, Class::TypeFunction);
    let text = b.call_value(make, &[], &[TEXT]).1[0];
    b.call(Disp::Static, static_call(zap), true, &[object, text], &[]);
    b.finish(&mut p);

    let inner = p.declare("handle.func1");
    let mut b = FuncBuilder::new(inner, "handle.func1");
    b.declared(0);
    let request = b.capture_param(0, 0, TEXT);
    let out = b.ret(0, TEXT);
    b.copy(request, out);
    let writer = b.local(OBJECT);
    let audit = p.extern_callee("(example.com/acme/audit.Writer).Write");
    b.call(
        Disp::Static,
        static_call(audit),
        true,
        &[writer, request],
        &[],
    );
    b.finish(&mut p);

    let id = p.declare("handle");
    let mut b = FuncBuilder::new(id, "handle");
    let request = b.param(0, TEXT);
    b.endpoint("grpc", &[0]);
    let object = b.local(OBJECT);
    let make = b.func_ref(inner);
    b.store(request, Content::capture(0), make);
    b.call(
        Disp::Static,
        static_call(Callee::Func(lazy)),
        true,
        &[object, make],
        &[],
    );
    b.finish(&mut p);
    let rules = rules(&[
        (ACME, "sql"),
        (ZAP, "sql"),
        ("(example.com/acme/audit.Writer).Write", "audit"),
    ]);
    assert_eq!(
        found(&mut p, &rules),
        ["audit in handle.func1", "sql in handle"]
    );
}
