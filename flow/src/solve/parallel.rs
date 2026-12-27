//! Several threads solve, and the result is the one of a run with one thread.
//!
//! One thread solves the components one after the other, callees first. What
//! the solve of a component gives depends on the results of other functions
//! that it reads, on what the passes before found out about its own functions,
//! and on the order in which the run asked for sets of left out places (see
//! `left_out`).
//!
//! Here each thread takes a component whose callees are solved, and shows the
//! result to the other threads at once. The main thread takes the results in
//! the order of a run with one thread. It takes a result only when the solve
//! read what one thread reads at this point; if not, the component is solved
//! again, and now all components before it are taken. So the threads can only
//! lose time, and never change a result.
//!
//! A solve can find a callee that nobody knew before, for example through a
//! function value. When this callee is not solved yet, the solve stops, and
//! the component waits for it.
//!
//! Results that wait for the run and solves that go on at the same time need
//! memory that one thread does not need. Both have a limit (see `Memory`).
//! With too many results, only the component that the run waits for can start.
//! With too much memory in the solves, all but the first one wait.

use super::local::MEMORY_CHECK;
use super::places::{Found, Place, PlaceSeed};
use super::shared_arena::{Linked, Needs, SharedArena};
use super::*;
use crate::algebra::left_out::{self, SharedSets};
use crate::probe;
use std::cell::{OnceCell, RefCell};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering, Ordering::Relaxed};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The stack of a thread: a solve can go deep.
const STACK: usize = 64 << 20;
/// The memory for the records of results that wait until the run takes them, in
/// bytes.
const ROOM: usize = 1 << 30;
/// All solves together can have this much for each thread in any case, in
/// bytes. A program with small results can still have solves that need much.
const ROOM_OF_A_THREAD: usize = 512 << 20;
/// How often a thread that waits for memory looks again.
const LOOK: Duration = Duration::from_millis(3);
/// So many lines tell about components that the run did not take twice.
const LINES: u64 = 10;

/// What the threads did, in all passes.
#[derive(Copy, Clone, Debug, Default)]
pub struct ThreadCounts {
    /// The solves of a component that came to their end.
    pub solves: u64,
    /// The solves that stopped: they needed a result that was not there yet.
    pub stopped: u64,
    /// The results that the run did not take: all of them, and those that read
    /// a result that is solved again, that saw two sets of left out places in
    /// another order, and that got such a set without room for it.
    pub not_taken: u64,
    pub older: u64,
    pub order: u64,
    pub no_room: u64,
    /// The time in which a thread had no work, for all threads together. A part
    /// of it: there was work, but no memory for it.
    pub idle_ns: u64,
    pub held_ns: u64,
    /// The time in which a solve waited, because all of them together needed
    /// too much memory.
    pub paused_ns: u64,
    /// The most memory of the results that waited for the run, and of one
    /// solve, in bytes.
    pub most_waiting: u64,
    pub heaviest: u64,
    /// The time of the longest chain of components in which each one waits for
    /// the one before it. More threads cannot make the solve shorter than this.
    pub chain_ns: u64,
}

/// What a test does to the threads, to see that the run finds each wrong
/// result.
#[derive(Copy, Clone, Debug, Default)]
pub struct Disturb {
    /// A component does not wait for its callees, and its solve goes on
    /// without the results that are not there.
    pub hasty: bool,
    /// The threads stop at this component, and one thread goes on.
    pub stop_at: Option<usize>,
    /// The solve of this component fails in a thread that works with others.
    pub fail_at: Option<usize>,
    /// The run does not take the first results of this component, so many.
    pub refuse: Option<(usize, usize)>,
    /// There is never enough memory for a second solve, or for a result that
    /// waits.
    pub no_memory: bool,
    pub no_room: bool,
}

/// What a solve finds out about a function.
struct OfFunction<W> {
    summary: Option<Summary<W>>,
    open: OpenSignatures,
    /// Is the summary another one than before the pass?
    changed: bool,
    found: Option<Found>,
    asked: BTreeSet<(u32, Path)>,
    bound_state: u8,
    group_step: u8,
    writes_off: bool,
    writes_bound: u64,
    bound_default: Option<Summary<W>>,
}

/// The functions of a component, in its order.
type Solved<W> = Arc<Vec<OfFunction<W>>>;

/// Do other components see the same in both results?
fn equal<W: Weight>(a: &Solved<W>, b: &Solved<W>) -> bool {
    a.iter()
        .zip(b.iter())
        .all(|(a, b)| a.summary == b.summary && a.open == b.open)
}

/// What the run gets with a result.
struct Record {
    /// The time of the solve.
    ns: u64,
    stats: Stats,
    fn_times: Vec<FnTime>,
    outside_ns: u64,
    counts: probe::Counts,
    lines: Vec<String>,
    needs: Needs,
    sets: left_out::Notes,
    /// The components whose results the solve read, and which ones.
    reads: Vec<(u32, u32)>,
    /// About the memory of this record and of the result, in bytes.
    size: usize,
    result_size: usize,
}

/// Why the run does not take a result.
enum Refused {
    /// The solve read a result of this component that is not the last one.
    Older(usize),
    Sets(left_out::Wrong),
    /// The threads did not know that one thread solves the component in this
    /// pass.
    NotSolved,
    Panic(String),
    ForTest,
}

impl fmt::Display for Refused {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Refused::Older(c) => write!(f, "it read an older result of component {c}"),
            Refused::Sets(left_out::Wrong::Order) => {
                write!(f, "it saw another order of the left-out sets")
            }
            Refused::Sets(left_out::Wrong::Room) => {
                write!(f, "it got a left-out set, and the run has no room for more")
            }
            Refused::NotSolved => write!(f, "it was not solved in this pass"),
            Refused::Panic(text) => write!(f, "panic: {text}"),
            Refused::ForTest => write!(f, "a test refuses it"),
        }
    }
}

