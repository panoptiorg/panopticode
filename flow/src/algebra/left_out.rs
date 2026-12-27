//! The sets of places that paths leave out (see `Path`).
//!
//! A path holds the number of its set. Two paths that differ only in their
//! sets are in the order of the sets: the order in which the run asked for
//! each set the first time. One thread gives out the numbers in this order.
//!
//! When several threads solve, a number says nothing about the order: two
//! solves find new sets at the same time. So each solve notes the new sets
//! that it asks for, and `accept` puts them in order when the run takes its
//! result. The results are taken in the order of a run with one thread, so the
//! order of the sets is the same. A solve that compares two sets before their
//! order is known takes what the other threads found so far, and notes it too:
//! `accept` tells if it was wrong.
//!
//! A run has a limited number of sets; after the last one a path leaves out
//! nothing more. Only the sets of results that the run took count, so a solve
//! that is ahead of the run notes also if it got the set.

use super::content::{longest, looping, set_longest, set_looping, Path, LAST_SET};
use std::cell::RefCell;
use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::rc::Rc;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering::*};
use std::sync::{Arc, Mutex, OnceLock};

/// What a printing function shows of the objects that it gets (see
/// `prints.rs`).
#[derive(Clone, Debug, Default)]
pub struct Printer {
    /// The fields that the printer handles in its own way, and if it shows
    /// them. A field that is not here is printed as it is.
    pub fields: BTreeMap<u32, bool>,
    /// The printer, as an index, for a value in a field that is printed as it
    /// is. None: this value is printed as it is too.
    pub below: Option<u8>,
    /// The same for the fields that hold a part of the object without a name
    /// of its own: the printer shows the fields of the part.
    pub below_part: BTreeMap<u32, u8>,
    pub elements: Elements,
}

/// What a printer does with the values in a list or a map.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum Elements {
    /// The same as with any other value.
    #[default]
    Same,
    /// It prints them as they are.
    Shown,
    /// This printer, as an index, tells it.
    By(u8),
}

/// What a path leaves out: places, and what a printer does not show. The
/// number of a printer is its index plus one.
#[derive(Clone, Debug, Default, Eq, Hash, PartialEq)]
pub(super) struct Without {
    pub places: BTreeSet<Path>,
    pub printer: u8,
}

/// The sets that a run can have.
const MOST: u32 = u16::MAX as u32;
/// A thread that solves with others loads the sets that it needs. When they
/// have more places than this, it starts again without any.
const LOADED: usize = 1 << 18;

/// The sets of a thread. The number of a set is its index plus one.
struct LeftOut {
    /// None: a set of another thread that this one did not need yet, or one
    /// that the run does not have.
    sets: Vec<Option<Rc<Without>>>,
    numbers: HashMap<Rc<Without>, u32>,
    /// How many places they have, with one more for each set.
    loaded: usize,
    printers: Vec<Printer>,
    /// The places of the sets in their order, from 1; 0: the run does not have
    /// it. An empty list: the numbers are the places.
    places: Vec<u32>,
    placed: u32,
    most: u32,
    /// Of a thread that solves together with others.
    solve: Option<Solve>,
}

impl Default for LeftOut {
    fn default() -> Self {
        LeftOut {
            sets: Vec::new(),
            numbers: HashMap::new(),
            loaded: 0,
            printers: Vec::new(),
            places: Vec::new(),
            placed: 0,
            most: MOST,
            solve: None,
        }
    }
}

thread_local! {
    static LEFT_OUT: RefCell<LeftOut> = RefCell::default();
}

/// A run of this thread can have so many sets. For tests: it comes before the
/// first set.
pub fn set_most(sets: u32) {
    LEFT_OUT.with(|l| l.borrow_mut().most = sets);
}

pub(super) fn get(number: u32) -> Rc<Without> {
    LEFT_OUT.with(|l| l.borrow_mut().get(number))
}

