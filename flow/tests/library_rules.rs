//! Which rules count for the call of a library function: names that the call
//! does not have itself, and places in the rules with a constant key.

mod small;
use flow::ir::*;
use flow::proto::Dispatch;
use small::*;

const NONE: [&str; 0] = [];

fn summary(callee: &str, from: &str, to: &str) -> String {
    format!("[[summary]]\ncallee = {callee:?}\nfrom = '{from}'\nto = '{to}'\nflow = \"value\"\n")
}

fn sink(callee: &str) -> String {
    format!("[[sink]]\ncallee = {callee:?}\narg = 1\nclass = \"row\"\naccepts = [\"remote\"]\n")
}

// ---- places with a constant key

/// `const list = lib.split(src.Get())`, and then the part under `key`.
fn part_of_result(rule: &str, key: Option<&str>) -> Vec<String> {
    let p = main_of(|p, b| {
        let s = data(p, b);
        let list = library(p, b, "lib.split", &[s], L);
        let x = b.local(S);
        let part = match key {
            Some(key) => flow::algebra::Content::map_value_at(p.constant(key)),
            None => flow::algebra::Content::map_value(),
        };
        b.load(list, part, x);
        show(p, b, "one.Do", x);
    });
    ends(&p, rule)
}

#[test]
fn a_number_in_brackets_is_one_element_of_a_list() {
    let rule = summary("lib.split", "Arg(0)", "Return(0).[1]");
    assert_eq!(part_of_result(&rule, Some("1")), ["one"]);
    assert_eq!(part_of_result(&rule, Some("0")), NONE);
    assert_eq!(
        part_of_result(&rule, None),
        ["one"],
        "a key that is not known"
    );
}

