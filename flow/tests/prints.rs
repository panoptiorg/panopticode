//! `[[prints]]`: a printer shows the text that the own method of a value
//! gives, not the fields of the value.
//!
//! Each program makes an object with a public field `text` and a secret field
//! `token` that holds outside data, and prints the object.

use flow::algebra::*;
use flow::catalog::Catalog;
use flow::ir::*;
use flow::proto::TypeClass::{self, *};
use flow::proto::{DeriveHow, Dispatch, SiteKind};
use flow::solve::Solver;

const BASE: &str = r#"
kinds = ["remote"]

[[source]]
callee = "src.Get"
out = "Return(0)"
kind = "remote"

[[sink]]
callee = "log.Do"
arg = 0
class = "log"
accepts = ["remote"]

[[sink]]
callee = "sql.Do"
arg = 0
class = "sql"
accepts = ["remote"]

[[sink]]
callee = "log.One"
arg = 0
class = "log"
accepts = ["remote"]

[[sink]]
callee = "log.All"
arg = 0
class = "log"
accepts = ["remote"]

[[sink]]
callee = "log.Each"
arg = 0
path = "[]"
class = "log"
accepts = ["remote"]

[[summary]]
callee = "fmt.Text"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "fmt.Format"
from = "Arg(1)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "fmt.Errorf"
from = "Arg(1)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "errors.Wrapf"
from = "Arg(0)"
to = "Return(0)"
flow = "value"

[[summary]]
callee = "errors.Wrapf"
from = "Arg(2)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "fmt.Strict"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"

[[summary]]
callee = "json.Text"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"
"#;

const PRINTS: &str = r#"
[[prints]]
class = "log"
with = ["Error", "String"]

[[prints]]
callee = "fmt.Text"
with = ["Error", "String"]

[[prints]]
callee = "fmt.Strict"
with = ["Error() string", "Format(State, rune)", "WriteTo(*enc.Encoder)"]

[[prints]]
callee = "fmt.Format"
format = 0
with = ["Error", "String"]

[[prints]]
callee = "fmt.Errorf"
format = 0
with = ["Error() string", "String() string"]

[[prints]]
callee = "errors.Wrapf"
format = 1
with = ["Error() string", "String() string"]

[[prints]]
callee = "log.One"
with = ["LogValue"]
lists = 0

[[prints]]
callee = "log.All"
with = ["LogValue"]
lists = 1

[[prints]]
callee = "log.Each"
with = ["LogValue"]
lists = 0

[[prints]]
callee = "json.Text"
with = ["MarshalJSON"]
skips = ["-"]
deep = true
"#;

/// The type of the object.
const T: &str = "pkg.Err";

/// The method `name` of the type `T`.
fn method(p: &mut Program, name: &str, body: impl FnOnce(&mut Program, &mut FuncBuilder, NodeId)) {
    let class = if name.starts_with("(*") {
        TypeStructPointer
    } else {
        TypeStruct
    };
    method_of(p, T, class, name, body);
}

fn method_of(
    p: &mut Program,
    owner: &str,
    class: TypeClass,
    name: &str,
    body: impl FnOnce(&mut Program, &mut FuncBuilder, NodeId),
) {
    let id = p.declare(name);
    let mut b = FuncBuilder::new(id, name);
    let (r, t) = (b.receiver(class), p.type_id(owner));
    b.typed(r, t);
    body(p, &mut b, r);
    b.finish(p);
}

/// `return r.field`
fn gives(field: &'static str) -> impl Fn(&mut Program, &mut FuncBuilder, NodeId) {
    gives_of(T, field)
}

fn gives_of(
    owner: &'static str,
    field: &'static str,
) -> impl Fn(&mut Program, &mut FuncBuilder, NodeId) {
    move |p, b, r| {
        let (f, s) = (p.field_def(owner, field, ""), b.local(TypeString));
        b.load(r, f, s);
        let out = b.ret(0, TypeString);
        b.copy(s, out);
    }
}

fn call(
    p: &mut Program,
    b: &mut FuncBuilder,
    callee: &str,
    args: &[NodeId],
    results: &[TypeClass],
) -> Vec<NodeId> {
    let c = p.extern_callee(callee);
    b.call(Dispatch::Static, static_call(c), false, args, results)
        .1
}

/// `x := T{token: outside}` or `x := &T{…}`.
fn object(p: &mut Program, b: &mut FuncBuilder, class: TypeClass) -> NodeId {
    let secret = call(p, b, "src.Get", &[], &[TypeString])[0];
    let wire = p
        .fields
        .iter()
        .find(|f| f.name == "token")
        .map(|f| f.wire.clone())
        .unwrap_or_default();
    let (x, t, f) = (b.local(class), p.type_id(T), p.field_def(T, "token", &wire));
    b.typed(x, t);
    b.store(secret, f, x);
    x
}

/// `any(x)`
fn boxed(b: &mut FuncBuilder, x: NodeId) -> NodeId {
    let i = b.local(TypeInterface);
    b.copy(x, i);
    i
}

fn main_with(p: &mut Program, body: impl FnOnce(&mut Program, &mut FuncBuilder)) {
    let id = p.declare("pkg.main");
    let mut b = FuncBuilder::new(id, "pkg.main");
    body(p, &mut b);
    b.finish(p);
}

