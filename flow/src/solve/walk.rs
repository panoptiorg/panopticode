//! The sinks that a value reaches, and the ways to them.
//!
//! The walk starts at the rows that take the value, and goes down the calls to
//! the sinks. All the starts of a walk have one sink class. A walk can have one
//! start or a hundred thousand: a value in a package variable meets each row
//! that reads the variable, and these rows go through the same callees again
//! and again. The cheapest way goes first, so a callee is entered once for each
//! look of the value, and a sink gets its cheapest route first.

use super::*;
use std::collections::hash_map::Entry;
use std::collections::VecDeque;
use std::sync::Arc;

/// What a way costs, the most important part first: a call on it cannot run;
/// it exists only with a guess about code that is not there (a remote server, a
/// function value without a body); its guesses and its notes (see `guess_cost`).
pub(super) type Price = (bool, bool, usize);

pub(super) fn price<W: Weight>(labels: &Labels, w: &W) -> Price {
    let is_foreign = rests_on(w, REMOTE_RESULT_BIT) || rests_on(w, CALLBACK_RESULT_BIT);
    (labels.unreachable_call, is_foreign, w.set_cost())
}

/// Does each guess set of the weight have a guess of the kind?
pub(super) fn rests_on<W: Weight>(w: &W, kind: u32) -> bool {
    let is_of_kind = |g: &Guess| guess_kind_bit(g) & kind != 0;
    w.sets_count() > 0 && !w.some_set(&mut |s| !s.iter().any(is_of_kind))
}

/// One way to a place, for the kinds that need the same guesses.
#[derive(Clone)]
pub(super) struct Way<W, T> {
    /// What the sink classes see of the value.
    look: Look,
    pub(super) price: Price,
    pub(super) kinds: KindSet,
    pub(super) w: W,
    /// Where the way comes from.
    pub(super) from: T,
}

impl<W: Weight, T> Way<W, T> {
    fn new(labels: &Labels, g: &Group<W>, from: T) -> Self {
        Way {
            look: labels.look(),
            price: price(labels, &g.w),
            kinds: g.mask,
            w: g.w.clone(),
            from,
        }
    }

    /// Is each fault of this way a fault of the other one too?
    fn has_no_more_faults<U>(&self, other: &Way<W, U>) -> bool {
        self.price.0 <= other.price.0 && self.price.1 <= other.price.1
    }

    /// Does this way bring all that the other one brings?
    fn is_like<U>(&self, other: &Way<W, U>) -> bool {
        self.look == other.look && self.kinds & other.kinds == other.kinds
    }

    /// Is this way as good as the other one with the guesses `set`, whatever
    /// follows? A later step can bring a fault that the other one has already,
    /// and it can need a guess again. So a way with a fault or with other
    /// guesses can end cheaper.
    fn replaces<U>(&self, other: &Way<W, U>, set: &[Guess]) -> bool {
        let cost = guess_cost(set);
        let is_part = |s: &[Guess]| {
            cost == usize::MAX || (guess_cost(s) <= cost && guesses_of(s).all(|g| set.contains(g)))
        };
        self.is_like(other)
            && self.has_no_more_faults(other)
            && self.w.some_set(&mut |s| is_part(s))
    }
}

/// The ways to one place that say something new.
#[derive(Clone)]
pub(super) struct Ways<W, T>(Vec<Way<W, T>>);

impl<W, T> Default for Ways<W, T> {
    fn default() -> Self {
        Ways(Vec::new())
    }
}

impl<W: Weight, T> Ways<W, T> {
    pub(super) fn iter(&self) -> impl Iterator<Item = &Way<W, T>> {
        self.0.iter()
    }

    pub(super) fn iter_mut(&mut self) -> impl Iterator<Item = &mut Way<W, T>> {
        self.0.iter_mut()
    }

    pub(super) fn bytes(&self) -> usize {
        self.0.capacity() * std::mem::size_of::<Way<W, T>>()
    }

    /// Notes the way of each group. `false`: they say nothing new. `most`: how
    /// many guess sets to follow for one look of the value.
    pub(super) fn note(
        &mut self,
        labels: &Labels,
        groups: &[Group<W>],
        most: usize,
        from: impl Fn() -> T,
    ) -> bool {
        let mut is_new = false;
        for g in groups
            .iter()
            .filter(|g| self.needs(&Way::new(labels, g, ()), most))
            .collect::<Vec<_>>()
        {
            is_new = true;
            self.put(Way::new(labels, g, from()));
        }
        is_new
    }

    /// Joins the ways of two walks to one place.
    pub(super) fn join(&mut self, ways: impl Iterator<Item = Way<W, T>>, most: usize) {
        for way in ways {
            if self.needs(&way, most) {
                self.put(way);
            }
        }
    }