#[test]
fn a_text_in_brackets_is_the_value_under_this_key() {
    let rule = summary("lib.split", "Arg(0)", r#"Return(0).["user.name"]"#);
    assert_eq!(part_of_result(&rule, Some("user.name")), ["one"]);
    assert_eq!(part_of_result(&rule, Some("name")), NONE);
}

#[test]
fn a_text_in_braces_is_a_part_that_no_key_of_the_program_reaches() {
    let rule = summary("lib.split", "Arg(0)", r#"Return(0).{"name"}"#);
    assert_eq!(part_of_result(&rule, Some("name")), NONE);
}

#[test]
fn brackets_without_a_key_are_an_error() {
    for place in ["Return(0).[\"\"]", "Return(0).[x]", "Return(0).[-1]"] {
        let mut p = Program::new();
        let rule = format!(
            "kinds = [\"remote\"]\n{}",
            summary("lib.split", "Arg(0)", place)
        );
        assert!(
            flow::catalog::Catalog::parse(&rule, &mut p).is_err(),
            "{place}"
        );
    }
}

/// `lib.on({ a: one, b: two }, key, src.Get())`: the library calls the function
/// under the key.
fn handler_under(key: impl FnOnce(&mut Program, &mut FuncBuilder) -> NodeId) -> Vec<String> {
    let mut p = Program::new();
    let (one, two) = (
        shows(&mut p, "one", "one.Do"),
        shows(&mut p, "two", "two.Do"),
    );
    add(&mut p, "main", |p, b| {
        let table = b.local(P);
        for (name, f) in [("a", one), ("b", two)] {
            let f = b.func_ref(f);
            let at = flow::algebra::Content::map_value_at(p.constant(name));
            b.store(f, at, table);
        }
        let key = key(p, b);
        let s = data(p, b);
        library(p, b, "lib.on", &[table, key, s], ANY);
    });
    ends(
        &p,
        &summary("lib.on", "Arg(2)", "Arg(0).{Arg(1)}.Parameter(0)"),
    )
}

#[test]
fn an_argument_can_be_the_key_of_the_function_that_a_library_calls() {
    assert_eq!(handler_under(|p, b| b.constant(p, "a", S)), ["one"]);
    assert_eq!(handler_under(|p, b| b.constant(p, "b", S)), ["two"]);
    assert_eq!(handler_under(|p, b| b.constant(p, "c", S)), NONE);
    assert_eq!(
        handler_under(|_, b| b.local(S)),
        ["one", "two"],
        "it can be each key"
    );
}

#[test]
fn the_key_can_be_a_copy_of_one_constant_but_not_of_two() {
    let copies = |names: &'static [&'static str]| {
        handler_under(|p, b| {
            let key = b.local(S);
            for name in names {
                let c = b.constant(p, name, S);
                b.copy(c, key);
            }
            key
        })
    };
    assert_eq!(copies(&["a"]), ["one"]);
    assert_eq!(copies(&["a", "a"]), ["one"]);
    assert_eq!(copies(&["a", "b"]), ["one", "two"]);
}

// ---- names

/// `object.<method>(src.Get())` with an object of the type `of`.
fn call_of_method(name: &str, of: &str, rules: &str) -> Vec<String> {
    let p = main_of(|p, b| {
        let o = library(p, b, "lib.make", &[], P);
        let t = p.type_id(of);
        b.typed(o, t);
        let s = data(p, b);
        method(p, b, name, &[o, s], ANY);
    });
    ends(&p, rules)
}

#[test]
fn a_rule_for_a_class_counts_for_a_method_that_it_inherits() {
    let rule = sink("http.ClientRequest.write");
    assert_eq!(
        call_of_method("stream.Writable.write", "http.ClientRequest", &rule),
        ["row"]
    );
    assert_eq!(
        call_of_method("stream.Writable.write", "http.Other", &rule),
        NONE
    );
    assert_eq!(
        call_of_method("stream.Writable.end", "http.ClientRequest", &rule),
        NONE
    );
}

#[test]
fn a_rule_for_the_class_that_declares_the_method_counts_too() {
    let rules = sink("stream.Writable.write");
    assert_eq!(
        call_of_method("stream.Writable.write", "http.ClientRequest", &rules),
        ["row"]
    );
}

#[test]
fn a_rule_with_a_question_mark_is_for_a_method_of_an_unknown_object() {
    let rule = sink("?.query");
    assert_eq!(call_of_method("?.query", "", &rule), ["row"]);
    assert_eq!(
        call_of_method("db.query", "", &rule),
        ["row"],
        "a name that no rule has"
    );
    assert_eq!(
        call_of_method("db.query", "db.Pool", &rule),
        NONE,
        "a known type"
    );
}

#[test]
fn a_rule_with_the_full_name_comes_before_the_question_mark() {
    let rules = sink("?.query") + "[[neutral]]\ncallee = \"db.query\"\n";
    assert_eq!(call_of_method("db.query", "", &rules), NONE);
}

/// The first call of `main` after `change`.
fn call_of_library(
    name: &str,
    rules: &str,
    change: impl FnOnce(&mut flow::proto::Site, &mut SiteInfo),
) -> Vec<String> {
    let mut p = main_of(|p, b| {
        let s = data(p, b);
        let props = b.local(P);
        b.copy(s, props);
        library(p, b, name, &[props, s], ANY);
    });
    let f = &mut p.funcs[0];
    change(&mut f.flow.sites[1], &mut f.sites[1]);
    ends(&p, rules)
}

#[test]
fn the_rules_of_a_second_name_count_too() {
    let like =
        |_: &mut flow::proto::Site, info: &mut SiteInfo| info.like = Some("jsx.element".into());
    let rules = sink("jsx.element");
    assert_eq!(call_of_library("jsx.a", &rules, like), ["row"]);
    assert_eq!(call_of_library("jsx.a", &rules, |_, _| ()), NONE);
    let both =
        rules + "[[sink]]\ncallee = \"jsx.a\"\narg = 0\nclass = \"link\"\naccepts = [\"remote\"]\n";
    assert_eq!(call_of_library("jsx.a", &both, like), ["link", "row"]);
}

/// `const send = lib.make(); send(1, src.Get())`, where the call of the value
/// has a name.
fn call_of_named_value(name: Option<&str>, rules: &str) -> Vec<String> {
    let mut p = main_of(|p, b| {
        let s = data(p, b);
        let send = library(p, b, "lib.make", &[], F);
        b.call_value(send, &[send, s], &[]);
    });
    p.funcs[0].sites[2].value_name = name.map(str::to_string);
    assert_eq!(p.funcs[0].flow.sites[2].dispatch(), Dispatch::FuncValue);
    ends(&p, rules)
}

#[test]
fn a_function_value_with_a_name_in_the_rules_is_a_library_function() {
    let rules = sink("ofetch.Fetch");
    assert_eq!(call_of_named_value(Some("ofetch.Fetch"), &rules), ["row"]);
    assert_eq!(call_of_named_value(Some("ofetch.Other"), &rules), NONE);
    assert_eq!(call_of_named_value(None, &rules), NONE);
}

/// The call of a value with a name that no rule has is the call of what the
/// value holds.
#[test]
fn a_name_without_a_rule_leaves_a_function_value_as_it_is() {
    let named = sink("lib.Named").replace("arg = 1", "arg = 0");
    for (rules, want) in [("", ["one"]), (&named, ["row"])] {
        let mut p = Program::new();
        let one = shows(&mut p, "one", "one.Do");
        let main = add(&mut p, "main", |p, b| {
            let s = data(p, b);
            let f = b.func_ref(one);
            b.call_value(f, &[s], &[]);
        });
        p.funcs[main as usize].sites[1].value_name = Some("lib.Named".into());
        assert_eq!(ends(&p, rules), want);
    }
}

// ---- source rules for a field

/// `x = req.query; one.Do(x.<name>)`, where the step says that `http.Request`
/// has the field `query`.
fn read_of_field(rule: &str, shown: &str) -> Vec<String> {
    let mut p = main_of(|p, b| {
        let (req, query, x) = (b.param(0, P), b.local(P), b.local(S));
        let (all, name) = (part(p, "query"), part(p, shown));
        b.load(req, all, query);
        b.load(query, name, x);
        show(p, b, "one.Do", x);
    });
    let t = p.type_id("http.Request");
    p.funcs[0].flow.steps[0].decl_types = vec![t];
    ends(&p, rule)
}

#[test]
fn a_source_rule_can_be_for_a_part_of_a_field() {
    let rule =
        "[[source]]\nfield = \"http.Request#query\"\npath = \"<object#name>\"\nkind = \"remote\"\n";
    assert_eq!(read_of_field(rule, "name"), ["one"]);
    assert_eq!(read_of_field(rule, "id"), NONE);
    let whole = "[[source]]\nfield = \"http.Request#query\"\nkind = \"remote\"\n";
    assert_eq!(read_of_field(whole, "id"), ["one"]);
}
