//! The memory of the solver: very many small blocks with a short life. The
//! allocator of musl gives a group of blocks back to the system when all of
//! them are free, and asks for the same memory again a moment later. In a
//! large solve, this costs a lot of time. Here a free block stays in a list
//! of its size, for the next use by the same thread.
//!
//! When several threads solve, one thread makes a block and often another one
//! frees it. So a thread keeps only a few free blocks of each size. It gives
//! the others to a pool, many at a time, and a thread that has no free block
//! looks there first.
//!
//! The memory in use is counted when blocks come to a thread or leave it many
//! at a time, so the counts cost nothing for a single block.

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::UnsafeCell;
use std::ptr::null_mut;
use std::sync::atomic::{AtomicPtr, AtomicUsize, Ordering::Relaxed};
use std::sync::Mutex;

/// Larger blocks, and blocks with a larger alignment, come from the system.
const LARGEST: usize = 32 << 10;
const ALIGN: usize = 16;
/// The memory that is taken from the system at once.
const CHUNK: usize = 1 << 20;
/// Up to `STEPPED` bytes the sizes grow by 16; above it each doubling has
/// four sizes.
const STEPPED: usize = 512;
const STEPS: usize = STEPPED / ALIGN;
const SIZES: usize = STEPS + 4 * (LARGEST / STEPPED).trailing_zeros() as usize;

/// The free blocks that go to the pool together: this number of bytes, but at
/// least 4 blocks and at most 512.
const BATCH: usize = 64 << 10;

pub struct FreeLists;

struct Block {
    next: *mut Block,
    /// For the first block of a batch in the pool: the next batch.
    batch: *mut Block,
}

/// The free blocks of one size that a thread has.
#[derive(Copy, Clone)]
struct Free {
    first: *mut Block,
    /// So many blocks more, and the list is a batch.
    room: usize,
    /// One more batch, or nothing.
    more: *mut Block,
}

struct Lists {
    free: [Free; SIZES],
    /// The part of the last chunk that no block has used yet.
    next: *mut u8,
    left: usize,
    /// The memory that came to this thread, less what left it: its blocks can
    /// go to other threads. And the most of it after the last `start_count`.
    has: isize,
    most: isize,
    start: isize,
}

thread_local! {
    static LISTS: UnsafeCell<Lists> = const {
        let mut free = [Free { first: null_mut(), room: 0, more: null_mut() }; SIZES];
        let mut n = 0;
        while n < SIZES {
            free[n].room = in_batch(n);
            n += 1;
        }
        UnsafeCell::new(Lists { free, next: null_mut(), left: 0, has: 0, most: 0, start: 0 })
    };
}

/// The batches of one size that all threads can take.
struct Pool {
    first: AtomicPtr<Block>,
    change: Mutex<()>,
}

/// In bytes: what the lists got from the system, what of it waits in the pool,
/// and the larger blocks.
static FROM_SYSTEM: AtomicUsize = AtomicUsize::new(0);
static IN_POOL: AtomicUsize = AtomicUsize::new(0);
static LARGE: AtomicUsize = AtomicUsize::new(0);

/// The memory in use, in bytes, with the few free blocks that each thread
/// keeps. None: the program has another allocator.
pub fn in_use() -> Option<usize> {
    let small = FROM_SYSTEM.load(Relaxed);
    (small > 0).then(|| (small + LARGE.load(Relaxed)).saturating_sub(IN_POOL.load(Relaxed)))
}

/// Count the memory of this thread from here on.
pub fn start_count() {
    LISTS.with(|lists| unsafe {
        let lists = &mut *lists.get();
        (lists.start, lists.most) = (lists.has, lists.has);
    })
}

/// The most memory that this thread had at one time after `start_count`.
pub fn most_since_start() -> usize {
    LISTS.with(|lists| unsafe { (*lists.get()).most - (*lists.get()).start }) as usize
}

static POOL: [Pool; SIZES] = [const {
    Pool {
        first: AtomicPtr::new(null_mut()),
        change: Mutex::new(()),
    }
}; SIZES];

impl Pool {
    unsafe fn put(&self, batch: *mut Block) {
        let _one = self.change.lock();
        (*batch).batch = self.first.load(Relaxed);
        self.first.store(batch, Relaxed);
    }

    unsafe fn take(&self) -> *mut Block {
        if self.first.load(Relaxed).is_null() {
            return null_mut();
        }
        let _one = self.change.lock();
        let batch = self.first.load(Relaxed);
        if !batch.is_null() {
            self.first.store((*batch).batch, Relaxed);
        }
        batch
    }
}

/// The blocks of a batch.
const fn in_batch(n: usize) -> usize {
    let blocks = BATCH / size_of_number(n);
    if blocks < 4 {
        4
    } else if blocks > 512 {
        512
    } else {
        blocks
    }
}

