//! A sink row with `via` reads its argument through a method of the
//! argument's own type: a query object passed whole to an executor is read
//! as the text that its `ToSql` returns. Where the type is not known, or
//! the method has no body, the argument is read whole, as a row without
//! `via` reads it; a guess inside the method stays on the finding; a method
//! that calls the sink on its own receiver ends.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::DeriveHow;
use flow::solve::Solver;

const S: Class = Class::TypeString;
const SP: Class = Class::TypeStructPointer;

const CAT_HEAD: &str = r#"
kinds = ["k"]

[[class]]
name = "q"
accepts = ["k"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "k"
"#;

const SINK_VIA: &str = r#"
[[sink]]
callee = "db.Queryx"
arg = 0
class = "q"
via = "ToSql"
via_result = 0
"#;

const SINK_WHOLE: &str = r#"
[[sink]]
callee = "db.Queryx"
arg = 0
class = "q"
"#;

const T: &str = "*q.T";
/// The name of the same type as the loader keeps it: `norm_type` drops the
/// star, so a value and a pointer share the name; the method keeps its
/// declared receiver form `(*q.T)`.
const T_NORM: &str = "q.T";
const METHOD: &str = "(*q.T).ToSql";

/// How the method `(*q.T).ToSql` is made.
#[derive(Clone, Copy)]
enum Method {
    /// Constant text; the name field is result 1 (a bound argument).
    Bound,
    /// The name field is concatenated into the text (result 0).
    Format,
    /// The text is the result of a bodyless callee of the name field.
    Guessed,
    /// No body.
    Bodyless,
    /// None at all.
    Absent,
    /// The name field is concatenated into the text, and the method also
    /// runs the sink on its own receiver.
    Recursive,
}

/// main: v = src.Get(); obj.name = v; db.Queryx(obj). `typed`: the object
/// node names the type `*q.T`.
fn program(m: Method, typed: bool) -> Program {
    program_with(m, typed, T, false)
}

/// `boxed`: the object is a copy of the pointer node into an interface
/// node (the boxing into the `any` of the executor), and `ty_name` is the
/// name of the type as the loader keeps it: one name for a value and a
/// pointer, the star of `*q.T` dropped.
fn program_with(m: Method, typed: bool, ty_name: &str, boxed: bool) -> Program {
    let mut p = Program::new();
    let main = p.declare("main");
    let meth = match m {
        Method::Absent => None,
        _ => Some(p.declare(METHOD)),
    };
    let name = p.field("name");
    let ty = p.type_id(ty_name);
    let db = p.extern_callee("db.Queryx");
    let src = p.extern_callee("src.Get");
    let unknown = p.extern_callee("x.Unknown");

    let mut b = FuncBuilder::new(main, "main");
    let v = b.call(Disp::Static, static_call(src), false, &[], &[S]).1[0];
    let obj = if boxed {
        let p0 = b.local(SP);
        b.typed(p0, ty);
        b.store(v, name, p0);
        let obj = b.local(Class::TypeInterface);
        b.copy(p0, obj);
        obj
    } else {
        let obj = b.local(SP);
        if typed {
            b.typed(obj, ty);
        }
        b.store(v, name, obj);
        obj
    };
    b.call(Disp::Static, static_call(db), false, &[obj], &[]);
    b.finish(&mut p);

    if let Some(g) = meth {
        if !matches!(m, Method::Bodyless) {
            let mut b = FuncBuilder::new(g, METHOD);
            let r = b.receiver(SP);
            b.typed(r, ty);
            let text = b.ret(0, S);
            let args = b.ret(1, S);
            let n = b.local(S);
            b.load(r, name, n);
            match m {
                Method::Bound => {
                    let c = b.constant(&mut p, "SELECT id FROM t WHERE name = $1", S);
                    b.copy(c, text);
                    b.copy(n, args);
                }
                Method::Format | Method::Recursive => {
                    b.derive(n, text, DeriveHow::DeriveConcat);
                    if matches!(m, Method::Recursive) {
                        b.call(Disp::Static, static_call(db), false, &[r], &[]);
                    }
                }
                Method::Guessed => {
                    let out = b
                        .call(Disp::Static, static_call(unknown), false, &[n], &[S])
                        .1[0];
                    b.copy(out, text);
                }
                Method::Bodyless | Method::Absent => unreachable!(),
            }
            b.finish(&mut p);
        }
    }
    p.seal();
    p
}

/// The findings of main's sink site: (tier, guesses).
fn findings(m: Method, typed: bool, sink: &str) -> Vec<(u8, Vec<String>)> {
    findings_in(program(m, typed), sink)
}

/// The findings of the boxed shape: the type name as the loader keeps it
/// (without the star), the object boxed into the `any` of the executor.
fn findings_boxed(m: Method, sink: &str) -> Vec<(u8, Vec<String>)> {
    findings_in(program_with(m, true, T_NORM, true), sink)
}

fn findings_in(p: Program, sink: &str) -> Vec<(u8, Vec<String>)> {
    let mut p = p;
    let cat = Catalog::parse(&format!("{CAT_HEAD}{sink}"), &mut p).expect("catalog");
    flow::solve::add_render_sites(&mut p, &cat);
    let mut s = Solver::<MinSets>::new(&p, &cat);
    s.solve_all();
    flow::cli::findings_json(&p, &cat, &s.findings())
        .into_iter()
        .filter(|f| f.source.rule == "src.Get")
        .map(|f| (f.tier, f.guesses))
        .collect()
}

#[test]
fn a_bound_name_is_no_query_text() {
    assert_eq!(
        findings(Method::Bound, true, SINK_VIA),
        vec![],
        "via reads the text only"
    );
    assert_eq!(
        findings(Method::Bound, true, SINK_WHOLE).len(),
        1,
        "without via the object is read whole"
    );
}

#[test]
fn a_formatted_name_is_query_text() {
    let f = findings(Method::Format, true, SINK_VIA);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].0, 1, "{f:?}");
}

