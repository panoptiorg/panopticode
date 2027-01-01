//! Contents and access paths.

use super::left_out::{self, Elements, Printer, Without};
use crate::probe::{tally, Tally};
use std::cell::{Cell, RefCell};
use std::cmp::Ordering;
use std::collections::BTreeSet;
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

/// Longest concrete path. A longer path is cut and flagged.
pub const K: usize = 8;

/// In a path of more contents than this, a field that comes a second time is
/// the last one. So the paths into an object that can hold itself (a list
/// node, a tree) stay short, and the paths into a deep message are complete.
const SHORT: usize = 4;

thread_local! {
    static LONGEST: Cell<usize> = const { Cell::new(SHORT) };
    static LOOPING: RefCell<Arc<[u64]>> = RefCell::new(Arc::new([]));
}

/// The fields that can lead back to an object that has them: `node.parent`,
/// `block.next`. Objects that hold each other have very many paths, and many of
/// them lead to one place. So a path has at most one such field, and it ends
/// before the second one: `node.parent.name`, but `node.parent.*` for
/// `node.parent.parent.name`. The setting is for the thread, and it comes before
/// the first path of the solver.
pub fn set_loops(fields: impl Iterator<Item = bool>) {
    let mut bits = Vec::new();
    for (i, loops) in fields.enumerate() {
        if i % 64 == 0 {
            bits.push(0);
        }
        bits[i / 64] |= (loops as u64) << (i % 64);
    }
    if bits.iter().all(|b| *b == 0) {
        bits.clear();
    }
    LOOPING.set(bits.into());
}

pub(super) fn looping() -> Arc<[u64]> {
    LOOPING.with_borrow(Arc::clone)
}

pub(super) fn set_looping(fields: Arc<[u64]>) {
    LOOPING.set(fields);
}

/// The number of items before the second field that loops.
fn before_loops(items: &[Content]) -> usize {
    LOOPING.with_borrow(|bits| {
        if bits.is_empty() {
            return items.len();
        }
        let loops = |c: &Content| {
            let i = c.payload() as usize;
            c.kind() == ContentKind::Field
                && bits.get(i / 64).is_some_and(|b| b >> (i % 64) & 1 == 1)
        };
        let second = items.iter().zip(0..).filter(|(c, _)| loops(c)).nth(1);
        second.map_or(items.len(), |(_, i)| i)
    })
}

/// Without long paths each path has at most `SHORT` contents. The setting is
/// for the thread, and it comes before the first path.
pub fn set_long_paths(on: bool) {
    LONGEST.set(if on { K } else { SHORT });
}

pub fn long_paths() -> bool {
    LONGEST.get() > SHORT
}

pub(super) fn longest() -> usize {
    LONGEST.get()
}

pub(super) fn set_longest(n: usize) {
    LONGEST.set(n);
}

/// How many of the items a path keeps. When a list of items fits, each part of
/// it fits too: the order in which paths are put together does not matter. And
/// a path that was cut decides if another path meets it: no path that fits goes
/// on below the cut.
pub fn fitting(items: &[Content]) -> usize {
    let items = &items[..before_loops(items)];
    if items.len() <= SHORT {
        return items.len();
    }
    let longest = LONGEST.get();
    let second = |i: usize| {
        let before = items[..i].iter().filter(|c| **c == items[i]).count();
        before > items[i].has_no_name() as usize
    };
    let end = (1..items.len()).find(|n| *n == longest || second(*n - 1));
    end.map_or(items.len(), |n| n.max(SHORT))
}

const TAG_SHIFT: u32 = 28;
const PAYLOAD: u32 = (1 << TAG_SHIFT) - 1;

/// What lives under a value: a field, an element, a map value, and so on.
/// The kind sits in the top four bits, the interned payload in the rest.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Content(u32);

#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum ContentKind {
    Field,
    Element,
    MapValue,
    MapValueAt,
    MapKey,
    Deref,
    Capture,
    Unknown,
    /// A named part of a modeled value: a catalog content key `{"name"}`
    /// (the text and the bound args of a SQL builder, say). No Go map key
    /// can address it, so it is not a map value at a constant key: it
    /// matches only the same part (and `Unknown`, and a whole or deep
    /// path as any content does). The frontends never emit it — it has no
    /// proto form; the catalog parser makes it.
    Part,
}

