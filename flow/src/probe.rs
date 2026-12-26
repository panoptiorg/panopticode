//! The measurement probes of a run: exact counters and sampled timers.
//!
//! Each event is counted on every occurrence. Its time is measured only on
//! every 64th occurrence, so the cost of the measurement stays small. The
//! sampled nanoseconds cover one of 64 events; the estimate for the total is
//! the sampled time times 64. The stats file carries both the count and the
//! sampled nanoseconds of each event.
//!
//! Each thread counts for itself, because a counter that many threads write
//! is slow. The solver takes what a worker counted and adds it to its own
//! counters (see `Counts`).

use std::cell::Cell;
use std::time::Instant;

/// The events that the probes measure. The names go to the stats file.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Event {
    /// A constraint was applied: a step row (also an export or sink row).
    ApplyStep,
    /// A constraint was applied: the rows of a callee with a body.
    ApplyCallBody,
    /// A constraint was applied: catalog rows of a callee without a body.
    ApplyCallModel,
    /// A constraint was applied: the typed default of a callee without a
    /// body and without a catalog row.
    ApplyCallDefault,
    /// A constraint was applied: a call of a function value.
    ApplyFuncValue,
    /// A row composition (`compose_traced`) in the local solve.
    Compose,
    /// A row insert that took a new key.
    InsertNewKey,
    /// A row insert that joined into a row under the same key.
    InsertJoined,
    /// A row insert that was not better than the row under the same key.
    InsertRejected,
    /// A weight product (`Weight::times`).
    WeightTimes,
    /// A row join (`join_groups`, the "either holds" of two rows).
    WeightJoin,
    /// A derivation allocation (`Arena::alloc` that made a new one).
    DerivAlloc,
    /// A work item pushed on the heap.
    HeapPush,
    /// A work item popped from the heap.
    HeapPop,
    /// A path operation that allocates (`Path::concat`).
    PathConcat,
    /// A check of the memory limit (`getrusage`).
    MemoryCheck,
    /// A fair-share victim scan (the pair walk and the worst-key search).
    FairShare,
}

pub const N_EVENTS: usize = 17;

pub const NAMES: [(&str, Event); N_EVENTS] = [
    ("apply_step", Event::ApplyStep),
    ("apply_call_body", Event::ApplyCallBody),
    ("apply_call_model", Event::ApplyCallModel),
    ("apply_call_default", Event::ApplyCallDefault),
    ("apply_func_value", Event::ApplyFuncValue),
    ("compose", Event::Compose),
    ("insert_new_key", Event::InsertNewKey),
    ("insert_joined", Event::InsertJoined),
    ("insert_rejected", Event::InsertRejected),
    ("weight_times", Event::WeightTimes),
    ("weight_join", Event::WeightJoin),
    ("deriv_alloc", Event::DerivAlloc),
    ("heap_push", Event::HeapPush),
    ("heap_pop", Event::HeapPop),
    ("path_concat", Event::PathConcat),
    ("memory_check", Event::MemoryCheck),
    ("fair_share", Event::FairShare),
];

const SAMPLE_EVERY: u64 = 64;

/// Counters without a timer.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Tally {
    /// Catalog lookups that matched through the generic (stripped) name.
    GenericHits,
    /// The patterns of catalog rows that were tested, and that matched.
    PatternTests,
    PatternHits,
    /// Guess sets that became one `Guess::Many`.
    CollapsedSets,
    /// Weights that dropped guess sets, and the sets that they dropped.
    WeightCuts,
    WeightSetsDropped,
    /// Reads of a named part that a map value did not match.
    NamedPartRefused,
}

const N_TALLIES: usize = 7;

struct Slots {
    counts: [Cell<u64>; N_EVENTS],
    ns: [Cell<u64>; N_EVENTS],
    tallies: [Cell<u64>; N_TALLIES],
    /// The largest number of guess sets that one weight got.
    most_sets: Cell<u64>,
}

thread_local! {
    static SLOTS: Slots = const {
        const Z: Cell<u64> = Cell::new(0);
        Slots { counts: [Z; N_EVENTS], ns: [Z; N_EVENTS], tallies: [Z; N_TALLIES], most_sets: Z }
    };
}

#[inline]
fn add(to: &Cell<u64>, n: u64) -> u64 {
    let new = to.get() + n;
    to.set(new);
    new
}

/// The counters of a thread.
#[derive(Clone, Debug)]
pub struct Counts {
    counts: [u64; N_EVENTS],
    ns: [u64; N_EVENTS],
    tallies: [u64; N_TALLIES],
    most_sets: u64,
}

impl Counts {
    /// The counters of this thread.
    pub fn now() -> Counts {
        SLOTS.with(|s| {
            let get = |i: &Cell<u64>| i.get();
            Counts {
                counts: s.counts.each_ref().map(get),
                ns: s.ns.each_ref().map(get),
                tallies: s.tallies.each_ref().map(get),
                most_sets: s.most_sets.get(),
            }
        })
    }