/// The number of the set. 0: the run has no room for it.
pub(super) fn number(set: Without) -> u32 {
    LEFT_OUT.with(|l| l.borrow_mut().number(set))
}

pub(super) fn with_printers<T>(ask: impl FnOnce(&[Printer]) -> T) -> T {
    LEFT_OUT.with(|l| ask(&l.borrow().printers))
}

pub(super) fn set_printers(printers: Vec<Printer>) {
    LEFT_OUT.with(|l| l.borrow_mut().printers = printers);
}

/// The order of two sets, by their numbers. No set comes first.
pub(super) fn order(a: u32, b: u32) -> Ordering {
    if a == b || a == 0 || b == 0 {
        return a.cmp(&b);
    }
    LEFT_OUT.with(|l| {
        let l = &mut *l.borrow_mut();
        match &mut l.solve {
            Some(s) => s.order(a, b),
            None if l.places.is_empty() => a.cmp(&b),
            None => l.places[a as usize - 1].cmp(&l.places[b as usize - 1]),
        }
    })
}

impl LeftOut {
    fn get(&mut self, number: u32) -> Rc<Without> {
        let i = number as usize - 1;
        if let Some(Some(set)) = self.sets.get(i) {
            return Rc::clone(set);
        }
        let shared = &self.solve.as_ref().expect("a set of this thread").shared;
        let set = Rc::new((*shared.lock().sets[i]).clone());
        self.keep(number, &set);
        set
    }

    fn keep(&mut self, number: u32, set: &Rc<Without>) {
        let i = number as usize - 1;
        self.sets.resize(self.sets.len().max(i + 1), None);
        self.sets[i] = Some(Rc::clone(set));
        self.numbers.insert(Rc::clone(set), number);
        self.loaded += 1 + set.places.len();
    }

    fn number(&mut self, set: Without) -> u32 {
        if set == Without::default() {
            return 0;
        }
        let known = self.numbers.get(&set).copied();
        if let Some(solve) = &mut self.solve {
            let Some(n) = known.or_else(|| solve.shared.number(&set)) else {
                return 0;
            };
            let has = solve.ask(n);
            if known.is_none() {
                self.keep(n, &Rc::new(set));
            }
            return if has { n } else { 0 };
        }
        let only_one = self.places.is_empty();
        let n = match known {
            Some(n) => n,
            None if only_one && self.sets.len() == self.most as usize => return 0,
            None if !only_one && self.placed == self.most => return 0,
            None => {
                let n = self.sets.len() as u32 + 1;
                self.keep(n, &Rc::new(set));
                n
            }
        };
        if only_one || self.put_last(n) {
            n
        } else {
            0
        }
    }

    /// The set gets the next place, if it has none. No: the run has no room for
    /// it.
    fn put_last(&mut self, number: u32) -> bool {
        let i = number as usize - 1;
        self.places.resize(self.places.len().max(i + 1), 0);
        if self.places[i] == 0 && self.placed < self.most {
            self.placed += 1;
            self.places[i] = self.placed;
        }
        self.places[i] > 0
    }

    fn place(&self, number: u32) -> u32 {
        self.places.get(number as usize - 1).copied().unwrap_or(0)
    }
}

/// The places above this one are not final: the component that asked first,
/// plus one, and in the lower half its how many-th new set this is.
const FINAL: u64 = u32::MAX as u64;

/// The places of the sets are in parts of this size, as a power of two.
const PART: u32 = 16;
type Part = Box<[AtomicU64]>;

/// The sets of threads that solve together.
pub struct SharedSets {
    all: Mutex<AllSets>,
    /// Where each set comes in the order, as far as it is known.
    places: Box<[OnceLock<Part>]>,
    /// How many sets the run has, and how many it can have.
    placed: AtomicU32,
    most: u32,
    printers: Vec<Printer>,
    longest: usize,
    looping: Arc<[u64]>,
}

struct AllSets {
    sets: Vec<Arc<Without>>,
    numbers: HashMap<Arc<Without>, u32>,
}