    /// Does the way have a guess set that no known way replaces?
    fn needs<U>(&self, way: &Way<W, U>, most: usize) -> bool {
        let known: Vec<&Way<W, T>> = self
            .0
            .iter()
            .filter(|k| k.is_like(way) && k.has_no_more_faults(way))
            .collect();
        known.is_empty()
            || way.w.some_set(&mut |set| {
                let mut shorter = 0;
                let is_known = known.iter().any(|k| {
                    k.w.some_set(&mut |s| {
                        shorter += (guess_cost(s) <= guess_cost(set)) as usize;
                        false
                    });
                    k.replaces(way, set)
                });
                !is_known && shorter < most
            })
    }

    fn put(&mut self, way: Way<W, T>) {
        self.0
            .retain(|k| k.w.some_set(&mut |set| !way.replaces(k, set)));
        self.0.push(way);
    }
}

impl<W: Weight> Ways<W, u32> {
    /// The numbers of the states that the ways come from.
    pub(super) fn states(&self) -> impl Iterator<Item = u32> + '_ {
        self.0.iter().map(|w| w.from)
    }
}

/// The end of a route: what the sink sees, and where the route comes from.
#[derive(Clone)]
pub(super) struct RouteEnd<W> {
    pub(super) labels: Labels,
    /// The start of the walk, and the state whose frame holds the sink.
    pub(super) start: u32,
    pub(super) parent: u32,
    pub(super) entry: SinkMemberEntry<W>,
}

/// One sink that a walk found, with the ways to it.
pub(super) struct SinkHit<W> {
    pub(super) key: SinkKey,
    pub(super) routes: Ways<W, RouteEnd<W>>,
}

/// One state of a walk: a class row of one function that the walk stands on.
pub(super) struct WalkState<W> {
    func: u32,
    key: SinkFrameKey,
    groups: Arc<[Group<W>]>,
    /// The label effect from the start to this state's frame input.
    labels: Labels,
    /// The number of the start.
    start: u32,
    /// The state before, and the member of its frame that led here.
    parent: Option<u32>,
    member: Option<SinkMemberEntry<W>>,
}

/// What a route needs of a state.
pub(super) struct WayStep<W> {
    pub(super) func: u32,
    pub(super) member: Option<SinkMemberEntry<W>>,
    pub(super) parent: Option<u32>,
}

/// The states on the ways to the hits, with new numbers. A walk that is kept
/// for other seeds holds only these.
pub(super) fn ways_to<W: Weight>(
    hits: &mut [SinkHit<W>],
    states: Vec<WalkState<W>>,
) -> Vec<WayStep<W>> {
    let mut used = vec![false; states.len()];
    for route in hits.iter().flat_map(|h| h.routes.iter()) {
        used[route.from.parent as usize] = true;
    }
    // a state comes after the state before it
    for i in (0..states.len())
        .rev()
        .filter(|i| states[*i].parent.is_some())
    {
        let parent = states[i].parent.map_or(0, |p| p as usize);
        used[parent] |= used[i];
    }
    let mut number = vec![0u32; states.len()];
    let mut out = Vec::with_capacity(used.iter().filter(|u| **u).count());
    for (i, state) in states.into_iter().enumerate().filter(|(i, _)| used[*i]) {
        number[i] = out.len() as u32;
        let parent = state.parent.map(|p| number[p as usize]);
        out.push(WayStep {
            func: state.func,
            member: state.member,
            parent,
        });
    }
    for route in hits.iter_mut().flat_map(|h| h.routes.iter_mut()) {
        route.from.parent = number[route.from.parent as usize];
    }
    out
}

/// The states of a walk that wait, by their price.
struct Walk<W> {
    states: Vec<WalkState<W>>,
    waiting: BTreeMap<Price, VecDeque<u32>>,
    frames: HashMap<(u32, SinkFrameKey), Ways<W, u32>, Fast>,
}

impl<W: Weight> Walk<W> {
    fn offer(&mut self, state: WalkState<W>, most: usize) {
        let id = self.states.len() as u32;
        let ways = self.frames.entry((state.func, state.key)).or_default();
        if ways.note(&state.labels, &state.groups, most, || id) {
            let cheapest = state
                .groups
                .iter()
                .map(|g| price(&state.labels, &g.w))
                .min();
            self.waiting
                .entry(cheapest.unwrap_or_default())
                .or_default()
                .push_back(id);
            self.states.push(state);
        }
    }

    /// The next state of this price that no cheaper one has replaced.
    fn next(&mut self, price: Price) -> Option<u32> {
        loop {
            let id = self.waiting.get_mut(&price)?.pop_front()?;
            let state = &self.states[id as usize];
            if self.frames[&(state.func, state.key)]
                .states()
                .any(|x| x == id)
            {
                return Some(id);
            }
        }
    }
}

