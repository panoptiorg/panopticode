//! The sink frames of a summary. A sink-class row says that an input reaches a
//! sink of a class. Its frame says which sinks, by the next step: a sink in the
//! function itself, or a sink row of a callee.
//!
//! In a large program the frames are the largest part of the summaries. One
//! value reaches many sinks, and many inputs reach the same sinks. So a frame
//! holds runs of members that share the weight and the labels, and equal lists
//! of members are stored once.

use super::*;
use std::collections::hash_map::Entry;
use std::collections::HashSet;
use std::rc::Rc;
use std::sync::Arc;

/// The key of a sink frame: the input port, the input path and the class.
pub type SinkFrameKey = (Port, Path, u32);

/// A member of a sink frame: how the input reaches one concrete sink, or one
/// callee row of the same class.
#[derive(Clone, Eq, PartialEq, Hash, Debug)]
pub enum SinkMember {
    /// A local sink: catalog rule, (global) site, argument position.
    Local { rule: u32, site: u32, arg: u32 },
    /// A call: the (global) site, the callee, and the key of the callee row
    /// of the same class (its input port, input path and class). `input` is
    /// the port the caller fills; `None` for a row that starts inside the
    /// callee (a source below the call).
    Call {
        site: u32,
        callee: u32,
        input: Option<Port>,
        key: SinkFrameKey,
    },
}

static ALL_MEMBERS: Table<SinkMember> = Table::new();

thread_local! {
    static MEMBERS: Seen<SinkMember> = const { Seen::of(&ALL_MEMBERS) };
}

impl SinkMember {
    pub(super) fn shared(self) -> Shared<SinkMember> {
        MEMBERS.with(|t| t.get(self))
    }

    /// The same member, with the whole value at the input of the callee.
    pub(super) fn without_path(&self) -> SinkMember {
        let mut member = self.clone();
        if let SinkMember::Call { key, .. } = &mut member {
            key.1 = Path::DEEP;
        }
        member
    }
}

/// One member with its weight, kind masks and proof (from the input port to
/// the local sink argument, or to the call argument).
#[derive(Clone, Eq, PartialEq, Debug)]
pub struct SinkMemberEntry<W> {
    pub member: Shared<SinkMember>,
    pub groups: Arc<[Group<W>]>,
    /// The label effect of the chain from the frame input to the sink (or
    /// call) argument.
    pub labels: Labels,
}

impl<W: Weight> SinkMemberEntry<W> {
    /// The same member once more: the weights join, the cheapest way per kind
    /// stays, the labels join.
    pub(super) fn join(&mut self, groups: &[Group<W>], labels: &Labels) {
        let merged = join_groups(&self.groups, groups);
        let joined = self.labels.join(labels);
        if !same_weights(&merged, &self.groups) || joined != self.labels {
            self.groups = merged.into();
            self.labels = joined;
        }
    }

    /// Equal in meaning: the same member, equal masks and weights, equal
    /// labels.
    pub(super) fn same(&self, other: &SinkMemberEntry<W>) -> bool {
        self.member == other.member
            && same_weights(&self.groups, &other.groups)
            && self.labels == other.labels
    }
}

/// The groups of a member for a value with the groups `value`, given to a row
/// of a callee that takes the kinds of `row`. The members of one value have
/// mostly the same groups: `last` holds those of the member before.
pub(super) fn member_groups<W: Weight>(
    last: &mut Arc<[Group<W>]>,
    value: &[Group<W>],
    row: &[Group<W>],
    extra: &W,
) -> Arc<[Group<W>]> {
    let pairs = || {
        value
            .iter()
            .flat_map(|x| row.iter().map(move |y| (x, x.mask & y.mask)))
            .filter(|(_, mask)| *mask != 0)
    };
    let group = |(x, mask): (&Group<W>, KindSet)| Group {
        mask,
        w: x.w.times(extra),
        proof: x.proof,
        via: DerivId::NONE,
    };
    if !pairs().map(group).eq(last.iter().cloned()) {
        *last = pairs().map(group).collect();
    }
    Arc::clone(last)
}

/// One frame of all these members: the ways of equal members join.
pub(super) fn union<W: Weight>(
    entries: impl Iterator<Item = SinkMemberEntry<W>>,
) -> Vec<SinkMemberEntry<W>> {
    let mut at: HashMap<usize, usize, Fast> = HashMap::default();
    let mut frame: Vec<SinkMemberEntry<W>> = Vec::new();
    for e in entries {
        match at.entry(e.member.address()) {
            Entry::Occupied(i) => frame[*i.get()].join(&e.groups, &e.labels),
            Entry::Vacant(v) => {
                v.insert(frame.len());
                frame.push(e);
            }
        }
    }
    frame
}

