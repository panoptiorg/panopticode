//! Values that are made once and shared. Equal values have one place in
//! memory: a copy is a pointer, and most comparisons read no value.

use std::borrow::Borrow;
use std::cell::RefCell;
use std::collections::HashSet;
use std::fmt;
use std::hash::{BuildHasher, BuildHasherDefault, Hash, Hasher};
use std::ops::Deref;
use std::sync::Mutex;

/// A value of a `Table`. It lives as long as the process.
pub struct Shared<T: 'static>(&'static T);

impl<T> Shared<T> {
    /// Where the value is. Two values of one table are equal if and only if
    /// they have one address.
    pub fn address(self) -> usize {
        self.0 as *const T as usize
    }
}

impl<T> Copy for Shared<T> {}
impl<T> Clone for Shared<T> {
    fn clone(&self) -> Self {
        *self
    }
}
impl<T> Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.0
    }
}
impl<T> Borrow<T> for Shared<T> {
    fn borrow(&self) -> &T {
        self.0
    }
}
impl<T: Eq> Eq for Shared<T> {}
impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool {
        std::ptr::eq(self.0, other.0) || self.0 == other.0
    }
}
impl<T: Hash> Hash for Shared<T> {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.hash(h)
    }
}
impl<T: fmt::Debug> fmt::Debug for Shared<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// The parts of a table, as a power of two: two threads seldom need the same
/// one at the same time.
const PARTS: u32 = 6;

/// The shared values of one type, for all threads.
pub struct Table<T: 'static>([Mutex<HashSet<Shared<T>, Fast>>; 1 << PARTS]);

impl<T> Table<T> {
    #[allow(clippy::new_without_default)]
    pub const fn new() -> Table<T> {
        Table([const { Mutex::new(HashSet::with_hasher(Fast::new())) }; 1 << PARTS])
    }
}

impl<T: Eq + Hash> Table<T> {
    fn get(&self, value: T) -> Shared<T> {
        // a part uses the low and the highest bits
        let part = Fast::new().hash_one(&value) >> 32 & ((1 << PARTS) - 1);
        let mut all = self.0[part as usize]
            .lock()
            .expect("a table of shared values");
        if let Some(s) = all.get(&value) {
            return *s;
        }
        let s = Shared(Box::leak(Box::new(value)));
        all.insert(s);
        s
    }
}

/// The values of a table that one thread knows: it finds them again without
/// a lock.
pub struct Seen<T: 'static> {
    known: RefCell<HashSet<Shared<T>, Fast>>,
    all: &'static Table<T>,
}

impl<T: Eq + Hash> Seen<T> {
    pub const fn of(all: &'static Table<T>) -> Seen<T> {
        Seen {
            known: RefCell::new(HashSet::with_hasher(Fast::new())),
            all,
        }
    }

    pub fn get(&self, value: T) -> Shared<T> {
        if let Some(s) = self.known.borrow().get(&value) {
            return *s;
        }
        let s = self.all.get(value);
        self.known.borrow_mut().insert(s);
        s
    }
}

/// A fast hash for keys that no outside party chooses.
pub type Fast = BuildHasherDefault<FastHasher>;

#[derive(Copy, Clone, Default)]
pub struct FastHasher(u64);

impl FastHasher {
    fn add(&mut self, x: u64) {
        self.0 = (self.0.rotate_left(5) ^ x).wrapping_mul(0x517c_c1b7_2722_0a95);
    }
}

impl Hasher for FastHasher {
    fn finish(&self) -> u64 {
        // the low bits of a product are weak, and a table uses them first
        self.0.rotate_left(26)
    }
    fn write(&mut self, bytes: &[u8]) {
        for c in bytes.chunks(8) {
            let mut x = [0; 8];
            x[..c.len()].copy_from_slice(c);
            self.add(u64::from_le_bytes(x));
        }
    }
    fn write_u8(&mut self, x: u8) {
        self.add(x as u64)
    }
    fn write_u16(&mut self, x: u16) {
        self.add(x as u64)
    }
    fn write_u32(&mut self, x: u32) {
        self.add(x as u64)
    }
    fn write_u64(&mut self, x: u64) {
        self.add(x)
    }
    fn write_usize(&mut self, x: usize) {
        self.add(x as u64)
    }
}

static ALL_TEXTS: Table<String> = Table::new();

thread_local! {
    static TEXTS: Seen<String> = const { Seen::of(&ALL_TEXTS) };
}

/// A text that is stored once. Use it for a text that many values repeat, for
/// example the name of a function.
#[derive(Copy, Clone)]
pub struct Text(Shared<String>);

impl From<String> for Text {
    fn from(text: String) -> Text {
        Text(TEXTS.with(|t| t.get(text)))
    }
}
impl From<&str> for Text {
    fn from(text: &str) -> Text {
        text.to_string().into()
    }
}
impl Default for Text {
    fn default() -> Text {
        "".into()
    }
}
impl Deref for Text {
    type Target = str;
    fn deref(&self) -> &str {
        self.0 .0
    }
}
impl Eq for Text {}
impl PartialEq for Text {
    fn eq(&self, other: &Text) -> bool {
        self.0 == other.0
    }
}
impl PartialEq<str> for Text {
    fn eq(&self, other: &str) -> bool {
        **self == *other
    }
}
impl PartialEq<&str> for Text {
    fn eq(&self, other: &&str) -> bool {
        **self == **other
    }
}
/// Equal texts are one object, so its address stands for the text.
impl Hash for Text {
    fn hash<H: Hasher>(&self, h: &mut H) {
        self.0.address().hash(h)
    }
}
impl fmt::Debug for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        (**self).fmt(f)
    }
}
impl fmt::Display for Text {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self)
    }
}