impl Content {
    fn tagged(tag: u32, payload: u32) -> Content {
        debug_assert!(payload <= PAYLOAD);
        Content((tag << TAG_SHIFT) | payload)
    }
    pub fn field(id: u32) -> Content {
        Self::tagged(0, id)
    }
    pub fn element() -> Content {
        Self::tagged(1, 0)
    }
    pub fn map_value() -> Content {
        Self::tagged(2, 0)
    }
    pub fn map_value_at(constant: u32) -> Content {
        Self::tagged(3, constant)
    }
    pub fn map_key() -> Content {
        Self::tagged(4, 0)
    }
    pub fn deref() -> Content {
        Self::tagged(5, 0)
    }
    pub fn capture(k: u32) -> Content {
        Self::tagged(6, k)
    }
    pub fn unknown() -> Content {
        Self::tagged(7, 0)
    }
    /// A named part of a modeled value: the payload is the part's name in
    /// the constant table. Made by the catalog parser for `{"name"}`.
    pub fn part(constant: u32) -> Content {
        Self::tagged(8, constant)
    }
    /// Elements, map values and the like have one name for all places of
    /// their kind: a list of lists has it two times.
    fn has_no_name(self) -> bool {
        use ContentKind::*;
        matches!(self.kind(), Element | MapValue | MapKey | Deref)
    }
    pub fn kind(self) -> ContentKind {
        match self.0 >> TAG_SHIFT {
            0 => ContentKind::Field,
            1 => ContentKind::Element,
            2 => ContentKind::MapValue,
            3 => ContentKind::MapValueAt,
            4 => ContentKind::MapKey,
            5 => ContentKind::Deref,
            6 => ContentKind::Capture,
            7 => ContentKind::Unknown,
            8 => ContentKind::Part,
            _ => ContentKind::Unknown,
        }
    }
    /// A part that a text, a number or a bool does not have.
    pub fn is_part_of_object(self) -> bool {
        matches!(
            self.kind(),
            ContentKind::Field | ContentKind::Deref | ContentKind::Capture
        )
    }
    pub fn payload(self) -> u32 {
        self.0 & PAYLOAD
    }

    /// The match relation. It is not equality and it is not transitive:
    /// `Unknown` matches each content, `MapValue` matches each `MapValueAt`,
    /// and two `MapValueAt` match only with the same key. A named part
    /// matches only itself (and `Unknown`): a map value under an unknown
    /// key, a map value at a constant key, and a map key are things a Go
    /// map can address; a named part of a modeled value is not.
    pub fn matches(self, other: Content) -> bool {
        if self == other {
            return true;
        }
        let (a, b) = (self.kind(), other.kind());
        if a == ContentKind::Unknown || b == ContentKind::Unknown {
            return true;
        }
        if a == ContentKind::Part || b == ContentKind::Part {
            // a part is no map value at a constant key, so a fact at a
            // variable key (`MapValue`, `{}`) does not match it: the run
            // counts these refusals
            let other_kind = if a == ContentKind::Part { b } else { a };
            if matches!(other_kind, ContentKind::MapValue | ContentKind::MapValueAt) {
                tally(Tally::NamedPartRefused, 1);
            }
            return false;
        }
        matches!(
            (a, b),
            (ContentKind::MapValue, ContentKind::MapValueAt)
                | (ContentKind::MapValueAt, ContentKind::MapValue)
        )
    }
}

impl fmt::Debug for Content {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.kind() {
            ContentKind::Field => write!(f, "f{}", self.payload()),
            ContentKind::Element => write!(f, "[]"),
            ContentKind::MapValue => write!(f, "{{}}"),
            ContentKind::MapValueAt => write!(f, "{{k{}}}", self.payload()),
            ContentKind::Part => write!(f, "{{part{}}}", self.payload()),
            ContentKind::MapKey => write!(f, "{{key}}"),
            ContentKind::Deref => write!(f, "^"),
            ContentKind::Capture => write!(f, "cap{}", self.payload()),
            ContentKind::Unknown => write!(f, "?"),
        }
    }
}

const PAD: Content = Content(u32::MAX);

/// A path of at most `K` contents. `rest` says: "and something more below,
/// path unknown" (written `.*`).
///
/// A path stands for all that is below its end. The input path of a row can
/// leave out places there: the function gives them a new value before it reads
/// the object, so the row does not read what they held. When a row does not say
/// where below its output path the data is (after a decoder filled an object),
/// the output path leaves out the places that got a new value after that.
#[derive(Copy, Clone, Eq, PartialEq)]
pub struct Path {
    items: [Content; K],
    /// `rest` in the first bit, then the length, and from `BUT` on the number
    /// of the set of places that are left out, 0: none.
    end: u32,
}