impl Lists {
    #[inline]
    unsafe fn put(&mut self, n: usize, block: *mut Block) {
        if self.free[n].room == 0 {
            self.end_batch(n);
        }
        let free = &mut self.free[n];
        (*block).next = free.first;
        free.first = block;
        free.room -= 1;
    }

    /// The list is a batch now. The one before it goes to the pool.
    #[cold]
    unsafe fn end_batch(&mut self, n: usize) {
        let free = &mut self.free[n];
        let more = std::mem::replace(&mut free.more, free.first);
        (free.first, free.room) = (null_mut(), in_batch(n));
        if !more.is_null() {
            self.give(n, more);
        }
    }

    unsafe fn give(&mut self, n: usize, batch: *mut Block) {
        let size = in_batch(n) * size_of_number(n);
        IN_POOL.fetch_add(size, Relaxed);
        self.count(-(size as isize));
        POOL[n].put(batch);
    }

    /// Memory came to this thread, or left it.
    fn count(&mut self, size: isize) {
        self.has += size;
        self.most = self.most.max(self.has);
    }

    /// The list has no block: take the other batch, or one from the pool, or
    /// make a new block.
    #[cold]
    unsafe fn fill(&mut self, n: usize) -> *mut u8 {
        let free = &mut self.free[n];
        let more = std::mem::replace(&mut free.more, null_mut());
        let batch = if more.is_null() { POOL[n].take() } else { more };
        if batch.is_null() {
            return self.new_block(n);
        }
        if more.is_null() {
            let size = in_batch(n) * size_of_number(n);
            IN_POOL.fetch_sub(size, Relaxed);
            self.count(size as isize);
        }
        let free = &mut self.free[n];
        // a batch of a thread that ended can have less blocks
        (free.first, free.room) = ((*batch).next, 1);
        batch as *mut u8
    }

    /// A new block, from the last chunk or from the next one.
    unsafe fn new_block(&mut self, n: usize) -> *mut u8 {
        let size = size_of_number(n);
        if self.left < size {
            self.use_rest();
            let chunk = System.alloc(Layout::from_size_align_unchecked(CHUNK, ALIGN));
            if chunk.is_null() {
                return chunk;
            }
            (self.next, self.left) = (chunk, CHUNK);
            FROM_SYSTEM.fetch_add(CHUNK, Relaxed);
            self.count(CHUNK as isize);
        }
        let block = self.next;
        self.next = block.add(size);
        self.left -= size;
        block
    }

    /// Make free blocks of what is left of the last chunk, the largest first.
    unsafe fn use_rest(&mut self) {
        for n in (0..SIZES).rev() {
            while self.left >= size_of_number(n) {
                let block = self.next as *mut Block;
                self.next = self.next.add(size_of_number(n));
                self.left -= size_of_number(n);
                self.put(n, block);
            }
        }
    }
}

/// This thread ends: the others can have its free blocks.
pub fn give_back() {
    LISTS.with(|lists| unsafe {
        let lists = &mut *lists.get();
        lists.use_rest();
        for n in 0..SIZES {
            let old = std::mem::replace(
                &mut lists.free[n],
                Free {
                    first: null_mut(),
                    room: in_batch(n),
                    more: null_mut(),
                },
            );
            for batch in [old.first, old.more].into_iter().filter(|b| !b.is_null()) {
                lists.give(n, batch);
            }
        }
    })
}

/// The number of the smallest size that holds the block.
fn size_number(l: Layout) -> Option<usize> {
    if l.size() > LARGEST || l.align() > ALIGN {
        return None;
    }
    if l.size() <= STEPPED {
        return Some(l.size().max(1).div_ceil(ALIGN) - 1);
    }
    let top = l.size() - 1;
    let log = top.ilog2() as usize;
    Some(STEPS + 4 * (log - STEPPED.ilog2() as usize) + ((top >> (log - 2)) & 3))
}

const fn size_of_number(n: usize) -> usize {
    if n < STEPS {
        return (n + 1) * ALIGN;
    }
    let (doubling, quarter) = ((n - STEPS) / 4, (n - STEPS) % 4);
    (STEPPED << doubling) / 4 * (5 + quarter)
}

/// A larger block of `now` bytes in the place of one of `before` bytes.
fn count_large(before: usize, now: usize) {
    LARGE.fetch_add(now.wrapping_sub(before), Relaxed);
    LISTS.with(|lists| unsafe { (*lists.get()).count(now as isize - before as isize) })
}

