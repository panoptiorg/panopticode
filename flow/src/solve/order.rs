//! When the steps and the calls of a function run (FACT_ORDER), and the
//! question that the ways of a write need: can the function go from one moment
//! to another while a place keeps its object?

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::rc::Rc;

use crate::ir::Func;

/// A moment in the run of a function: one of its steps, or one of its calls.
#[derive(Copy, Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) enum Moment {
    Step(u32),
    Call(u32),
    /// Before the first step.
    Start,
    /// After the last step of a block.
    End(u32),
}

/// What gives a place another object.
#[derive(Copy, Clone, Debug)]
pub(super) struct Change {
    pub(super) at: Moment,
    /// `false`: a call that can change the place, and can leave it as it is.
    pub(super) always: bool,
}

/// The position inside a block: a call runs before the step whose number it
/// has, and two calls run in the order of the sites. The number 0 is the start
/// of the function.
type Position = (u32, u32);

/// The blocks of a function.
#[derive(Debug)]
pub(super) struct Order {
    /// The first step and the first site of each block, and one more entry
    /// for the end.
    steps: Vec<u32>,
    sites: Vec<u32>,
    /// The blocks that can run just before each block, and just after it.
    before: Vec<Vec<u32>>,
    next: Vec<Vec<u32>>,
    /// The blocks that this block can come after before they are done: it runs
    /// after a recovered panic.
    broken: Vec<Vec<u32>>,
    /// The number of steps of its block that run before each call.
    calls: Vec<u32>,
    after: RefCell<BTreeMap<u32, Rc<Vec<bool>>>>,
}

impl Order {
    /// `None` when the frontend did not state the order.
    pub(super) fn of(func: &Func) -> Option<Order> {
        if !func.ordered {
            return None;
        }
        let flow = &func.flow;
        let calls = flow.sites.iter().map(|s| s.step).collect();
        if flow.blocks.is_empty() {
            let (steps, sites) = (flow.steps.len() as u32, flow.sites.len() as u32);
            return Some(Order::new(
                vec![0, steps],
                vec![0, sites],
                vec![vec![]],
                calls,
            ));
        }
        let (mut steps, mut sites) = (vec![0], vec![0]);
        let mut before = vec![Vec::new(); flow.blocks.len()];
        let mut broken = before.clone();
        for (i, b) in flow.blocks.iter().enumerate() {
            steps.push(steps[i] + b.steps);
            sites.push(sites[i] + b.sites);
            for s in &b.succs {
                if let Some(p) = before.get_mut(*s as usize) {
                    p.push(i as u32);
                }
            }
            if let [.., s, last] = b.succs[..] {
                broken
                    .get_mut(s as usize)
                    .filter(|_| s == last)
                    .into_iter()
                    .for_each(|p| p.push(i as u32));
            }
        }
        Some(Order {
            broken,
            ..Order::new(steps, sites, before, calls)
        })
    }

    fn new(steps: Vec<u32>, sites: Vec<u32>, before: Vec<Vec<u32>>, calls: Vec<u32>) -> Order {
        let mut next = vec![Vec::new(); before.len()];
        for (b, from) in before.iter().enumerate() {
            from.iter().for_each(|p| next[*p as usize].push(b as u32));
        }
        let broken = vec![Vec::new(); before.len()];
        Order {
            steps,
            sites,
            before,
            next,
            broken,
            calls,
            after: RefCell::default(),
        }
    }

    pub(super) fn blocks(&self) -> usize {
        self.before.len()
    }

    /// The steps and the calls of a block.
    pub(super) fn of_block(&self, b: u32) -> (Range<u32>, Range<u32>) {
        let of = |starts: &[u32]| starts[b as usize]..starts[b as usize + 1];
        (of(&self.steps), of(&self.sites))
    }

    pub(super) fn has_place(&self, m: Moment) -> bool {
        self.place(m).is_some()
    }

    /// The block of a moment.
    pub(super) fn block_of(&self, m: Moment) -> Option<u32> {
        self.place(m).map(|(b, _)| b)
    }

    /// The block of a moment and the position in it. `None`: a step that runs
    /// where blocks meet, and has no stated place.
    fn place(&self, m: Moment) -> Option<(u32, Position)> {
        let block = |starts: &[u32], i: u32| {
            let b = starts.partition_point(|s| *s <= i);
            (b < starts.len()).then(|| b as u32 - 1)
        };
        match m {
            Moment::Step(s) => {
                block(&self.steps, s).map(|b| (b, (s - self.steps[b as usize] + 1, u32::MAX)))
            }
            Moment::Call(c) => block(&self.sites, c).map(|b| (b, (self.calls[c as usize] + 1, c))),
            Moment::Start => Some((0, (0, 0))),
            Moment::End(b) => Some((b, (u32::MAX, u32::MAX))),
        }
    }

