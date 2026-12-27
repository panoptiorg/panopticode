//! A bottom-up taint solver over Flow IR with access-path summary rows.
//!
//! - `algebra`: contents, paths, ports, weights, rows and their composition.
//! - `ir`: the Flow IR of a program, and a builder for hand-made graphs.
//! - `catalog`: sources, sinks, summaries and guards as data.
//! - `solve`: the local solve, call composition, recursion and findings.

pub mod algebra;
pub mod alloc;
pub mod argument_keys;
pub mod captures;
pub mod catalog;
pub mod check;
pub mod cli;
pub mod contract;
pub mod engine;
pub mod format_verbs;
pub mod frontend_rows;
pub mod function_types;
pub mod implementers;
pub mod ir;
pub mod keys;
pub mod like;
pub mod load;
pub mod mem;
pub mod one_body;
pub mod ports;
pub mod prints;
pub mod probe;
pub mod refuted;
pub mod run_stats;
pub mod say;
pub mod settings;
pub mod solve;
pub mod start_lists;
pub mod trace;
pub mod uncalled;
pub mod used_interface;
pub mod variables;
pub mod why_not;

/// The Flow IR messages, generated from `proto/flowir.proto`.
pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/panopti.flowir.v1.rs"));
}