/// Joins `before`, the members of the round before, into `frame`: a member that
/// only the round before had is kept, and the ways of equal members join. Gives
/// how many members of the frame are new or changed.
pub(super) fn join_before<W: Weight>(
    frame: &mut Vec<SinkMemberEntry<W>>,
    before: &[SinkMemberEntry<W>],
) -> usize {
    // equal members have one address, so no member is compared with all others:
    // a frame can have thousands of them, and each round joins each frame
    let mut old: HashMap<usize, Vec<&SinkMemberEntry<W>>, Fast> = HashMap::default();
    for e in before {
        old.entry(e.member.address()).or_default().push(e);
    }
    let mut at: HashMap<usize, Vec<usize>, Fast> = HashMap::default();
    let mut changed = 0;
    for (i, e) in frame.iter().enumerate() {
        let known = old.get(&e.member.address());
        if !known.is_some_and(|known| known.iter().any(|o| o.same(e))) {
            changed += 1;
        }
        at.entry(e.member.address()).or_default().push(i);
    }
    for o in before {
        let places = at.entry(o.member.address()).or_default();
        if places.iter().any(|i| frame[*i].same(o)) {
            continue;
        }
        // same member, other weights or labels: keep the
        // cheapest per kind, join the labels and the guess
        // weights. The route marks come from the weights:
        // a marked chain joined with a clean one keeps the
        // clean set, so the joined member is marked only
        // when every retained guess set holds the mark.
        match places.first() {
            Some(i) => {
                let e = &mut frame[*i];
                let was = e.clone();
                e.groups = join_groups(&e.groups, &o.groups).into();
                e.labels = e.labels.join(&o.labels);
                if !was.same(e) {
                    changed += 1;
                }
            }
            None => {
                places.push(frame.len());
                frame.push(o.clone());
            }
        }
    }
    changed
}

/// The order of the members in a frame that was joined with the frame of the
/// round before: by their debug text, which is the same in each run. One value
/// reaches many sinks and many inputs reach the same sinks, so the text of a
/// member is made once for all frames of a function.
#[derive(Default)]
pub(super) struct Order {
    texts: HashMap<usize, Rc<str>, Fast>,
}

impl Order {
    pub(super) fn sort<W: Weight>(&mut self, frame: &mut [SinkMemberEntry<W>]) {
        frame.sort_by_cached_key(|e| {
            let text = || format!("{:?}", e.member).into();
            Rc::clone(self.texts.entry(e.member.address()).or_insert_with(text))
        });
    }
}

/// Members that follow each other and share the groups and the labels.
#[derive(Clone, PartialEq, Debug)]
pub struct Run<W> {
    members: Arc<[Shared<SinkMember>]>,
    pub groups: Arc<[Group<W>]>,
    labels: Labels,
}

impl<W> Run<W> {
    pub(super) fn members(&self) -> &[Shared<SinkMember>] {
        &self.members
    }

    pub(super) fn labels(&self) -> &Labels {
        &self.labels
    }
}

/// The lists of members that the runs of a function have. Equal lists are one.
pub(super) type Lists = HashSet<Arc<[Shared<SinkMember>]>, Fast>;

/// The members of one sink-class row of a function.
#[derive(Clone, PartialEq, Debug)]
pub struct SinkFrame<W> {
    pub runs: Box<[Run<W>]>,
}

impl<W> Default for SinkFrame<W> {
    fn default() -> Self {
        SinkFrame {
            runs: Box::default(),
        }
    }
}

impl<W: Weight> SinkFrame<W> {
    /// About the memory of the frame, in bytes, as if it had its lists alone.
    pub(super) fn memory(&self) -> usize {
        use std::mem::size_of;
        let run =
            |r: &Run<W>| size_of::<Run<W>>() + r.members.len() * size_of::<Shared<SinkMember>>();
        self.runs.iter().map(run).sum()
    }

    pub(super) fn new(entries: &[SinkMemberEntry<W>], lists: &mut Lists) -> SinkFrame<W> {
        let run = |run: &[SinkMemberEntry<W>]| {
            let members: Arc<[Shared<SinkMember>]> = run.iter().map(|e| e.member).collect();
            let members = lists.get(&members).cloned().unwrap_or_else(|| {
                lists.insert(Arc::clone(&members));
                members
            });
            Run {
                members,
                groups: Arc::clone(&run[0].groups),
                labels: run[0].labels,
            }
        };
        SinkFrame {
            runs: entries
                .chunk_by(|a, b| a.groups == b.groups && a.labels == b.labels)
                .map(run)
                .collect(),
        }
    }

    pub fn members(&self) -> impl Iterator<Item = &SinkMember> {
        self.runs
            .iter()
            .flat_map(|r| r.members.iter().map(|m| &**m))
    }