    /// The moments where the function ends. `None`: it can also end in the
    /// middle of a block, because it goes on after a panic.
    pub(super) fn ends(&self) -> Option<Vec<Moment>> {
        if self.before.iter().skip(1).any(|p| p.is_empty()) {
            return None;
        }
        let goes_on: BTreeSet<u32> = self.before.iter().flatten().copied().collect();
        let last = (0..self.before.len() as u32).filter(|b| !goes_on.contains(b));
        Some(last.map(Moment::End).collect())
    }

    /// The blocks that can run after the block `b`; `b` is one of them when it
    /// is in a loop.
    fn after(&self, b: u32) -> Rc<Vec<bool>> {
        if let Some(known) = self.after.borrow().get(&b) {
            return Rc::clone(known);
        }
        let mut out = vec![false; self.before.len()];
        let mut work = vec![b];
        while let Some(x) = work.pop() {
            for t in &self.next[x as usize] {
                if !std::mem::replace(&mut out[*t as usize], true) {
                    work.push(*t);
                }
            }
        }
        let out = Rc::new(out);
        self.after.borrow_mut().insert(b, Rc::clone(&out));
        out
    }

    /// Can the function go from `from` to `to`? Not for a step without a
    /// stated place.
    pub(super) fn reaches(&self, from: Moment, to: Moment) -> bool {
        let (Some((a, start)), Some((b, end))) = (self.place(from), self.place(to)) else {
            return false;
        };
        (a == b && start < end) || self.after(a)[b as usize]
    }

    /// Does one of the changes run on each way from `from` to `to`? Not when
    /// there is no way.
    pub(super) fn always_between(&self, changes: &[Change], from: Moment, to: Moment) -> bool {
        self.reaches(from, to) && self.keeps(changes, from, to).is_none()
    }

