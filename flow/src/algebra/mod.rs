//! The row algebra: contents, paths, ports, weights, rows, composition.

mod content;
mod labels;
pub mod left_out;
mod port;
mod row;
mod shared;
mod weight;

pub use content::{fitting, long_paths, set_long_paths, set_loops, Content, ContentKind, Path, K};
pub use labels::{
    position_by_name, position_names, Labels, LabelsState, Look, Names, POS_AFTER, POS_FRAGMENT,
    POS_QUERY, POS_START,
};
pub use left_out::{Elements, Printer};
pub use port::{Base, Cont, Port, MAX_CONT_DEPTH};
pub use row::{
    compose, compose_joined, compose_traced, composes, copy_row, derive_row, join_groups, load_row,
    plus_groups, same_weights, store_row, times_groups, DerivId, Group, KindSet, Row, RowKey,
};
pub use shared::{Fast, Seen, Shared, Table, Text};
pub use weight::{
    collapsed_events, guess_cost, guess_kind_bit, guesses_in, guesses_of, many_names,
    named_part_refused, trunc_events, trunc_in_max, trunc_sets_dropped, BoundedSets, CheapestSet,
    Guess, MinSets, Weight, CALLBACK_RESULT_BIT, MANY_GUESS_BOUND, MIN_SETS_LIMIT, NOTES_BOUND,
    REMOTE_RESULT_BIT,
};

/// This thread is one of `threads` that solve: it has its part of the memory
/// for results that can come again.
pub fn one_of(threads: usize) {
    weight::one_of(threads);
    labels::one_of(threads);
}
