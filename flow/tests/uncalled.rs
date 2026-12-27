//! A record that only its copies stand for has no routes, except when a
//! function that counts uses it.

use flow::ir::*;
use flow::proto::NodeKind;
use flow::uncalled::drop_uncalled;

/// `main` and, for each name, a function with one node. `uses`: `(f, g, how)`,
/// the function f calls g, or holds it as a value.
fn program(uses: &[(&str, &str, &str)]) -> Program {
    let mut p = Program::new();
    let names = ["main", "load", "copy", "literal"];
    let ids: Vec<u32> = names.iter().map(|n| p.declare(n)).collect();
    let id = |name: &str| ids[names.iter().position(|n| *n == name).unwrap()];
    for name in names {
        let mut b = FuncBuilder::new(id(name), name);
        b.local(Class::TypeString);
        for (_, g, how) in uses.iter().filter(|u| u.0 == name) {
            if *how == "calls" {
                b.call(
                    Disp::Static,
                    static_call(Callee::Func(id(g))),
                    false,
                    &[],
                    &[],
                );
            } else {
                b.func_ref(id(g));
            }
        }
        b.finish(&mut p);
    }
    for name in ["load", "literal"] {
        p.funcs[id(name) as usize].flow.only_copies_called = true;
    }
    p
}

fn dropped(p: &mut Program) -> Vec<String> {
    let n = drop_uncalled(p);
    let out: Vec<String> = p
        .funcs
        .iter()
        .filter(|f| !f.has_body())
        .map(|f| f.name.clone())
        .collect();
    assert_eq!(out.len(), n);
    assert!(p
        .funcs
        .iter()
        .filter(|f| !f.has_body())
        .all(|f| f.flow.nodes.is_empty() && f.sites.is_empty()));
    out
}

#[test]
fn a_record_that_only_copies_stand_for() {
    let mut p = program(&[("main", "copy", "calls"), ("load", "literal", "holds")]);
    assert_eq!(dropped(&mut p), ["load", "literal"]);
}

#[test]
fn a_copy_uses_the_literal() {
    let mut p = program(&[
        ("main", "copy", "calls"),
        ("load", "literal", "holds"),
        ("copy", "literal", "holds"),
    ]);
    assert_eq!(dropped(&mut p), ["load"]);
}

#[test]
fn a_call_or_a_value_needs_the_record() {
    for how in ["calls", "holds"] {
        let mut p = program(&[("main", "load", how), ("load", "literal", "holds")]);
        assert!(dropped(&mut p).is_empty(), "{how}");
    }
}

#[test]
fn a_call_from_itself_does_not() {
    let mut p = program(&[
        ("load", "load", "calls"),
        ("load", "literal", "holds"),
        ("literal", "load", "calls"),
    ]);
    assert_eq!(dropped(&mut p), ["load", "literal"]);
}

/// Outside code enters a function with an endpoint.
#[test]
fn an_endpoint_needs_the_record() {
    let mut p = program(&[("load", "literal", "holds")]);
    let entry = EndpointInfo {
        kind: "grpc".into(),
        contract: String::new(),
        params: vec![0],
        closed: vec![],
        requests: vec![],
        answer: None,
    };
    p.funcs[1].endpoints.push(entry);
    assert!(dropped(&mut p).is_empty());
    assert!(p
        .funcs
        .iter()
        .all(|f| f.flow.nodes.iter().any(|n| n.kind() == NodeKind::NodeLocal)));
}