impl<W: Weight> Solver<'_, W> {
    /// The sinks that a value reaches from the starts, and the states of the
    /// walk. The route of a sink says from which start it comes.
    pub(super) fn walk_to_sinks<'s>(
        &self,
        source: (u32, u32, u32),
        starts: impl Iterator<Item = ((u32, SinkFrameKey), &'s Start<W>)>,
        fstats: &mut FrameStats,
    ) -> (Vec<SinkHit<W>>, Vec<WalkState<W>>)
    where
        W: 's,
    {
        fstats.walks_run += 1;
        let most = self.limits.guess_ways;
        let mut walk = Walk {
            states: Vec::new(),
            waiting: BTreeMap::new(),
            frames: HashMap::default(),
        };
        for (start, ((func, key), from)) in (0..).zip(starts) {
            let (groups, labels) = (from.init.as_slice().into(), from.labels);
            walk.offer(
                WalkState {
                    func,
                    key,
                    groups,
                    labels,
                    start,
                    parent: None,
                    member: None,
                },
                most,
            );
        }
        let mut hits: Vec<SinkHit<W>> = Vec::new();
        // for each hit, the price of its cheapest route that its class takes
        let mut cheapest: Vec<Option<Price>> = Vec::new();
        let mut hit_at: HashMap<(u32, u32, u32), u32, Fast> = HashMap::default();
        while let Some((&price, _)) = walk.waiting.first_key_value() {
            // The findings take the cheapest sinks. When these are known, a new
            // sink is dearer than each of them, but a dearer route to a known
            // sink can still say more about it.
            let is_full = cheapest.iter().flatten().filter(|p| **p < price).count()
                >= self.limits.finding_cap;
            while let Some(id) = walk.next(price) {
                fstats.states_visited += 1;
                if fstats.states_visited.is_multiple_of(1024) && self.limits.over_memory() {
                    return (Vec::new(), walk.states);
                }
                let state = &walk.states[id as usize];
                let (groups, labels, start) =
                    (Arc::clone(&state.groups), state.labels, state.start);
                let summary = self.summaries[state.func as usize].as_ref();
                let Some(frame) = summary.and_then(|s| s.frames.get(&state.key)) else {
                    continue;
                };
                for run in frame.runs.iter() {
                    let total: Arc<[Group<W>]> = times_groups(&groups, &run.groups).into();
                    if total.is_empty() || self.limits.has_too_many_guesses(&total) {
                        continue;
                    }
                    let labels = labels.then(run.labels());
                    for member in run.members() {
                        let entry = || SinkMemberEntry {
                            member: *member,
                            groups: Arc::clone(&run.groups),
                            labels: *run.labels(),
                        };
                        match &**member {
                            SinkMember::Local { rule, site, arg } => {
                                let at = match hit_at.entry((*rule, *site, *arg)) {
                                    Entry::Occupied(e) => *e.get() as usize,
                                    Entry::Vacant(_) if is_full => {
                                        fstats.cap += 1;
                                        continue;
                                    }
                                    Entry::Vacant(e) => {
                                        e.insert(hits.len() as u32);
                                        let key =
                                            (source.0, source.1, source.2, *rule, *site, *arg);
                                        hits.push(SinkHit {
                                            key,
                                            routes: Ways::default(),
                                        });
                                        cheapest.push(None);
                                        hits.len() - 1
                                    }
                                };
                                let from = || RouteEnd {
                                    labels,
                                    start,
                                    parent: id,
                                    entry: entry(),
                                };
                                if hits[at].routes.note(&labels, &total, most, from) {
                                    cheapest[at] = self.price_of(&hits[at]);
                                }
                            }
                            SinkMember::Call {
                                callee,
                                input: Some(_),
                                key,
                                ..
                            } => {
                                let Callee::Func(func) = self.prog.callee_from_id(*callee) else {
                                    continue;
                                };
                                let (groups, key, parent) = (Arc::clone(&total), *key, Some(id));
                                walk.offer(
                                    WalkState {
                                        func,
                                        key,
                                        groups,
                                        labels,
                                        start,
                                        parent,
                                        member: Some(entry()),
                                    },
                                    most,
                                );
                            }
                            SinkMember::Call { input: None, .. } => {}
                        }
                    }
                }
            }
            walk.waiting.remove(&price);
        }
        (hits, walk.states)
    }

    /// The price of the cheapest route that the class of the sink takes.
    pub(super) fn price_of(&self, hit: &SinkHit<W>) -> Option<Price> {
        let class = self
            .cat
            .class_index(&self.cat.sinks[hit.key.3 as usize].class);
        let takes = |labels: &Labels| self.verdict(class, labels).takes();
        hit.routes
            .iter()
            .filter(|r| takes(&r.from.labels))
            .map(|r| r.price)
            .min()
    }
}