#[test]
fn an_unknown_type_is_read_whole() {
    assert_eq!(
        findings(Method::Bound, false, SINK_VIA),
        findings(Method::Bound, false, SINK_WHOLE)
    );
    assert_eq!(findings(Method::Bound, false, SINK_VIA).len(), 1);
}

#[test]
fn a_bodyless_or_absent_method_is_read_whole() {
    for m in [Method::Bodyless, Method::Absent] {
        let via = findings(m, true, SINK_VIA);
        assert_eq!(via, findings(m, true, SINK_WHOLE));
        assert_eq!(via.len(), 1, "{via:?}");
    }
}

#[test]
fn a_guess_in_the_method_stays_on_the_finding() {
    let f = findings(Method::Guessed, true, SINK_VIA);
    assert_eq!(f.len(), 1, "{f:?}");
    assert_eq!(f[0].0, 2, "the text comes through a bodyless callee: {f:?}");
    assert!(f[0].1.iter().any(|g| g.contains("x.Unknown")), "{f:?}");
}

#[test]
fn a_method_that_runs_the_sink_on_its_receiver_ends() {
    let f = findings(Method::Recursive, true, SINK_VIA);
    assert!(!f.is_empty(), "the finding of main stays: {f:?}");
    assert!(f.iter().any(|x| x.0 == 1), "{f:?}");
}

/// The shape of the loaded facts: the loader keeps one type name for a
/// value and a pointer (the star of `*q.T` is dropped), the object is the
/// receiver of the same type's method boxed into the `any` of the
/// executor, and the concrete type arrives through the copy into the box.
/// The pointer form comes from the class of the value, not from the name:
/// the method set of the pointer has `(*q.T).ToSql`, so the sink reads the
/// text and not the object.
#[test]
fn a_pointer_method_is_found_by_class_not_by_name_star() {
    assert_eq!(
        findings_boxed(Method::Bound, SINK_VIA),
        vec![],
        "the pointer-receiver method renders the boxed argument"
    );
    assert_eq!(
        findings_boxed(Method::Bound, SINK_WHOLE).len(),
        1,
        "without via the object is read whole"
    );
    assert_eq!(
        findings_boxed(Method::Format, SINK_VIA).len(),
        1,
        "a name the method formats into the text stays a finding"
    );
}
