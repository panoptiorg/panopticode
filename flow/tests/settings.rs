//! The settings: what users get, and how a run changes them.

use flow::settings::{Settings, Sources, SWITCHES};

/// The product, written out: a change of a value here is a change of the
/// results of every user.
const PRODUCT: &str = "
by-field=on
outside-callers=on
coarse-steps=on
format-verbs=on
implementers=on
exact-callbacks=on
object-writes=on
typed-paths=on
struct-paths=on
object-types=on
long-paths=on
function-places=on
function-tables=on
wrapped-errors=on
shared-results=on
shared-variables=on
own-captures=on
overwrites=on
silent-services=on
exact-signatures=on
skip-covered=on
complete-rows-once=on
join-copies=on
checked-places=on
exact-sink-rows=on
function-types=on
count-notes=off
paths_per_node=64
paths_per_pair=1024
overflow_rows_per_pair=16
rows_per_function=16384
walks_alone=512
guess_ways=4
most_guesses=2
open_ports_per_function=64
opening_depth=32
facts_per_static=256
work_per_group=40000000
work_per_solve=300000
place_passes=8
global_steps=200000
sources=all
classes=all
threads=1
max-rss-mb=14000
";

#[test]
fn the_product_settings_are_these() {
    assert_eq!(Settings::product().list().join("\n"), PRODUCT.trim());
}

/// The limits that no option changes are those of the library.
#[test]
fn the_product_keeps_the_other_limits() {
    let (product, library) = (Settings::product().limits, flow::solve::Limits::default());
    assert_eq!(product.scc_rounds, library.scc_rounds);
    assert_eq!(product.work_per_group, library.work_per_group);
    assert_eq!(product.global_facts, library.global_facts);
    assert_eq!(product.finding_cap, library.finding_cap);
}

#[test]
fn bare_settings_have_each_switch_off() {
    let bare = Settings::bare();
    assert!(SWITCHES.iter().all(|s| bare.switch(s.name) == Some(false)));
    assert_eq!(bare.sources, Sources::All);
    assert_eq!(
        bare.limits.paths_per_node,
        flow::solve::Limits::default().paths_per_node
    );
}

#[test]
fn a_switch_is_on_or_off_and_nothing_else() {
    let mut s = Settings::product();
    s.set_switch("by-field", "off").expect("off is a value");
    assert_eq!(s.switch("by-field"), Some(false));
    s.set_switch("by-field", "on").expect("on is a value");
    assert_eq!(s.switch("by-field"), Some(true));
    for wrong in ["of", "yes", "ON", "1", ""] {
        let e = s.set_switch("by-field", wrong).expect_err("not a value");
        assert!(e.contains("--by-field"), "{e}");
    }
    assert!(s.set_switch("by-fields", "on").is_err());
}

#[test]
fn a_switch_without_the_switch_that_it_needs_is_an_error() {
    for (name, needed) in [
        ("overwrites", "object-writes"),
        ("checked-places", "overwrites"),
        ("shared-results", "object-writes"),
        ("function-places", "exact-callbacks"),
    ] {
        let mut s = Settings::bare();
        s.set_switch(name, "on").expect("a switch");
        let e = s.check().expect_err("it needs another switch");
        assert!(
            e.contains(&format!("--{name}")) && e.contains(&format!("--{needed}")),
            "{e}"
        );
    }
    assert_eq!(Settings::product().check(), Ok(()));
    assert_eq!(Settings::bare().check(), Ok(()));
}

#[test]
fn the_limits_are_read_by_name() {
    let mut s = Settings::product();
    s.set_limits("paths_per_pair=32,most_guesses=5")
        .expect("two limits");
    assert_eq!((s.limits.paths_per_pair, s.limits.most_guesses), (32, 5));
    assert_eq!(s.limits.paths_per_node, 64, "the others stay");
    // 4294967296 is one more than the field can hold
    for wrong in [
        "paths_per_pair",
        "paths_per_pair=x",
        "paths_per_pair=4294967296",
        "pairs=1",
    ] {
        assert!(s.set_limits(wrong).is_err(), "{wrong}");
    }
}

/// The command line gives the exit code 2 for a wrong value, and it says so
/// before it reads a file.
#[test]
fn the_command_line_refuses_wrong_values() {
    let run = |args: &[&str]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_flow"))
            .args([
                "run",
                "--flow-ir",
                "no-such-folder",
                "--rules",
                "no-such-file",
                "--out",
                "no-such-out",
            ])
            .args(args)
            .output()
            .expect("the engine runs");
        (
            out.status.code(),
            String::from_utf8_lossy(&out.stderr).to_string(),
        )
    };
    for (args, named) in [
        (&["--overwrites", "of"][..], "--overwrites"),
        (&["--implementers", "yes"], "--implementers"),
        (&["--settings", "bar"], "--settings"),
        (&["--sources", "some"], "--sources"),
        (&["--limits", "most_guesses=two"], "most_guesses"),
        (&["--threads", "0"], "--threads"),
        (&["--object-writes", "off"], "--object-writes"),
    ] {
        let (code, text) = run(args);
        assert_eq!(code, Some(2), "{args:?}: {text}");
        assert!(text.contains(named), "{args:?}: {text}");
    }
}