    /// The members with their weights and labels.
    pub fn entries(&self) -> impl Iterator<Item = SinkMemberEntry<W>> + '_ {
        self.runs.iter().flat_map(|r| {
            r.members.iter().map(|m| SinkMemberEntry {
                member: *m,
                groups: Arc::clone(&r.groups),
                labels: r.labels,
            })
        })
    }

    /// The number of the members.
    pub fn size(&self) -> usize {
        self.runs.iter().map(|r| r.members.len()).sum()
    }

    /// Equal in meaning, member by member.
    pub(super) fn same(&self, other: &SinkFrame<W>) -> bool {
        self.size() == other.size() && self.entries().zip(other.entries()).all(|(a, b)| a.same(&b))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(site: u32, proof: u32) -> SinkMemberEntry<MinSets> {
        let group = Group {
            proof: DerivId(proof),
            ..Group::new(1, MinSets::one())
        };
        SinkMemberEntry {
            member: SinkMember::Local {
                rule: 0,
                site,
                arg: 0,
            }
            .shared(),
            groups: Arc::new([group]),
            labels: Labels::default(),
        }
    }

    /// The join of two frames, member against member, as `join_before` says it.
    fn join_all_pairs(
        mut frame: Vec<SinkMemberEntry<MinSets>>,
        before: &[SinkMemberEntry<MinSets>],
    ) -> (Vec<SinkMemberEntry<MinSets>>, usize) {
        let is_new = |e: &&SinkMemberEntry<MinSets>| !before.iter().any(|o| o.same(e));
        let mut changed = frame.iter().filter(is_new).count();
        for o in before {
            if frame.iter().any(|e| e.same(o)) {
                continue;
            }
            match frame.iter_mut().find(|e| e.member == o.member) {
                Some(e) => {
                    let was = e.clone();
                    e.groups = join_groups(&e.groups, &o.groups).into();
                    e.labels = e.labels.join(&o.labels);
                    changed += !was.same(e) as usize;
                }
                None => frame.push(o.clone()),
            }
        }
        frame.sort_by(|a, b| format!("{:?}", a.member).cmp(&format!("{:?}", b.member)));
        (frame, changed)
    }

    #[test]
    fn a_frame_joins_the_round_before_as_all_pairs_do() {
        // numbers that look random and are the same in each run
        let mut state = 7u32;
        let mut next = |below: u32| {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            (state >> 16) % below
        };
        let weights = [
            MinSets::one(),
            MinSets::guess(Guess::Widened),
            MinSets::guess(Guess::Untyped(3)),
        ];
        let mut order = Order::default();
        let mut joined_ways = 0;
        for _ in 0..300 {
            let mut frame = || -> Vec<SinkMemberEntry<MinSets>> {
                let size = next(24);
                let one = |_| {
                    let mut e = entry(next(16), next(1000));
                    let w = weights[next(3) as usize].clone();
                    e.groups = Arc::new([Group::new(1 + next(3) as KindSet, w)]);
                    e.labels.write_depth = next(2) as u8;
                    e
                };
                (0..size).map(one).collect()
            };
            let (mut new, before) = (frame(), frame());
            let (want, want_changed) = join_all_pairs(new.clone(), &before);
            joined_ways += (want.len() < new.len() + before.len()) as usize;
            assert_eq!(join_before(&mut new, &before), want_changed);
            order.sort(&mut new);
            assert_eq!(new, want);
        }
        assert!(joined_ways > 100);
    }

    #[test]
    fn a_frame_keeps_its_members_in_order_and_shares_equal_lists() {
        let mut lists = Lists::default();
        // the inputs 7 and 8 reach the sinks 1 to 3, and 7 reaches 4 on another way
        let first: Vec<_> = [(1, 7), (2, 7), (3, 7), (4, 9), (5, 7)]
            .map(|(s, p)| entry(s, p))
            .into();
        let second: Vec<_> = [(1, 8), (2, 8), (3, 8)].map(|(s, p)| entry(s, p)).into();
        let (a, b) = (
            SinkFrame::new(&first, &mut lists),
            SinkFrame::new(&second, &mut lists),
        );
        assert_eq!(
            (a.entries().collect::<Vec<_>>(), a.size()),
            (first.clone(), 5)
        );
        assert_eq!((b.entries().collect::<Vec<_>>(), b.size()), (second, 3));
        assert_eq!((a.runs.len(), b.runs.len(), lists.len()), (3, 1, 3));
        assert!(Arc::ptr_eq(&a.runs[0].members, &b.runs[0].members));
        // the weights are equal, and the proofs do not count
        assert!(b.same(&SinkFrame::new(&first[..3], &mut lists)) && !a.same(&b));
    }

    #[test]
    fn the_members_of_one_value_share_their_groups() {
        let value = [
            Group::new(0b011, MinSets::one()),
            Group::new(0b100, MinSets::guess(Guess::Widened)),
        ];
        let mut last = Arc::from([]);
        let mut take = |mask| {
            member_groups(
                &mut last,
                &value,
                &[Group::new(mask, MinSets::one())],
                &MinSets::one(),
            )
        };
        let (a, b, c) = (take(0b001), take(0b001), take(0b101));
        assert!(Arc::ptr_eq(&a, &b));
        assert_eq!(a.iter().map(|g| g.mask).collect::<Vec<_>>(), [0b001]);
        assert_eq!(
            c.iter()
                .map(|g| (g.mask, g.w == MinSets::one()))
                .collect::<Vec<_>>(),
            [(0b001, true), (0b100, false)]
        );
    }
}
