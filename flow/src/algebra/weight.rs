//! Weights: what a row costs in guesses.

use super::shared::{Seen, Shared, Table};
use crate::probe::{most_sets, most_sets_so_far, tally, tally_of, Tally};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::HashMap;
use std::fmt::Debug;

/// One guess that a derivation relies on. A guess is a plain value, so the
/// product of two weights needs no table.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub enum Guess {
    /// A call without a body or model: argument `i` reaches result `j`.
    Leaf { callee: u32, i: u32, j: u32 },
    /// A call without a body or model: argument position `arg` is written
    /// into the receiver or into a pointer argument at position `target`
    /// (positions of the site, the receiver first).
    LeafOut { callee: u32, arg: u32, target: u32 },
    /// An interface call: this target was one of several.
    Disp { site: u32, target: u32 },
    /// A limit cut a path or a set. The proof of the row names the place.
    Widened,
    /// The callee has no types: any argument reaches any result.
    Untyped(u32),
    /// A callee without a body gets a function value at argument `arg`:
    /// whether it calls the value is a guess.
    Calls { callee: u32, arg: u32 },
    /// The solve of the callee crossed the facts bound and the function is
    /// defaulted to its bodyless default: every flow through it rests on
    /// that guess, never on a dropped proof.
    SolveBound(u32),
    /// A guess set with more than `MANY_GUESS_BOUND` guesses collapsed into
    /// one guess. The bits name the kinds of the guesses that it replaced
    /// (see `many_names`).
    Many(u32),
    /// A remote client call's typed default leaf (the site is remote by
    /// FACT_REMOTE_SITES): argument `i` reaches result `j`, but the result
    /// comes from the remote server, not from this program. A route that
    /// holds it carries the `remote_result` mark; a finding whose every
    /// route holds one leaves every profile but `all`.
    RemoteResult { callee: u32, i: u32, j: u32 },
    /// The bodyless default of a callee that takes a function value: the
    /// argument or a capture of the closure is assumed to reach the
    /// caller's result. A route that holds it carries the
    /// `callback_result` mark; a finding whose every route holds one
    /// leaves every profile but `all`. A flow proven by the closure's
    /// real body (a modelled or bodied path) holds no such guess.
    CallbackResult { callee: u32 },
    /// The place that the store `step` of the function `func` writes got
    /// several objects, and the order does not say which of them a write
    /// through the place reaches.
    Object { func: u32, step: u32 },
    /// The same for a place that the call `site` fills.
    ObjectOfCall { site: u32 },
    /// A place that several functions share (a package variable, a field)
    /// holds one of several function values: this function is one of them.
    OneOf { func: u32 },
    /// The function `func` calls one function value at several places, and
    /// the data of one call is not kept apart from the result of another.
    SameCallback { func: u32 },
    /// An interface call: the object is of this type, one of several. Two
    /// calls that reach methods of one type have one note. It is a note and
    /// no guess (see `is_note`), if it is not `counted`.
    Type { ty: u32, counted: bool },
    /// More than `NOTES_BOUND` notes `Type` of one way. This is a guess: on
    /// a long way it is less sure that all these objects belong together.
    Types,
}

impl Guess {
    /// A note says which object a call got: the solve saw an object of this
    /// type arrive there, and the call can get other types too. So the way
    /// exists in the code. It does not count as a guess: a way with notes is
    /// as sure as a way without them.
    pub fn is_note(&self) -> bool {
        matches!(self, Guess::Type { counted: false, .. })
    }
}

/// The names of the guess kinds, by the bit of `Guess::Many`.
const GUESS_KINDS: [&str; 12] = [
    "assumed",
    "leaf_out",
    "dispatch",
    "widened",
    "untyped",
    "calls",
    "solve-bound",
    "remote",
    "callback",
    "object",
    "one-of",
    "same-callback",
];

/// The names that a collapsed set (`Guess::Many`) replaced, by its bits.
pub fn many_names(bits: u32) -> Vec<&'static str> {
    (0..GUESS_KINDS.len())
        .filter(|i| bits & (1 << i) != 0)
        .map(|i| GUESS_KINDS[i])
        .collect()
}