unsafe impl GlobalAlloc for FreeLists {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        let Some(n) = size_number(l) else {
            count_large(0, l.size());
            return System.alloc(l);
        };
        LISTS.with(|lists| {
            let lists = &mut *lists.get();
            let free = &mut lists.free[n];
            let first = free.first;
            if first.is_null() {
                return lists.fill(n);
            }
            free.first = (*first).next;
            free.room += 1;
            first as *mut u8
        })
    }

    unsafe fn alloc_zeroed(&self, l: Layout) -> *mut u8 {
        if size_number(l).is_none() {
            count_large(0, l.size());
            return System.alloc_zeroed(l);
        }
        let p = self.alloc(l);
        if !p.is_null() {
            p.write_bytes(0, l.size());
        }
        p
    }

    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        let Some(n) = size_number(l) else {
            count_large(l.size(), 0);
            return System.dealloc(p, l);
        };
        LISTS.with(|lists| (*lists.get()).put(n, p as *mut Block))
    }

    unsafe fn realloc(&self, p: *mut u8, l: Layout, size: usize) -> *mut u8 {
        let new = Layout::from_size_align_unchecked(size, l.align());
        match (size_number(l), size_number(new)) {
            (None, None) => {
                count_large(l.size(), size);
                System.realloc(p, l, size)
            }
            (a, b) if a == b => p,
            _ => {
                let q = self.alloc(new);
                if !q.is_null() {
                    std::ptr::copy_nonoverlapping(p, q, l.size().min(size));
                    self.dealloc(p, l);
                }
                q
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_hold_their_blocks() {
        for size in 0..=LARGEST {
            let n = size_number(Layout::from_size_align(size, 8).unwrap()).unwrap();
            assert!(n < SIZES && size_of_number(n) >= size, "{size}");
            assert!(
                n == 0 || size_of_number(n - 1) < size,
                "{size}: a smaller size holds it"
            );
            assert_eq!(size_of_number(n) % ALIGN, 0);
        }
        assert_eq!(
            size_number(Layout::from_size_align(LARGEST + 1, 8).unwrap()),
            None
        );
        assert_eq!(size_number(Layout::from_size_align(64, 64).unwrap()), None);
    }

    /// One thread makes the blocks and another one frees them, again and
    /// again: they come back, also when the threads end.
    #[test]
    fn blocks_go_back_to_the_thread_that_makes_them() {
        for size in [24, 700, 30_000] {
            let l = Layout::from_size_align(size, 8).unwrap();
            let mut seen = std::collections::HashSet::new();
            for _ in 0..50 {
                let make = move || {
                    let new: Vec<usize> = (0..2000)
                        .map(|_| unsafe { FreeLists.alloc(l) } as usize)
                        .collect();
                    give_back();
                    new
                };
                let new = std::thread::spawn(make).join().unwrap();
                assert_eq!(
                    new.iter().collect::<std::collections::HashSet<_>>().len(),
                    new.len()
                );
                seen.extend(new.iter().copied());
                new.into_iter()
                    .for_each(|p| unsafe { FreeLists.dealloc(p as *mut u8, l) });
            }
            // the thread that frees keeps two batches, and other tests take some
            assert!(
                seen.len() < 8000,
                "{size}: {} places for 2000 blocks",
                seen.len()
            );
        }
        give_back();
    }

    #[test]
    fn blocks_are_apart() {
        let work = |seed| {
            move || {
                keep_blocks_apart(seed);
                give_back();
            }
        };
        let threads: Vec<_> = (7..11).map(|seed| std::thread::spawn(work(seed))).collect();
        threads.into_iter().for_each(|t| t.join().unwrap());
    }

    /// Blocks in use never share memory, and a block keeps its bytes when it
    /// grows or shrinks.
    fn keep_blocks_apart(seed: u64) {
        let mut held: Vec<(*mut u8, Layout, u8)> = Vec::new();
        let mut x = seed;
        let mut next = |n: usize| {
            x = x
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            (x >> 33) as usize % n
        };
        let same = |p: *mut u8, n: usize, b: u8| (0..n).all(|i| unsafe { *p.add(i) } == b);
        for step in 0..60_000 {
            let kind = next(4);
            let size = 1 + next([24, 200, 3000, 60_000][kind]);
            let b = step as u8;
            unsafe {
                match next(5) {
                    0 | 1 if !held.is_empty() => {
                        let (p, l, b) = held.swap_remove(next(held.len()));
                        assert!(same(p, l.size(), b));
                        FreeLists.dealloc(p, l);
                    }
                    2 if !held.is_empty() => {
                        let i = next(held.len());
                        let (p, l, old) = held[i];
                        let q = FreeLists.realloc(p, l, size);
                        assert!(same(q, l.size().min(size), old));
                        q.write_bytes(b, size);
                        held[i] = (q, Layout::from_size_align(size, l.align()).unwrap(), b);
                    }
                    _ => {
                        let l = Layout::from_size_align(size, [1, 8, 16, 64][next(4)]).unwrap();
                        let p = FreeLists.alloc(l);
                        assert_eq!(p as usize % l.align(), 0);
                        p.write_bytes(b, size);
                        held.push((p, l, b));
                    }
                }
            }
        }
        for (p, l, b) in held {
            assert!(same(p, l.size(), b));
            unsafe { FreeLists.dealloc(p, l) };
        }
    }
}