impl SharedSets {
    /// The sets of this thread, for threads that join it.
    pub fn of_this_thread() -> SharedSets {
        LEFT_OUT.with(|l| {
            let l = &mut *l.borrow_mut();
            if l.places.is_empty() {
                l.placed = l.sets.len() as u32;
                l.places = (1..=l.placed).collect();
            }
            let nothing = Arc::new(Without::default());
            let set = |s: &Option<Rc<Without>>| {
                s.as_deref()
                    .map_or(Arc::clone(&nothing), |s| Arc::new(s.clone()))
            };
            let sets: Vec<Arc<Without>> = l.sets.iter().map(set).collect();
            let numbers = sets
                .iter()
                .cloned()
                .zip(1..)
                .filter(|(_, n)| l.place(*n) > 0)
                .collect();
            let shared = SharedSets {
                all: Mutex::new(AllSets { sets, numbers }),
                places: (0..=LAST_SET >> PART).map(|_| OnceLock::new()).collect(),
                placed: AtomicU32::new(l.placed),
                most: l.most,
                printers: l.printers.clone(),
                longest: longest(),
                looping: looping(),
            };
            for (place, n) in l.places.iter().zip(1..).filter(|(p, _)| **p > 0) {
                shared.place(n).store(*place as u64, Relaxed);
            }
            shared
        })
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, AllSets> {
        self.all.lock().expect("the sets of left out places")
    }

    fn place(&self, number: u32) -> &AtomicU64 {
        let i = number - 1;
        let part = || (0..1 << PART).map(|_| AtomicU64::new(u64::MAX)).collect();
        &self.places[(i >> PART) as usize].get_or_init(part)[i as usize % (1 << PART)]
    }

    /// None: it is a new one, and the run has no room for it.
    fn number(&self, set: &Without) -> Option<u32> {
        let is_full = self.placed.load(Acquire) == self.most;
        let mut all = self.lock();
        let known = all.numbers.get(set).copied();
        if known.is_some() || is_full {
            return known;
        }
        let set = Arc::new(set.clone());
        all.sets.push(Arc::clone(&set));
        let n = all.sets.len() as u32;
        assert!(n <= LAST_SET, "too many sets of left out places");
        all.numbers.insert(set, n);
        Some(n)
    }

    /// This thread solves with the shared sets from now on.
    pub fn join(self: &Arc<Self>) {
        set_longest(self.longest);
        set_looping(Arc::clone(&self.looping));
        let new = LeftOut {
            printers: self.printers.clone(),
            solve: Some(Solve::new(self)),
            ..LeftOut::default()
        };
        LEFT_OUT.with(|l| *l.borrow_mut() = new);
    }

    /// This thread does not solve any more.
    pub fn forget() {
        LEFT_OUT.with(|l| *l.borrow_mut() = LeftOut::default());
    }

    /// The other threads are done: this thread has the sets of the run again.
    pub fn leave(&self) {
        LEFT_OUT.with(|l| {
            let l = &mut *l.borrow_mut();
            let all = self.lock();
            l.places.resize(all.sets.len(), 0);
            l.sets.resize(all.sets.len(), None);
            for (set, i) in all.sets.iter().zip(0..) {
                if l.places[i] > 0 && l.sets[i].is_none() {
                    l.keep(i as u32 + 1, &Rc::new((**set).clone()));
                }
            }
        })
    }

    /// The run takes the result of a solve: its new sets are the next ones in
    /// the order. If one thread sees other sets here, or another order of two
    /// sets, the run cannot take it.
    pub fn accept(&self, notes: &Notes) -> Result<(), Wrong> {
        LEFT_OUT.with(|l| {
            let l = &mut *l.borrow_mut();
            let before = l.placed;
            let mut new = Vec::new();
            let mut got = |(n, has): &(u32, bool)| {
                let old = l.place(*n) > 0;
                let gets = l.put_last(*n);
                if gets && !old {
                    new.push(*n);
                }
                gets == *has
            };
            let sets = notes.asked.iter().all(&mut got);
            let right = |(a, b): &(u32, u32)| (1..l.place(*b)).contains(&l.place(*a));
            let wrong = match notes.pairs.iter().all(right) {
                _ if !sets => Some(Wrong::Room),
                false => Some(Wrong::Order),
                true => None,
            };
            if let Some(wrong) = wrong {
                new.iter().for_each(|n| l.places[*n as usize - 1] = 0);
                l.placed = before;
                return Err(wrong);
            }
            new.iter()
                .for_each(|n| self.place(*n).store(l.place(*n) as u64, Relaxed));
            self.placed.store(l.placed, Release);
            Ok(())
        })
    }
}

/// Why the run cannot take a result.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Wrong {
    /// The solve got a set for which the run has no room.
    Room,
    /// It compared two sets in another order.
    Order,
}