/// The kind bits of the two route marks: a route carries the
/// `remote_result` mark when every guess set of its weight holds a guess
/// of the `remote` kind, and the `callback_result` mark when every set
/// holds a guess of the `callback` kind.
pub const REMOTE_RESULT_BIT: u32 = 1 << 7;
pub const CALLBACK_RESULT_BIT: u32 = 1 << 8;

/// The kind bit of a guess: its slot of `GUESS_KINDS`. A collapsed set
/// (`Guess::Many`) keeps the kind bits of the guesses it replaced, so a
/// mark survives the collapse.
pub fn guess_kind_bit(g: &Guess) -> u32 {
    match g {
        Guess::Leaf { .. } => 1,
        Guess::LeafOut { .. } => 2,
        Guess::Disp { .. } | Guess::Type { .. } | Guess::Types => 4,
        Guess::Widened => 8,
        Guess::Untyped(_) => 16,
        Guess::Calls { .. } => 32,
        Guess::SolveBound(_) => 64,
        Guess::Many(bits) => *bits,
        Guess::RemoteResult { .. } => REMOTE_RESULT_BIT,
        Guess::CallbackResult { .. } => CALLBACK_RESULT_BIT,
        Guess::Object { .. } | Guess::ObjectOfCall { .. } => 1 << 9,
        Guess::OneOf { .. } => 1 << 10,
        Guess::SameCallback { .. } => 1 << 11,
    }
}

/// How many collapsed sets this thread made.
pub fn collapsed_events() -> u64 {
    tally_of(Tally::CollapsedSets)
}

/// How many reads of a named part were refused for a `{}` map-value fact: a
/// part is a content kind of its own, not a map value at a constant key.
pub fn named_part_refused() -> u64 {
    tally_of(Tally::NamedPartRefused)
}

/// A set with more guesses than the bound becomes one `Guess::Many` that
/// keeps the names of the guesses it replaced.
fn collapse(set: Vec<Guess>) -> Vec<Guess> {
    let (set, over) = collapse_over(set);
    tally(Tally::CollapsedSets, over as u64);
    set
}

/// `collapse`, and whether the set went over the bound here.
fn collapse_over(mut set: Vec<Guess>) -> (Vec<Guess>, bool) {
    set.sort();
    set.dedup();
    // more notes than the bound become one guess, and it takes in each more note
    let notes = set.iter().filter(|g| g.is_note()).count();
    if notes > NOTES_BOUND || set.contains(&Guess::Types) {
        set.retain(|g| !g.is_note() && *g != Guess::Types);
        set.push(Guess::Types);
    }
    let guesses = guesses_of(&set).count();
    // a set that already holds a collapsed guess merges into it, so a set
    // holds at most one `Many` and never a `Many` beside a plain guess
    if guesses > MANY_GUESS_BOUND || set.iter().any(|g| matches!(g, Guess::Many(_))) {
        let bits = set.iter().fold(0u32, |b, g| b | guess_kind_bit(g));
        // the counter counts events: sets that go over the bound. A merged
        // set of already-collapsed guesses is no new collapse.
        return (vec![Guess::Many(bits)], guesses > MANY_GUESS_BOUND);
    }
    (set, false)
}

/// The guesses of a set, without its notes.
pub fn guesses_of(set: &[Guess]) -> impl Iterator<Item = &Guess> {
    set.iter().filter(|g| !g.is_note())
}

/// The cost of one guess. All notes of a set together cost less.
const GUESS_COST: usize = NOTES_BOUND + 1;

/// The cost of a guess set: the number of its guesses, and for sets with the
/// same number the notes decide. A collapsed set costs more than any set of
/// plain guesses.
pub fn guess_cost(set: &[Guess]) -> usize {
    let cost_of = |g: &Guess| match g {
        Guess::Many(_) => usize::MAX,
        g if g.is_note() => 1,
        _ => GUESS_COST,
    };
    set.iter().map(cost_of).fold(0, usize::saturating_add)
}

