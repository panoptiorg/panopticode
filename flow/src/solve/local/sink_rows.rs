//! The rows to a sink class.
//!
//! Such a row ends a route: no step of the function takes it further. Only a
//! caller and the list of findings read it, by its key. So it does not count for
//! the limits of the facts, which stop the growth of the work. It has a limit
//! of its own. Past that limit the rows of a pair join into a wide row, and the
//! sinks of the joined rows go with it, with the guess of the cut.

use super::*;
use std::collections::BTreeSet;

#[derive(Default)]
pub(super) struct Count {
    pairs: HashMap<(Port, Port), usize>,
    all: usize,
    /// The inputs whose row joined a wide one.
    joined: BTreeSet<SinkFrameKey>,
}

impl Count {
    /// A row came (1) or went away (-1).
    pub(super) fn note(&mut self, limits: &Limits, key: &RowKey, by: isize) {
        if limits.exact_sink_rows && matches!(key.out_port, Port::SinkClass(_)) {
            let of = self.pairs.entry((key.in_port, key.out_port)).or_default();
            *of = of.saturating_add_signed(by);
            self.all = self.all.saturating_add_signed(by);
        }
    }
}

impl<'a, W: Weight> Local<'a, W> {
    /// The facts that a step can take further. The others have a limit of their
    /// own.
    pub(super) fn facts_that_go_on(&self) -> usize {
        self.facts.len() - self.sink_rows.all
    }

    /// Has the function no room for a fact more?
    pub(super) fn function_is_full(&self) -> bool {
        self.facts_that_go_on() >= self.limits.rows_per_function
    }

    pub(super) fn insert_sink_row(&mut self, pair: (Port, Port), r: Row<W>) {
        let held = self.sink_rows.pairs.get(&pair).map_or(0, |n| *n);
        if held < self.limits.rows_per_function || self.facts.contains_key(&r.key()) {
            return self.join_insert(r, false);
        }
        if let Port::SinkClass(class) = r.out_port {
            self.sink_rows.joined.insert((r.in_port, r.in_path, class));
        }
        self.overflow_arrival(pair, r, RowLimitArm::PairBudget);
    }

    /// The nearest wide row above the path of a joined row gets its sinks. The
    /// frame of the joined row stays: a function that calls this one and that it
    /// calls can know it from an earlier round.
    pub(super) fn move_sinks(&mut self, rows: &[Row<W>]) {
        let mut joined = std::mem::take(&mut self.sink_rows.joined);
        if joined.is_empty() {
            return;
        }
        let mut wide: HashMap<(Port, u32), Vec<Path>> = HashMap::default();
        for r in rows {
            let Port::SinkClass(class) = r.out_port else {
                continue;
            };
            joined.remove(&(r.in_port, r.in_path, class));
            if r.in_path.rest() {
                wide.entry((r.in_port, class)).or_default().push(r.in_path);
            }
        }
        let mut moved: BTreeMap<SinkFrameKey, Vec<SinkMemberEntry<W>>> = BTreeMap::new();
        for (port, path, class) in joined {
            let above = wide
                .get(&(port, class))
                .into_iter()
                .flatten()
                .filter(|w| path.covered_by(w));
            let Some(to) = above.max_by_key(|w| (w.len(), **w)) else {
                continue;
            };
            let Some(sinks) = self.frames.get(&(port, path, class)).cloned() else {
                continue;
            };
            let sinks = sinks.into_iter().map(|e| {
                let groups =
                    self.stamp_member_cut(&e.groups, Port::SinkClass(class), CutKind::RowLimit);
                SinkMemberEntry { groups, ..e }
            });
            moved.entry((port, *to, class)).or_default().extend(sinks);
        }
        for (key, sinks) in moved {
            let frame = self.frames.entry(key).or_default();
            *frame = frames::union(std::mem::take(frame).into_iter().chain(sinks));
        }
    }
}