const BUT: u32 = 5;
/// The largest number of a set that a path can have.
pub(super) const LAST_SET: u32 = u32::MAX >> BUT;

impl Ord for Path {
    fn cmp(&self, other: &Self) -> Ordering {
        // the length decides before `rest`
        let content = |p: &Self| (p.items, p.end & ((1 << BUT) - 1));
        content(self)
            .cmp(&content(other))
            .then_with(|| left_out::order(self.but(), other.but()))
    }
}

impl PartialOrd for Path {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

/// The solver looks up paths all the time, and most paths are short.
#[allow(clippy::derived_hash_with_manual_eq)]
impl std::hash::Hash for Path {
    fn hash<H: std::hash::Hasher>(&self, h: &mut H) {
        h.write_u64(self.end as u64);
        for two in self.items().chunks(2) {
            h.write_u64(two[0].0 as u64 | (two.get(1).map_or(0, |c| c.0) as u64) << 32);
        }
    }
}

/// How many places one path can leave out. A path that leaves out fewer places
/// stands for more, so a limit here loses no flow.
const MAX_LEFT_OUT: usize = 16;

/// What a printer does with a place.
#[derive(Eq, PartialEq)]
enum Print {
    Shows,
    Hides,
    /// It depends on what comes below, and this printer decides.
    Open(u8),
}

impl Path {
    pub const EMPTY: Path = Path {
        items: [PAD; K],
        end: 0,
    };

    /// The path that reads or holds everything below the root.
    pub const DEEP: Path = Path {
        items: [PAD; K],
        end: 1,
    };

    fn but(&self) -> u32 {
        self.end >> BUT
    }

    fn set_but(&mut self, number: u32) {
        self.end = self.end & ((1 << BUT) - 1) | number << BUT;
    }

    fn set_len(&mut self, len: usize) {
        self.end = self.end & !(((1 << BUT) - 1) & !1) | (len as u32) << 1;
    }

    fn set_rest(&mut self, rest: bool) {
        self.end = self.end & !1 | rest as u32;
    }

    /// The places that the path leaves out, from its end down.
    fn without(&self) -> Option<Rc<Without>> {
        (self.but() > 0).then(|| left_out::get(self.but()))
    }

    /// The printers of the program that is solved in this thread.
    pub fn set_printers(printers: Vec<Printer>) {
        left_out::set_printers(printers);
    }

    /// The path that leaves out what the printer with this index does not show.
    pub fn printed_by(mut self, printer: u8) -> Path {
        let mut set = self.without().map(|s| (*s).clone()).unwrap_or_default();
        set.printer = printer + 1;
        self.set_but(left_out::number(set));
        self
    }

    /// The path without the places `more`, which start at its end.
    pub fn leave_out(mut self, more: impl IntoIterator<Item = Path>) -> Path {
        let old_set = self.without();
        let printer = old_set.as_ref().map_or(0, |s| s.printer);
        let mut all: BTreeSet<Path> = old_set.map(|s| s.places.clone()).unwrap_or_default();
        let old = all.len();
        all.extend(
            more.into_iter()
                .filter(|p| !p.items().is_empty())
                .map(|p| p.whole().without_rest()),
        );
        if all.len() == old {
            return self;
        }
        // a place below another one that is left out says nothing new
        let mut set: BTreeSet<Path> = BTreeSet::new();
        for p in &all {
            if set.len() < MAX_LEFT_OUT
                && !(1..p.len()).any(|n| all.contains(&Path::of(&p.items()[..n])))
            {
                set.insert(*p);
            }
        }
        self.set_but(left_out::number(Without {
            places: set,
            printer,
        }));
        self
    }

    /// The first path, in the order of the paths, that is below this one. All
    /// that are below come after it, and before the path itself.
    pub fn first_below(&self) -> Path {
        let mut p = Path {
            items: [Content(0); K],
            ..Path::EMPTY
        };
        p.items[..self.len()].copy_from_slice(self.items());
        p
    }

    /// The path with all that is below its end.
    pub fn whole(mut self) -> Path {
        self.set_but(0);
        self
    }