    /// The counters before a piece of work. The largest number starts again
    /// at 0.
    pub fn start() -> Counts {
        SLOTS.with(|s| s.most_sets.set(0));
        Counts::now()
    }

    /// What this thread counted after this start.
    pub fn since(self) -> Counts {
        let mut now = Counts::now();
        let less =
            |now: &mut [u64], old: &[u64]| now.iter_mut().zip(old).for_each(|(n, o)| *n -= o);
        less(&mut now.counts, &self.counts);
        less(&mut now.ns, &self.ns);
        less(&mut now.tallies, &self.tallies);
        now
    }

    /// Adds these counts to the counters of this thread.
    pub fn add(&self) {
        SLOTS.with(|s| {
            let more = |to: &[Cell<u64>], n: &[u64]| {
                to.iter().zip(n).for_each(|(to, n)| to.set(to.get() + n))
            };
            more(&s.counts, &self.counts);
            more(&s.ns, &self.ns);
            more(&s.tallies, &self.tallies);
        });
        most_sets(self.most_sets);
    }
}

/// Count `n` more.
#[inline]
pub fn tally(of: Tally, n: u64) {
    SLOTS.with(|s| add(&s.tallies[of as usize], n));
}

pub fn tally_of(of: Tally) -> u64 {
    SLOTS.with(|s| s.tallies[of as usize].get())
}

/// One weight got `n` guess sets.
pub fn most_sets(n: u64) {
    SLOTS.with(|s| s.most_sets.set(s.most_sets.get().max(n)));
}

pub fn most_sets_so_far() -> u64 {
    SLOTS.with(|s| s.most_sets.get())
}

/// A timer of one event: made before the event, dropped after. The time is
/// taken only when this occurrence is one of the sampled ones, and it is
/// taken when the timer goes out of scope — at an explicit `end`, at an
/// early `return`, or at the end of the block. A site that only binds the
/// timer (`let _t = Timer::begin(..)`) measures too.
pub struct Timer {
    event: usize,
    t0: Option<Instant>,
}

impl Timer {
    /// Start the timer of `event` and count one occurrence.
    #[inline]
    pub fn begin(event: Event) -> Timer {
        let i = event as usize;
        let n = SLOTS.with(|s| add(&s.counts[i], 1));
        let t0 = if n.is_multiple_of(SAMPLE_EVERY) {
            Some(Instant::now())
        } else {
            None
        };
        Timer { event: i, t0 }
    }
    /// Stop the timer here. The measurement happens in the drop; `end`
    /// only names the place.
    #[inline]
    pub fn end(self) {}
}

impl Drop for Timer {
    #[inline]
    fn drop(&mut self) {
        if let Some(t0) = self.t0.take() {
            let dt = t0.elapsed().as_nanos() as u64;
            SLOTS.with(|s| add(&s.ns[self.event], dt));
        }
    }
}

/// Count one occurrence of `event` without a timer.
#[inline]
pub fn count(event: Event) {
    SLOTS.with(|s| add(&s.counts[event as usize], 1));
}

/// The exact count of `event` so far, in this thread.
#[inline]
pub fn count_of(event: Event) -> u64 {
    SLOTS.with(|s| s.counts[event as usize].get())
}

/// Count one occurrence of `event` and add `ns` to its measured time.
pub fn add_ns(event: Event, ns: u64) {
    let i = event as usize;
    SLOTS.with(|s| {
        add(&s.counts[i], 1);
        add(&s.ns[i], ns);
    });
}

/// The events as (name, count, sampled ns).
pub fn snapshot() -> Vec<(&'static str, u64, u64)> {
    let of = |(name, e): &(&'static str, Event)| {
        let i = *e as usize;
        SLOTS.with(|s| (*name, s.counts[i].get(), s.ns[i].get()))
    };
    NAMES.iter().map(of).collect()
}

/// The sampled timers nest: a timer of `compose` runs inside a timer of one
/// of the apply events, and so on. This table says, per event, which other
/// events its timer sits inside ("-" = none), so that nobody adds the times
/// of nested events twice. An event can also run outside any timer of the
/// solve loop (setup, the findings walk); those places carry no timer, so
/// their share of the event is not measured.
pub fn nested_in(event: Event) -> &'static str {
    match event {
        Event::ApplyStep
        | Event::ApplyCallBody
        | Event::ApplyCallModel
        | Event::ApplyCallDefault
        | Event::ApplyFuncValue
        | Event::HeapPop
        | Event::FairShare => "-",
        Event::Compose => "apply_step, apply_call_body, apply_call_model, apply_call_default",
        Event::InsertNewKey | Event::InsertJoined | Event::InsertRejected | Event::HeapPush => {
            "apply_step, apply_call_body, apply_call_model, apply_call_default, apply_func_value"
        }
        Event::WeightTimes | Event::WeightJoin | Event::PathConcat => {
            "compose (which itself nests in the apply_* timers)"
        }
        Event::DerivAlloc => "the apply_* timers (work loop) and setup, which carries no timer",
        Event::MemoryCheck => "the apply_* timers (work loop); the findings walk carries no timer",
    }
}