/// The memory of a pass, in bytes.
struct Memory {
    /// What the run had before the pass.
    before: usize,
    /// The results of the pass up to now. One thread needs this memory too.
    results: AtomicUsize,
    /// The records of the results that the run did not take yet, and the most
    /// of them. One thread does not need them.
    waiting: AtomicUsize,
    most_waiting: AtomicUsize,
    /// The most that one solve needed.
    heaviest: AtomicUsize,
    /// A line tells when more than this is in use.
    told: AtomicUsize,
    /// What the solves can use in any case.
    room: usize,
}

impl Memory {
    fn new(before: &ThreadCounts, threads: usize) -> Memory {
        let now = crate::alloc::in_use().unwrap_or_else(|| crate::mem::peak_rss_bytes() as usize);
        Memory {
            before: now,
            results: AtomicUsize::new(0),
            waiting: AtomicUsize::new(0),
            most_waiting: AtomicUsize::new(before.most_waiting as usize),
            heaviest: AtomicUsize::new(before.heaviest as usize),
            told: AtomicUsize::new((2 * now).max(4 << 30)),
            room: ROOM.max(threads * ROOM_OF_A_THREAD),
        }
    }

    /// A new result waits for the run.
    fn wait(&self, record: &Record) {
        self.results.fetch_add(record.result_size, Relaxed);
        let now = self.waiting.fetch_add(record.size, Relaxed) + record.size;
        self.most_waiting.fetch_max(now, Relaxed);
    }

    /// Can more results wait?
    fn has_room(&self) -> bool {
        self.waiting.load(Relaxed) < ROOM && !self.is_full()
    }

    /// The solves can use two and a half times the memory that one thread needs
    /// for the same results, as far as it is known.
    fn is_full(&self) -> bool {
        let one = self.before + self.results.load(Relaxed) + self.heaviest.load(Relaxed);
        crate::alloc::in_use().is_some_and(|now| now > self.room.max(one / 2 * 5))
    }
}

enum State<W> {
    /// There is no result of this pass yet.
    Open,
    /// The pass does not solve the component: the results before it hold.
    Old,
    New(Solved<W>),
}

impl<W> Clone for State<W> {
    fn clone(&self) -> Self {
        match self {
            State::Open => State::Open,
            State::Old => State::Old,
            State::New(s) => State::New(Arc::clone(s)),
        }
    }
}

struct Slot<W> {
    state: State<W>,
    /// The number of the result; 0: there is none. A component that is solved
    /// again gives another number when its result is another one.
    version: u32,
    /// The last number that it gave.
    last: u32,
    record: Option<Box<Record>>,
    /// The result that the run did not take, with its number.
    old: Option<(u32, Solved<W>)>,
    /// The text of the panic that ended the last solve.
    panic: Option<String>,
}

impl<W> Slot<W> {
    fn new() -> Slot<W> {
        Slot {
            state: State::Open,
            version: 0,
            last: 0,
            record: None,
            old: None,
            panic: None,
        }
    }
}

impl Record {
    /// About the memory of the record, in bytes, without its needs. The lists
    /// in the statistics have a few entries.
    fn memory(&self) -> usize {
        use std::mem::size_of;
        2 * size_of::<Record>()
            + self.fn_times.capacity() * size_of::<FnTime>()
            + self.sets.size()
            + self.reads.len() * size_of::<(u32, u32)>()
    }
}

/// What the run knows before the pass.
#[derive(Copy, Clone)]
struct Before<'a, W> {
    setup: &'a Setup,
    seeds: &'a [Vec<PlaceSeed>],
    carried: &'a BTreeSet<Place>,
    asked: &'a [BTreeSet<(u32, Path)>],
    summaries: &'a [Option<Summary<W>>],
    open: &'a [OpenSignatures],
    bound_state: &'a [u8],
    group_step: &'a [u8],
    writes_off: &'a [bool],
    writes_bound: &'a [u64],
    bound_defaults: &'a [Option<Summary<W>>],
}

/// A component needs a function of another one.
struct Need {
    by: u32,
    /// The place of the function in its component.
    func: u32,
    /// The component is solved when the function changes.
    decides: bool,
}

/// What a pass solves.
pub(super) struct Plan<'a> {
    pub comps: &'a [Vec<u32>],
    pub comp_of: &'a [u32],
    /// For each component the functions of other ones that it can call, as far
    /// as the program says it.
    pub calls: &'a [Vec<u32>],
    /// The components that the pass solves in any case.
    pub always: Vec<bool>,
    /// For each component the functions of components before it whose change
    /// in this pass makes the pass solve it.
    pub decide: Vec<BTreeSet<u32>>,
    /// Does it count which summaries changed?
    pub compare: bool,
}

struct Pass<'a, W> {
    comps: &'a [Vec<u32>],
    comp_of: &'a [u32],
    compare: bool,
    disturb: Disturb,
    before: Before<'a, W>,
    slots: Vec<Mutex<Slot<W>>>,
    /// Who needs the functions of each component.
    needs: Vec<Vec<Need>>,
    /// The work that waits for the component, with its own.
    urgency: Vec<u64>,
    board: Mutex<Board>,
    /// There is work, or no more work comes.
    work: Condvar,
    /// The component that the run takes next has a result.
    has_next: Condvar,
    /// The number of the components that the run took.
    taken: AtomicUsize,
    memory: Memory,
    /// The component that each thread solves; `usize::MAX`: none.
    solving: Vec<AtomicUsize>,
    paused_ns: AtomicU64,
    /// A thread ended with a panic.
    broken: AtomicBool,
    /// The pass ends: no solve is needed any more.
    ended: AtomicBool,
}

