//! A catalog row on an interface method applies to an interface call that
//! names the method, and to a call of the same-named method of a concrete type
//! that satisfies the interface. A row on the concrete method wins.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::{Finding, Solver};

const CAT: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "sink.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[summary]]
callee = "(lib.Reader).Read"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "(error).Error"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[neutral]]
callee = "(*lib.Quiet).Read"
"#;

const S: Class = Class::TypeString;
/// A number receiver: the typed default gives it no flow, so a finding can
/// only come from a catalog row.
const N: Class = Class::TypeNumber;

/// `v := src.Get(); x := recv.<method>(); sink.Do(x)` where the receiver
/// holds the source value, and the call is `callee`.
fn run(
    callee: &str,
    recv_type: Option<&str>,
    implements: &[(&str, &str)],
    interface_call: Option<&str>,
) -> Vec<Finding> {
    let mut p = Program::new();
    let id = p.declare("main");
    let mut b = FuncBuilder::new(id, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[N]).1[0];
    if let Some(t) = recv_type {
        let ty = p.type_id(t);
        p.set_receiver_type(callee, ty);
    }
    for (t, iface) in implements {
        let ty = p.type_id(t);
        p.add_implements(ty, iface);
    }
    let c = p.extern_callee(callee);
    let (site, res) = match interface_call {
        Some(_) => b.call(Disp::Interface, static_call(c), true, &[v], &[S]),
        None => b.call(Disp::Static, static_call(c), true, &[v], &[S]),
    };
    if let Some(m) = interface_call {
        b.set_interface_method(site, m);
    }
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[res[0]], &[]);
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(CAT, &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    s.findings()
}

#[test]
fn an_interface_call_that_names_the_method_gets_the_row_true() {
    let f = run("(lib.Impl).Read", None, &[], Some("(lib.Reader).Read"));
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1);
}

#[test]
fn an_interface_call_that_names_another_method_gets_no_row_false() {
    let f = run("(lib.Impl).Read", None, &[], Some("(lib.Other).Read"));
    assert!(f.is_empty());
}

#[test]
fn a_concrete_method_of_a_type_that_satisfies_the_interface_gets_no_row_false() {
    // A row on an interface method applies only where the call dispatches
    // through that interface. A static call on a concrete type that merely
    // implements the interface takes its body or the bodyless default —
    // never the interface's row (an `(expvar.Var).String` row must not
    // fire for `(uuid.UUID).String`).
    let f = run(
        "(*lib.Impl).Read",
        Some("lib.Impl"),
        &[("lib.Impl", "lib.Reader")],
        None,
    );
    assert!(f.is_empty());
    // the same method through an interface value: the row applies
    let g = run(
        "(*lib.Impl).Read",
        Some("lib.Impl"),
        &[("lib.Impl", "lib.Reader")],
        Some("(lib.Reader).Read"),
    );
    assert_eq!(g.len(), 1);
    assert_eq!(g[0].tier, 1);
    assert!(g[0].guesses.is_empty());
}

#[test]
fn a_type_that_does_not_satisfy_the_interface_gets_no_row_false() {
    // the type satisfies another interface, and the method name is the same
    let f = run(
        "(*lib.Impl).Read",
        Some("lib.Impl"),
        &[("lib.Impl", "lib.Writer")],
        None,
    );
    assert!(f.is_empty());
    // no relation at all
    assert!(run("(*lib.Impl).Read", Some("lib.Impl"), &[], None).is_empty());
    // the relation is for another type
    let f = run(
        "(*lib.Impl).Read",
        Some("lib.Impl"),
        &[("lib.Other", "lib.Reader")],
        None,
    );
    assert!(f.is_empty());
}

#[test]
fn another_method_of_a_type_that_satisfies_the_interface_gets_no_row_false() {
    let f = run(
        "(*lib.Impl).Close",
        Some("lib.Impl"),
        &[("lib.Impl", "lib.Reader")],
        None,
    );
    assert!(f.is_empty());
}