/// What a solve did with new sets.
#[derive(Debug, Default)]
pub struct Notes {
    /// The sets that it asked for, each at its first time, and if it got them.
    asked: Vec<(u32, bool)>,
    /// The sets that it compared before their order was final: the first one
    /// came before the second one.
    pairs: Vec<(u32, u32)>,
}

impl Notes {
    /// The other threads can see now which new sets the component has.
    pub fn tell(&self, shared: &SharedSets, component: usize) {
        for ((n, _), i) in self.asked.iter().zip(1..).filter(|((_, has), _)| *has) {
            shared
                .place(*n)
                .fetch_min(asked_at(component as u64 + 1, i), Relaxed);
        }
    }

    /// The memory of the notes, in bytes.
    pub fn size(&self) -> usize {
        8 * (self.asked.capacity() + self.pairs.capacity())
    }
}

fn asked_at(component: u64, i: u32) -> u64 {
    component << 32 | i as u64
}

/// The solve of a thread that solves together with others.
struct Solve {
    shared: Arc<SharedSets>,
    /// The component plus one.
    component: u64,
    /// All components before this one are taken: the places of their sets are
    /// final, and what other threads say about other sets does not count.
    first: bool,
    /// For each set how many new ones this solve asked for up to it; 0: it did
    /// not ask for it.
    asked: Vec<u32>,
    /// How many of them it got.
    got: u32,
    /// The place of each set that this solve compared: it stays the same up to
    /// the end of the solve.
    fixed: Vec<u64>,
    compared: Vec<u32>,
    /// Some of the last pairs, to note a pair only once.
    recent: [(u32, u32); 64],
    /// With so many pairs the equal ones go.
    many: usize,
    notes: Notes,
}

impl Solve {
    fn new(shared: &Arc<SharedSets>) -> Solve {
        Solve {
            shared: Arc::clone(shared),
            component: 0,
            first: false,
            asked: Vec::new(),
            got: 0,
            fixed: Vec::new(),
            compared: Vec::new(),
            recent: [(0, 0); 64],
            many: 0,
            notes: Notes::default(),
        }
    }

    /// The notes, and nothing more of this solve stays.
    fn end(&mut self) -> Notes {
        let mut notes = std::mem::take(&mut self.notes);
        notes
            .asked
            .iter()
            .for_each(|(n, _)| self.asked[*n as usize - 1] = 0);
        self.compared
            .drain(..)
            .for_each(|n| self.fixed[n as usize - 1] = 0);
        (self.got, self.recent) = (0, [(0, 0); 64]);
        notes.pairs.sort_unstable();
        notes.pairs.dedup();
        notes
    }

    /// Does the solve get the set?
    fn ask(&mut self, number: u32) -> bool {
        // all sets that it counts have their places
        let placed = self.shared.placed.load(Acquire);
        if self.shared.place(number).load(Relaxed) <= FINAL {
            return true;
        }
        let i = number as usize - 1;
        self.asked.resize(self.asked.len().max(i + 1), 0);
        if self.asked[i] == 0 {
            // the run can get more sets before it comes to this component
            let own = if self.first { self.got } else { 0 };
            let has = placed + own < self.shared.most;
            self.got += has as u32;
            self.notes.asked.push((number, has));
            self.asked[i] = self.notes.asked.len() as u32;
        }
        self.notes.asked[self.asked[i] as usize - 1].1
    }