/// `log.Do(&T{token: outside})`
fn log_pointer(p: &mut Program) {
    main_with(p, |p, b| {
        let x = object(p, b, TypeStructPointer);
        let i = boxed(b, x);
        call(p, b, "log.Do", &[i], &[]);
    });
}

/// The number of findings without the print rules and with them.
fn findings(build: impl FnOnce(&mut Program)) -> (usize, usize) {
    let mut p = Program::new();
    build(&mut p);
    let count = |text: &str| {
        let mut p = p.clone();
        p.seal();
        let cat = Catalog::parse(text, &mut p).expect("catalog");
        flow::prints::drop_hidden(&mut p, &cat);
        let mut s = Solver::<MinSets>::new(&p, &cat);
        s.limits.object_writes = true;
        s.limits.typed_paths = true;
        s.solve_all();
        s.findings().len()
    };
    (count(BASE), count(&format!("{BASE}{PRINTS}")))
}

const HIDDEN: (usize, usize) = (1, 0);
const SHOWN: (usize, usize) = (1, 1);

#[test]
fn a_field_that_the_method_does_not_read_is_not_printed() {
    let of = |field| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", gives(field));
            log_pointer(p);
        })
    };
    assert_eq!(of("text"), HIDDEN);
    assert_eq!(of("token"), SHOWN);
}

#[test]
fn a_type_without_a_method_shows_its_fields() {
    assert_eq!(findings(log_pointer), SHOWN);
    // a method that no printer calls
    let other = findings(|p| {
        method(p, "(*pkg.Err).Code", gives("text"));
        log_pointer(p);
    });
    assert_eq!(other, SHOWN);
}

/// The rule of a printing function: its result holds what the method gives.
#[test]
fn a_text_function_follows_the_same_rule() {
    let of = |field| {
        findings(|p| {
            method(p, "(*pkg.Err).String", gives(field));
            main_with(p, |p, b| {
                let x = object(p, b, TypeStructPointer);
                let i = boxed(b, x);
                let s = call(p, b, "fmt.Text", &[i], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of("text"), HIDDEN);
    assert_eq!(of("token"), SHOWN);
}

/// A database gets the object itself: no printer, no rule.
#[test]
fn a_sink_that_does_not_print_gets_all_fields() {
    let sql = findings(|p| {
        method(p, "(*pkg.Err).Error", gives("text"));
        main_with(p, |p, b| {
            let x = object(p, b, TypeStructPointer);
            let i = boxed(b, x);
            call(p, b, "sql.Do", &[i], &[]);
        });
    });
    assert_eq!(sql, SHOWN);
}

/// The method gives the object to a helper: what the helper reads counts.
#[test]
fn the_reads_of_a_helper_count() {
    let of = |field: &'static str| {
        findings(|p| {
            let h = p.declare("pkg.show");
            let mut b = FuncBuilder::new(h, "pkg.show");
            let (x, t) = (b.param(0, TypeStructPointer), p.type_id(T));
            b.typed(x, t);
            gives(field)(p, &mut b, x);
            b.finish(p);
            method(p, "(*pkg.Err).Error", |_, b, r| {
                let s = b
                    .call(
                        Dispatch::Static,
                        static_call(Callee::Func(h)),
                        false,
                        &[r],
                        &[TypeString],
                    )
                    .1[0];
                let out = b.ret(0, TypeString);
                b.copy(s, out);
            });
            log_pointer(p);
        })
    };
    assert_eq!(of("text"), HIDDEN);
    assert_eq!(of("token"), SHOWN);
}

/// Unknown code, a goroutine or a global variable gets the object: it can
/// show each field.
#[test]
fn no_rule_when_other_code_gets_the_object() {
    let of = |leak: &dyn Fn(&mut Program, &mut FuncBuilder, NodeId)| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", |p, b, r| {
                leak(p, b, r);
                gives("text")(p, b, r);
            });
            log_pointer(p);
        })
    };
    let unknown = of(&|p, b, r| {
        call(p, b, "lib.Do", &[r], &[]);
    });
    let value = of(&|_, b, r| {
        let f = b.local(TypeFunction);
        b.call_value(f, &[r], &[]);
    });
    let global = of(&|p, b, r| {
        let g = b.global(p, "pkg.last", TypeStructPointer);
        b.copy(r, g);
    });
    assert_eq!((unknown, value, global), (SHOWN, SHOWN, SHOWN));

    let goroutine = findings(|p| {
        let h = p.declare("pkg.later");
        let mut b = FuncBuilder::new(h, "pkg.later");
        b.param(0, TypeStructPointer);
        b.finish(p);
        method(p, "(*pkg.Err).Error", |p, b, r| {
            b.call(
                Dispatch::Static,
                static_call(Callee::Func(h)),
                false,
                &[r],
                &[],
            );
            gives("text")(p, b, r);
        });
        let m = p
            .funcs
            .iter()
            .position(|f| f.name == "(*pkg.Err).Error")
            .unwrap();
        p.funcs[m].flow.sites[0].kind = SiteKind::SiteGo as i32;
        log_pointer(p);
    });
    assert_eq!(goroutine, SHOWN);
}