/// Which components can be solved now.
struct Board {
    ready: Vec<bool>,
    /// How many are ready, and how many threads have no work.
    open: usize,
    idle: usize,
    /// The ready ones by urgency, and by their order. An entry whose component
    /// is not ready any more does not count.
    urgent: BinaryHeap<(u64, Reverse<usize>)>,
    lowest: BinaryHeap<Reverse<usize>>,
    /// Which of the two orders the next thread takes.
    turn: u8,
    /// For each component the needs that have no result yet.
    waits: Vec<u32>,
    /// The components that the pass solves, as far as it is known.
    solve: Vec<bool>,
    done: Vec<Done>,
    /// The components that had a result, also if the run did not take it: the
    /// ones that need them do not wait any more.
    known: Vec<bool>,
    /// The components that wait for a callee that their solve found.
    found: HashMap<usize, Vec<usize>>,
    counts: ThreadCounts,
    stop: bool,
}

#[derive(Copy, Clone, Eq, PartialEq)]
enum Done {
    No,
    Yes,
    /// The solve stopped with a panic.
    Failed,
}

/// What a solver that works with others knows of the functions that it does
/// not solve.
pub(super) struct Others<'p, W> {
    pass: &'p Pass<'p, W>,
    component: usize,
    /// The results that this solve reads, for each component.
    known: Vec<OnceCell<State<W>>>,
    reads: RefCell<Vec<(u32, u32)>>,
    /// The solve needs this component, and it has no result yet.
    missing: Cell<Option<usize>>,
    /// The number of the thread.
    thread: usize,
}

/// Where the results of a function are.
pub(super) enum Known<'a, W> {
    /// In this entry of the lists of the solver.
    Own(usize),
    Of(Option<&'a Summary<W>>, &'a OpenSignatures),
}

static NOTHING: OpenSignatures = OpenSignatures::new();

impl<'p, W> Others<'p, W> {
    fn new(pass: &'p Pass<'p, W>, thread: usize) -> Others<'p, W> {
        let known = pass.comps.iter().map(|_| OnceCell::new()).collect();
        Others {
            pass,
            component: 0,
            known,
            reads: RefCell::default(),
            missing: Cell::new(None),
            thread,
        }
    }

    /// The next solve is the one of this component.
    fn start(&mut self, component: usize) {
        self.component = component;
        let missing = self.missing.take().map(|c| c as u32);
        for c in self.reads.take().into_iter().map(|(c, _)| c).chain(missing) {
            self.known[c as usize].take();
        }
    }

    /// The place of a function in the component.
    pub fn at(&self, f: u32) -> Option<usize> {
        self.pass.comps[self.component].binary_search(&f).ok()
    }

    pub fn find(&self, g: u32) -> Known<'_, W> {
        let Some(c) = self.pass.comp_of.get(g as usize) else {
            return Known::Of(None, &NOTHING);
        };
        let c = *c as usize;
        if c == self.component {
            return Known::Own(self.at(g).expect("a function of this component"));
        }
        let i = g as usize;
        let before = || {
            Known::Of(
                self.pass.before.summaries[i].as_ref(),
                &self.pass.before.open[i],
            )
        };
        if c > self.component {
            return before(); // one thread solves it later in this pass
        }
        match self.known[c].get_or_init(|| self.read(c)) {
            State::Open => Known::Of(None, &NOTHING),
            State::Old => before(),
            State::New(all) => {
                let of = &all[self.pass.comps[c]
                    .binary_search(&g)
                    .expect("a function of the component")];
                Known::Of(of.summary.as_ref(), &of.open)
            }
        }
    }

    fn read(&self, c: usize) -> State<W> {
        let slot = self.pass.slot(c);
        match slot.state {
            State::Open if !self.pass.disturb.hasty => self.missing.set(Some(c)),
            _ => self.reads.borrow_mut().push((c as u32, slot.version)),
        }
        slot.state.clone()
    }

    /// Did the solve need a result that is not there yet? What it finds then
    /// is not used.
    pub fn is_missing(&self) -> bool {
        self.missing.get().is_some()
    }

    /// When all solves together need too much memory, this one waits, and keeps
    /// what it has. The one of the first component never waits, so the others
    /// can go on when it ends.
    pub fn pause(&self) {
        let pass = self.pass;
        pass.memory
            .heaviest
            .fetch_max(crate::alloc::most_since_start(), Relaxed);
        pass.tell_memory();
        let of = &pass.solving[self.thread];
        let t = Instant::now();
        let is_behind = || {
            pass.solving
                .iter()
                .any(|c| c.load(Relaxed) < self.component)
        };
        while (pass.memory.is_full() || pass.disturb.no_memory)
            && is_behind()
            && !pass.ended.load(Relaxed)
        {
            std::thread::sleep(LOOK);
        }
        debug_assert_eq!(of.load(Relaxed), self.component);
        let paused = t.elapsed();
        if paused > LOOK {
            pass.paused_ns.fetch_add(paused.as_nanos() as u64, Relaxed);
        }
        if pass.ended.load(Relaxed) {
            self.missing.set(Some(self.component));
        }
    }

    pub fn known_before(&self) -> (&'p Setup, &'p [Vec<PlaceSeed>], &'p BTreeSet<Place>) {
        let b = &self.pass.before;
        (b.setup, b.seeds, b.carried)
    }
}

