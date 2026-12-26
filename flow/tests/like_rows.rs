//! A `[[like]]` row: a call of an unknown function has the rows of a known
//! function with the same types.

use flow::catalog::Catalog;
use flow::cli::JFinding;
use flow::engine;
use flow::ir::*;
use flow::settings::Settings;

const OBJECT: Class = Class::TypeStructPointer;
// as the loader keeps them: without the star of the pointer
const REQUEST: &str = "net/http.Request";
const RESPONSE: &str = "net/http.Response";
const DOER: &str = "(example.com/shop/api.Doer).Do";
const CLIENT: &str = "(*net/http.Client).Do";

const RULES: &str = r#"
[[source]]
endpoint = "grpc"

[[like]]
takes = "*net/http.Request"
gives = "*net/http.Response"
callee = "(*net/http.Client).Do"
arg = 1
except = ["*).RoundTrip"]

[[sink]]
callee = "(*net/http.Client).Do"
arg = 1
class = "http"

[[summary]]
callee = "(*net/http.Client).Do"
from = "Arg(1)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(*net/http.Client).Do"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[sink]]
callee = "example.com/shop/log.Print"
arg = 0
class = "log"
"#;

/// The call `response = <targets>(...)` in the handler of a request.
struct Call {
    how: Disp,
    targets: Vec<Callee>,
    /// The types of the arguments; `REQUEST` is the data of the handler.
    args: Vec<&'static str>,
    has_receiver: bool,
    gives: &'static str,
    interface_method: Option<&'static str>,
    closed: bool,
}