/// Go finds a method with a pointer receiver only behind a pointer: a plain
/// value in an interface shows its fields.
#[test]
fn a_plain_value_does_not_have_the_method_of_the_pointer() {
    let of = |name: &str, class| {
        findings(|p| {
            method(p, name, gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, class);
                let i = boxed(b, x);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    assert_eq!(of("(*pkg.Err).Error", TypeStruct), SHOWN);
    assert_eq!(of("(pkg.Err).Error", TypeStruct), HIDDEN);
    assert_eq!(of("(pkg.Err).Error", TypeStructPointer), HIDDEN);

    // the plain value has one of the two methods
    let both = findings(|p| {
        method(p, "(*pkg.Err).Error", gives("text"));
        method(p, "(pkg.Err).String", gives("text"));
        main_with(p, |p, b| {
            let x = object(p, b, TypeStruct);
            let i = boxed(b, x);
            call(p, b, "log.Do", &[i], &[]);
        });
    });
    assert_eq!(both, HIDDEN);
}

/// The compiler makes a method for the pointer when the plain type has it.
/// The rule stays the one of the plain type, in either order.
#[test]
fn the_wrapper_for_the_pointer_does_not_hide_the_method() {
    for names in [
        ["(pkg.Err).Error", "(*pkg.Err).Error"],
        ["(*pkg.Err).Error", "(pkg.Err).Error"],
    ] {
        let got = findings(|p| {
            for n in names {
                method(p, n, gives("text"));
            }
            main_with(p, |p, b| {
                let x = object(p, b, TypeStruct);
                let i = boxed(b, x);
                call(p, b, "log.Do", &[i], &[]);
            });
        });
        assert_eq!(got, HIDDEN, "{names:?}");
    }
}

/// `fmt` asks for `Error` first. But an object of a library can hold the value
/// and call the other method, so a field is hidden only when no method reads it.
#[test]
fn each_print_method_of_the_type_counts() {
    let of = |error, string| {
        findings(|p| {
            method(p, "(*pkg.Err).String", gives(string));
            method(p, "(*pkg.Err).Error", gives(error));
            log_pointer(p);
        })
    };
    assert_eq!(of("text", "text"), HIDDEN);
    assert_eq!(of("text", "token"), SHOWN);
    assert_eq!(of("token", "text"), SHOWN);
}

/// Lists and maps print each element with its own method.
#[test]
fn elements_print_with_their_own_method() {
    for (class, at) in [
        (TypeCollection, Content::element()),
        (TypeMap, Content::map_value()),
    ] {
        let got = findings(|p| {
            method(p, "(*pkg.Err).Error", gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, TypeStructPointer);
                let list = b.local(class);
                b.store(x, at, list);
                let i = boxed(b, list);
                call(p, b, "log.Do", &[i], &[]);
            });
        });
        assert_eq!(got, HIDDEN, "{at:?}");
    }
}

/// `slog.Info("text", args...)` asks its arguments for `LogValue`, but not the
/// values in a list that is an argument.
#[test]
fn a_printer_can_look_only_into_the_list_of_its_arguments() {
    let of = |printer: &'static str, lists: u8| {
        findings(|p| {
            method(p, "(*pkg.Err).LogValue", gives("text"));
            main_with(p, |p, b| {
                let mut value = object(p, b, TypeStructPointer);
                for _ in 0..lists {
                    let list = b.local(TypeCollection);
                    let i = boxed(b, value);
                    b.store(i, Content::element(), list);
                    value = list;
                }
                let i = boxed(b, value);
                call(p, b, printer, &[i], &[]);
            });
        })
    };
    assert_eq!([of("log.One", 0), of("log.One", 1)], [HIDDEN, SHOWN]);
    assert_eq!([of("log.All", 1), of("log.All", 2)], [HIDDEN, SHOWN]);
    // the sink takes the elements of the list, so this list does not count
    assert_eq!([of("log.Each", 1), of("log.Each", 2)], [HIDDEN, SHOWN]);
}