impl<W: Weight> Pass<'_, W> {
    /// Show the result of a component to the other threads.
    fn show(&self, c: usize, new: &Solved<W>, record: Record) {
        self.memory.wait(&record);
        let mut slot = self.slot(c);
        slot.state = State::New(Arc::clone(new));
        slot.last += 1;
        slot.version = match slot.old.take() {
            Some((version, old)) if equal(&old, new) => version,
            _ => slot.last,
        };
        slot.record = Some(Box::new(record));
    }
}

impl<W> Pass<'_, W> {
    fn slot(&self, c: usize) -> MutexGuard<'_, Slot<W>> {
        self.slots[c].lock().expect("the result of a component")
    }

    fn board(&self) -> MutexGuard<'_, Board> {
        self.board.lock().expect("the state of the pass")
    }

    /// The next component to solve. None: there is no more work.
    fn next(&self, mut b: MutexGuard<'_, Board>) -> Option<usize> {
        while !b.stop {
            if let Some(c) = self.choose(&mut b) {
                b.open -= 1;
                self.wake(&b);
                return Some(c);
            }
            // with work for it, the thread waits for memory
            let held = b.open > 0;
            b.idle += 1;
            let t = Instant::now();
            b = match held {
                false => self.work.wait(b).expect("the state of the pass"),
                true => {
                    self.work
                        .wait_timeout(b, LOOK)
                        .expect("the state of the pass")
                        .0
                }
            };
            let ns = t.elapsed().as_nanos() as u64;
            b.counts.idle_ns += ns;
            b.counts.held_ns += if held { ns } else { 0 };
            b.idle -= 1;
        }
        None
    }

    /// Two threads of three go along the longest chain, and the third one takes
    /// the first component: the run waits for it soon, and it knows the
    /// sets of left out places that come first.
    fn choose(&self, b: &mut Board) -> Option<usize> {
        if !self.memory.has_room() || self.disturb.no_room {
            // the run waits for this one, and all that it needs has a result
            let c = self.taken.load(Relaxed);
            let is_ready = b.ready.get_mut(c).is_some_and(std::mem::take);
            return is_ready.then_some(c);
        }
        loop {
            b.turn = (b.turn + 1) % 3;
            let first = b.turn == 0;
            let next = if first {
                b.lowest.pop().map(|Reverse(c)| c)
            } else {
                b.urgent.pop().map(|(_, Reverse(c))| c)
            };
            let c = next?;
            if std::mem::take(&mut b.ready[c]) {
                return Some(c);
            }
        }
    }

    /// One more thread starts when there is work for it. It wakes the next
    /// one.
    fn wake(&self, b: &Board) {
        if b.open > 0 && b.idle > 0 {
            self.work.notify_one();
        }
    }

    /// A line for each doubling of the memory in use says where it is.
    fn tell_memory(&self) {
        let (m, mb) = (&self.memory, |bytes: usize| bytes >> 20);
        let Some(now) = crate::alloc::in_use() else {
            return;
        };
        let told = m.told.load(Relaxed);
        if now < told
            || m.told
                .compare_exchange(told, 2 * told, Relaxed, Relaxed)
                .is_err()
        {
            return;
        }
        let taken = self.taken.load(Relaxed);
        let solving: Vec<usize> = self
            .solving
            .iter()
            .map(|c| c.load(Relaxed))
            .filter(|c| *c < usize::MAX)
            .collect();
        eprintln!(
            "flow: {} MB in use: {} before the pass, about {} in results, {} in records of results that wait; the largest solve needed {} MB; the run has {taken} of {} components, the threads solve {solving:?}",
            mb(now),
            mb(m.before),
            mb(m.results.load(Relaxed)),
            mb(m.waiting.load(Relaxed)),
            mb(m.heaviest.load(Relaxed)),
            self.comps.len(),
        );
    }

    fn make_ready(&self, b: &mut Board, c: usize) {
        self.make_ready_as(b, c, self.urgency[c]);
    }

    fn make_ready_as(&self, b: &mut Board, c: usize, urgency: u64) {
        b.ready[c] = true;
        b.open += 1;
        b.urgent.push((urgency, Reverse(c)));
        b.lowest.push(Reverse(c));
    }

    /// The component has a result: others can start. `changed`: is the summary
    /// of this function another one than before?
    fn done(&self, b: &mut Board, c: usize, changed: impl Fn(usize) -> bool) {
        let mut work = vec![(c, true)];
        while let Some((c, solved)) = work.pop() {
            b.done[c] = Done::Yes;
            let first = !std::mem::replace(&mut b.known[c], true);
            if c == self.taken.load(Ordering::Relaxed) {
                self.has_next.notify_one();
            }
            for need in self.needs[c].iter().filter(|_| first) {
                let by = need.by as usize;
                b.solve[by] |= solved && need.decides && changed(need.func as usize);
                b.waits[by] -= 1;
                match (b.waits[by], b.solve[by]) {
                    (0, true) => self.make_ready(b, by),
                    (0, false) => {
                        self.keep(by);
                        work.push((by, false));
                    }
                    _ => {}
                }
            }
            for by in b.found.remove(&c).into_iter().flatten() {
                self.make_ready(b, by);
            }
        }
    }

    /// The results before the pass hold for the component.
    fn keep(&self, c: usize) {
        let mut slot = self.slot(c);
        slot.state = State::Old;
        slot.last += 1;
        slot.version = slot.last;
        self.drop_record(&mut slot);
    }

    fn drop_record(&self, slot: &mut Slot<W>) {
        if let Some(record) = slot.record.take() {
            self.memory.waiting.fetch_sub(record.size, Relaxed);
            self.memory.results.fetch_sub(record.result_size, Relaxed);
        }
    }

    /// The solve of the component stopped, because it needs another one.
    fn wait_for(&self, b: &mut Board, c: usize, other: usize) {
        match b.done[other] {
            Done::Yes => self.make_ready(b, c),
            _ => b.found.entry(other).or_default().push(c),
        }
    }

    /// The solve ended with a panic.
    fn fail(&self, c: usize, text: String) {
        self.slot(c).panic = Some(text);
        self.board().done[c] = Done::Failed;
        self.has_next.notify_one();
    }

    /// The run does not take the result of the component. It took all
    /// components before it.
    fn reopen(&self, c: usize) {
        let mut slot = self.slot(c);
        let version = std::mem::replace(&mut slot.version, 0);
        if let State::New(old) = std::mem::replace(&mut slot.state, State::Open) {
            slot.old = Some((version, old));
        }
        self.drop_record(&mut slot);
        drop(slot);
        self.board().done[c] = Done::No;
    }

    /// Wait for the result of the component. All components from this one up to
    /// the number that comes back have one. Err: there is none, and why.
    fn wait(&self, c: usize) -> Result<usize, Refused> {
        let mut b = self.board();
        loop {
            match b.done[c] {
                Done::Yes => {
                    return Ok(c + b.done[c..].iter().take_while(|d| **d == Done::Yes).count())
                }
                Done::Failed => {
                    drop(b);
                    return Err(Refused::Panic(
                        self.slot(c).panic.take().unwrap_or_default(),
                    ));
                }
                _ if self.broken.load(Relaxed) => {
                    return Err(Refused::Panic("a thread ended".to_string()))
                }
                _ => {
                    self.wake(&b);
                    b = self.has_next.wait(b).expect("the state of the pass");
                }
            }
        }
    }

    /// The components that wait for nothing can start.
    fn start(&self) {
        let mut b = self.board();
        for c in (0..self.comps.len())
            .filter(|c| b.waits[*c] == 0)
            .collect::<Vec<usize>>()
        {
            if b.solve[c] {
                self.make_ready(&mut b, c);
            } else {
                self.keep(c);
                self.done(&mut b, c, |_| false);
            }
        }
    }
}