/// The number of guesses of a set with this cost.
pub fn guesses_in(cost: usize) -> usize {
    cost / GUESS_COST
}

/// A weight is a provenance value. The solver is generic over it.
pub trait Weight: Send + Sync + Clone + Eq + Debug {
    /// The weight of a step that needs no guess.
    fn one() -> Self;
    /// A weight that holds exactly this guess.
    fn guess(g: Guess) -> Self;
    /// Both derivations hold: join the guesses.
    fn times(&self, other: &Self) -> Self;
    /// Either derivation holds: keep the cheaper one.
    fn join(&self, other: &Self) -> Self {
        if other.cost_cmp(self) == Ordering::Less {
            other.clone()
        } else {
            self.clone()
        }
    }
    /// Total order. `Less` means cheaper. Equal means the same weight.
    fn cost_cmp(&self, other: &Self) -> Ordering;
    /// The cheapest guess set (used for the tier and for reports).
    fn cheapest(&self) -> &[Guess];
    /// The cost of the cheapest set for the worklist order and the ranks. A
    /// collapsed set costs more than any set of plain guesses.
    fn set_cost(&self) -> usize {
        guess_cost(self.cheapest())
    }
    /// Each minimal guess set that the weight holds.
    fn all_sets(&self) -> Vec<Vec<Guess>> {
        vec![self.cheapest().to_vec()]
    }
    /// Does the test hold for some minimal guess set of the weight?
    fn some_set(&self, test: &mut dyn FnMut(&[Guess]) -> bool) -> bool {
        test(self.cheapest())
    }
    /// How many minimal sets the weight holds (1 for a single set).
    fn sets_count(&self) -> usize {
        1
    }
    /// Did the weight drop a set to stay within its bound?
    fn is_truncated(&self) -> bool {
        false
    }
    /// The bytes of the owned heap of the weight (0 for a weight with no
    /// heap).
    fn heap_bytes(&self) -> usize {
        0
    }
    /// A number for the tables: equal weights have the same one.
    fn number(&self) -> usize {
        self.set_cost()
    }
}

/// One cheapest set of guesses. `times` is the union, `join` keeps the set
/// with fewer guesses (ties by the order of the guesses).
#[derive(Clone, Eq, PartialEq, Debug, Default)]
pub struct CheapestSet {
    guesses: Vec<Guess>,
}

impl CheapestSet {
    pub fn from_guesses(g: Vec<Guess>) -> CheapestSet {
        CheapestSet {
            guesses: collapse(g),
        }
    }
}

impl Weight for CheapestSet {
    fn one() -> Self {
        CheapestSet {
            guesses: Vec::new(),
        }
    }
    fn guess(g: Guess) -> Self {
        CheapestSet { guesses: vec![g] }
    }
    fn times(&self, other: &Self) -> Self {
        let _t = crate::probe::Timer::begin(crate::probe::Event::WeightTimes);
        let mut v = Vec::with_capacity(self.guesses.len() + other.guesses.len());
        v.extend_from_slice(&self.guesses);
        v.extend_from_slice(&other.guesses);
        CheapestSet::from_guesses(v)
    }
    fn cost_cmp(&self, other: &Self) -> Ordering {
        by_cost(&self.guesses, &other.guesses)
    }
    fn cheapest(&self) -> &[Guess] {
        &self.guesses
    }
}

/// The order of the guess sets, the cheapest one first.
fn by_cost(a: &[Guess], b: &[Guess]) -> Ordering {
    guess_cost(a).cmp(&guess_cost(b)).then_with(|| a.cmp(b))
}

/// The most minimal guess sets a `MinSets` weight keeps.
pub const MIN_SETS_LIMIT: usize = 4;

/// A guess set with more guesses than this bound collapses into one
/// `Guess::Many`.
pub const MANY_GUESS_BOUND: usize = 8;

/// A set with more notes than this bound has the guess `Guess::Types` for them.
pub const NOTES_BOUND: usize = 4;