    /// Does the path leave out the place `tail` below its end?
    pub fn leaves_out(&self, tail: &[Content]) -> bool {
        self.without().is_some_and(|s| {
            s.places.iter().any(|p| tail.starts_with(p.items()))
                || self.prints(s.printer, tail) == Print::Hides
        })
    }

    /// What the printer, as its index plus one, does with the place `tail`.
    fn prints(&self, mut printer: u8, tail: &[Content]) -> Print {
        if printer == 0 {
            return Print::Shows;
        }
        left_out::with_printers(|printers| {
            for c in tail {
                match c.kind() {
                    ContentKind::Element
                    | ContentKind::MapValue
                    | ContentKind::MapValueAt
                    | ContentKind::MapKey => match printers[printer as usize - 1].elements {
                        Elements::Same => {}
                        Elements::Shown => return Print::Shows,
                        Elements::By(next) => printer = next + 1,
                    },
                    ContentKind::Field => {
                        let p = &printers[printer as usize - 1];
                        match (p.fields.get(&c.payload()), p.below) {
                            (Some(false), _) => return Print::Hides,
                            (None, Some(below)) => {
                                printer =
                                    p.below_part.get(&c.payload()).copied().unwrap_or(below) + 1
                            }
                            _ => return Print::Shows,
                        }
                    }
                    _ => return Print::Shows,
                }
            }
            Print::Open(printer)
        })
    }

    /// The places that the path leaves out below the place `tail`, from there
    /// down.
    fn left_out_below(&self, tail: &[Content]) -> Vec<Path> {
        let Some(s) = self.without() else {
            return Vec::new();
        };
        let below = s
            .places
            .iter()
            .filter(|p| p.len() > tail.len() && p.items().starts_with(tail));
        below.map(|p| p.suffix(tail.len())).collect()
    }

    /// The printer, as its index plus one, that still decides about the
    /// places below the place `tail`.
    fn printer_below(&self, tail: &[Content]) -> u8 {
        match self.prints(self.without().map_or(0, |s| s.printer), tail) {
            Print::Open(printer) => printer,
            _ => 0,
        }
    }

    /// The path that leaves out what `reader` leaves out, when `reader` reads
    /// the value of this path at `tail` below the end of `reader`.
    pub fn read_by(self, reader: &Path, tail: &[Content]) -> Path {
        if reader.but() == 0 {
            return self;
        }
        let out = self.leave_out(reader.left_out_below(tail));
        match (reader.printer_below(tail), out.printer_below(&[])) {
            (printer @ 1.., 0) => out.printed_by(printer - 1),
            _ => out,
        }
    }

    /// Does the path leave out a place?
    pub fn leaves_out_some(&self) -> bool {
        self.but() > 0
    }

    /// The path without the places that `reader` leaves out below the place
    /// `tail`, which is the end of this path.
    pub fn also_without(self, reader: &Path, tail: &[Content]) -> Path {
        match reader.but() {
            0 => self,
            _ => self.leave_out(reader.left_out_below(tail)),
        }
    }

    /// The path that stands for all that this one and `other` stand for, when
    /// they are the same up to the places that they leave out.
    pub fn with_places_of(self, other: &Path) -> Path {
        let places = |p: &Path| p.without().map(|s| s.places.clone()).unwrap_or_default();
        let both = |a: &Path, b: &Path| {
            let out = |p: &Path| b.leaves_out(p.items());
            places(a).into_iter().filter(out).collect::<Vec<_>>()
        };
        let out = both(&self, other).into_iter().chain(both(other, &self));
        self.whole().leave_out(out)
    }

    /// Build from items. Items that do not fit (see [`fitting`]) are cut and
    /// the flag is set; the second value tells whether items were cut.
    pub fn from_items(items: &[Content], rest: bool) -> (Path, bool) {
        let mut p = Path::EMPTY;
        let n = fitting(items);
        p.items[..n].copy_from_slice(&items[..n]);
        p.set_len(n);
        let cut = n < items.len();
        p.set_rest(rest || cut);
        (p, cut)
    }

    /// Build a path from one item, or from items of another path: they fit.
    pub fn of(items: &[Content]) -> Path {
        assert!(items.len() <= K, "the path is too long");
        let mut p = Path::EMPTY;
        p.items[..items.len()].copy_from_slice(items);
        p.set_len(items.len());
        p.set_rest(false);
        p
    }