/// The threads end when this goes, also when the main thread panics.
struct Stop<'a, W>(&'a Pass<'a, W>);

impl<W> Drop for Stop<'_, W> {
    fn drop(&mut self) {
        self.0.ended.store(true, Relaxed);
        if let Ok(mut b) = self.0.board.lock() {
            b.stop = true;
        }
        self.0.work.notify_all();
    }
}

/// How a thread solves.
#[derive(Clone)]
struct Way<'a> {
    prog: &'a Program,
    cat: &'a Catalog,
    limits: Limits,
    coarse_steps: bool,
    arena: Arc<SharedArena>,
    sets: Arc<SharedSets>,
    threads: usize,
}

impl<'a> Way<'a> {
    fn solver<W: Weight>(&self, pass: &'a Pass<'a, W>, thread: usize) -> Solver<'a, W> {
        Solver {
            limits: self.limits.clone(),
            coarse_steps: self.coarse_steps,
            arena: Arena {
                linked: Some(Box::new(Linked::of_component(Arc::clone(&self.arena)))),
                ..Arena::default()
            },
            others: Some(Box::new(Others::new(pass, thread))),
            ..Solver::of(self.prog, self.cat, 0)
        }
    }

    /// The work of a thread: all components, or only this one.
    fn work<W: Weight>(&self, pass: &'a Pass<'a, W>, thread: usize, only: Option<usize>) {
        crate::algebra::one_of(self.threads);
        self.sets.join();
        crate::say::keep();
        let mut solver = self.solver(pass, thread);
        let mut next = only.or_else(|| pass.next(pass.board()));
        while let Some(c) = next {
            pass.solving[thread].store(c, Relaxed);
            crate::alloc::start_count();
            let solve = AssertUnwindSafe(|| {
                assert!(
                    only.is_some() || pass.disturb.fail_at != Some(c),
                    "a test lets this solve fail"
                );
                solver.solve_with_others(pass, c, &self.sets)
            });
            let result = catch_unwind(solve);
            pass.memory
                .heaviest
                .fetch_max(crate::alloc::most_since_start(), Relaxed);
            pass.solving[thread].store(usize::MAX, Relaxed);
            pass.tell_memory();
            let mut board;
            match result {
                Ok(Ok((new, record))) => {
                    let new = Arc::new(new);
                    pass.show(c, &new, record);
                    board = pass.board();
                    board.counts.solves += 1;
                    pass.done(&mut board, c, |i| new[i].changed);
                }
                Ok(Err(other)) => {
                    board = pass.board();
                    board.counts.stopped += 1;
                    pass.wait_for(&mut board, c, other);
                }
                Err(panic) => {
                    let text = panic.downcast_ref::<String>().map(|s| s.as_str());
                    let text = text
                        .or_else(|| panic.downcast_ref::<&str>().copied())
                        .unwrap_or("no text");
                    solver = self.solver(pass, thread);
                    pass.fail(c, text.to_string());
                    board = pass.board();
                }
            }
            next = if only.is_some() {
                None
            } else {
                pass.next(board)
            };
        }
    }

    /// A new thread solves the component, and the run waits for it. Nothing of
    /// the work of the other threads is in this one.
    fn work_alone<W: Weight>(&self, pass: &'a Pass<'a, W>, c: usize) {
        let work = || {
            self.work(pass, pass.solving.len() - 1, Some(c));
            end_of_thread();
        };
        let thread = std::thread::Builder::new()
            .name("solve alone".to_string())
            .stack_size(STACK);
        if !std::thread::scope(|s| thread.spawn_scoped(s, work).is_ok_and(|t| t.join().is_ok())) {
            pass.fail(
                c,
                "the solve in a new thread did not come to its end".to_string(),
            );
        }
    }
}

