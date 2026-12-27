//! The derivations of a run with several threads.
//!
//! Each thread puts the derivations of its results here at once, so that the
//! other threads can use the results. Equal derivations are one, as in the
//! arena of one thread. The run counts a derivation when it takes a result
//! that needs it. What only a result that nobody took needs stays here, and
//! does not count.

use super::{Deriv, DerivId, FREE};
use crate::algebra::Fast;
use std::collections::HashSet;
use std::hash::BuildHasher;
use std::sync::atomic::{AtomicU32, Ordering::Relaxed};
use std::sync::{Arc, Mutex, OnceLock};

/// The derivations of one part, as a power of two.
const PART: u32 = 16;
/// The tables that find equal derivations, as a power of two: two threads
/// seldom need the same one at the same time.
const TABLES: u32 = 8;

/// A thread keeps a set for so many derivations for its next component.
const MOST_KEPT: usize = 1 << 14;

type Part = Box<[OnceLock<Deriv>]>;

/// It only grows, and a derivation stays where it is: a reader needs no lock.
pub(super) struct SharedArena {
    parts: Box<[OnceLock<Part>]>,
    len: AtomicU32,
    tables: Box<[Mutex<Table>]>,
}

/// The numbers of the derivations, each at the first free place from the one
/// that its hash names. The size is a power of two.
#[derive(Default)]
struct Table {
    places: Vec<u32>,
    len: usize,
}

impl Default for SharedArena {
    fn default() -> Self {
        SharedArena {
            parts: (0..1usize << (32 - PART))
                .map(|_| OnceLock::new())
                .collect(),
            len: AtomicU32::new(0),
            tables: (0..1 << TABLES).map(|_| Mutex::default()).collect(),
        }
    }
}

fn hash(d: &Deriv) -> u64 {
    Fast::default().hash_one(d)
}

impl SharedArena {
    pub fn get(&self, id: DerivId) -> &Deriv {
        let part = self.parts[(id.0 >> PART) as usize].get();
        let d = part.and_then(|p| p[id.0 as usize % (1 << PART)].get());
        d.expect("a derivation of the run")
    }

    /// The number of the derivation, and if no other result had it.
    fn put(&self, new: Deriv) -> (DerivId, bool) {
        let hash = hash(&new);
        // the low bits choose the place in the table
        let table = &self.tables[(hash >> (64 - TABLES)) as usize];
        let mut table = table.lock().expect("the table of the derivations");
        if table.places.len() <= 2 * table.len {
            self.grow(&mut table);
        }
        let last = table.places.len() - 1;
        let mut at = hash as usize & last;
        while table.places[at] != FREE {
            let old = DerivId(table.places[at]);
            if *self.get(old) == new {
                return (old, false);
            }
            at = (at + 1) & last;
        }
        let id = self.len.fetch_add(1, Relaxed);
        assert!(id < FREE, "too many derivations");
        let part = self.parts[(id >> PART) as usize]
            .get_or_init(|| (0..1 << PART).map(|_| OnceLock::new()).collect());
        let empty = part[id as usize % (1 << PART)].set(new).is_ok();
        debug_assert!(empty);
        table.places[at] = id;
        table.len += 1;
        (DerivId(id), true)
    }

    fn grow(&self, table: &mut Table) {
        let size = (2 * table.places.len()).max(1 << 6);
        let old = std::mem::replace(&mut table.places, vec![FREE; size]);
        for id in old.into_iter().filter(|id| *id != FREE) {
            let mut at = hash(self.get(DerivId(id))) as usize & (size - 1);
            while table.places[at] != FREE {
                at = (at + 1) & (size - 1);
            }
            table.places[at] = id;
        }
    }
}

/// The derivations that the solve of a component needs.
#[derive(Default)]
pub(super) struct Needs {
    /// Each one once, in the order of the solve.
    all: Vec<DerivId>,
    /// So many of them are new for all threads.
    new: usize,
    /// The solve needed one of them again after the last new one.
    again: bool,
}

impl Needs {
    /// The memory of the list, and of the derivations that are new.
    pub fn memory(&self) -> (usize, usize) {
        use std::mem::size_of;
        (
            self.all.capacity() * size_of::<DerivId>(),
            self.new * size_of::<OnceLock<Deriv>>(),
        )
    }
}

/// The arena of one thread: the derivations of all threads, and which of them
/// this one needs.
pub(super) struct Linked {
    all: Arc<SharedArena>,
    of: Of,
}

enum Of {
    Component(Needs, HashSet<DerivId, Fast>),
    Run(Taken),
}

/// The derivations of the results that the run has.
#[derive(Default)]
struct Taken {
    has: Vec<bool>,
    len: usize,
    /// How many there were when the last one was made or found.
    before_last: Option<usize>,
}

impl Taken {
    /// Is the derivation new for the run?
    fn take(&mut self, id: DerivId) -> bool {
        let i = id.0 as usize;
        if self.has.len() <= i {
            self.has.resize((i + 1).next_power_of_two(), false);
        }
        self.before_last = Some(self.len);
        let new = !std::mem::replace(&mut self.has[i], true);
        if new {
            self.len += 1;
            crate::probe::count(crate::probe::Event::DerivAlloc);
        }
        new
    }
}