    fn order(&mut self, a: u32, b: u32) -> Ordering {
        let (x, y) = ((self.place(a), a), (self.place(b), b));
        if x.0.max(y.0) > FINAL {
            let pair = if x < y { (a, b) } else { (b, a) };
            let last = &mut self.recent[(a ^ b) as usize % 64];
            if *last != pair {
                *last = pair;
                self.note(pair);
            }
        }
        x.cmp(&y)
    }

    fn note(&mut self, pair: (u32, u32)) {
        let pairs = &mut self.notes.pairs;
        pairs.push(pair);
        if pairs.len() > self.many.max(1 << 12) {
            pairs.sort_unstable();
            pairs.dedup();
            self.many = 2 * pairs.len();
        }
    }

    fn place(&mut self, number: u32) -> u64 {
        let i = number as usize - 1;
        self.fixed.resize(self.fixed.len().max(i + 1), 0);
        if self.fixed[i] == 0 {
            let known = self.shared.place(number).load(Relaxed);
            let own = self
                .asked
                .get(i)
                .filter(|at| **at > 0)
                .map_or(u64::MAX, |at| asked_at(self.component, *at));
            self.fixed[i] = match known {
                ..=FINAL => known,
                _ if self.first => own,
                _ => known.min(own),
            };
            self.compared.push(number);
        }
        self.fixed[i]
    }
}

/// This thread solves a component now. With `first` all components before it
/// are taken.
pub fn start_solve(component: usize, first: bool) {
    LEFT_OUT.with(|l| {
        let l = &mut *l.borrow_mut();
        let s = l.solve.as_mut().expect("a thread that solves with others");
        s.end(); // of a solve that did not come to its end
        (s.component, s.first, s.many) = (component as u64 + 1, first, 0);
        if l.loaded > LOADED {
            (l.sets, l.numbers, l.loaded) = (Vec::new(), HashMap::new(), 0);
        }
    })
}

/// The notes of the solve that ended.
pub fn end_solve() -> Notes {
    LEFT_OUT.with(|l| {
        l.borrow_mut()
            .solve
            .as_mut()
            .expect("a thread that solves with others")
            .end()
    })
}

#[cfg(test)]
mod tests {
    use super::super::content::Content;
    use super::*;
    use rand::rngs::StdRng;
    use rand::{Rng, SeedableRng};
    use std::sync::atomic::AtomicUsize;

    fn set(i: u32) -> Without {
        let printer = (i % 3) as u8;
        Without {
            places: BTreeSet::from([Path::of(&[Content::field(i)])]),
            printer,
        }
    }

    /// A component compares the sets that it asks for with each other, and with
    /// the sets of a component before it.
    struct Work {
        asks: Vec<u32>,
        below: Option<usize>,
    }

    fn random(seed: u64) -> Vec<Work> {
        let mut r = StdRng::seed_from_u64(seed);
        let sets = r.gen_range(4..60);
        let work = |c: usize| Work {
            asks: (0..r.gen_range(0..5))
                .map(|_| r.gen_range(0..sets))
                .collect(),
            below: (c > 0 && r.gen_bool(0.7)).then(|| r.gen_range(c.saturating_sub(6)..c)),
        };
        (0..60).map(work).collect()
    }

    type Result = (Vec<u32>, Vec<Ordering>);

    /// The numbers of the sets that the component has, and what it sees.
    fn work(w: &Work, below: Vec<u32>) -> Result {
        let mut has = below;
        let mut seen = Vec::new();
        for i in &w.asks {
            let n = number(set(*i));
            assert!(n == 0 || *get(n) == set(*i));
            seen.extend(has.iter().map(|m| order(*m, n)));
            has.push(n);
        }
        seen.extend(has.windows(2).map(|two| order(two[0], two[1])));
        (has, seen)
    }