/// A thread does not solve any more: others can have its memory.
fn end_of_thread() {
    SharedSets::forget();
    crate::alloc::give_back();
}

impl<'p, W: Weight> Solver<'p, W> {
    /// Solve a component from the state before the pass. Err: it needs a
    /// component that has no result yet.
    fn solve_with_others(
        &mut self,
        pass: &Pass<W>,
        c: usize,
        sets: &SharedSets,
    ) -> Result<(Vec<OfFunction<W>>, Record), usize> {
        let (comp, before) = (&pass.comps[c], &pass.before);
        let each = || comp.iter().map(|f| *f as usize);
        self.others
            .as_mut()
            .expect("a solver that works with others")
            .start(c);
        self.summaries = vec![None; comp.len()];
        self.open_signatures = each().map(|f| before.open[f].clone()).collect();
        self.bound_state = each().map(|f| before.bound_state[f]).collect();
        self.group_step = each().map(|f| before.group_step[f]).collect();
        self.writes_off = each().map(|f| before.writes_off[f]).collect();
        self.writes_bound = each().map(|f| before.writes_bound[f]).collect();
        self.bound_default_summaries = each().map(|f| before.bound_defaults[f].clone()).collect();
        self.places.asked = each().map(|f| before.asked[f].clone()).collect();
        self.places.found = vec![Found::default(); comp.len()];
        self.places.told = vec![false; comp.len()];
        // The memory check comes after a number of steps. A component can have
        // less, so the steps of the solves before count.
        let steps = self.stats.local_applies % MEMORY_CHECK;
        self.stats = Stats {
            local_applies: steps,
            ..Stats::default()
        };
        self.fn_times.clear();
        self.times.outside_ns.set(0);
        self.arena
            .linked
            .as_mut()
            .expect("the arena of a thread")
            .end_component();
        crate::say::keep();
        // the main thread waits for this solve, or it takes others meanwhile
        left_out::start_solve(c, pass.taken.load(Ordering::Acquire) == c);
        let counts = probe::Counts::start();
        let t = Instant::now();

        self.solve_component(c, pass.comps.len(), comp);

        let others = self
            .others
            .as_ref()
            .expect("a solver that works with others");
        if let Some(other) = others.missing.get() {
            return Err(other);
        }
        let mut stats = std::mem::take(&mut self.stats);
        self.stats.local_applies = stats.local_applies;
        stats.local_applies -= steps;
        let mut record = Record {
            ns: t.elapsed().as_nanos() as u64,
            stats,
            fn_times: std::mem::take(&mut self.fn_times),
            outside_ns: self.times.outside_ns.get(),
            counts: counts.since(),
            lines: crate::say::keep(),
            needs: self
                .arena
                .linked
                .as_mut()
                .expect("the arena of a thread")
                .end_component(),
            sets: left_out::end_solve(),
            reads: others.reads.borrow().clone(),
            size: 0,
            result_size: 0,
        };
        let (list, derivations) = record.needs.memory();
        record.size = list + record.memory();
        record.result_size = derivations
            + comp.len() * std::mem::size_of::<OfFunction<W>>()
            + self
                .summaries
                .iter()
                .flatten()
                .map(Summary::memory)
                .sum::<usize>();
        record.sets.tell(sets, c);
        let changed = |i: usize| match (&self.summaries[i], &before.summaries[comp[i] as usize]) {
            _ if !pass.compare => true,
            (Some(new), Some(old)) => !new.same(old),
            (new, old) => new.is_some() || old.is_some(),
        };
        let changed: Vec<bool> = (0..comp.len()).map(changed).collect();
        let of = |i: usize| OfFunction {
            summary: self.summaries[i].take(),
            open: std::mem::take(&mut self.open_signatures[i]),
            changed: changed[i],
            found: self.places.told[i].then(|| std::mem::take(&mut self.places.found[i])),
            asked: std::mem::take(&mut self.places.asked[i]),
            bound_state: self.bound_state[i],
            group_step: self.group_step[i],
            writes_off: self.writes_off[i],
            writes_bound: self.writes_bound[i],
            bound_default: self.bound_default_summaries[i].take(),
        };
        Ok(((0..comp.len()).map(of).collect(), record))
    }

    /// Can several threads solve? The lines and the records of a trace, of the
    /// rounds and of the progress come in the order of the work.
    pub(super) fn has_threads(&self) -> bool {
        self.threads > 1 && self.trace.is_none() && self.progress.is_none() && !self.record_rounds
    }