    /// Can the function go from `from` to `to` while the place keeps its
    /// object? `None`: on each way a change always runs between, or there is
    /// no way. `Some(false)`: on each such way a call runs between that can
    /// change the place. `Some(true)`: also without such a call. A step
    /// without a stated place can run at each moment.
    pub(super) fn keeps(&self, changes: &[Change], from: Moment, to: Moment) -> Option<bool> {
        let (Some((first, start)), Some((last, end))) = (self.place(from), self.place(to)) else {
            return Some(changes.iter().all(|c| c.at == from));
        };
        let mut at: BTreeMap<u32, Vec<(Position, bool)>> = BTreeMap::new();
        for c in changes {
            if let Some((b, p)) = self.place(c.at) {
                at.entry(b).or_default().push((p, c.always));
            }
        }
        at.values_mut().for_each(|v| v.sort());
        // Backwards from `to`: the block, the position that the way back starts
        // at (none: its end), whether no call was on the way that can change
        // the place, and whether the way left the block after any of its steps:
        // then no change of the block counts. A call that writes at `to` can
        // change it first.
        let clean = !changes.iter().any(|c| c.at == to && !c.always);
        let mut work = vec![(last, Some(end), clean, false)];
        let mut seen = vec![[[false; 2]; 2]; self.before.len()];
        let mut out = None;
        while let Some((b, until, mut clean, broken)) = work.pop() {
            if until.is_none() {
                let s = &mut seen[b as usize][broken as usize];
                if s[1] || (!clean && s[0]) {
                    continue;
                }
                s[clean as usize] = true;
            }
            // `from` stands in this block, and the way back meets it
            let start = (b == first && until.is_none_or(|u| start < u)).then_some(start);
            let mut met = true;
            for &(p, always) in at.get(&b).into_iter().flatten().rev().filter(|_| !broken) {
                if until.is_some_and(|u| p >= u) {
                    continue;
                }
                if start.is_some_and(|s| p <= s) {
                    break;
                }
                if always {
                    met = false;
                    break;
                }
                clean = false;
            }
            if !met {
                continue;
            }
            if start.is_some() {
                if clean {
                    return Some(true);
                }
                out = Some(false);
                continue;
            }
            work.extend(
                self.before[b as usize]
                    .iter()
                    .map(|p| (*p, None, clean, false)),
            );
            work.extend(
                self.broken[b as usize]
                    .iter()
                    .map(|p| (*p, None, clean, true)),
            );
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Blocks with ten steps each, and one call before the step 5 of each.
    fn order(succs: &[&[u32]]) -> Order {
        let mut before = vec![Vec::new(); succs.len()];
        for (i, s) in succs.iter().enumerate() {
            s.iter().for_each(|t| before[*t as usize].push(i as u32));
        }
        let n = succs.len() as u32;
        Order::new(
            (0..=n).map(|i| 10 * i).collect(),
            (0..=n).collect(),
            before,
            vec![5; n as usize],
        )
    }

    fn always(s: u32) -> Change {
        Change {
            at: Moment::Step(s),
            always: true,
        }
    }

    fn maybe(c: u32) -> Change {
        Change {
            at: Moment::Call(c),
            always: false,
        }
    }

    #[test]
    fn one_block() {
        let o = order(&[&[]]);
        let (s, c) = (Moment::Step, Moment::Call);
        assert_eq!(o.keeps(&[], s(1), s(2)), Some(true));
        assert_eq!(o.keeps(&[], s(2), s(1)), None, "no way back");
        assert_eq!(
            o.keeps(&[always(1)], s(1), s(3)),
            Some(true),
            "the change itself"
        );
        assert_eq!(o.keeps(&[always(2)], s(1), s(3)), None);
        assert_eq!(o.keeps(&[always(2)], s(2), c(0)), Some(true));
        assert_eq!(
            o.keeps(&[always(5)], s(2), c(0)),
            Some(true),
            "the call runs before the step 5"
        );
        assert_eq!(o.keeps(&[always(4)], s(2), c(0)), None);
        assert_eq!(o.keeps(&[], c(0), s(5)), Some(true));
        assert_eq!(o.keeps(&[], c(0), s(4)), None);
        assert_eq!(o.keeps(&[maybe(0)], s(1), s(8)), Some(false));
        assert_eq!(
            o.keeps(&[maybe(0)], s(1), c(0)),
            Some(false),
            "the call changes the place, then writes"
        );
        assert_eq!(o.keeps(&[maybe(0)], c(0), s(8)), Some(true));
    }

    #[test]
    fn branches() {
        // 0 -> 1 | 2 -> 3
        let o = order(&[&[1, 2], &[3], &[3], &[]]);
        let s = Moment::Step;
        assert_eq!(
            o.keeps(&[], s(11), s(21)),
            None,
            "one branch does not run after the other"
        );
        assert_eq!(
            o.keeps(&[always(11)], s(1), s(31)),
            Some(true),
            "the other branch keeps it"
        );
        assert_eq!(o.keeps(&[always(11), always(21)], s(1), s(31)), None);
        assert_eq!(o.keeps(&[always(11), always(21)], s(21), s(31)), Some(true));
        assert_eq!(o.keeps(&[always(11), maybe(2)], s(1), s(31)), Some(false));
    }

    #[test]
    fn loops() {
        // 0 -> 1 -> 2 -> 1, 1 -> 3
        let o = order(&[&[1], &[2, 3], &[1], &[]]);
        let s = Moment::Step;
        assert_eq!(o.keeps(&[], s(22), s(21)), Some(true), "in the next round");
        assert_eq!(o.keeps(&[always(12)], s(22), s(21)), None);
        assert_eq!(
            o.keeps(&[always(24)], s(24), s(24)),
            Some(true),
            "one round later"
        );
        assert_eq!(
            o.keeps(&[always(21)], s(1), s(31)),
            Some(true),
            "no round at all"
        );
    }

    #[test]
    fn start_and_end() {
        // 0 -> 1 | 2, 1 -> 1
        let o = order(&[&[1, 2], &[1, 2], &[]]);
        let s = Moment::Step;
        assert_eq!(o.ends(), Some(vec![Moment::End(2)]));
        assert!(o.reaches(Moment::Start, s(0)));
        assert!(o.reaches(s(12), s(11)), "in the next round");
        assert!(!o.reaches(s(2), s(1)));
        assert!(!o.reaches(s(21), s(11)));
        assert!(o.reaches(s(29), Moment::End(2)));
        assert!(
            o.always_between(&[always(0)], Moment::Start, Moment::End(2)),
            "the first step"
        );
        assert!(o.always_between(&[always(21)], Moment::Start, Moment::End(2)));
        assert!(!o.always_between(&[always(11)], Moment::Start, Moment::End(2)));
        assert!(!o.always_between(&[always(1)], s(21), s(11)), "no way");
        assert_eq!(
            order(&[&[], &[]]).ends(),
            None,
            "the block 1 runs after a panic"
        );
    }

    /// The block 2 runs after a panic in the block 0 or 1.
    #[test]
    fn a_block_that_runs_after_a_panic() {
        let block = |succs: &[u32]| crate::proto::Block {
            steps: 10,
            succs: succs.to_vec(),
            ..Default::default()
        };
        let mut p = crate::ir::Program::new();
        let f = p.declare("f") as usize;
        p.funcs[f].ordered = true;
        p.funcs[f].flow.blocks = vec![block(&[1, 2, 2]), block(&[2, 2]), block(&[])];
        let o = Order::of(&p.funcs[f]).unwrap();
        let s = Moment::Step;
        assert_eq!(o.ends(), Some(vec![Moment::End(2)]));
        assert_eq!(
            o.keeps(&[always(5)], s(1), s(12)),
            None,
            "the next block runs after the change"
        );
        assert_eq!(
            o.keeps(&[always(5)], s(1), s(22)),
            Some(true),
            "the panic comes before the change"
        );
        assert_eq!(o.keeps(&[always(21)], s(1), s(22)), None);
    }

    #[test]
    fn a_step_without_a_place_runs_at_each_moment() {
        let o = order(&[&[1], &[]]);
        let s = Moment::Step;
        assert_eq!(o.keeps(&[], s(25), s(1)), Some(true));
        assert_eq!(o.keeps(&[always(3)], s(25), s(5)), Some(false));
    }
}