impl Call {
    fn of(target: Callee, args: &[&'static str]) -> Call {
        Call {
            how: Disp::Static,
            targets: vec![target],
            args: args.to_vec(),
            has_receiver: false,
            gives: RESPONSE,
            interface_method: None,
            closed: false,
        }
    }

    fn interface(targets: Vec<Callee>, method: &'static str) -> Call {
        Call {
            how: Disp::Interface,
            targets,
            args: vec!["example.com/shop/api.Doer", REQUEST],
            has_receiver: true,
            gives: RESPONSE,
            interface_method: Some(method),
            closed: false,
        }
    }
}

/// `func handle(request) { response := <the call>; log.Print(response) }`
fn findings(mut p: Program, call: Call) -> Vec<JFinding> {
    let id = p.declare("handle");
    let mut b = FuncBuilder::new(id, "handle");
    let request = b.param(0, OBJECT);
    b.endpoint("grpc", &[0]);
    let mut args = Vec::new();
    for t in &call.args {
        let node = if *t == REQUEST && !args.contains(&request) {
            request
        } else {
            b.local(OBJECT)
        };
        let ty = p.type_id(t);
        args.push(b.typed(node, ty));
    }
    let to = call
        .targets
        .iter()
        .map(|&callee| Candidate {
            callee,
            recv_type: 0,
        })
        .collect();
    let (site, results) = b.call(call.how, to, call.has_receiver, &args, &[OBJECT]);
    let gives = p.type_id(call.gives);
    b.typed(results[0], gives);
    if let Some(m) = call.interface_method {
        b.set_interface_method(site, m);
    }
    let log = p.extern_callee("example.com/shop/log.Print");
    b.call(Disp::Static, static_call(log), false, &[results[0]], &[]);
    b.finish(&mut p);
    p.funcs[id as usize].sites[site as usize].closed = call.closed;
    p.seal();
    let mut cat = Catalog::parse(RULES, &mut p).expect("rules");
    let solved =
        engine::solve(&mut p, &mut cat, &Settings::product(), |_, _| Ok(())).expect("a run");
    let solver = solved.solver;
    let all = flow::cli::findings_json(solver.prog, solver.cat, &solver.findings());
    let checked = flow::check::check_routes(solver.prog, solver.cat, &all);
    assert!(checked.failures.is_empty(), "{:?}", checked.failures);
    all
}

/// Class, sink row, argument, and `guess` for a route that is not certain.
fn short(all: &[JFinding]) -> Vec<String> {
    let line = |f: &JFinding| {
        format!(
            "{} {} {} {}",
            f.sink.class,
            f.sink.rule,
            f.sink.arg,
            if f.tier == 1 { "certain" } else { "guess" }
        )
    };
    let mut out: Vec<String> = all.iter().map(line).collect();
    out.sort();
    out
}

#[test]
fn an_interface_of_the_program_without_an_implementer_sends() {
    let mut p = Program::new();
    let doer = p.extern_callee(DOER);
    let all = findings(p, Call::interface(vec![doer], DOER));
    assert_eq!(
        short(&all),
        [
            &format!("http {DOER} 1 certain"),
            "log example.com/shop/log.Print 0 certain"
        ]
    );
}

/// The facts say that no type of the program is a target. The call has the
/// rows, and the findings the mark of a call that cannot run.
#[test]
fn a_closed_interface_call_without_a_target_sends() {
    let call = Call {
        closed: true,
        ..Call::interface(vec![], DOER)
    };
    let all = findings(Program::new(), call);
    assert_eq!(short(&all)[0], format!("http {DOER} 1 certain"));
}

/// `ctxhttp.Do(ctx, client, request)`: the argument has another position than
/// in the rows of the known function.
#[test]
fn a_library_function_with_the_context_first_sends() {
    let mut p = Program::new();
    let send = p.extern_callee("example.com/lib/ctxhttp.Do");
    let all = findings(
        p,
        Call::of(send, &["context.Context", "net/http.Client", REQUEST]),
    );
    assert_eq!(
        short(&all),
        [
            "http example.com/lib/ctxhttp.Do 2 certain",
            "log example.com/shop/log.Print 0 certain"
        ]
    );
}

/// `func send(request) response { return nil }`
#[test]
fn a_function_with_a_body_keeps_its_body() {
    let mut p = Program::new();
    let id = p.declare("send");
    let mut b = FuncBuilder::new(id, "send");
    b.param(0, OBJECT);
    b.ret(0, OBJECT);
    b.finish(&mut p);
    let all = findings(p, Call::of(Callee::Func(id), &[REQUEST]));
    assert_eq!(short(&all), [""; 0]);
}

/// The facts know `*http.Client` as a target. Its rows count, and the unknown
/// target adds no second finding.
#[test]
fn a_known_target_of_an_interface_wins() {
    let mut p = Program::new();
    let targets = vec![p.extern_callee(CLIENT), p.extern_callee(DOER)];
    let http: Vec<String> = short(&findings(p, Call::interface(targets, DOER)))
        .into_iter()
        .filter(|l| l.starts_with("http"))
        .collect();
    assert_eq!(http, [format!("http {CLIENT} 1 certain")]);
}

#[test]
fn a_transport_and_other_types_are_not_like_the_client() {
    let http = |args: &[&'static str], name: &str, gives: &'static str| {
        let mut p = Program::new();
        let callee = p.extern_callee(name);
        let all = findings(
            p,
            Call {
                gives,
                ..Call::of(callee, args)
            },
        );
        all.iter().any(|f| f.sink.class == "http")
    };
    assert!(http(&["T", REQUEST], "(example.com/lib.T).Send", RESPONSE));
    assert!(!http(
        &["T", REQUEST],
        "(example.com/lib.T).RoundTrip",
        RESPONSE
    ));
    assert!(!http(
        &["T", REQUEST],
        "(example.com/lib.T).Send",
        "example.com/lib.Answer"
    ));
    assert!(!http(
        &["T", "example.com/lib.Ask"],
        "(example.com/lib.T).Send",
        RESPONSE
    ));
    assert!(
        !http(&[REQUEST, REQUEST], "example.com/lib.Copy", RESPONSE),
        "which of the two is sent?"
    );
}

#[test]
fn a_like_row_needs_the_rows_of_its_callee() {
    let rules =
        "[[like]]\ntakes = \"A\"\ngives = \"B\"\ncallee = \"example.com/lib.Nothing\"\narg = 0\n";
    let error = Catalog::parse(rules, &mut Program::new()).expect_err("no row names the callee");
    assert!(error.contains("example.com/lib.Nothing"), "{error}");
}