    /// One pass with several threads. The result has the components that the
    /// pass solved, in their order, with what changed in each one, and the
    /// number of the components that are done. When this is not the number of
    /// all, one thread must go on.
    pub(super) fn solve_pass(&mut self, plan: Plan) -> (Vec<(usize, Vec<bool>)>, usize) {
        let Plan {
            comps,
            comp_of,
            calls,
            always,
            decide,
            compare,
        } = plan;
        let disturb = self.disturb;
        if self.arena.linked.is_none() {
            assert!(
                self.arena.is_empty(),
                "the first pass starts with an empty arena"
            );
            self.arena.linked = Some(Box::new(Linked::of_run(Arc::default())));
        }
        let arena = Arc::clone(
            self.arena
                .linked
                .as_ref()
                .expect("the arena of the run")
                .all(),
        );
        let sets = Arc::new(SharedSets::of_this_thread());

        let mut needs: Vec<Vec<Need>> = comps.iter().map(|_| Vec::new()).collect();
        let mut waits = vec![0; comps.len()];
        for (c, (calls, decide)) in calls
            .iter()
            .zip(&decide)
            .enumerate()
            .filter(|_| !disturb.hasty)
        {
            let mut need = |func: u32, decides: bool| {
                let other = comp_of[func as usize] as usize;
                let at = comps[other]
                    .binary_search(&func)
                    .expect("a function of the component");
                needs[other].push(Need {
                    by: c as u32,
                    func: at as u32,
                    decides,
                });
                waits[c] += 1;
            };
            calls
                .iter()
                .filter(|g| !decide.contains(g))
                .for_each(|g| need(*g, false));
            decide.iter().for_each(|g| need(*g, true));
        }
        let mut urgency: Vec<u64> = Vec::new();
        for (comp, needs) in comps.iter().zip(&needs).rev() {
            let above = needs
                .iter()
                .map(|n| urgency[comps.len() - 1 - n.by as usize])
                .max()
                .unwrap_or(0);
            urgency.push(
                above
                    + comp
                        .iter()
                        .map(|f| local::static_size(&self.prog.funcs[*f as usize]))
                        .sum::<u64>(),
            );
        }
        urgency.reverse();

        let threads = self.threads.min(comps.len()).max(1);
        let way = Way {
            prog: self.prog,
            cat: self.cat,
            limits: self.limits.clone(),
            coarse_steps: self.coarse_steps,
            arena,
            sets: Arc::clone(&sets),
            threads,
        };
        let pass = Pass {
            comps,
            comp_of,
            compare,
            disturb,
            before: Before {
                setup: &self.setup,
                seeds: &self.places.seeds,
                carried: &self.places.carried,
                asked: &self.places.asked,
                summaries: &self.summaries,
                open: &self.open_signatures,
                bound_state: &self.bound_state,
                group_step: &self.group_step,
                writes_off: &self.writes_off,
                writes_bound: &self.writes_bound,
                bound_defaults: &self.bound_default_summaries,
            },
            slots: comps.iter().map(|_| Mutex::new(Slot::new())).collect(),
            needs,
            urgency,
            board: Mutex::new(Board {
                ready: vec![false; comps.len()],
                open: 0,
                idle: 0,
                urgent: BinaryHeap::new(),
                lowest: BinaryHeap::new(),
                turn: 0,
                waits,
                solve: always.clone(),
                done: vec![Done::No; comps.len()],
                known: vec![false; comps.len()],
                found: HashMap::new(),
                counts: self.thread_counts,
                stop: false,
            }),
            work: Condvar::new(),
            has_next: Condvar::new(),
            taken: AtomicUsize::new(0),
            memory: Memory::new(&self.thread_counts, threads),
            // the last one is for a thread that solves alone
            solving: (0..=threads)
                .map(|_| AtomicUsize::new(usize::MAX))
                .collect(),
            paused_ns: AtomicU64::new(0),
            broken: AtomicBool::new(false),
            ended: AtomicBool::new(false),
        };
        let mut run = Run {
            arena: &mut self.arena,
            stats: &mut self.stats,
            fn_times: &mut self.fn_times,
            times: &self.times,
            sets: &sets,
            versions: Vec::new(),
            seen: 0,
            chains: vec![0; comps.len()],
            refused: [0; 4],
            lines: 0,
        };
        let name = |c: usize| self.prog.funcs[comps[c][0] as usize].name.as_str();
        pass.start();
        let (done, why) = std::thread::scope(|s| {
            let stop = Stop(&pass);
            let start = |i: &usize| {
                let (way, pass, i) = (way.clone(), &pass, *i);
                let thread = std::thread::Builder::new()
                    .name(format!("solve {i}"))
                    .stack_size(STACK);
                let work = move || {
                    let all = catch_unwind(AssertUnwindSafe(|| way.work(pass, i, None)));
                    end_of_thread();
                    if all.is_err() {
                        pass.broken.store(true, Ordering::Relaxed);
                        // the main thread waits now, or it sees the flag
                        drop(pass.board.lock());
                        pass.has_next.notify_one();
                    }
                };
                thread.spawn_scoped(s, work).is_ok()
            };
            // the system can refuse a thread: the others do its work
            let any = (0..threads).filter(start).count() > 0;
            let mut why = (!any).then(|| "the system gives no thread".to_string());
            let mut changed = vec![false; comp_of.len()];
            let mut done = 0;
            for (always, decide) in always.iter().zip(&decide).filter(|_| any) {
                let must = *always || decide.iter().any(|g| changed[*g as usize]);
                if disturb.stop_at == Some(done) {
                    why = Some("a test stops them".to_string());
                } else if let Err(refused) =
                    run.take(&way, &pass, done, must, &mut changed, name(done))
                {
                    why = Some(refused);
                }
                if why.is_some() {
                    break;
                }
                done += 1;
                pass.taken.store(done, Ordering::Release);
            }
            drop(stop);
            (done, why)
        });
        let chain = run.chains.iter().max().copied().unwrap_or(0);
        let refused = run.refused;
        sets.leave();
        let c = &mut self.thread_counts;
        *c = pass.board().counts;
        c.chain_ns += chain;
        c.older += refused[0];
        c.order += refused[1];
        c.no_room += refused[2];
        c.not_taken += refused[3];
        c.paused_ns += pass.paused_ns.load(Relaxed);
        c.most_waiting = pass.memory.most_waiting.load(Relaxed) as u64;
        c.heaviest = pass.memory.heaviest.load(Relaxed) as u64;
        if let Some(why) = why {
            let at = comps.get(done).map_or("", |_| name(done));
            eprintln!("flow: the threads stopped at component {done} of {} ({at}), one thread goes on: {why}", comps.len());
            self.threads = 1;
        }
        let slots = pass.slots;
        let mut solved = Vec::new();
        for (c, slot) in slots.into_iter().enumerate().take(done) {
            let State::New(all) = slot.into_inner().expect("the result of a component").state
            else {
                continue;
            };
            let all = Arc::try_unwrap(all).ok().expect("the threads have ended");
            solved.push((c, all.iter().map(|x| x.changed).collect()));
            for (f, x) in comps[c].iter().map(|f| *f as usize).zip(all) {
                self.summaries[f] = x.summary;
                self.open_signatures[f] = x.open;
                self.bound_state[f] = x.bound_state;
                self.group_step[f] = x.group_step;
                self.writes_off[f] = x.writes_off;
                self.writes_bound[f] = x.writes_bound;
                self.bound_default_summaries[f] = x.bound_default;
                self.places.asked[f] = x.asked;
                if let Some(found) = x.found {
                    self.places.found[f] = found;
                }
            }
        }
        (solved, done)
    }
}