/// Minimal guess sets (an antichain under inclusion of the guesses; of two
/// sets with the same guesses the one with fewer notes stays), at most `K` of
/// them.
/// `times` is the pairwise union and `join` is the union of the antichains.
/// Unlike one cheapest set, this weight distributes: `times` over `join`,
/// as long as no set was dropped. Dropped sets are the most expensive ones;
/// the cheapest set, and so the tier, never changes. A weight that dropped a
/// set says so (`truncated`), and the mark survives each product and join.
///
/// Equal weights share one value, so a copy of a weight is a pointer, and the
/// products and joins that were made once are looked up.
#[derive(Copy, Clone, Eq, PartialEq)]
pub struct BoundedSets<const K: usize>(Shared<Sets>);

#[derive(Eq, PartialEq, Hash, Debug, Default)]
struct Sets {
    sets: Vec<Vec<Guess>>,
    truncated: bool,
}

impl<const K: usize> Debug for BoundedSets<K> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let s = &*self.0;
        f.debug_struct("BoundedSets")
            .field("sets", &s.sets)
            .field("truncated", &s.truncated)
            .finish()
    }
}

impl<const K: usize> Default for BoundedSets<K> {
    fn default() -> Self {
        Self::zero()
    }
}

/// What one normal form counted on its way: sets over the guess bound, and
/// the number of sets that it got and dropped when there were too many.
#[derive(Copy, Clone, Default)]
struct Events {
    collapsed: u32,
    cut_in: u32,
    dropped: u32,
}

impl Events {
    fn count(self) {
        if self.collapsed > 0 {
            tally(Tally::CollapsedSets, self.collapsed as u64);
        }
        if self.cut_in > 0 {
            tally(Tally::WeightCuts, 1);
            tally(Tally::WeightSetsDropped, self.dropped as u64);
            most_sets(self.cut_in as u64);
        }
    }
}

/// The operation, where its two operands are, and the bound of the sets.
type Operation = (bool, usize, usize, usize);

/// The products and joins that are kept for a second use, by all threads.
const KNOWN_LIMIT: usize = 1 << 21;

static ALL_SETS: Table<Sets> = Table::new();

thread_local! {
    static SETS: Seen<Sets> = const { Seen::of(&ALL_SETS) };
    static KNOWN: RefCell<HashMap<Operation, (Shared<Sets>, Events), super::shared::Fast>> = RefCell::default();
    static KNOWN_HERE: Cell<usize> = const { Cell::new(KNOWN_LIMIT) };
}

/// This thread is one of `threads` that solve: it keeps its part of the
/// products and joins.
pub(super) fn one_of(threads: usize) {
    KNOWN_HERE.set(KNOWN_LIMIT / threads);
}

/// The weight of the solver.
pub type MinSets = BoundedSets<MIN_SETS_LIMIT>;

/// How many `canon` calls of this thread dropped sets (the weight went over
/// its bound).
pub fn trunc_events() -> u64 {
    tally_of(Tally::WeightCuts)
}

/// Guess sets the bound dropped, summed over the truncation events.
pub fn trunc_sets_dropped() -> u64 {
    tally_of(Tally::WeightSetsDropped)
}

/// The largest number of sets one `canon` call received.
pub fn trunc_in_max() -> u64 {
    most_sets_so_far()
}

