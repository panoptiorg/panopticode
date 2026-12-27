//! The labels a value carries beside its taint kinds: where in a URL the
//! value sits, and which barrier types it passed. The labels ride on the
//! rows as facts about the value, joined by union; they change no key, so
//! the path and pair limits are unchanged.

use super::shared::{Fast, Seen, Shared, Table};
use std::cell::{Cell, RefCell};
use std::collections::{BTreeSet, HashMap};

/// The position of a string value inside the URL it may build.
pub const POS_START: u8 = 1; // the value can be the whole URL
pub const POS_AFTER: u8 = 2; // the value sits after a safe prefix
pub const POS_QUERY: u8 = 4; // the value sits in the query part
pub const POS_FRAGMENT: u8 = 8; // the value sits in the fragment

/// The name of a position label, as the catalog writes it.
pub fn position_by_name(name: &str) -> Option<u8> {
    match name {
        "start" => Some(POS_START),
        "after-safe-prefix" => Some(POS_AFTER),
        "query" => Some(POS_QUERY),
        "fragment" => Some(POS_FRAGMENT),
        _ => None,
    }
}

/// The names of a position bitset, for reports.
pub fn position_names(pos: u8) -> Vec<&'static str> {
    let mut out = Vec::new();
    if pos & POS_START != 0 {
        out.push("start");
    }
    if pos & POS_AFTER != 0 {
        out.push("after-safe-prefix");
    }
    if pos & POS_QUERY != 0 {
        out.push("query");
    }
    if pos & POS_FRAGMENT != 0 {
        out.push("fragment");
    }
    out
}

/// The labels of a row. A row in the facts map carries the composed effect
/// of the chain that made it, from the value's seed; a static step or
/// catalog row carries the effect of the one edge. The state of the value
/// is the effect applied to the seed state (`start`, plain).
///
/// Position: `pos_replace` (when non-zero) is the position the edge gives
/// the value — the step that builds the string decides where the part
/// sits, so it replaces the position the value had; `pos_add` adds labels
/// (an extraction: the part cut out can begin with attacker text).
///
/// Types: `ty_clear` says the value passed a barrier node (its class or
/// named type is in a sink class's barrier list, or a catalog row labelled
/// it), so it no longer counts as `plain`; `ty_add` names the barrier
/// labels it carries (`simple:<name>`). A conversion back to a string keeps
/// the labels: the machine never clears them again.
#[derive(Copy, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Labels {
    pub pos_replace: u8,
    pub pos_add: u8,
    pub ty_clear: bool,
    pub ty_add: Names,
    /// The route passed a passing origin test (the URL start is fixed).
    /// It decides no class cut; it is a mark on the finding.
    pub origin_fixed: bool,
    /// The route's sink (or the call it flows through) sits at a closed
    /// call site with no targets: the call cannot run. It decides no class
    /// cut; it is a mark on the finding (`unreachable_call`). Of two routes
    /// to one point, both must have it.
    pub unreachable_call: bool,
    /// Each route to this value made a copy of the object (a struct value):
    /// the content is the same, the object is not. A write into the copy
    /// does not go back. A write behind a pointer that lies in the copy does.
    /// It decides no class cut and is no mark. It stays false without
    /// `Limits::object_writes`.
    pub copied: bool,
    /// Of a summary row that writes an argument: the depth of the written
    /// place, the number of path items from the argument down to it. One
    /// more than the length of the output path: the write is somewhere
    /// below that path. 0: no write, or a row that does not say it (a
    /// catalog row). A fact inside a function has 0 here.
    pub write_depth: u8,
    /// The input is a text, a number or a bool: the value went through a
    /// place of such a type as it is (a type assertion of an `any`), so
    /// nothing is below it. False without `Limits::typed_paths`.
    pub no_parts: bool,
    /// Only the value at the input path counts, and not the data in a part of
    /// it. The row ends in a sink that takes a text or an object, and only a
    /// text is an end there (`text_only`).
    pub itself_only: bool,
}

