//! Records that no call needs.
//!
//! A frontend writes a copy of a function for the callers that switch off a
//! part of it, and one record for all other callers. When each call goes to
//! a copy, the record for all callers holds code that no caller switches on:
//!
//! ```go
//! func load(full bool) { v := "-"; if full { v = secret() }; log(v) }
//! load(false)
//! ```
//!
//! The frontend states this for the calls in its own repository
//! (`FlowFunction.only_copies_called`). [`drop_uncalled`] looks at all
//! functions of the run.

use std::collections::HashMap;

use crate::ir::{Callee, Program};
use crate::proto::{BodyState, FlowFunction, NodeKind};

/// Take out the body of each record that only copies stand for: no function
/// that counts calls it, and none holds it as a value. Returns how many.
pub fn drop_uncalled(prog: &mut Program) -> usize {
    let mut counts: Vec<bool> = prog
        .funcs
        .iter()
        .map(|f| !f.flow.only_copies_called || !f.endpoints.is_empty())
        .collect();
    if counts.iter().all(|c| *c) {
        return 0;
    }
    let index: HashMap<&str, usize> = prog
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| (f.iid.as_str(), i))
        .collect();
    let mut todo: Vec<usize> = (0..counts.len()).filter(|i| counts[*i]).collect();
    while let Some(i) = todo.pop() {
        let f = &prog.funcs[i];
        let called = f
            .sites
            .iter()
            .flat_map(|s| &s.candidates)
            .filter_map(|c| match c.callee {
                Callee::Func(g) => Some(g as usize),
                _ => None,
            });
        let held = f
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeFuncRef);
        for g in called.chain(held.filter_map(|n| index.get(n.func.as_str()).copied())) {
            if !std::mem::replace(&mut counts[g], true) {
                todo.push(g);
            }
        }
    }
    let mut dropped = 0;
    for (f, _) in prog
        .funcs
        .iter_mut()
        .zip(counts)
        .filter(|(f, counts)| !counts && f.has_body())
    {
        f.flow = FlowFunction {
            iid: f.flow.iid.clone(),
            ..Default::default()
        };
        f.flow.set_body(BodyState::BodyNone);
        f.sites.clear();
        dropped += 1;
    }
    dropped
}