impl<const K: usize> BoundedSets<K> {
    fn canon(sets: Vec<Vec<Guess>>, truncated: bool) -> Self {
        let (sets, events) = Self::normal(sets, truncated);
        events.count();
        Self::shared(sets)
    }
    fn shared(s: Sets) -> Self {
        BoundedSets(SETS.with(|t| t.get(s)))
    }
    fn normal(mut sets: Vec<Vec<Guess>>, mut truncated: bool) -> (Sets, Events) {
        let n_in = sets.len();
        let mut events = Events::default();
        for s in sets.iter_mut() {
            let (set, over) = collapse_over(std::mem::take(s));
            events.collapsed += over as u32;
            *s = set;
        }
        sets.sort_by(|a, b| by_cost(a, b));
        let mut keep: Vec<Vec<Guess>> = Vec::new();
        for s in sets {
            if !keep.iter().any(|k| guesses_of(k).all(|g| s.contains(g))) {
                keep.push(s);
            }
        }
        if keep.len() > K {
            events.cut_in = n_in as u32;
            events.dropped = (keep.len() - K) as u32;
            keep.truncate(K);
            truncated = true;
        }
        (
            Sets {
                sets: keep,
                truncated,
            },
            events,
        )
    }
    /// The result of `make`, or the known one for the same two weights.
    fn known(product: bool, a: &Self, b: &Self, make: impl FnOnce() -> (Sets, Events)) -> Self {
        let key = (product, a.0.address(), b.0.address(), K);
        let old = KNOWN.with(|k| k.borrow().get(&key).copied());
        let (out, events) = old.unwrap_or_else(|| {
            let (sets, events) = make();
            let new = (Self::shared(sets).0, events);
            KNOWN.with(|k| {
                let mut k = k.borrow_mut();
                if k.len() >= KNOWN_HERE.get() {
                    k.clear();
                }
                k.insert(key, new);
            });
            new
        });
        events.count();
        BoundedSets(out)
    }
    pub fn zero() -> Self {
        Self::shared(Sets::default())
    }
    pub fn sets(&self) -> &[Vec<Guess>] {
        &self.0.sets
    }
    pub fn from_sets(sets: Vec<Vec<Guess>>) -> Self {
        Self::canon(sets, false)
    }
    /// Did a set get dropped on the way to this weight?
    pub fn truncated(&self) -> bool {
        self.0.truncated
    }
}

impl<const K: usize> Weight for BoundedSets<K> {
    fn one() -> Self {
        thread_local!(static ONE: Shared<Sets> = SETS.with(|t| t.get(Sets { sets: vec![Vec::new()], ..Sets::default() })));
        BoundedSets(ONE.with(|s| *s))
    }
    fn guess(g: Guess) -> Self {
        Self::shared(Self::normal(vec![vec![g]], false).0)
    }
    fn times(&self, other: &Self) -> Self {
        let _t = crate::probe::Timer::begin(crate::probe::Event::WeightTimes);
        Self::known(true, self, other, || {
            let mut out = Vec::new();
            for a in self.sets() {
                for b in other.sets() {
                    let mut u = a.clone();
                    u.extend_from_slice(b);
                    out.push(u);
                }
            }
            Self::normal(out, self.truncated() || other.truncated())
        })
    }
    fn join(&self, other: &Self) -> Self {
        let _t = crate::probe::Timer::begin(crate::probe::Event::WeightJoin);
        if self == other {
            return *self;
        }
        Self::known(false, self, other, || {
            let all = self.sets().iter().chain(other.sets()).cloned().collect();
            Self::normal(all, self.truncated() || other.truncated())
        })
    }
    fn cost_cmp(&self, other: &Self) -> Ordering {
        if self.0.address() == other.0.address() {
            return Ordering::Equal;
        }
        match (self.sets().first(), other.sets().first()) {
            (None, None) => Ordering::Equal,
            (None, Some(_)) => Ordering::Greater,
            (Some(_), None) => Ordering::Less,
            (Some(a), Some(b)) => by_cost(a, b),
        }
    }
    fn cheapest(&self) -> &[Guess] {
        self.sets().first().map(|v| v.as_slice()).unwrap_or(&[])
    }
    fn all_sets(&self) -> Vec<Vec<Guess>> {
        self.sets().to_vec()
    }
    fn some_set(&self, test: &mut dyn FnMut(&[Guess]) -> bool) -> bool {
        self.sets().iter().any(|s| test(s))
    }
    fn sets_count(&self) -> usize {
        self.sets().len()
    }
    fn is_truncated(&self) -> bool {
        self.truncated()
    }
    fn number(&self) -> usize {
        self.0.address()
    }
}
