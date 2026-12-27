//! What a check tells of a value: a UUID check that passed, a comparison with
//! a constant, the rules of a validator.
//!
//! `tests/data/checks` holds small programs, each with the facts that the
//! frontend wrote for it. A comment on each logged value says what the program
//! gives to the log: `text` is free text of the request, `value` is a value
//! that passed a check. The engine must find both. Only the second one may have
//! the mark of a check.

mod programs;

use programs::{expected, findings, Found};

/// The option, together with all others that a scan uses.
const OPTIONS: &[&str] = &[
    "checked-places",
    "exact-sink-rows",
    "format-verbs",
    "long-paths",
    "object-types",
    "function-tables",
    "wrapped-errors",
    "shared-results",
    "own-captures",
    "exact-signatures",
    "skip-covered",
    "complete-rows-once",
    "join-copies",
];

/// `no_mark`: the checked values whose check the engine does not see.
fn all_answers_are_right(program: &str, no_mark: &[u32]) {
    let found = findings(program, OPTIONS, "");
    for (line, text) in expected(program) {
        let at = |class: &str| {
            found
                .iter()
                .filter(move |f| f.line == line && f.class == class)
                .collect::<Vec<_>>()
        };
        assert!(
            !at("log_data").is_empty(),
            "{program}:{line}: the value comes to the log, and no finding says it"
        );
        let plain = at("log").iter().any(|f| f.plain);
        let expected = text || no_mark.contains(&line);
        assert_eq!(
            plain, expected,
            "{program}:{line}: free text comes: {text}, the engine says: {plain}"
        );
    }
}

#[test]
fn a_check_counts_on_the_ways_where_it_passed() {
    all_answers_are_right("ways", &[]);
}

#[test]
fn a_check_ends_when_the_place_changes() {
    all_answers_are_right("changes", &[]);
}

/// In TypeScript an object is like a map: a write with an unknown name can change
/// each field. Two objects that go into one object give it both of their values.
#[test]
fn a_check_ends_when_any_field_of_the_object_can_change() {
    all_answers_are_right("objects", &[]);
}

/// A library function changes only the objects that it gets, and what hangs on
/// them.
#[test]
fn a_library_changes_only_what_it_gets() {
    all_answers_are_right("library", &[]);
}

#[test]
fn the_usual_forms_of_a_validator_are_known() {
    all_answers_are_right("forms", &[]);
}

#[test]
fn where_ways_meet_only_what_is_true_on_each_way_stays() {
    all_answers_are_right("meets", &[]);
}

/// Getters, an error in a wrapper, a map of errors. `first(id, "x")` (line 292)
/// gives another value when the first one is empty: that is no getter.
#[test]
fn a_check_is_seen_through_getters_and_wrapped_errors() {
    all_answers_are_right("wraps", &[292]);
}

/// A call that panics for a bad value has checked it when it comes back. A
/// change that waits for the end of the function counts at the end. The
/// comparison of a UUID with an empty one (line 288) says nothing of its text.
#[test]
fn a_function_that_comes_back_has_checked_the_value() {
    all_answers_are_right("returns", &[288]);
}

/// Only the rules that are in the list for sure count, and only up to a rule
/// that can end the check. A list of allowed words counts when all of them are
/// constants.
#[test]
fn only_the_rules_that_a_validator_gets_for_sure_count() {
    all_answers_are_right("lists", &[]);
}

/// `Kind(text)` is the same text with another type.
#[test]
fn a_check_of_a_converted_text_is_a_check_of_the_text() {
    all_answers_are_right("texts", &[]);
}

/// A joined bool or error, chains of errors.
#[test]
fn an_outcome_that_a_block_joins_is_known() {
    all_answers_are_right("joins", &[]);
}

/// A pointer that a block before asks for: the facts state its value.
#[test]
fn a_pointer_that_a_later_block_makes_has_a_value() {
    all_answers_are_right("addresses", &[]);
}

/// In each of these programs a check passed, and then free text comes to the
/// log: from another value (the next item of a loop, another element, another
/// field of the object), or because something changed the place.
#[test]
fn a_check_says_nothing_of_another_value() {
    let folder = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/data/checks/another-value"
    );
    let programs = std::fs::read_dir(folder).expect("the folder of the programs");
    let mut names: Vec<String> = programs
        .map(|p| p.unwrap().file_name().into_string().unwrap())
        .collect();
    names.sort();
    assert!(names.len() > 30, "{names:?}");
    for name in names {
        all_answers_are_right(&format!("another-value/{name}"), &[]);
    }
}

/// A text that `time.Parse` takes with a constant layout is a date. With a layout
/// from the request each text can pass.
#[test]
fn a_text_that_a_parser_takes_is_no_free_text() {
    all_answers_are_right("dates", &[]);
}

/// A mark belongs to the moment when the program reads the text: a second name
/// for a checked list, a copy of a value that is stated later, a field that gets
/// its old value back.
#[test]
fn the_text_gets_the_mark_where_it_is_read() {
    all_answers_are_right("readers", &[]);
}

/// A function builds a text from characters or fills a slice of bytes that it
/// gets: the text is there, and it is free text.
#[test]
fn a_text_of_characters_is_a_text() {
    all_answers_are_right("bytes", &[]);
}

/// Without the option no value has the mark, and no finding is lost.
#[test]
fn without_the_option_a_checked_value_is_a_value_like_another() {
    let found = findings("ways", &[], "");
    for (line, _) in expected("ways") {
        assert!(
            found
                .iter()
                .any(|f| f.line == line && f.class == "log_data"),
            "line {line}"
        );
    }
    let marked = findings("ways", OPTIONS, "");
    let plain = |all: &[Found]| all.iter().filter(|f| f.class == "log" && f.plain).count();
    assert!(plain(&found) > plain(&marked));
}
