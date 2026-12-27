//! The shape of the call graph: self-recursion, and interface calls whose
//! candidates have bodies join their callees into one component.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;

const S: Class = Class::TypeString;

/// A solved program: the call graph comes out of the solver.
fn graph(build: impl FnOnce(&mut Program)) -> flow::solve::CallGraphStats {
    let mut p = Program::new();
    build(&mut p);
    p.seal();
    let cat = Catalog::parse("kinds = []\n", &mut p).expect("catalog");
    let mut s = Solver::<CheapestSet>::new(&p, &cat);
    s.solve_all();
    s.call_graph()
}

/// A function that calls itself gives `self_recursive = 1` and one edge.
#[test]
fn a_self_call_counts_as_self_recursive() {
    let cg = graph(|p: &mut Program| {
        let p = &mut *p;
        let r = p.declare("r");
        let mut b = FuncBuilder::new(r, "r");
        let x = b.param(0, S);
        b.call(Disp::Static, static_call(Callee::Func(r)), false, &[x], &[]);
        b.finish(p);
    });
    assert_eq!(cg.self_recursive, 1, "{cg:?}");
    assert_eq!(cg.components, 1);
    assert_eq!(cg.components_over_one, 0);
    assert_eq!(cg.call_edges, 1);
    assert_eq!(cg.sites, 1);
    assert_eq!(cg.sites_with_body_target, 1);
    assert_eq!(cg.interface_sites_with_body_target, 0);
    assert_eq!(cg.body_targets, 1);
}

/// Two methods that call each other through an interface call with body
/// candidates form one component of 2.
#[test]
fn two_methods_on_an_interface_call_form_one_component() {
    let cg = graph(|p: &mut Program| {
        let mut p = &mut *p;
        let a = p.declare("a");
        let b = p.declare("b");
        let mut ab = FuncBuilder::new(a, "a");
        let va = ab.local(S);
        let (site, _) = ab.call(
            Disp::Interface,
            static_call(Callee::Func(b)),
            false,
            &[va],
            &[],
        );
        ab.set_interface_method(site, "p.I.M");
        ab.finish(p);
        let mut bb = FuncBuilder::new(b, "b");
        let vb = bb.local(S);
        let (site, _) = bb.call(
            Disp::Interface,
            static_call(Callee::Func(a)),
            false,
            &[vb],
            &[],
        );
        bb.set_interface_method(site, "p.I.M");
        bb.finish(p);
    });
    assert_eq!(cg.components_over_one, 1, "{cg:?}");
    assert_eq!(cg.largest_component, 2, "{cg:?}");
    assert_eq!(cg.self_recursive, 0, "{cg:?}");
    assert_eq!(cg.call_edges, 2, "{cg:?}");
    assert_eq!(cg.sites_with_body_target, 2, "{cg:?}");
    assert_eq!(cg.interface_sites_with_body_target, 2, "{cg:?}");
    assert_eq!(cg.body_targets, 2, "{cg:?}");
}
