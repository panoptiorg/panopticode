//! `Limits::exact_sink_rows`: a function with more rows to one sink class than
//! the limit loses none of its sinks.

mod programs;

use programs::{expected, findings};
use std::collections::BTreeSet;

const PROGRAMS: &[&str] = &["ways", "changes", "forms", "meets", "wraps"];

fn lost(program: &str, more: &[&str], limits: &str) -> Vec<u32> {
    let found: BTreeSet<u32> = findings(program, more, limits)
        .iter()
        .filter(|f| f.class == "log_data")
        .map(|f| f.line)
        .collect();
    expected(program)
        .into_iter()
        .map(|(line, _)| line)
        .filter(|line| !found.contains(line))
        .collect()
}

/// Most functions log two fields or more of one request. With room for one
/// exact row and no exact rows for the sinks the second one is lost.
#[test]
fn a_row_to_a_sink_does_not_count_for_the_limit_of_the_facts() {
    let small = "paths_per_pair=1,overflow_rows_per_pair=1";
    let without: usize = PROGRAMS.iter().map(|p| lost(p, &[], small).len()).sum();
    assert!(without > 0, "the limit is reached");
    // the lines with a finding that has no guess
    let sure = |p: &str, more: &[&str]| {
        let sure =
            |f: &programs::Found| (f.class == "log_data" && f.guesses == 0).then_some(f.line);
        findings(p, more, small)
            .iter()
            .filter_map(sure)
            .collect::<BTreeSet<u32>>()
    };
    for p in PROGRAMS {
        assert_eq!(
            lost(p, &["exact-sink-rows"], small),
            Vec::<u32>::new(),
            "{p}"
        );
        assert!(
            sure(p, &["exact-sink-rows"]).is_superset(&sure(p, &[])),
            "{p}"
        );
    }
    let all = |more: &[&str]| PROGRAMS.iter().map(|p| sure(p, more).len()).sum::<usize>();
    assert!(all(&["exact-sink-rows"]) > all(&[]));
}

/// Past the limit of the function the rows join into a wide row. Its sinks are
/// those of the joined rows, as a guess.
#[test]
fn the_sinks_of_the_joined_rows_go_with_the_wide_row() {
    for p in PROGRAMS {
        assert_eq!(
            lost(
                p,
                &["exact-sink-rows"],
                "paths_per_pair=1,overflow_rows_per_pair=1,rows_per_function=1"
            ),
            Vec::<u32>::new(),
            "{p}"
        );
    }
}
