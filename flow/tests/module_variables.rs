//! Objects and functions that a file keeps in its variables: each function of
//! the program has the same object there.

mod small;
use flow::ir::*;
use flow::settings::Settings;
use small::*;

const NONE: [&str; 0] = [];

/// `lib.run(options, x)` calls `options.done(x)`.
const RUN: &str = r#"
[[summary]]
callee = "lib.run"
from = "Arg(1)"
to = "Arg(0).<object#done>.Parameter(0)"
flow = "value"
"#;

/// ```ts
/// const options = { <field>: one }; const others = { done: two }
/// function main() { lib.run(options, src.Get()) }
/// ```
fn library_calls(field: &str) -> Program {
    let mut p = Program::new();
    let (one, two) = (
        shows(&mut p, "app/a:one", "one.Do"),
        shows(&mut p, "app/a:two", "two.Do"),
    );
    let (named, done) = (part(&mut p, field), part(&mut p, "done"));
    for (variable, of, f) in [("app/a:options", named, one), ("app/a:others", done, two)] {
        add(&mut p, &format!("{variable} start"), |p, b| {
            let (o, f, g) = (b.local(P), b.func_ref(f), b.global(p, variable, P));
            b.store(f, of, o);
            b.copy(o, g);
        });
    }
    add(&mut p, "app/a:main", |p, b| {
        let g = b.global(p, "app/a:options", P);
        let s = data(p, b);
        library(p, b, "lib.run", &[g, s], ANY);
    });
    p
}

#[test]
fn a_library_calls_the_function_that_the_object_in_a_variable_has() {
    assert_eq!(ends(&library_calls("done"), RUN), ["one"]);
}

#[test]
fn a_rule_does_not_reach_a_field_with_the_same_name_in_another_object() {
    assert_eq!(ends(&library_calls("other"), RUN), NONE);
}

/// The program calls `options.run()` itself. The field belongs to the type `of`.
/// The guesses of the one finding.
fn guesses_of_a_call(of: &str) -> Vec<String> {
    let mut p = Program::new();
    let one = shows(&mut p, "app/a:one", "one.Do");
    let field = p.field_def(of, "run", "");
    add(&mut p, "app/a:start", |p, b| {
        let (o, f, g) = (b.local(P), b.func_ref(one), b.global(p, "app/a:options", P));
        b.store(f, field, o);
        b.copy(o, g);
    });
    add(&mut p, "app/a:main", |p, b| {
        let (o, f) = (b.param(0, P), b.local(F));
        b.load(o, field, f);
        let s = data(p, b);
        b.call_value(f, &[s], &[]);
    });
    let mut found = run(&p, "");
    assert_eq!(found.len(), 1);
    found.remove(0).guesses
}

#[test]
fn only_the_program_fills_an_object_without_a_type_name() {
    assert_eq!(guesses_of_a_call("object"), NONE);
    assert_eq!(guesses_of_a_call(""), NONE);
    assert_eq!(
        guesses_of_a_call("lib/x.Options").len(),
        1,
        "a library can fill it too"
    );
}

/// ```ts
/// const cache = {}
/// function get() { const user = {}; cache.user = user; return user }
/// function fill() { cache.user.<written> = src.Get() }
/// function main() { one.Do(get().name) }
/// ```
fn object_of_a_variable(written: &str) -> Program {
    let mut p = Program::new();
    let (user, name, to) = (
        part(&mut p, "user"),
        part(&mut p, "name"),
        part(&mut p, written),
    );
    let get = add(&mut p, "get", |p, b| {
        let (g, o, r) = (b.global(p, "cache", P), b.local(P), b.ret(0, P));
        b.store(o, user, g);
        b.copy(o, r);
    });
    add(&mut p, "fill", |p, b| {
        let (g, o) = (b.global(p, "cache", P), b.local(P));
        b.load(g, user, o);
        let s = data(p, b);
        b.store(s, to, o);
    });
    add(&mut p, "main", |p, b| {
        let (o, x) = (own(b, get, &[], &[P])[0], b.local(S));
        b.load(o, name, x);
        show(p, b, "one.Do", x);
    });
    p
}

#[test]
fn an_object_in_a_variable_is_the_same_object_in_each_other_place() {
    assert_eq!(ends(&object_of_a_variable("name"), ""), ["one"]);
    assert_eq!(ends(&object_of_a_variable("id"), ""), NONE);
    let mut without = Settings::product();
    without.set_switch("shared-variables", "off").unwrap();
    assert!(run_with(&object_of_a_variable("name"), "", &without)
        .0
        .is_empty());
}

/// `one = src.Get(); two = one; three = two; show(three)`, each in a function of its own.
#[test]
fn the_way_through_the_variables_has_a_limit_in_a_language_with_free_arguments() {
    let mut p = Program::new();
    add(&mut p, "app/a:first", |p, b| {
        let (g, s) = (b.global(p, "app/a:one", P), data(p, b));
        b.copy(s, g);
    });
    for (from, to) in [("app/a:one", "app/a:two"), ("app/a:two", "app/a:three")] {
        add(&mut p, &format!("{to} start"), |p, b| {
            let (from, to) = (b.global(p, from, P), b.global(p, to, P));
            b.copy(from, to);
        });
    }
    add(&mut p, "app/a:last", |p, b| {
        let g = b.global(p, "app/a:three", P);
        show(p, b, "two.Do", g);
    });
    let count = |p: &Program, steps: u64| {
        let mut settings = Settings::product();
        settings.limits.global_steps = steps;
        run_with(p, "", &settings).0.len()
    };
    assert_eq!([count(&p, 0), count(&p, 1)], [1, 1]);
    p.funcs
        .iter_mut()
        .for_each(|f| f.language.free_arguments = true);
    assert_eq!([count(&p, 0), count(&p, 3), count(&p, 1)], [1, 1, 0]);
}