#[test]
fn a_row_on_the_concrete_method_wins_over_the_interface_row() {
    // `(*lib.Quiet).Read` is neutral in the catalog: the data does not flow,
    // although the type satisfies the interface that has a summary.
    let f = run(
        "(*lib.Quiet).Read",
        Some("lib.Quiet"),
        &[("lib.Quiet", "lib.Reader")],
        None,
    );
    assert!(f.is_empty());
}

#[test]
fn the_error_interface_reaches_the_error_method_only_through_the_interface() {
    // a static call on the concrete type: no row, whatever the type
    // implements
    assert!(run(
        "(*lib.MyErr).Error",
        Some("lib.MyErr"),
        &[("lib.MyErr", "error")],
        None
    )
    .is_empty());
    // the call through the error interface: the row applies
    let f = run(
        "(*lib.MyErr).Error",
        Some("lib.MyErr"),
        &[("lib.MyErr", "error")],
        Some("(error).Error"),
    );
    assert_eq!(f.len(), 1);
    assert_eq!(f[0].tier, 1);
}

/// `x := transport.RoundTrip(src.Get()); sink.Do(x)` through the interface
/// method `(lib.Transport).RoundTrip`. The program has one implementation
/// with code, `(p.Own).RoundTrip`; it gives its argument back when
/// `gives_back`. The other possible target has no code: the call is not
/// closed then, and the frontend names the interface method as a target.
fn round_trip(own_code_first: bool, gives_back: bool, closed: bool) -> (Program, Vec<Finding>) {
    let mut cat = CAT.to_string();
    cat += r#"
[[summary]]
callee = "(lib.Transport).RoundTrip"
from = "Arg(1)"
to = "Return(0)"
flow = "value"
"#;
    if own_code_first {
        cat += "own_code_first = true\n";
    }
    let mut p = Program::new();
    let own = p.declare("(p.Own).RoundTrip");
    let main = p.declare("main");
    let mut b = FuncBuilder::new(own, "(p.Own).RoundTrip");
    b.receiver(Class::TypeStructPointer);
    let request = b.param(0, S);
    let answer = b.ret(0, S);
    if gives_back {
        b.copy(request, answer);
    }
    b.finish(&mut p);

    let mut b = FuncBuilder::new(main, "main");
    let src = p.extern_callee("src.Get");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let transport = b.local(Class::TypeStructPointer);
    let mut targets = static_call(Callee::Func(own));
    if !closed {
        targets.extend(static_call(p.extern_callee("(lib.Transport).RoundTrip")));
    }
    let (site, res) = b.call(Disp::Interface, targets, true, &[transport, v], &[S]);
    b.set_interface_method(site, "(lib.Transport).RoundTrip");
    let sink = p.extern_callee("sink.Do");
    b.call(Disp::Static, static_call(sink), false, &[res[0]], &[]);
    b.finish(&mut p);
    p.funcs[main as usize].sites[site as usize].closed = closed;
    p.seal();
    let cat = Catalog::parse(&cat, &mut p).expect("catalog");
    flow::solve::add_row_only_candidates(&mut p, &cat);
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    let findings = s.findings();
    (p, findings)
}

#[test]
fn a_summary_row_on_an_interface_counts_also_for_known_code() {
    // the code gives nothing back, but the row says that each implementation does
    assert_eq!(round_trip(false, false, true).1.len(), 1);
}

#[test]
fn own_code_first_lets_known_code_speak_for_itself() {
    assert!(round_trip(true, false, true).1.is_empty());
    let (_, found) = round_trip(true, true, true);
    assert_eq!(found.len(), 1);
    assert!(found[0].guesses.is_empty());
}

#[test]
fn own_code_first_keeps_the_row_for_a_target_without_code() {
    // the code of the known target gives nothing back, but the call can reach another one
    let (_, found) = round_trip(true, false, false);
    assert_eq!(found.len(), 1);
}

#[test]
fn own_code_first_adds_no_target_to_a_closed_call() {
    let targets = |own_code_first| {
        let (p, _) = round_trip(own_code_first, true, true);
        let main = p.funcs.iter().find(|f| f.name == "main").unwrap();
        main.sites[1].candidates.len()
    };
    assert_eq!((targets(false), targets(true)), (2, 1));
}