    /// The number of items. A path with no items can still have an open end:
    /// [`Path::is_itself`] asks for both.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        (self.end >> 1) as usize & ((1 << (BUT - 1)) - 1)
    }
    /// No items and no open end: the place itself, and nothing below it.
    pub fn is_itself(&self) -> bool {
        self.end & ((1 << BUT) - 1) == 0
    }
    pub fn rest(&self) -> bool {
        self.end & 1 == 1
    }
    pub fn items(&self) -> &[Content] {
        &self.items[..self.len()]
    }
    pub fn item(&self, i: usize) -> Content {
        self.items[i]
    }
    pub fn with_rest(mut self) -> Path {
        self.set_rest(true);
        self
    }
    pub fn without_rest(mut self) -> Path {
        self.set_rest(false);
        self
    }

    /// The path after the first `from` items. The flag stays.
    pub fn suffix(&self, from: usize) -> Path {
        let mut p = Path::EMPTY;
        let n = self.len().saturating_sub(from);
        p.items[..n].copy_from_slice(&self.items[from.min(self.len())..self.len()]);
        p.end = self.end;
        p.set_len(n);
        p
    }

    /// `self` followed by `tail`. Items that do not fit are cut and the flag is set;
    /// the second value tells whether items were cut. A path that is already
    /// open (`.*`) swallows the tail.
    pub fn concat(&self, tail: Path) -> (Path, bool) {
        let _t = crate::probe::Timer::begin(crate::probe::Event::PathConcat);
        if self.rest() {
            return (*self, false);
        }
        let (head, below) = (self.items(), tail.items());
        let mut all = [PAD; 2 * K];
        all[..head.len()].copy_from_slice(head);
        all[head.len()..][..below.len()].copy_from_slice(below);
        let all = &all[..head.len() + below.len()];
        let (mut p, cut) = Path::from_items(all, tail.rest());
        if !cut {
            p.set_but(tail.but());
            p = p.read_by(self, tail.items());
        }
        (p, cut)
    }

    /// `self` is the same as `other` or a part of it, with the match relation.
    pub fn first_matches(&self, c: Content) -> bool {
        !self.items().is_empty() && self.items[0].matches(c)
    }

    /// Can the two paths lead to the same place, or one of them to a place
    /// below the other?
    pub fn meets(&self, other: Path) -> bool {
        let (a, b) = (self.items(), other.items());
        a.iter().zip(b).all(|(a, b)| a.matches(*b))
            && !(other.but() > 0 && a.len() > b.len() && other.leaves_out(&a[b.len()..]))
            && !(self.but() > 0 && b.len() > a.len() && self.leaves_out(&b[a.len()..]))
    }

    /// `other` covers `self`: each concrete path that `self` stands for
    /// is one that `other` stands for.
    pub fn covered_by(&self, other: &Path) -> bool {
        if other.len() > self.len() {
            return false;
        }
        if other.items()[..] != self.items()[..other.len()] {
            return false;
        }
        // what `other` leaves out, `self` must not have
        let tail = &self.items()[other.len()..];
        if other.leaves_out(tail)
            || other
                .left_out_below(tail)
                .iter()
                .any(|p| !self.leaves_out(p.items()))
        {
            return false;
        }
        let printer = other.printer_below(tail);
        if printer > 0 && self.printer_below(&[]) != printer {
            return false;
        }
        if self.len() == other.len() {
            return other.rest() || !self.rest();
        }
        other.rest()
    }
}

impl fmt::Debug for Path {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut first = true;
        for c in self.items() {
            if !first {
                write!(f, ".")?;
            }
            write!(f, "{:?}", c)?;
            first = false;
        }
        if self.rest() {
            if !first {
                write!(f, ".")?;
            }
            write!(f, "*")?;
        } else if first {
            write!(f, "e")?;
        }
        if let Some(s) = self.without() {
            s.places.iter().try_for_each(|p| write!(f, "-{p:?}"))?;
            if s.printer > 0 {
                write!(f, "-print{}", s.printer)?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_path_from_before_the_setting_still_fits() {
        let (messages, headers) = (Content::field(0), Content::field(1));
        let (path, _) = Path::from_items(&[messages, headers], false);
        set_loops([true, true].into_iter());
        assert_eq!(Path::of(path.items()), path);
        let (short, was_cut) = Path::from_items(path.items(), false);
        assert_eq!((short.items(), was_cut), (&[messages][..], true));
        set_loops(std::iter::empty());
    }
}