/// The parts of the run that grow with each result.
struct Run<'a> {
    arena: &'a mut Arena,
    stats: &'a mut Stats,
    fn_times: &'a mut Vec<FnTime>,
    times: &'a PhaseTimes,
    sets: &'a SharedSets,
    /// The number of the result of each component that the run took.
    versions: Vec<u32>,
    /// The components before this one have a result.
    seen: usize,
    /// The time from the start of the first component that a component waits
    /// for to its own end, when nothing else waits.
    chains: Vec<u64>,
    /// The results that the run did not take: see `ThreadCounts`. The last
    /// number is the one of all.
    refused: [u64; 4],
    /// The lines about components that were not taken twice.
    lines: u64,
}

impl Run<'_> {
    /// Take the result of the next component. `must`: one thread solves the
    /// component in this pass. Err: one thread must go on here, and why.
    fn take<'p, W: Weight>(
        &mut self,
        way: &Way<'p>,
        pass: &'p Pass<'p, W>,
        c: usize,
        must: bool,
        changed: &mut [bool],
        name: &str,
    ) -> Result<(), String> {
        let mut all_why = String::new();
        for solves in 1.. {
            let result = if self.seen > c {
                Ok(self.seen)
            } else {
                pass.wait(c)
            };
            let checked = result.and_then(|seen| {
                self.seen = seen;
                match pass.disturb.refuse {
                    Some((at, n)) if at == c && solves <= n => Err(Refused::ForTest),
                    _ => self.check(pass, c, must),
                }
            });
            let Err(why) = checked else { break };
            let kind = match why {
                Refused::Older(_) => Some(0),
                Refused::Sets(left_out::Wrong::Order) => Some(1),
                Refused::Sets(left_out::Wrong::Room) => Some(2),
                _ => None,
            };
            kind.into_iter()
                .chain([3])
                .for_each(|k| self.refused[k] += 1);
            let and = if all_why.is_empty() {
                ""
            } else {
                ", and then "
            };
            all_why += &format!("{and}{why}");
            if solves == 3 || pass.broken.load(Relaxed) {
                return Err(all_why);
            }
            self.seen = c;
            pass.reopen(c);
            if solves == 1 {
                // now all components before it are taken
                let mut b = pass.board();
                pass.make_ready_as(&mut b, c, u64::MAX);
                pass.wake(&b);
                continue;
            }
            self.lines += 1;
            if self.lines <= LINES {
                eprintln!(
                    "flow: a new thread solves component {c} of {} ({name}) alone: {all_why}",
                    pass.comps.len()
                );
            }
            way.work_alone(pass, c);
        }
        self.keep(pass, c, changed);
        Ok(())
    }

    /// Is the result the one of a run with one thread?
    fn check<W: Weight>(&self, pass: &Pass<W>, c: usize, must: bool) -> Result<(), Refused> {
        let slot = pass.slot(c);
        match (&slot.state, &slot.record) {
            (State::Old, _) if !must => Ok(()),
            // the thread did not know that nothing changes for the component
            (State::New(_), _) if !must => {
                drop(slot);
                pass.keep(c);
                Ok(())
            }
            (State::New(_), Some(record)) if must => {
                let older = record
                    .reads
                    .iter()
                    .find(|(c, v)| self.versions[*c as usize] != *v);
                match older {
                    Some((c, _)) => Err(Refused::Older(*c as usize)),
                    None => self.sets.accept(&record.sets).map_err(Refused::Sets),
                }
            }
            _ => Err(Refused::NotSolved),
        }
    }

    fn keep<W: Weight>(&mut self, pass: &Pass<W>, c: usize, changed: &mut [bool]) {
        let mut slot = pass.slot(c);
        self.versions.push(slot.version);
        self.chains[c] += slot.record.as_ref().map_or(0, |r| r.ns);
        for need in &pass.needs[c] {
            let above = need.by as usize;
            self.chains[above] = self.chains[above].max(self.chains[c]);
        }
        if let State::New(all) = &slot.state {
            for (f, x) in pass.comps[c].iter().zip(all.iter()) {
                changed[*f as usize] = x.changed;
            }
        }
        if let Some(record) = slot.record.take() {
            pass.memory.waiting.fetch_sub(record.size, Relaxed);
            self.add(*record);
        }
    }

    fn add(&mut self, record: Record) {
        let Record {
            ns: _,
            stats,
            mut fn_times,
            outside_ns,
            counts,
            lines,
            needs,
            sets: _,
            reads: _,
            size: _,
            result_size: _,
        } = record;
        self.stats.add(stats);
        self.fn_times.append(&mut fn_times);
        self.times
            .outside_ns
            .set(self.times.outside_ns.get() + outside_ns);
        counts.add();
        lines.into_iter().for_each(crate::say::say);
        self.arena
            .linked
            .as_mut()
            .expect("the arena of the run")
            .take(&needs);
    }
}
