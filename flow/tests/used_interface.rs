//! A rule on the method of an interface: it can name the interface that declares
//! the method, or the one that the code uses.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::solve::Solver;
use flow::used_interface::name_calls;

const RULES: &str = r#"
[[class]]
name = "log"

[[source]]
callee = "src.Get"
out = "Return(0)"
"#;

fn end(callee: &str, arg: u32) -> String {
    format!("\n[[sink]]\ncallee = \"{callee}\"\narg = {arg}\nclass = \"log\"\n")
}

/// The number of routes in `func f(l lib.Logger) { l.Info(in, "a text") }`, where
/// `lib.Logger` takes `Info` from `lib.InfoLogger`.
fn routes(ends: &str) -> usize {
    let mut p = Program::new();
    let id = p.declare("f");
    let mut b = FuncBuilder::new(id, "f");
    let logger = b.param(0, Class::TypeInterface);
    b.typed(logger, p.type_id("lib.Logger"));
    let get = p.extern_callee("src.Get");
    let input = b
        .call(
            Disp::Static,
            static_call(get),
            false,
            &[],
            &[Class::TypeString],
        )
        .1[0];
    let text = b.local(Class::TypeString);
    let info = p.extern_callee("(lib.InfoLogger).Info");
    let (site, _) = b.call(
        Disp::Interface,
        static_call(info),
        true,
        &[logger, input, text],
        &[],
    );
    b.set_interface_method(site, "(lib.InfoLogger).Info");
    b.finish(&mut p);
    p.seal();
    let cat = Catalog::parse(&format!("{RULES}{ends}"), &mut p).expect("the rules load");
    name_calls(&mut p, &cat);
    let mut solver = Solver::<CheapestSet>::new(&p, &cat);
    solver.solve_all();
    solver.findings().len()
}

#[test]
fn a_rule_can_name_either_interface() {
    assert_eq!(routes(&end("(lib.InfoLogger).Info", 1)), 1);
    assert_eq!(routes(&end("(lib.Logger).Info", 1)), 1);
    assert_eq!(routes(&end("(lib.WarnLogger).Info", 1)), 0);
}

#[test]
fn the_interface_that_declares_the_method_comes_first() {
    let both = end("(lib.InfoLogger).Info", 2) + &end("(lib.Logger).Info", 1);
    assert_eq!(routes(&both), 0);
}