/// A set of label names. Equal sets share one value, so a copy is a pointer.
/// Most values carry no name.
#[derive(Copy, Clone, Default, PartialEq, Eq)]
pub struct Names(Option<Shared<BTreeSet<String>>>);

static NO_NAMES: BTreeSet<String> = BTreeSet::new();

static ALL_NAMES: Table<BTreeSet<String>> = Table::new();

thread_local! {
    static NAMES: Seen<BTreeSet<String>> = const { Seen::of(&ALL_NAMES) };
    /// The union of two sets, by where the sets are.
    static UNIONS: RefCell<HashMap<(usize, usize), Names, Fast>> = RefCell::default();
    static UNIONS_HERE: Cell<usize> = const { Cell::new(usize::MAX) };
}

/// This thread is one of `threads` that solve: it keeps its part of a limited
/// number of unions.
pub(super) fn one_of(threads: usize) {
    UNIONS_HERE.set((1 << 20) / threads);
}

/// What the classes see of a value (see `Labels::look`).
pub type Look = (u8, bool, usize);

impl Names {
    /// Where the set is; 0 without names. Equal sets have one place.
    fn address(self) -> usize {
        self.0.map_or(0, |s| s.address())
    }

    /// The names of the two sets.
    pub fn with(self, other: Names) -> Names {
        match (self.0, other.0) {
            (a, None) => Names(a),
            (None, b) => Names(b),
            (Some(a), Some(b)) if a.address() == b.address() => self,
            (Some(a), Some(b)) => {
                let key = (a.address(), b.address());
                let known = UNIONS.with(|u| u.borrow().get(&key).copied());
                known.unwrap_or_else(|| {
                    let new = a.union(&b).cloned().collect();
                    UNIONS.with(|u| {
                        let mut u = u.borrow_mut();
                        if u.len() >= UNIONS_HERE.get() {
                            u.clear();
                        }
                        u.insert(key, new);
                    });
                    new
                })
            }
        }
    }
    pub fn insert(&mut self, name: String) {
        self.extend([name]);
    }
}

impl std::ops::Deref for Names {
    type Target = BTreeSet<String>;
    fn deref(&self) -> &BTreeSet<String> {
        self.0.as_deref().unwrap_or(&NO_NAMES)
    }
}
impl From<BTreeSet<String>> for Names {
    fn from(names: BTreeSet<String>) -> Names {
        Names((!names.is_empty()).then(|| NAMES.with(|t| t.get(names))))
    }
}
impl FromIterator<String> for Names {
    fn from_iter<I: IntoIterator<Item = String>>(names: I) -> Names {
        names.into_iter().collect::<BTreeSet<String>>().into()
    }
}
impl Extend<String> for Names {
    fn extend<I: IntoIterator<Item = String>>(&mut self, names: I) {
        *self = self.with(names.into_iter().collect());
    }
}
/// By the names, never by the place in memory.
impl Ord for Names {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        (**self).cmp(&**other)
    }
}
impl PartialOrd for Names {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}
impl std::fmt::Debug for Names {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        std::fmt::Debug::fmt(&**self, f)
    }
}

impl Labels {
    /// No label fact: the value keeps what it has.
    pub fn none() -> Labels {
        Labels::default()
    }

    /// The position labels of a source value.
    pub fn position(pos: u8) -> Labels {
        Labels {
            pos_replace: pos,
            ..Labels::default()
        }
    }

    /// Is this the identity (no fact at all)?
    pub fn is_none(&self) -> bool {
        self.pos_replace == 0
            && self.pos_add == 0
            && !self.ty_clear
            && self.ty_add.is_empty()
            && !self.origin_fixed
            && !self.unreachable_call
            && !self.copied
            && self.write_depth == 0
            && !self.no_parts
            && !self.itself_only
    }

