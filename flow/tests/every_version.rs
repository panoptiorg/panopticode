//! A rule file with `every_version = true` names the functions of a module
//! without a major version, and its rows count for each version.

use flow::catalog::{Catalog, RuleKind};
use flow::ir::Program;

const EVERY: &str = r#"
every_version = true

[[class]]
name = "sql"

[[sink]]
callee = "(example.com/orm/db.DB).Raw"
arg = 1
class = "sql"

[[summary]]
callee = "example.com/orm.Quote"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"
"#;

fn catalog(texts: &[&str]) -> Catalog {
    let mut prog = Program::new();
    Catalog::parse_many(texts, &mut prog).expect("the rules load")
}

#[test]
fn a_row_counts_for_each_major_version() {
    let cat = catalog(&[EVERY]);
    for name in [
        "(*example.com/orm/db.DB).Raw",
        "(*example.com/orm/v2/db.DB).Raw",
        "(example.com/orm/v11/db.DB).Raw",
        "(*example.com/orm/v2/db.DB[example.com/app/v3.User]).Raw",
    ] {
        assert_eq!(cat.rule_named(RuleKind::Sink, name), [0], "{name}");
        assert!(cat.any_named(RuleKind::Sink, name), "{name}");
        assert!(cat.models(name), "{name}");
    }
    let quote = cat.rule_named(RuleKind::Summary, "example.com/orm/v2.Quote");
    assert_eq!(quote, [0]);
    for name in [
        "(*example.com/orm/v1/db.DB).Raw", // a folder: version 1 has no `/v1`
        "(*example.com/orm/v2beta/db.DB).Raw",
        "(*example.com/orm/view/db.DB).Raw",
        "(*example.com/other/v2/db.DB).Raw",
    ] {
        assert!(cat.rule_named(RuleKind::Sink, name).is_empty(), "{name}");
        assert!(!cat.any_named(RuleKind::Sink, name), "{name}");
    }
}

#[test]
fn a_row_of_another_file_names_one_version_only() {
    let one = EVERY.replace("every_version = true", "");
    let cat = catalog(&[&one]);
    assert_eq!(
        cat.rule_named(RuleKind::Sink, "(example.com/orm/db.DB).Raw"),
        [0]
    );
    assert!(cat
        .rule_named(RuleKind::Sink, "(example.com/orm/v2/db.DB).Raw")
        .is_empty());
}

/// The key is for its file: a row with the same name in another file still names
/// one version.
#[test]
fn a_row_of_another_file_with_the_same_name_does_not_count() {
    let own = r#"
[[sink]]
callee = "(example.com/orm/db.DB).Raw"
arg = 2
class = "sql"
"#;
    let cat = catalog(&[EVERY, own]);
    let raw = |version: &str| {
        cat.rule_named(
            RuleKind::Sink,
            &format!("(*example.com/orm{version}/db.DB).Raw"),
        )
    };
    assert_eq!(raw(""), [0, 1]);
    assert_eq!(raw("/v2"), [0]);
}

#[test]
fn a_name_with_a_star_counts_for_each_version() {
    let star = r#"
every_version = true

[[class]]
name = "sql"

[[sink]]
callee = "example.com/orm.Raw*"
arg = 0
class = "sql"

[[neutral]]
callee = "example.com/orm.Raw*"
"#;
    let cat = catalog(&[star]);
    for name in ["example.com/orm.RawContext", "example.com/orm/v2.Raw"] {
        assert_eq!(cat.rule_named(RuleKind::Sink, name), [0], "{name}");
        assert_eq!(cat.rule_named(RuleKind::Neutral, name), [0], "{name}");
    }
    assert!(!cat.any_named(RuleKind::Sink, "example.com/orm/v2.Open"));
    // another file says what the functions of version 2 move
    let own = r#"
[[summary]]
callee = "example.com/orm/v2.RawC*"
from = "Arg(0)"
to = "Return(0)"
flow = "taint"
"#;
    let cat = catalog(&[star, own]);
    assert!(!cat.any_named(RuleKind::Neutral, "example.com/orm/v2.RawContext"));
    assert!(cat.any_named(RuleKind::Neutral, "example.com/orm/v2.Raw"));
}

#[test]
fn a_check_counts_for_each_version() {
    let checks = r#"
every_version = true

[[barrier]]
callee = "example.com/text.Quote"
out = "Return(0)"
clears = []

[[guard]]
callee = "example.com/text.IsSafe"
arg = 0
outcome = "true"
label = "safe"

[[prints]]
callee = "example.com/text.Print"
"#;
    let cat = catalog(&[checks]);
    assert!(cat.any_named(RuleKind::Barrier, "example.com/text/v3.Quote"));
    assert!(cat.any_named(RuleKind::Guard, "example.com/text/v3.IsSafe"));
    assert!(cat.any_named(RuleKind::Prints, "example.com/text/v3.Print"));
}

/// A row that names something else than a function would count for one version
/// only, so the file does not load.
#[test]
fn a_row_without_a_function_is_an_error() {
    for row in [
        "[[source]]\nfield = \"example.com/orm.Row#Text\"\n",
        "[[never]]\ncallee = \"example.com/orm.Fail\"\noutcome = \"nil\"\n",
    ] {
        let load = |head: &str| {
            Catalog::parse_many(&[&format!("{head}{row}")], &mut Program::new()).map(|_| ())
        };
        load("").expect("without the key it is right");
        let error = load("every_version = true\n").unwrap_err();
        assert!(error.contains("another file"), "{error}");
    }
}

/// What a function moves comes from one file: a row that names the version says
/// everything, also when it is of the other kind.
#[test]
fn a_row_for_the_version_itself_comes_first() {
    let own = r#"
[[neutral]]
callee = "example.com/orm/v2.Quote"

[[neutral]]
callee = "(example.com/orm/v2/db.DB).Raw"
"#;
    let cat = catalog(&[EVERY, own]);
    assert!(cat
        .rule_named(RuleKind::Summary, "example.com/orm/v2.Quote")
        .is_empty());
    let first = cat.rule_named(RuleKind::Summary, "example.com/orm.Quote");
    assert_eq!(first, [0]);
    // an end stays an end
    let raw = "(*example.com/orm/v2/db.DB).Raw";
    assert_eq!(cat.rule_named(RuleKind::Sink, raw), [0]);
}