impl Linked {
    /// The arena of a thread that solves components.
    pub fn of_component(all: Arc<SharedArena>) -> Linked {
        Linked {
            all,
            of: Of::Component(Needs::default(), HashSet::default()),
        }
    }

    /// The arena of the run.
    pub fn of_run(all: Arc<SharedArena>) -> Linked {
        Linked {
            all,
            of: Of::Run(Taken::default()),
        }
    }

    pub fn all(&self) -> &Arc<SharedArena> {
        &self.all
    }

    pub fn get(&self, id: DerivId) -> &Deriv {
        self.all.get(id)
    }

    pub fn alloc(&mut self, new: Deriv) -> DerivId {
        let (id, is_new) = self.all.put(new);
        match &mut self.of {
            Of::Component(needs, seen) => {
                needs.new += is_new as usize;
                needs.again = !seen.insert(id);
                if !needs.again {
                    needs.all.push(id);
                }
            }
            Of::Run(taken) => {
                taken.take(id);
            }
        }
        id
    }

    /// What the component needed. The next component starts.
    pub fn end_component(&mut self) -> Needs {
        match &mut self.of {
            Of::Component(needs, seen) => {
                if seen.capacity() > MOST_KEPT {
                    *seen = HashSet::default();
                }
                seen.clear();
                std::mem::take(needs)
            }
            Of::Run(_) => Needs::default(),
        }
    }

    /// The run takes the result of a component.
    pub fn take(&mut self, needs: &Needs) {
        let Of::Run(taken) = &mut self.of else { return };
        needs.all.iter().for_each(|id| {
            taken.take(*id);
        });
        if needs.again {
            taken.before_last = Some(taken.len);
        }
    }

    /// The derivations that the run has.
    pub fn len(&self) -> usize {
        match &self.of {
            Of::Component(needs, _) => needs.all.len(),
            Of::Run(taken) => taken.len,
        }
    }

    /// The places that the lists of one thread would have for them: the
    /// derivations, and the table that finds them.
    pub fn places(&self) -> (usize, usize) {
        let Of::Run(Taken {
            len,
            before_last: Some(before),
            ..
        }) = &self.of
        else {
            return (0, 0);
        };
        let mut table = super::FIRST_INDEX;
        while table <= 2 * before {
            table *= 2;
        }
        (len.next_power_of_two().max(4), table)
    }
}

#[cfg(test)]
mod tests {
    use super::super::How;
    use super::*;
    use crate::algebra::Port;

    fn seed(i: u32, prev: DerivId) -> Deriv {
        Deriv {
            how: How::Seed(Port::Param(i)),
            prev,
        }
    }

    #[test]
    fn equal_derivations_of_many_threads_are_one() {
        let all = Arc::new(SharedArena::default());
        let of = |first: u32| {
            let mut arena = Linked::of_component(Arc::clone(&all));
            let mut prev = DerivId::NONE;
            let chain: Vec<DerivId> = (first..first + 200_000)
                .map(|i| {
                    prev = arena.alloc(seed(i % 1000, prev));
                    prev
                })
                .collect();
            (chain, arena.end_component())
        };
        let made: Vec<_> = std::thread::scope(|s| {
            let threads: Vec<_> = [0, 0, 1, 1].map(|first| s.spawn(move || of(first))).into();
            threads.into_iter().map(|t| t.join().unwrap()).collect()
        });
        assert_eq!(made[0].0, made[1].0);
        assert_eq!(made[2].0, made[3].0);
        assert_ne!(made[0].0, made[2].0);
        for (first, (chain, _)) in [0, 0, 1, 1].into_iter().zip(&made) {
            for (i, id) in chain.iter().enumerate() {
                let prev = if i == 0 { DerivId::NONE } else { chain[i - 1] };
                assert_eq!(*all.get(*id), seed((first + i as u32) % 1000, prev));
            }
        }
        // the run counts each derivation once, and only those that it took
        let mut run = Linked::of_run(Arc::clone(&all));
        assert_eq!((run.len(), run.places()), (0, (0, 0)));
        run.take(&made[0].1);
        run.take(&made[1].1);
        assert_eq!((run.len(), run.places()), (200_000, (1 << 18, 1 << 19)));
        run.take(&made[2].1);
        assert_eq!(run.len(), 400_000);
        assert_eq!(all.len.load(Relaxed), 400_000);
    }

    /// The sizes are those of the arena of one thread, for each number of
    /// derivations and with or without a last one that it had already.
    #[test]
    fn the_places_are_those_of_one_thread() {
        let all = Arc::new(SharedArena::default());
        let mut one = super::super::Arena::default();
        let mut run = Linked::of_run(Arc::clone(&all));
        for i in 0..3000 {
            for again in [false, true] {
                let mut component = Linked::of_component(Arc::clone(&all));
                for i in [i, i].into_iter().take(1 + again as usize) {
                    component.alloc(seed(i, DerivId::NONE));
                    one.alloc(How::Seed(Port::Param(i)), DerivId::NONE);
                }
                run.take(&component.end_component());
                assert_eq!(
                    (run.len(), run.places()),
                    (one.len(), one.places()),
                    "{i} {again}"
                );
            }
        }
    }
}