    /// `self` first, then `next`: the composition of two edge effects.
    pub fn then(&self, next: &Labels) -> Labels {
        let origin_fixed = self.origin_fixed || next.origin_fixed;
        let unreachable_call = self.unreachable_call || next.unreachable_call;
        let copied = self.copied || next.copied;
        let write_depth = self.write_depth.max(next.write_depth);
        if next.pos_replace != 0 {
            // the downstream edge decides the position outright
            Labels {
                pos_replace: next.pos_replace,
                pos_add: next.pos_add,
                ty_clear: self.ty_clear || next.ty_clear,
                ty_add: self.ty_add.with(next.ty_add),
                origin_fixed,
                unreachable_call,
                copied,
                write_depth,
                no_parts: self.no_parts,
                itself_only: self.itself_only,
            }
        } else {
            Labels {
                pos_replace: self.pos_replace,
                pos_add: self.pos_add | next.pos_add,
                ty_clear: self.ty_clear || next.ty_clear,
                ty_add: self.ty_add.with(next.ty_add),
                origin_fixed,
                unreachable_call,
                copied,
                write_depth,
                no_parts: self.no_parts,
                itself_only: self.itself_only,
            }
        }
    }

    /// The join of two labels that reached the same point by two routes:
    /// the value can carry either, so the result over-approximates both.
    /// The algebra is exact against the state it gives, for every
    /// composition downstream:
    ///
    /// - both routes replace (`const(A)` JOIN `const(B)`): the replace
    ///   force keeps with the union of the sets. The state is the union of
    ///   the two states, with no `start` that neither route had; the
    ///   identity JOIN const(R) = add(R) applied to the source's own set.
    /// - one route replaces, the other does not (the other keeps the seed
    ///   `start`): the replaces degrade to adds, so the state is
    ///   `start` plus every replaced set — the union of the two states.
    ///
    /// Types: the merged value may be the value of either route. It only
    /// loses `plain` (it only counts as a barrier value) when EVERY route
    /// passed a barrier node: one plain route means a non-barrier value can
    /// sit here, and the cut must not drop the finding for it. The simple
    /// names stay the union: a route that carries one keeps the fact that
    /// this point can hold that barrier type.
    pub fn join(&self, other: &Labels) -> Labels {
        let pos_replace = if self.pos_replace != 0 && other.pos_replace != 0 {
            self.pos_replace | other.pos_replace
        } else {
            0
        };
        let dropped = if pos_replace != 0 {
            0
        } else {
            self.pos_replace | other.pos_replace
        };
        Labels {
            pos_replace,
            pos_add: self.pos_add | other.pos_add | dropped,
            ty_clear: self.ty_clear && other.ty_clear,
            ty_add: self.ty_add.with(other.ty_add),
            origin_fixed: self.origin_fixed || other.origin_fixed,
            unreachable_call: self.unreachable_call && other.unreachable_call,
            copied: self.copied && other.copied,
            write_depth: self.write_depth.max(other.write_depth),
            no_parts: self.no_parts && other.no_parts,
            itself_only: self.itself_only && other.itself_only,
        }
    }

    /// The look of the value: equal looks are equal states.
    pub fn look(&self) -> Look {
        let start = if self.pos_replace != 0 {
            self.pos_replace
        } else {
            POS_START
        };
        (start | self.pos_add, self.ty_clear, self.ty_add.address())
    }

    /// The state of the value this effect gives, from the seed state
    /// (`start`, plain, no barrier labels).
    pub fn state(&self) -> LabelsState {
        LabelsState {
            pos: if self.pos_replace != 0 {
                self.pos_replace | self.pos_add
            } else {
                POS_START | self.pos_add
            },
            plain: !self.ty_clear,
            simple: (*self.ty_add).clone(),
        }
    }
}

/// The labels of a value at one point: the effect applied to the seed state.
/// Ordered, so it can key the states of the findings walk: two routes whose
/// states are equal are interchangeable for every class decision.
#[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct LabelsState {
    pub pos: u8,
    pub plain: bool,
    pub simple: BTreeSet<String>,
}