    /// Threads work at the same time, and the run takes their notes in the
    /// order of the components. A component that saw another order works again.
    fn with_threads(all: &[Work], again: &mut usize) -> Vec<Vec<Ordering>> {
        let shared = Arc::new(SharedSets::of_this_thread());
        let results: Vec<Mutex<Option<(Result, Notes)>>> =
            all.iter().map(|_| Mutex::default()).collect();
        let (next, taken) = (AtomicUsize::new(0), AtomicUsize::new(0));
        let numbers = |c: usize| loop {
            if let Some((r, _)) = &*results[c].lock().unwrap() {
                return r.0.clone();
            }
            std::thread::yield_now();
        };
        let solve = |c: usize| {
            let below = all[c].below.map(numbers).unwrap_or_default();
            start_solve(c, taken.load(Acquire) == c);
            let result = work(&all[c], below);
            let notes = end_solve();
            notes.tell(&shared, c);
            *results[c].lock().unwrap() = Some((result, notes));
        };
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    shared.join();
                    while let Some(c) = Some(next.fetch_add(1, SeqCst)).filter(|c| *c < all.len()) {
                        solve(c);
                    }
                });
            }
            let take = |c: usize| {
                numbers(c);
                // a component before it can have other numbers now
                let below = all[c].below.map(numbers).unwrap_or_default();
                let right = |r: &Option<(Result, Notes)>| {
                    let (result, notes) = r.as_ref().unwrap();
                    result.0.starts_with(&below) && shared.accept(notes).is_ok()
                };
                if !right(&results[c].lock().unwrap()) {
                    *again += 1;
                    let (shared, solve) = (&shared, &solve);
                    let alone = move || {
                        shared.join();
                        solve(c);
                    };
                    s.spawn(alone).join().unwrap();
                    assert!(
                        right(&results[c].lock().unwrap()),
                        "all before the component is known"
                    );
                }
                taken.store(c + 1, Release);
            };
            (0..all.len()).for_each(take);
        });
        shared.leave();
        // this thread has the sets again, in the same order
        let all: Vec<Result> = results
            .into_iter()
            .map(|r| r.into_inner().unwrap().unwrap().0)
            .collect();
        with_all_known(all)
    }

    /// What the components saw, and what the thread of the run sees at the end.
    fn with_all_known(all: Vec<Result>) -> Vec<Vec<Ordering>> {
        let has: Vec<u32> = all.iter().flat_map(|r| r.0.clone()).collect();
        let mut last: Vec<Ordering> = has.windows(2).map(|two| order(two[0], two[1])).collect();
        last.extend((0..70).map(|i| order(number(set(i)), 0)));
        all.into_iter().map(|r| r.1).chain([last]).collect()
    }

    fn with_one(all: &[Work]) -> Vec<Vec<Ordering>> {
        let mut done: Vec<Result> = Vec::new();
        for w in all {
            done.push(work(
                w,
                w.below.map(|c| done[c].0.clone()).unwrap_or_default(),
            ));
        }
        with_all_known(done)
    }

    #[test]
    fn each_component_sees_the_order_of_one_thread() {
        let mut again = 0;
        for seed in 0..1000 {
            let all = random(seed);
            let again = &mut again;
            // the last one has room for all sets
            let most = [0, 1, 5, 30, 100][seed as usize % 5];
            let one = || {
                set_most(most);
                with_one(&all)
            };
            let many = || {
                set_most(most);
                with_threads(&all, again)
            };
            std::thread::scope(|s| {
                let (one, many) = (s.spawn(one).join().unwrap(), s.spawn(many).join().unwrap());
                assert_eq!(one, many, "{seed}");
            });
        }
        assert!(again > 0, "no component saw a wrong order");
    }
}