/// A log line cannot call the method of a value in a field that is not
/// exported, so the rule stops at the first field. JSON never shows such a
/// field: its rule looks deeper.
#[test]
fn only_a_deep_printer_looks_behind_a_field() {
    let of = |printer: &'static str, name: &'static str| {
        findings(|p| {
            method(p, name, gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, TypeStructPointer);
                let (o, f) = (
                    b.local(TypeStructPointer),
                    p.field_def("pkg.Outer", "Inner", ""),
                );
                b.store(x, f, o);
                let i = boxed(b, o);
                let s = call(p, b, printer, &[i], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of("fmt.Text", "(pkg.Err).Error"), SHOWN);
    assert_eq!(of("json.Text", "(pkg.Err).MarshalJSON"), HIDDEN);
    // JSON cannot find the method of the pointer when the field holds the
    // plain value, and the facts do not tell what the field holds
    assert_eq!(of("json.Text", "(*pkg.Err).MarshalJSON"), SHOWN);
}

/// A type with an own method prints what is below it in its own way: `outer`
/// gives the inner object to `fmt`, which does not call `MarshalJSON`.
#[test]
fn a_deep_printer_stops_at_a_type_with_an_own_method() {
    let of = |reads: &'static str| {
        findings(|p| {
            method(p, "(pkg.Err).MarshalJSON", gives("text"));
            let id = p.declare("(pkg.Outer).MarshalJSON");
            let mut b = FuncBuilder::new(id, "(pkg.Outer).MarshalJSON");
            let (r, t) = (b.receiver(TypeStruct), p.type_id("pkg.Outer"));
            b.typed(r, t);
            gives_of("pkg.Outer", reads)(p, &mut b, r);
            b.finish(p);
            main_with(p, |p, b| {
                let x = object(p, b, TypeStruct);
                let (o, f) = (
                    b.local(TypeStructPointer),
                    p.field_def("pkg.Outer", "Err", ""),
                );
                b.store(x, f, o);
                let i = boxed(b, o);
                let s = call(p, b, "json.Text", &[i], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of("Err"), SHOWN);
    assert_eq!(of("Name"), HIDDEN);
}

/// JSON leaves out the fields that the rule names by their wire name.
#[test]
fn a_skipped_field_is_not_printed() {
    let of = |wire, own: Option<&'static str>, plain: bool| {
        findings(|p| {
            if let Some(name) = own {
                method(p, name, gives("text"));
            }
            main_with(p, |p, b| {
                p.field_def(T, "token", wire);
                let x = object(p, b, if plain { TypeStruct } else { TypeStructPointer });
                let i = boxed(b, x);
                let s = call(p, b, "json.Text", &[i], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of("-", None, false), HIDDEN);
    assert_eq!(of("json:token", None, false), SHOWN);
    // JSON calls the method, or it prints the fields: a field is hidden when
    // both hide it
    let own = Some("(*pkg.Err).MarshalJSON");
    assert_eq!(of("json:token", own, false), HIDDEN);
    assert_eq!(of("json:token", own, true), SHOWN);
    assert_eq!(of("-", own, true), HIDDEN);
}

/// `%#v` shows the fields, and an unknown format can hold `%#v`.
#[test]
fn a_format_can_ask_for_the_fields() {
    let of = |format: Option<&'static str>| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", gives("text"));
            main_with(p, |p, b| {
                let f = match format {
                    Some(t) => b.constant(p, t, TypeString),
                    None => b.param(0, TypeString),
                };
                let x = object(p, b, TypeStructPointer);
                let i = boxed(b, x);
                let s = call(p, b, "fmt.Format", &[f, i], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of(Some("%d: %v")), HIDDEN);
    assert_eq!(of(Some("%+v")), HIDDEN);
    assert_eq!(of(Some("%s %#v")), SHOWN);
    assert_eq!(of(Some("%+#v")), SHOWN);
    assert_eq!(of(Some("%5#v")), SHOWN);
    assert_eq!(of(Some("100%% #%v")), HIDDEN);
    assert_eq!(of(None), SHOWN);
}

/// `%d` calls no print method: for an object it shows the fields.
#[test]
fn a_verb_for_numbers_shows_the_fields_of_an_object() {
    let of = |format: &'static str| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", gives("text"));
            main_with(p, |p, b| {
                let f = b.constant(p, format, TypeString);
                // fmt.Format(format, 7, x)
                let (n, all, list) = (
                    b.local(TypeNumber),
                    b.local(TypePointer),
                    b.local(TypeCollection),
                );
                let x = object(p, b, TypeStructPointer);
                for operand in [n, x] {
                    let i = boxed(b, operand);
                    b.store(i, Content::element(), all);
                }
                b.derive(all, list, DeriveHow::DeriveSlice);
                let s = call(p, b, "fmt.Format", &[f, list], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of("%d: %v"), HIDDEN);
    assert_eq!(of("%5.2f: %-10q"), HIDDEN);
    assert_eq!(of("%d: %d"), SHOWN);
    assert_eq!(of("%s: %t"), SHOWN);
    assert_eq!(of("%[1]d %[2]s"), SHOWN);
    assert_eq!(of("%[1]s %[2]s"), HIDDEN);
    assert_eq!(of("%d%% %v"), HIDDEN);
    // only fmt.Errorf knows this verb
    assert_eq!(of("%d: %w"), SHOWN);
}

/// `%w` keeps the whole error in the new one: `errors.As` gives its fields
/// back. The other verbs keep only its text.
#[test]
fn a_new_error_keeps_the_error_that_it_wraps() {
    let of = |format: &'static str| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", gives("text"));
            main_with(p, |p, b| {
                let f = b.constant(p, format, TypeString);
                let x = object(p, b, TypeStructPointer);
                let i = boxed(b, x);
                let (all, list) = (b.local(TypePointer), b.local(TypeCollection));
                b.store(i, Content::element(), all);
                b.derive(all, list, DeriveHow::DeriveSlice);
                let e = call(p, b, "fmt.Errorf", &[f, list], &[TypeInterface])[0];
                call(p, b, "sql.Do", &[e], &[]);
            });
        })
    };
    assert_eq!(of("bad: %v"), HIDDEN);
    assert_eq!(of("bad: %s"), HIDDEN);
    assert_eq!(of("bad: %w"), SHOWN);
}

/// `fmt.Errorf("%w: %v", err, Secret(outside))`, and `Secret` is a text with an
/// own print method that gives `***`.
#[test]
fn a_kept_error_does_not_show_the_other_texts() {
    let of = |format: &'static str, method: &'static str| {
        findings(|p| {
            let id = p.declare(method);
            let mut b = FuncBuilder::new(id, method);
            let (r, t) = (b.receiver(TypeString), p.type_id("pkg.Secret"));
            b.typed(r, t);
            let out = b.ret(0, TypeString);
            let stars = b.constant(p, "***", TypeString);
            b.copy(stars, out);
            b.finish(p);
            main_with(p, |p, b| {
                let f = b.constant(p, format, TypeString);
                let (err, all, list) = (
                    call(p, b, "pkg.Do", &[], &[TypeInterface])[0],
                    b.local(TypePointer),
                    b.local(TypeCollection),
                );
                let raw = call(p, b, "src.Get", &[], &[TypeString])[0];
                let (s, t) = (b.local(TypeString), p.type_id("pkg.Secret"));
                b.typed(s, t);
                b.copy(raw, s);
                let secret = boxed(b, s);
                b.store(err, Content::element(), all);
                b.store(secret, Content::element(), all);
                b.derive(all, list, DeriveHow::DeriveSlice);
                let e = call(p, b, "fmt.Errorf", &[f, list], &[TypeInterface])[0];
                call(p, b, "sql.Do", &[e], &[]);
            });
        })
    };
    let (text, error) = ("(pkg.Secret).String", "(pkg.Secret).Error");
    assert_eq!(of("%v: %v", text), HIDDEN);
    assert_eq!(of("%w: %v", text), HIDDEN);
    assert_eq!(of("%v: %v", error), HIDDEN);
    // the secret can be the error that the new one keeps
    assert_eq!(of("%v: %w", error), SHOWN);
    // `%d` prints the value itself
    assert_eq!(of("%w: %d", text), SHOWN);
}

/// `errors.Wrapf(Secret(outside), "bad")`: what stands before the format text
/// is not printed. The new error keeps it.
#[test]
fn an_error_before_the_format_text_is_not_printed() {
    let of = |first: bool| {
        findings(|p| {
            let id = p.declare("(pkg.Secret).Error");
            let mut b = FuncBuilder::new(id, "(pkg.Secret).Error");
            let (r, t) = (b.receiver(TypeString), p.type_id("pkg.Secret"));
            b.typed(r, t);
            let out = b.ret(0, TypeString);
            let stars = b.constant(p, "***", TypeString);
            b.copy(stars, out);
            b.finish(p);
            main_with(p, |p, b| {
                let f = b.constant(p, "bad %v", TypeString);
                let raw = call(p, b, "src.Get", &[], &[TypeString])[0];
                let (s, t) = (b.local(TypeString), p.type_id("pkg.Secret"));
                b.typed(s, t);
                b.copy(raw, s);
                let secret = boxed(b, s);
                let other = call(p, b, "pkg.Do", &[], &[TypeInterface])[0];
                let args = if first {
                    [secret, f, other]
                } else {
                    [other, f, secret]
                };
                let e = call(p, b, "errors.Wrapf", &args, &[TypeInterface])[0];
                call(p, b, "sql.Do", &[e], &[]);
            });
        })
    };
    assert_eq!(of(true), SHOWN);
    assert_eq!(of(false), HIDDEN);
}

/// To compare a field or to take its length does not show it.
#[test]
fn a_test_of_the_field_does_not_show_it() {
    let got = findings(|p| {
        method(p, "(*pkg.Err).Error", |p, b, r| {
            let empty = b.local(TypeBool);
            b.derive(r, empty, DeriveHow::DeriveCompare);
            gives("text")(p, b, r);
        });
        log_pointer(p);
    });
    assert_eq!(got, HIDDEN);
}

/// `type Secret string` with `func (Secret) String() string { return "***" }`:
/// the value has no field that could name its type.
#[test]
fn a_text_type_can_hide_its_value() {
    let of = |shows: bool| {
        findings(|p| {
            let id = p.declare("(pkg.Secret).String");
            let mut b = FuncBuilder::new(id, "(pkg.Secret).String");
            let (r, t) = (b.receiver(TypeString), p.type_id("pkg.Secret"));
            b.typed(r, t);
            let out = b.ret(0, TypeString);
            let stars = b.constant(p, "***", TypeString);
            b.copy(if shows { r } else { stars }, out);
            b.finish(p);
            main_with(p, |p, b| {
                let raw = call(p, b, "src.Get", &[], &[TypeString])[0];
                let (s, t) = (b.local(TypeString), p.type_id("pkg.Secret"));
                b.typed(s, t);
                b.copy(raw, s);
                let i = boxed(b, s);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    assert_eq!(of(false), HIDDEN);
    assert_eq!(of(true), SHOWN);
}

/// `s := string(fmt.Strict(&T{…}))`, and `s` goes to the sink. This printer
/// states the signatures of its methods.
fn strict(p: &mut Program) {
    main_with(p, |p, b| {
        let x = object(p, b, TypeStructPointer);
        let i = boxed(b, x);
        let s = call(p, b, "fmt.Strict", &[i], &[TypeString])[0];
        call(p, b, "sql.Do", &[s], &[]);
    });
}

/// A logger in an object has `Error(args ...any)`. No printer calls it.
#[test]
fn only_a_method_with_the_right_signature_prints() {
    let of = |params: u32, results: u32| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", |p, b, r| {
                (0..params).for_each(|i| {
                    b.param(i, TypeCollection);
                });
                gives("text")(p, b, r);
                (1..results).for_each(|j| {
                    b.ret(j, TypeError);
                });
            });
            strict(p);
        })
    };
    assert_eq!(of(0, 1), HIDDEN);
    assert_eq!(of(1, 1), SHOWN);
    assert_eq!(of(0, 2), SHOWN);
}

/// `Format(sb *strings.Builder, wide bool)` is not the method of `fmt`, and
/// `Error() pkg.Text` is not the one of an error.
#[test]
fn only_a_method_with_the_right_types_prints() {
    let format = |(class, state): (TypeClass, &'static str), verb: &'static str| {
        findings(|p| {
            method(p, "(pkg.Err).Format", |p, b, _| {
                for (i, (class, t)) in [(class, state), (TypeNumber, verb)].into_iter().enumerate()
                {
                    let (n, t) = (b.param(i as u32, class), p.type_id(t));
                    b.typed(n, t);
                }
            });
            strict(p);
        })
    };
    assert_eq!(format((TypeInterface, "fmt.State"), "rune"), HIDDEN);
    assert_eq!(format((TypeInterface, "fmt.State"), "int32"), HIDDEN);
    assert_eq!(format((TypeInterface, "a.b/x/fmt.State"), "rune"), HIDDEN);
    assert_eq!(
        format((TypeStructPointer, "strings.Builder"), "bool"),
        SHOWN
    );
    assert_eq!(format((TypePointer, "fmt.State"), "rune"), SHOWN);
    let write = |class: TypeClass| {
        findings(|p| {
            method(p, "(pkg.Err).WriteTo", |p, b, _| {
                let (n, t) = (b.param(0, class), p.type_id("a.b/x/enc.Encoder"));
                b.typed(n, t);
            });
            strict(p);
        })
    };
    assert_eq!(write(TypeStructPointer), HIDDEN);
    assert_eq!(write(TypeStruct), SHOWN);
    let error = |result: &'static str| {
        findings(|p| {
            method(p, "(pkg.Err).Error", |p, b, r| {
                let (f, s) = (p.field_def(T, "text", ""), b.local(TypeString));
                b.load(r, f, s);
                let (out, t) = (b.ret(0, TypeString), p.type_id(result));
                b.typed(out, t);
                b.copy(s, out);
            });
            strict(p);
        })
    };
    assert_eq!(error("string"), HIDDEN);
    assert_eq!(error("pkg.Text"), SHOWN);
}

/// The frontend gives the value of a panic as one more result.
#[test]
fn a_method_that_can_panic_prints() {
    let of = |field: &'static str, class: TypeClass, t: &'static str| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", |p, b, r| {
                gives("text")(p, b, r);
                let (f, s) = (p.field_def(T, field, ""), b.local(TypeString));
                b.load(r, f, s);
                let (out, t) = (b.ret(1, class), p.type_id(t));
                b.typed(out, t);
                b.copy(s, out);
            });
            strict(p);
        })
    };
    assert_eq!(of("text", TypeInterface, "any"), HIDDEN);
    assert_eq!(of("token", TypeInterface, "any"), SHOWN);
    // a second result: no printer calls the method
    assert_eq!(of("text", TypeString, "string"), SHOWN);
}

/// `e.self = e; return e.self.token`
#[test]
fn a_method_that_keeps_the_object_in_itself() {
    let got = findings(|p| {
        method(p, "(*pkg.Err).Error", |p, b, r| {
            let own = p.field_def(T, "self", "");
            b.store(r, own, r);
            gives("text")(p, b, r);
        });
        log_pointer(p);
    });
    assert_eq!(got, SHOWN);
}

/// `func (e *Err) Error() string { panic(e.token) }`: the printer shows the
/// text of the panic. `Format` has no result, and that is no panic.
#[test]
fn a_method_that_never_returns_shows_all() {
    let panics = findings(|p| {
        method(p, "(*pkg.Err).Error", |_, _, _| {});
        strict(p);
    });
    let format = findings(|p| {
        method(p, "(*pkg.Err).Format", |_, b, _| {
            b.param(0, TypeInterface);
            b.param(1, TypeNumber);
        });
        strict(p);
    });
    assert_eq!((panics, format), (SHOWN, HIDDEN));
}

/// `func (b *Box[V]) Error() string`: the function has the type arguments in
/// its name, and so has the type.
#[test]
fn a_method_of_a_generic_type_counts() {
    const BOX: &str = "pkg.Box[string]";
    let of = |field: &'static str, class| {
        findings(|p| {
            method_of(
                p,
                BOX,
                TypeStructPointer,
                "(*pkg.Box[string]).Error[string]",
                gives_of(BOX, field),
            );
            main_with(p, |p, b| {
                let secret = call(p, b, "src.Get", &[], &[TypeString])[0];
                let (x, t, f) = (
                    b.local(class),
                    p.type_id(BOX),
                    p.field_def(BOX, "token", ""),
                );
                b.typed(x, t);
                b.store(secret, f, x);
                let i = boxed(b, x);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    assert_eq!(of("text", TypeStructPointer), HIDDEN);
    assert_eq!(of("token", TypeStructPointer), SHOWN);
    assert_eq!(of("text", TypeStruct), SHOWN);
}

/// The frontend can write a copy of a method for one caller. Both have the
/// same name, and each can run.
#[test]
fn each_copy_of_a_method_counts() {
    for fields in [["text", "token"], ["token", "text"]] {
        let got = findings(|p| {
            for f in fields {
                method(p, "(*pkg.Err).Error", gives(f));
            }
            log_pointer(p);
        });
        assert_eq!(got, SHOWN, "{fields:?}");
    }
}

/// `type Errs []Err` with `func (l Errs) Error() string`: the list prints what
/// this method reads of its elements.
#[test]
fn the_method_of_a_list_shows_what_it_reads() {
    let of = |field: &'static str| {
        findings(|p| {
            method(p, "(pkg.Err).Error", gives("text"));
            method_of(
                p,
                "pkg.Errs",
                TypeCollection,
                "(pkg.Errs).Error",
                |p, b, l| {
                    let (e, t) = (b.local(TypeStruct), p.type_id(T));
                    b.typed(e, t);
                    b.load(l, Content::element(), e);
                    gives(field)(p, b, e);
                },
            );
            main_with(p, |p, b| {
                let x = object(p, b, TypeStruct);
                let (list, t) = (b.local(TypeCollection), p.type_id("pkg.Errs"));
                b.typed(list, t);
                b.store(x, Content::element(), list);
                let i = boxed(b, list);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    assert_eq!(of("text"), HIDDEN);
    assert_eq!(of("token"), SHOWN);
}

/// `type Errs []Err`: the elements are plain values, and the printer cannot
/// call a method that needs a pointer. The name of the list does not tell it.
#[test]
fn a_named_list_can_hold_plain_values() {
    let of = |array: &'static str, name: &'static str| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, TypeStructPointer);
                let (all, list) = (b.local(TypePointer), b.local(TypeCollection));
                let (a, l) = (p.type_id(array), p.type_id(name));
                b.typed(all, a);
                b.typed(list, l);
                b.store(x, Content::element(), all);
                b.derive(all, list, DeriveHow::DeriveSlice);
                let i = boxed(b, list);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    assert_eq!(of("*[1]pkg.Err", "pkg.Errs"), SHOWN);
    assert_eq!(of("*[1]*pkg.Err", "pkg.Errs"), HIDDEN);
    assert_eq!(of("*[1]pkg.Err", "[]pkg.Err"), SHOWN);
    assert_eq!(of("*[1]*pkg.Err", "[]*pkg.Err"), HIDDEN);
}

/// `type Errs map[string]Err; Errs{"k": e}`: only the store tells what the map
/// holds. A plain value in a map has no method with a pointer receiver.
#[test]
fn a_store_tells_what_a_named_map_holds() {
    let of = |value: &'static str, class: TypeClass| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, class);
                let (v, l) = (p.type_id(value), p.type_id("pkg.Errs"));
                b.typed(x, v);
                let all = b.local(TypeMap);
                b.typed(all, l);
                b.store(x, Content::map_value(), all);
                let i = boxed(b, all);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    assert_eq!(of("pkg.Err", TypeStruct), SHOWN);
    assert_eq!(of("*pkg.Err", TypeStructPointer), HIDDEN);
}

/// `type Pages []Page; type Page []Err`
#[test]
fn a_named_list_of_named_lists() {
    let of = |value: &'static str, class: TypeClass| {
        findings(|p| {
            method(p, "(*pkg.Err).Error", gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, class);
                let t = p.type_id(value);
                b.typed(x, t);
                let mut inner = x;
                for name in ["pkg.Page", "pkg.Pages"] {
                    let (list, t) = (b.local(TypeCollection), p.type_id(name));
                    b.typed(list, t);
                    b.store(inner, Content::element(), list);
                    inner = list;
                }
                let i = boxed(b, inner);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    assert_eq!(of("pkg.Err", TypeStruct), SHOWN);
    assert_eq!(of("*pkg.Err", TypeStructPointer), HIDDEN);
}

/// `type plain Err; fmt.Sprintf("%+v", (*plain)(e))`: the new type has no
/// method, and its fields are those of the old one.
#[test]
fn no_rule_for_a_type_that_is_converted() {
    let got = findings(|p| {
        method(p, "(*pkg.Err).Error", gives("text"));
        main_with(p, |p, b| {
            let x = object(p, b, TypeStructPointer);
            let (y, t) = (b.local(TypeStructPointer), p.type_id("*pkg.plain"));
            b.typed(y, t);
            b.copy(x, y);
            let i = boxed(b, y);
            call(p, b, "log.Do", &[i], &[]);
        });
    });
    assert_eq!(got, SHOWN);
}

/// `func (o *Outer) MarshalJSON() []byte { return fmt.Text((*plain)(o)) }`: the
/// own method prints the inner object in its own way, also when the program
/// converts the type. JSON alone does not show the field `token`.
#[test]
fn a_deep_printer_stops_at_a_converted_type_with_an_own_method() {
    let of = |name: &'static str| {
        findings(|p| {
            p.field_def(T, "token", "-");
            let id = p.declare(name);
            let mut b = FuncBuilder::new(id, name);
            let (r, t) = (b.receiver(TypeStructPointer), p.type_id("*pkg.Outer"));
            b.typed(r, t);
            let (y, t) = (b.local(TypeStructPointer), p.type_id("*pkg.plain"));
            b.typed(y, t);
            b.copy(r, y);
            let i = boxed(&mut b, y);
            let s = call(p, &mut b, "fmt.Text", &[i], &[TypeString])[0];
            let out = b.ret(0, TypeString);
            b.copy(s, out);
            b.finish(p);
            main_with(p, |p, b| {
                let x = object(p, b, TypeStruct);
                let (o, f) = (
                    b.local(TypeStructPointer),
                    p.field_def("pkg.Outer", "Err", "json:err"),
                );
                b.store(x, f, o);
                let i = boxed(b, o);
                let s = call(p, b, "json.Text", &[i], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of("(*pkg.Outer).MarshalJSON"), SHOWN);
    assert_eq!(of("(*pkg.Outer).Text"), HIDDEN);
}

/// JSON prints the fields of an embedded struct as fields of the object, and
/// does not call the method of the embedded struct.
#[test]
fn json_shows_the_fields_of_an_embedded_struct() {
    let of = |field: &'static str, wire: &'static str| {
        findings(|p| {
            method(p, "(pkg.Err).MarshalJSON", gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, TypeStruct);
                let (o, f) = (
                    b.local(TypeStructPointer),
                    p.field_def("pkg.Outer", field, wire),
                );
                b.store(x, f, o);
                let i = boxed(b, o);
                let s = call(p, b, "json.Text", &[i], &[TypeString])[0];
                call(p, b, "sql.Do", &[s], &[]);
            });
        })
    };
    assert_eq!(of("Err", ""), SHOWN);
    assert_eq!(of("Err", "json:err"), HIDDEN);
    assert_eq!(of("Cause", ""), HIDDEN);
}

/// The method puts the object into another one and reads it there.
#[test]
fn no_rule_when_the_method_stores_the_object() {
    let got = findings(|p| {
        method(p, "(*pkg.Err).Error", |p, b, r| {
            let (o, f) = (
                b.local(TypeStructPointer),
                p.field_def("pkg.Box", "err", ""),
            );
            b.store(r, f, o);
            gives("text")(p, b, r);
        });
        log_pointer(p);
    });
    assert_eq!(got, SHOWN);
}

/// `names[e.code]`: a table that never changes holds no data of the object.
/// Another global variable can.
#[test]
fn a_method_can_read_a_table_that_does_not_change() {
    let of = |writer: Option<&'static str>, helper: bool| {
        findings(|p| {
            let read = |p: &mut Program, b: &mut FuncBuilder| {
                let (g, s) = (b.global(p, "pkg.names", TypeMap), b.local(TypeString));
                b.load(g, Content::map_value(), s);
            };
            let h = p.declare("pkg.name");
            let mut b = FuncBuilder::new(h, "pkg.name");
            read(p, &mut b);
            b.finish(p);
            method(p, "(*pkg.Err).Error", |p, b, r| {
                if helper {
                    b.call(
                        Dispatch::Static,
                        static_call(Callee::Func(h)),
                        false,
                        &[],
                        &[],
                    );
                } else {
                    read(p, b);
                }
                gives("text")(p, b, r);
            });
            if let Some(name) = writer {
                let id = p.declare(name);
                let mut b = FuncBuilder::new(id, name);
                let (g, s) = (b.global(p, "pkg.names", TypeMap), b.param(0, TypeString));
                b.store(s, Content::map_value(), g);
                b.finish(p);
            }
            log_pointer(p);
        })
    };
    for helper in [false, true] {
        assert_eq!(of(None, helper), HIDDEN);
        assert_eq!(of(Some("pkg.init"), helper), HIDDEN);
        assert_eq!(of(Some("pkg.Register"), helper), SHOWN);
    }
}

/// `type Err struct { error; text, token string }`: the program does not have
/// the method `Error` of the part.
#[test]
fn a_part_from_outside_can_bring_a_method() {
    let of_class = |field: &'static str,
                    part: &'static str,
                    methods: Option<&'static str>,
                    class: TypeClass| {
        findings(|p| {
            method(p, "(*pkg.Err).String", gives("text"));
            main_with(p, |p, b| {
                let x = object(p, b, TypeStructPointer);
                let (e, t) = (b.local(class), p.type_id(part));
                b.typed(e, t);
                let f = p.field_def(T, field, "");
                b.store(e, f, x);
                if let Some(m) = methods {
                    p.iface_methods.entry(t).or_default().insert(m.to_string());
                }
                let i = boxed(b, x);
                call(p, b, "log.Do", &[i], &[]);
            });
        })
    };
    let of = |field, part, methods| of_class(field, part, methods, TypeInterface);
    assert_eq!(of("error", "error", Some("Error")), SHOWN);
    assert_eq!(of("PathError", "*fs.PathError", None), SHOWN);
    assert_eq!(of("cause", "error", Some("Error")), HIDDEN);
    // its methods are known, and no printer calls them
    assert_eq!(of("Locker", "sync.Locker", Some("Lock")), HIDDEN);
    assert_eq!(of_class("Base", "pkg.Base", None, TypeStruct), HIDDEN);
    // `type failure interface{ error }` in the program: its methods are not known
    assert_eq!(of("failure", "pkg.failure", None), SHOWN);
}
