//! Checked places (`Limits::checked_places`).
//!
//! `if err := check(in); err != nil { return err }; log(in.ID)`: after the
//! test the field holds a value that passed the check. A rule says what such a
//! value is, for example a UUID, and each read of the place gives its value
//! this label. A label takes no finding away. It says for which sink classes
//! the value is harmless.
//!
//! The knowledge goes along the ways of the function, block by block. It
//! starts on a way out of a block whose branch says how the call ended, or that
//! a value is a constant (FACT_CHECKS). Where ways meet, only that stays which
//! is true on each of them. It ends at each step and at each call that can
//! change the place through any name of the object, so it is not necessary to
//! know the names. A place that can change at a moment that is not known is
//! never known.
//!
//! The knowledge is about places, and a call can write into a place by a way
//! that nothing states: a function value that it gets, or a library. The facts
//! show it. So a fact knows which calls put its data into an object
//! (`Local::called`), and for data that a call wrote only that counts which is
//! known without all that was known before this call (`Ways::after`).
//!
//! What is true at each end of the function goes to its callers: when the
//! function ended with this outcome, the place below its parameter is checked.
//! `uuid.MustParse(in.ID)` panics for a bad value. So the call came back at all
//! is an outcome too.

use super::super::order::{Moment, Order};
use super::library::{is_loose, LibraryWrites, Objects, Types};
use super::overwrites::{is_value, writes_bytes, Overwrites, Renewed, Writes};
use super::*;
use crate::catalog::RuleKind;
use crate::ir::Callee;
use crate::proto::{Block, Check, Dispatch, Outcome, SiteKind};
use crate::variables::SharedWrites;
use std::borrow::Cow;
use std::cell::{Cell, RefCell};

/// How often a block can be looked at again, on average, before the function
/// is given up.
const ROUNDS: usize = 20;

/// How many steps back the search for the rules of a check goes.
const RULE_STEPS: usize = 256;

/// How deep a rule can be made from other rules.
const RULE_DEPTH: usize = 8;

/// How many names of one place are looked at.
const NAMES: usize = 64;

/// How many places are looked at in the search for the steps that give a
/// checked value a name.
const PLACES: usize = 1 << 14;

/// How many known items are looked at in one function before it is given up.
const WORK: usize = 1 << 24;

/// How many known items are kept for one function before it is given up.
const HELD: usize = 1 << 20;

/// The outcome of a result of a call: the site, the result, the outcome.
type Ended = (u32, u32, i32);

/// The outcome of a call that came back: it did not panic.
const RETURNED: Outcome = Outcome::Unspecified;

/// What a function can know at one moment.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
enum Known {
    /// The place below the value of the node is checked.
    Place(u32, Path),
    /// It is checked if the call ended so.
    When(Ended, u32, Path),
    /// The place of the second node holds the value of the first node. For a
    /// struct (`Mark::value` is false) this is a copy, and it ends when one of
    /// the two changes.
    Holds(u32, u32, Path),
    /// The call ended so.
    Ended(Ended),
}

/// A value of type bool or error that a block joins where ways meet has an
/// outcome like the result of a call. This bit and its node stand for the call.
const JOINED: u32 = 1 << 31;

/// How a call ended, or the outcome of a joined value. `None`: the check says
/// that a value is a constant.
fn end_of(c: &Check, node: &[u32]) -> Option<Ended> {
    match c.outcome() {
        Outcome::Unspecified => None,
        _ if c.joined => Some((JOINED | node[c.value as usize], 0, c.outcome)),
        _ => Some((c.site, c.result, c.outcome)),
    }
}

/// What is known of a checked place.
#[derive(Clone, Debug, Default, PartialEq)]
struct Mark {
    label: Labels,
    /// The place holds a text, a number or a bool: nothing is below it.
    value: bool,
}

type State = BTreeMap<Known, Mark>;

/// What is known when each block starts. `None`: the block does not run.
type Starts = Vec<Option<Rc<State>>>;

/// What is known on each way out of a block. `None`: the way cannot run.
type OnWay = BTreeMap<(u32, u32), Option<Rc<State>>>;

/// What is known for the readers and at the ends of a function.
#[derive(Default)]
struct Found {
    /// The label of the value that a step reads.
    steps: BTreeMap<u32, Labels>,
    /// The checked places when a call starts: the node, the place, the label.
    calls: BTreeMap<u32, Rc<Vec<(u32, Path, Labels)>>>,
    /// The checked places below the parameters when the function ended so: the
    /// result and the outcome.
    ends: BTreeMap<(u32, i32), OfCaller>,
}

/// The checked places of a function, for its readers and for its callers.
pub(super) struct Checked<'a, W: Weight> {
    /// `None`: nothing is checked.
    ways: Option<Box<Ways<'a, W>>>,
    /// What is known of the data that no call wrote.
    all: Found,
    starts: Starts,
    /// What is known of the data that this call wrote. `None`: too much work.
    after: RefCell<BTreeMap<u32, Option<Rc<Found>>>>,
    /// The label of an argument of a call after this outcome.
    arguments: BTreeMap<(Ended, u32), Labels>,
    /// What the callers get.
    pub(super) guards: Vec<GuardRow>,
    pub(super) never: Vec<(u32, Outcome)>,
    pub(super) reads: Vec<ReadRow>,
}

impl<W: Weight> Default for Checked<'_, W> {
    fn default() -> Self {
        Checked {
            ways: None,
            all: Found::default(),
            starts: Vec::new(),
            after: RefCell::default(),
            arguments: BTreeMap::new(),
            guards: Vec::new(),
            never: Vec::new(),
            reads: Vec::new(),
        }
    }
}

/// The place below the parameter at the position of a call.
type OfCaller = BTreeMap<(u32, Path), Mark>;

/// The items of the way to a place that holds one value at a time.
fn holds_one(c: Content) -> bool {
    matches!(c.kind(), ContentKind::Field | ContentKind::Deref)
}

/// The place `path` below the place `at`.
fn below(at: Path, path: Path) -> Option<Path> {
    let (p, cut) = at.concat(path);
    (!cut).then_some(p)
}

fn join(a: &Mark, b: &Mark) -> Mark {
    Mark {
        label: a.label.join(&b.label),
        value: a.value && b.value,
    }
}

/// The mark of the place in the state. A checked place covers what is below it.
fn of_place(s: &State, n: u32, p: &Path) -> Option<Mark> {
    let items = p.items();
    let all = (0..=items.len()).filter_map(|k| s.get(&Known::Place(n, Path::of(&items[..k]))));
    all.cloned().reduce(|a, b| Mark {
        label: a.label.then(&b.label),
        value: b.value,
    })
}

/// Is the value a constant? An error, a pointer or a map that is one is nil.
fn is_constant(m: &Mark) -> bool {
    m.label.ty_clear && m.label.ty_add == closed_set().label.ty_add
}

/// The mark of a value that is a constant, or one of a few constants.
fn closed_set() -> Mark {
    let mut label = Labels {
        ty_clear: true,
        ..Labels::none()
    };
    label.ty_add.insert("closed_set".to_string());
    Mark { label, value: true }
}

/// The checked places below the value of the node.
fn places_of(s: &State, n: u32) -> impl Iterator<Item = (&Path, &Mark)> {
    s.iter().filter_map(move |(k, m)| match k {
        Known::Place(x, p) if *x == n => Some((p, m)),
        _ => None,
    })
}

/// What is known of the value at the place `at` below the node.
fn part_of(s: &State, n: u32, at: Path) -> Vec<(Path, Mark)> {
    let part = |p: &Path| match p.items().strip_prefix(at.items()) {
        Some(rest) => Some(Path::of(rest)),
        None => at.items().starts_with(p.items()).then_some(Path::EMPTY),
    };
    places_of(s, n)
        .filter_map(|(p, m)| Some((part(p)?, m.clone())))
        .collect()
}

/// The parameters: the node, and the position in a call.
fn params_of(func: &Func) -> Vec<(u32, u32)> {
    let nodes = &func.flow.nodes;
    let has_receiver = nodes.iter().any(|n| n.kind() == NodeKind::NodeReceiver);
    let position = |(i, n): (usize, &crate::proto::Node)| match n.kind() {
        NodeKind::NodeReceiver => Some((i as u32, 0)),
        NodeKind::NodeParam if n.index < func.ndecl => {
            Some((i as u32, n.index + has_receiver as u32))
        }
        _ => None,
    };
    nodes.iter().enumerate().filter_map(position).collect()
}

/// A result that is not a struct value.
fn is_plain_result(n: &crate::proto::Node) -> bool {
    n.kind() == NodeKind::NodeReturn && n.type_class() != TypeClass::TypeStruct
}

/// Does the step give the value itself? A text that gets another type is the
/// same text.
fn is_copy(st: &crate::proto::Step, nodes: &[crate::proto::Node]) -> bool {
    let is_text = |n: u32| nodes[n as usize].type_class() == TypeClass::TypeString;
    st.op() == Op::Copy && !st.other_value
        || st.op() == Op::Derive
            && st.how() == DeriveHow::DeriveConvert
            && is_text(st.from)
            && is_text(st.to)
}

/// The node that stands for each node with the same value: a copy is the value
/// itself when the function gives this node no other value. `flow.same` says
/// less: the variable of a loop is one object with each object that it gets.
fn one_value(func: &Func) -> Vec<u32> {
    let flow = &func.flow;
    let pair = |a: u32, b: u32| (a.min(b), a.max(b));
    let same: HashSet<(u32, u32)> = flow.same.iter().map(|s| pair(s.a, s.b)).collect();
    let mut given = vec![0u32; flow.nodes.len()];
    let steps = flow
        .steps
        .iter()
        .filter(|st| st.op() != Op::Store)
        .map(|st| st.to);
    steps
        .chain(flow.sites.iter().flat_map(|s| s.results.iter().copied()))
        .for_each(|n| given[n as usize] += 1);
    let kind = |n: u32| flow.nodes[n as usize].kind();
    let is_one = |st: &&crate::proto::Step| {
        let whole =
            st.op() == Op::Copy && st.clear.is_none() && !st.other_value && st.from_block == 0;
        whole
            && (st.guard.is_some() || same.contains(&pair(st.from, st.to)))
            && (given[st.to as usize], kind(st.to)) == (1, NodeKind::NodeLocal)
            && kind(st.from) != NodeKind::NodeConst
            && ![st.from, st.to].iter().any(|n| func.variables.contains(n))
    };
    let mut rep: Vec<u32> = (0..flow.nodes.len() as u32).collect();
    let find = |rep: &[u32], mut n: u32| {
        while rep[n as usize] != n {
            n = rep[n as usize];
        }
        n
    };
    for st in flow.steps.iter().filter(is_one) {
        let (a, b) = (find(&rep, st.from), find(&rep, st.to));
        rep[a.max(b) as usize] = a.min(b);
    }
    (0..rep.len() as u32).map(|n| find(&rep, n)).collect()
}

/// The checks that the block states.
fn all_checks(b: &Block) -> impl Iterator<Item = &Check> {
    let only = b
        .endings
        .iter()
        .flat_map(|e| &e.only_when)
        .chain(b.joined.iter().flat_map(|j| &j.only_when));
    b.checks.iter().chain(only)
}

/// The value and the place that are the same after the step: the node of the
/// value, the node of the place, the path.
fn names_of(
    st: &crate::proto::Step,
    node: &[u32],
    nodes: &[crate::proto::Node],
) -> Option<(u32, u32, Path)> {
    let (from, to) = (node[st.from as usize], node[st.to as usize]);
    let c = st.content.as_ref().map(content_of);
    match (st.op(), c) {
        _ if is_copy(st, nodes) => Some((to, from, Path::EMPTY)),
        (Op::Load, Some(c)) if holds_one(c) => Some((to, from, Path::of(&[c]))),
        (Op::Store, Some(c)) if holds_one(c) => Some((from, to, Path::of(&[c]))),
        _ => None,
    }
    .filter(|(v, n, _)| v != n)
}

/// What is true on both ways.
fn meet(a: &State, b: &State) -> State {
    let one = |a: &State, b: &State, out: &mut State| {
        for (k, m) in a {
            let other = match k {
                Known::Place(n, p) => of_place(b, *n, p),
                _ => b.get(k).cloned(),
            };
            if let Some(o) = other {
                out.insert(*k, join(m, &o));
            }
        }
    };
    let mut out = State::new();
    one(a, b, &mut out);
    one(b, a, &mut out);
    out
}

/// The way that the knowledge goes in one function.
struct Ways<'a, W: Weight> {
    prog: &'a Program,
    cat: &'a Catalog,
    callees: Callees<'a, W>,
    func: &'a Func,
    fid: u32,
    shared: &'a SharedWrites,
    order: Order,
    /// What the steps and the calls write.
    writes: Overwrites<'a>,
    /// The node that stands for each node.
    node: Vec<u32>,
    /// The nodes with a text, a number or a bool.
    plain: BTreeSet<u32>,
    /// The nodes that get their value where ways meet: the moment is not
    /// stated.
    floating: BTreeSet<u32>,
    /// The nodes that are the address of an element. One node stands for each
    /// element of a list.
    elements: BTreeSet<u32>,
    /// The values that the function gives to a function that it makes.
    captured: Vec<u32>,
    /// The places that a call checks.
    by_call: BTreeMap<Ended, Vec<(u32, Path, Mark)>>,
    /// The places that a call checks when it comes back at all.
    by_return: BTreeMap<u32, Vec<(u32, Path, Mark)>>,
    /// The same for the data that the call itself puts there before its check.
    by_call_own: BTreeMap<Ended, Vec<(u32, Path, Mark)>>,
    /// The calls that run when the function ends.
    deferred: Vec<u32>,
    /// The steps that give a block the values that it joins, by the block and
    /// the block that the function comes from.
    joins: BTreeMap<(u32, u32), Vec<u32>>,
    /// The outcomes that the function asks for.
    asked: BTreeSet<Ended>,
    /// The other steps of a block that give one node its value from more nodes.
    one_of: BTreeSet<u32>,
    /// The blocks. The facts have none for a function that is one block.
    blocks: Cow<'a, [Block]>,
    /// The results of a call that are the value at a place: the result, the
    /// node and the path of the place.
    reads: BTreeMap<u32, Vec<(u32, u32, Path)>>,
    /// The call and the result that give an error.
    errors: BTreeMap<u32, (u32, u32)>,
    /// The steps that can give a checked value a name, see `names_of`.
    wanted: BTreeSet<(u32, u32, Path)>,
    /// The places that can hold a checked value.
    places: BTreeSet<(u32, Path)>,
    /// The steps that write into an object that no other place holds: the
    /// function has just made it, or it never gives the object away.
    fresh: BTreeSet<u32>,
    /// The struct values, and the variables with a struct that the function
    /// never gives away: nothing else can change a field of them.
    own: BTreeSet<u32>,
    /// The known items that were looked at, see `WORK`.
    work: Cell<usize>,
    /// What changes at a moment, for the items of the places.
    changes: BTreeMap<Moment, BTreeSet<Content>>,
    /// The items of the places for which `changes` says all.
    sure: BTreeSet<Content>,
    /// The moments when an element or a value behind a pointer changes in an
    /// object that the function did not make. `None`: at each moment.
    below: Option<BTreeSet<Moment>>,
}

impl<'a, W: Weight> Ways<'a, W> {
    fn site(&self, s: u32) -> &'a crate::proto::Site {
        &self.func.flow.sites[s as usize]
    }

    fn n(&self, n: u32) -> u32 {
        self.node[n as usize]
    }

    fn class(&self, n: u32) -> TypeClass {
        self.func.flow.nodes[n as usize].type_class()
    }

    /// Can the function know the place at all?
    fn can_know(&self, n: u32, p: &Path) -> bool {
        !p.rest()
            && !self.floating.contains(&n)
            && (p.is_itself() || !self.elements.contains(&n))
            && p.items().iter().all(|c| self.sure.contains(c))
    }

    /// Does the moment change the place below the node, or what lies below the
    /// place?
    fn is_changed(&self, at: Moment, n: u32, p: &Path, value: bool) -> bool {
        let into = self.new_object(at);
        if into.is_some_and(|new| new != n) {
            return false;
        }
        // the first field is in the struct, the next one can be in another object
        let safe = (into.is_none() && self.own.contains(&n)) as usize;
        let here = self.changes.get(&at);
        here.is_some_and(|c| p.items().iter().skip(safe).any(|i| c.contains(i)))
            || !value && self.below.as_ref().is_none_or(|b| b.contains(&at))
    }

    /// The object that the step fills, when no other place holds it.
    fn new_object(&self, at: Moment) -> Option<u32> {
        let Moment::Step(i) = at else { return None };
        self.fresh
            .contains(&i)
            .then(|| self.n(self.func.flow.steps[i as usize].to))
    }

    /// The moment comes: what it changes is not known any more.
    fn change(&self, s: &mut State, at: Moment) {
        if !self.changes.contains_key(&at) && self.below.as_ref().is_some_and(|b| !b.contains(&at))
        {
            return;
        }
        let new = self.new_object(at);
        s.retain(|k, m| match k {
            Known::Place(n, p) | Known::When(_, n, p) => !self.is_changed(at, *n, p, m.value),
            Known::Holds(_, n, p) if m.value => !self.is_changed(at, *n, p, true),
            Known::Holds(v, n, _) => match new {
                Some(new) => new != *v && new != *n,
                None => self.own.contains(v) && self.own.contains(n),
            },
            Known::Ended(_) => true,
        });
    }

    /// The function ends after the block `b`: the deferred calls run. What they
    /// change is not known any more.
    fn run_deferred(&self, b: u32, s: &mut State) {
        let calls = self.deferred.iter().map(|si| Moment::Call(*si));
        calls
            .filter(|at| self.order.reaches(*at, Moment::End(b)))
            .for_each(|at| self.change(s, at));
    }

    /// The node gets a new value.
    fn renew(&self, s: &mut State, n: u32) {
        s.retain(|k, _| match k {
            Known::Place(x, _) => *x != n,
            Known::When(e, x, _) => *x != n && e.0 != JOINED | n,
            Known::Holds(v, x, _) => *v != n && *x != n,
            Known::Ended(e) => e.0 != JOINED | n,
        });
    }

    fn put(&self, s: &mut State, k: Known, m: Mark) {
        let known = match &k {
            Known::Place(n, p) | Known::When(_, n, p) => self.can_know(*n, p),
            Known::Holds(v, n, p) => {
                self.wanted.contains(&(*v, *n, *p))
                    && !self.floating.contains(v)
                    && self.can_know(*n, p)
            }
            Known::Ended(_) => true,
        };
        if !known {
            return;
        }
        s.entry(k)
            .and_modify(|old| old.label = old.label.then(&m.label))
            .or_insert(m);
    }

    /// The place, and each other place that holds the same value now.
    fn names(&self, s: &State, n: u32, p: Path) -> Vec<(u32, Path)> {
        let mut out = vec![(n, p)];
        let mut at = 0;
        while let Some(&(n, p)) = out.get(at) {
            at += 1;
            for k in s.keys() {
                let Known::Holds(v, x, q) = k else { continue };
                // the place that holds the value n, and each value that a
                // place on the way to p holds
                let at_place = below(*q, p).filter(|_| *v == n).map(|p| (*x, p));
                let of_value = p
                    .items()
                    .strip_prefix(q.items())
                    .filter(|_| *x == n)
                    .map(|p| (*v, Path::of(p)));
                for new in at_place.into_iter().chain(of_value) {
                    if !out.contains(&new) && out.len() < NAMES {
                        out.push(new);
                    }
                }
            }
        }
        out
    }

    /// The names of the place, and the mark for each of them. When one name is a
    /// node with a text, a number or a bool, then the value is one: it can be in
    /// an interface at this place.
    fn marked(&self, s: &State, n: u32, p: Path, m: &Mark) -> Vec<(u32, Path, Mark)> {
        let all = self.names(s, n, p);
        let plain = |(n, p): &(u32, Path)| p.is_itself() && self.plain.contains(n);
        let m = Mark {
            value: m.value || all.iter().any(plain),
            ..m.clone()
        };
        all.into_iter().map(|(n, p)| (n, p, m.clone())).collect()
    }

    /// The step runs. Returns the label of the value that it reads.
    fn step(&self, i: u32, s: &mut State) -> Labels {
        let st = &self.func.flow.steps[i as usize];
        let (from, to) = (self.n(st.from), self.n(st.to));
        let c = st.content.as_ref().map(content_of);
        let is_address = self.writes.takes_address(i);
        if st.op() == Op::Store {
            if is_address {
                return Labels::none();
            }
            let read = of_place(s, from, &Path::EMPTY);
            self.change(s, Moment::Step(i));
            if let Some(at) = c.filter(|c| holds_one(*c)).map(|c| Path::of(&[c])) {
                self.hold(s, from, to, at, self.same(st));
            }
            return read.map(|m| m.label).unwrap_or_default();
        }
        let at = match (st.op(), c) {
            (Op::Load, Some(c)) if holds_one(c) => Some(Path::of(&[c])),
            _ if is_copy(st, &self.func.flow.nodes) => Some(Path::EMPTY),
            _ => None,
        };
        let place = at.unwrap_or(match c {
            Some(c) if st.op() == Op::Load => Path::of(&[c]),
            _ => Path::EMPTY,
        });
        let read = of_place(s, from, &place).filter(|_| !is_address);
        if from == to {
            self.change(s, Moment::Step(i));
            if st.op() != Op::Copy {
                self.renew(s, to);
            }
            return read.map(|m| m.label).unwrap_or_default();
        }
        // what is known of the value that the new node gets
        let gets = at.map(|at| part_of(s, from, at)).unwrap_or_default();
        // a struct value that goes into an object changes each field
        self.change(s, Moment::Step(i));
        self.renew(s, to);
        // the node gets one of more values
        if self.one_of.contains(&i) {
            return read.map(|m| m.label).unwrap_or_default();
        }
        for (p, m) in gets {
            self.put(s, Known::Place(to, p), m);
        }
        if let Some(at) = at {
            self.put(s, Known::Holds(to, from, at), self.same(st));
        }
        read.map(|m| m.label).unwrap_or_default()
    }

    /// The mark of `Known::Holds` after the step.
    fn same(&self, st: &crate::proto::Step) -> Mark {
        Mark {
            value: !self.has_own_parts(st.from) && !self.has_own_parts(st.to),
            ..Mark::default()
        }
    }

    /// Can a copy of the value have parts of its own? An array is a value too,
    /// and its class is the one of a list.
    fn has_own_parts(&self, n: u32) -> bool {
        matches!(
            self.class(n),
            TypeClass::TypeStruct | TypeClass::TypeCollection
        )
    }

    /// The place `at` of the object `to` holds the value of the node `from`.
    fn hold(&self, s: &mut State, from: u32, to: u32, at: Path, same: Mark) {
        let mut known: Vec<(Path, Mark)> = places_of(s, from)
            .filter_map(|(p, m)| Some((below(at, *p)?, m.clone())))
            .collect();
        known.extend(
            self.constant(from)
                .filter(|_| self.places.contains(&(to, at)))
                .map(|m| (at, m)),
        );
        for (p, m) in known {
            self.put(s, Known::Place(to, p), m);
        }
        self.put(s, Known::Holds(from, to, at), same);
    }

    /// The mark of a constant.
    fn constant(&self, n: u32) -> Option<Mark> {
        (self.func.flow.nodes[n as usize].kind() == NodeKind::NodeConst).then(closed_set)
    }

    /// The function comes into the block `b` from the block `p`: the values that
    /// the block joins get theirs, all at once.
    fn arrive(&self, b: u32, p: u32, mut s: State) -> State {
        let Some(steps) = self.joins.get(&(b, p)) else {
            return s;
        };
        let steps = steps.iter().map(|i| &self.func.flow.steps[*i as usize]);
        let known = |st: &crate::proto::Step| -> Vec<(Path, Mark)> {
            let places = places_of(&s, self.n(st.from)).map(|(p, m)| (*p, m.clone()));
            places
                .chain(self.constant(st.from).map(|m| (Path::EMPTY, m)))
                .collect()
        };
        // a node can get one of several values from the same block: only what is
        // true for each of them counts
        let mut new: BTreeMap<u32, (State, Vec<&crate::proto::Step>)> = BTreeMap::new();
        for st in steps {
            let to = self.n(st.to);
            let places = known(st)
                .into_iter()
                .map(|(p, m)| (Known::Place(to, p), m))
                .collect();
            new.entry(to)
                .and_modify(|(all, from)| {
                    *all = meet(all, &places);
                    from.push(st);
                })
                .or_insert((places, vec![st]));
        }
        for to in new.keys() {
            self.renew(&mut s, *to);
        }
        for (to, (known, from)) in &new {
            for (k, m) in known {
                self.put(&mut s, *k, m.clone());
            }
            if let [st] = from[..] {
                if !new.contains_key(&self.n(st.from)) {
                    let holds = Known::Holds(*to, self.n(st.from), Path::EMPTY);
                    self.put(&mut s, holds, self.same(st));
                }
            }
        }
        s
    }

    /// What is known when the block `b` starts. `on`: the blocks that the
    /// function can come from, and what is known on the way. `None`: no way
    /// runs.
    fn start_of(&self, b: u32, on: &[(u32, &Rc<State>)]) -> Option<Rc<State>> {
        let block = &self.blocks[b as usize];
        if block.joined.is_empty() && !on.iter().any(|(p, _)| self.joins.contains_key(&(b, *p))) {
            let mut all = on.iter().map(|(_, s)| Rc::clone(s));
            let first = all.next()?;
            return Some(all.fold(first, |a, x| if a == x { a } else { Rc::new(meet(&a, &x)) }));
        }
        self.work.set(
            self.work.get()
                + on.iter().map(|(_, s)| s.len()).sum::<usize>() * (1 + block.joined.len()),
        );
        let mut all: Option<State> = None;
        for (p, s) in on {
            let now = self.arrive(b, *p, State::clone(s));
            all = Some(all.map_or(now.clone(), |all| meet(&all, &now)));
        }
        let mut all = all?;
        // what is true when a joined value has the outcome
        let mut when: BTreeMap<Ended, OfCaller> = BTreeMap::new();
        for j in &block.joined {
            let e = (JOINED | self.n(j.value), 0, j.outcome);
            for (p, s) in on
                .iter()
                .filter(|(p, _)| self.asked.contains(&e) && p + 1 == j.from)
            {
                let mut s = State::clone(s);
                if j.only_when.iter().all(|c| self.learn(c, &mut s)) {
                    let place = |(k, m)| match k {
                        Known::Place(n, p) => Some(((n, p), m)),
                        _ => None,
                    };
                    let now = self
                        .arrive(b, *p, s)
                        .into_iter()
                        .filter_map(place)
                        .collect();
                    let old = when.remove(&e);
                    when.insert(e, on_each(old, now));
                }
            }
        }
        for (e, ((n, p), m)) in when
            .into_iter()
            .flat_map(|(e, places)| places.into_iter().map(move |x| (e, x)))
        {
            if of_place(&all, n, &p).as_ref() != Some(&m) {
                self.put(&mut all, Known::When(e, n, p), m);
            }
        }
        Some(Rc::new(all))
    }

    /// An error that is nil is the end of the call that gave it.
    fn gave(&self, n: u32, p: &Path) -> Option<Ended> {
        self.errors
            .get(&n)
            .filter(|_| p.is_itself())
            .map(|(s, r)| (*s, *r, Outcome::Nil as i32))
    }

    /// The call runs.
    fn call(&self, si: u32, s: &mut State) {
        if !self.deferred.contains(&si) {
            self.change(s, Moment::Call(si));
        }
        for r in &self.site(si).results {
            self.renew(s, self.n(*r));
        }
        s.retain(|k, _| !matches!(k, Known::Ended(e) | Known::When(e, _, _) if e.0 == si));
        for (v, n, at) in self.reads.get(&si).into_iter().flatten() {
            for (p, m) in part_of(s, *n, *at) {
                self.put(s, Known::Place(*v, p), m);
            }
            self.put(
                s,
                Known::Holds(*v, *n, *at),
                Mark {
                    value: !self.has_own_parts(*v),
                    ..Mark::default()
                },
            );
        }
        let of = (si, 0, i32::MIN)..=(si, u32::MAX, i32::MAX);
        for (e, places) in self.by_call.range(of) {
            for (n, p, m) in places {
                for (n, p, m) in self.marked(s, *n, *p, m) {
                    self.put(s, Known::When(*e, n, p), m);
                }
            }
        }
        let mut ends = Vec::new();
        for (n, p, m) in self.by_return.get(&si).into_iter().flatten() {
            for (n, p, m) in self.marked(s, *n, *p, m) {
                ends.extend(self.gave(n, &p).filter(|_| is_constant(&m)));
                self.put(s, Known::Place(n, p), m);
            }
        }
        // when it cannot be, the call never comes back: what is known is true
        // where nothing runs
        self.ended(ends, s);
    }

    /// The call `si` put data into an object: nothing that was known before says
    /// anything of this data. Only what the call itself says of it.
    fn forget(&self, si: u32, s: &mut State) {
        let gives = self.reads.get(&si).map_or(&[][..], |r| &r[..]);
        s.retain(|k, _| match k {
            Known::Ended(_) => true,
            Known::Holds(v, n, p) => gives.contains(&(*v, *n, *p)),
            Known::Place(..) | Known::When(..) => false,
        });
        for (e, places) in self
            .by_call_own
            .range((si, 0, i32::MIN)..=(si, u32::MAX, i32::MAX))
        {
            for (n, p, m) in places {
                let k = if e.2 == RETURNED as i32 {
                    Known::Place(*n, *p)
                } else {
                    Known::When(*e, *n, *p)
                };
                self.put(s, k, m.clone());
            }
        }
    }

    /// The steps and the calls of the block run. `of`: the data that this call
    /// writes, or all data. `each`: called with what is known just before a
    /// call, and with the label of what a step read.
    fn block(
        &self,
        b: u32,
        s: &mut State,
        of: Option<u32>,
        mut each: impl FnMut(Moment, &State, Labels),
    ) {
        let (steps, sites) = self.order.of_block(b);
        let mut calls = sites.peekable();
        let first = steps.start;
        for i in steps.clone().chain([steps.end]) {
            self.work.set(self.work.get() + s.len());
            if self.work.get() > WORK {
                return s.clear();
            }
            while let Some(c) = calls.next_if(|c| i == steps.end || self.site(*c).step <= i - first)
            {
                each(Moment::Call(c), s, Labels::none());
                self.call(c, s);
                if of == Some(c) {
                    self.forget(c, s);
                }
            }
            // the values that the block joins came with the way, see `arrive`
            if i < steps.end && self.func.flow.steps[i as usize].from_block == 0 {
                let read = self.step(i, s);
                each(Moment::Step(i), s, read);
            }
        }
    }

    /// The check is true now. `false`: it cannot be true.
    fn learn(&self, c: &Check, s: &mut State) -> bool {
        let mut ends: Vec<Ended> = end_of(c, &self.node).into_iter().collect();
        if ends.is_empty() || c.joined && c.outcome() == Outcome::Nil {
            for (n, p) in self.names(s, self.n(c.value), Path::EMPTY) {
                ends.extend(self.gave(n, &p).filter(|e| !ends.contains(e)));
                self.put(s, Known::Place(n, p), closed_set());
            }
        }
        self.ended(ends, s)
    }

    /// The calls ended so. `false`: one of them cannot end so.
    fn ended(&self, mut ends: Vec<Ended>, s: &mut State) -> bool {
        let mut at = 0;
        while let Some(&e) = ends.get(at) {
            at += 1;
            let other =
                |k: &Known| matches!(k, Known::Ended(x) if (x.0, x.1) == (e.0, e.1) && x.2 != e.2);
            if s.keys().any(other) || !self.can_end(e) {
                return false;
            }
            let now: Vec<(u32, Path, Mark)> = s
                .iter()
                .filter_map(|(k, m)| match k {
                    Known::When(x, n, p) if *x == e => Some((*n, *p, m.clone())),
                    _ => None,
                })
                .collect();
            for (n, p, m) in now {
                ends.extend(
                    self.gave(n, &p)
                        .filter(|e| is_constant(&m) && !ends.contains(e)),
                );
                self.put(s, Known::Place(n, p), m);
            }
            s.insert(Known::Ended(e), Mark::default());
        }
        true
    }

    /// Can the call end so? A function that always gives an error does not end
    /// without one.
    fn can_end(&self, (si, r, o): Ended) -> bool {
        if si & JOINED != 0 {
            return true;
        }
        let info = &self.func.sites[si as usize];
        let known = self.site(si).dispatch() == Dispatch::Static || info.closed;
        let never = |c: &Candidate| match c.callee {
            Callee::Func(g) => {
                let sum = self.callees.summary(g);
                sum.is_some_and(|s| s.never.iter().any(|(x, y)| *x == r && *y as i32 == o))
            }
            Callee::Extern(_) => {
                let constant = |a: u32| {
                    let n = &self.func.flow.nodes[*self.site(si).args.get(a as usize)? as usize];
                    (n.kind() == NodeKind::NodeConst)
                        .then(|| self.prog.consts[n.const_text as usize].as_str())
                };
                self.cat.never(self.prog.callee_name(c.callee), o, constant)
            }
        };
        !known || info.candidates.is_empty() || !info.candidates.iter().all(never)
    }

    /// The state at the end of the block, on its way number `w`. `None`: the
    /// way cannot run.
    fn way(&self, b: &Block, w: u32, end: &Rc<State>) -> Option<Rc<State>> {
        let mut checks = b.checks.iter().filter(|c| c.way == w).peekable();
        if checks.peek().is_none() {
            return Some(Rc::clone(end));
        }
        let mut s = State::clone(end);
        checks.all(|c| self.learn(c, &mut s)).then(|| Rc::new(s))
    }

    /// What is known at the end of the block. `None`: the block does not run.
    fn end(&self, b: u32, starts: &Starts, of: Option<u32>) -> Option<State> {
        let mut s = State::clone(starts[b as usize].as_ref()?);
        self.block(b, &mut s, of, |_, _, _| {});
        Some(s)
    }

    /// The block of the call that writes the data.
    fn block_of(&self, of: Option<u32>) -> Option<u32> {
        self.order.block_of(Moment::Call(of?))
    }

    /// What is known when each block starts, and on its ways out, of the data
    /// `of`, see `block`. A block that the data does not come to has nothing
    /// here. `all`: the starts for all data. `None`: too much work, or too much
    /// to keep.
    fn starts(&self, of: Option<u32>, all: &Starts) -> Option<(Starts, OnWay)> {
        let blocks = &self.blocks;
        let mut into: Vec<Vec<(u32, u32)>> = vec![Vec::new(); blocks.len()];
        let mut always_empty = vec![false; blocks.len()];
        always_empty[0] = true;
        for (i, b) in blocks.iter().enumerate() {
            for (w, t) in b.succs.iter().enumerate() {
                into[*t as usize].push((i as u32, w as u32));
            }
            // the block that runs after a recovered panic knows nothing
            if let [.., s, last] = b.succs[..] {
                if s == last {
                    always_empty[s as usize] = true;
                }
            }
        }
        into.iter()
            .enumerate()
            .filter(|(_, p)| p.is_empty())
            .for_each(|(i, _)| always_empty[i] = true);
        let mut ways = OnWay::new();
        let mut start: Starts = vec![None; blocks.len()];
        let size = |s: &Option<Rc<State>>| s.as_ref().map_or(0, |s| s.len());
        let mut held = 0;
        let mut work: BTreeSet<u32> = BTreeSet::new();
        let leave = |b: u32, s: State, ways: &mut OnWay, work: &mut BTreeSet<u32>| -> isize {
            let s = Rc::new(s);
            let block = &blocks[b as usize];
            let mut more = 0;
            for (w, t) in block.succs.iter().enumerate() {
                let way = self.way(block, w as u32, &s);
                more += size(&way) as isize;
                let old = ways.insert((b, w as u32), way);
                more -= old.as_ref().map_or(0, size) as isize;
                if old.as_ref() != ways.get(&(b, w as u32)) {
                    work.insert(*t);
                }
            }
            more
        };
        let here = self.block_of(of);
        match here {
            None => work.extend((0..blocks.len() as u32).filter(|b| always_empty[*b as usize])),
            Some(b) => {
                held += self
                    .end(b, all, of)
                    .map_or(0, |s| leave(b, s, &mut ways, &mut work))
            }
        }
        let mut left = ROUNDS * blocks.len();
        while let Some(b) = work.pop_first() {
            left = left
                .checked_sub(1)
                .filter(|_| self.work.get() <= WORK && held <= HELD as isize)?;
            let new = if always_empty[b as usize] {
                Rc::default()
            } else {
                let on: Vec<(u32, &Rc<State>)> = into[b as usize]
                    .iter()
                    .filter_map(|w| Some((w.0, ways.get(w)?.as_ref()?)))
                    .collect();
                let Some(new) = self.start_of(b, &on) else {
                    continue;
                };
                new
            };
            if start[b as usize].as_ref() == Some(&new) {
                continue;
            }
            held += new.len() as isize;
            held -= size(&start[b as usize].replace(new)) as isize;
            // the call writes the data again before the end of its block
            if here != Some(b) {
                held += self
                    .end(b, &start, of)
                    .map_or(0, |s| leave(b, s, &mut ways, &mut work));
            }
        }
        Some((start, ways))
    }

    /// Does the step take the text at this moment? A second name of a list or of
    /// a pointer takes none: what the list gets later has this name too. The
    /// frontend states the copy of a value after a test at the first use of the
    /// copy, and this use can be on one way only. Who reads the text behind such
    /// a step gets the mark for its own moment.
    fn takes_text(&self, i: u32) -> bool {
        let st = &self.func.flow.steps[i as usize];
        st.guard.is_none() && (is_value(self.class(st.from)) || is_value(self.class(st.to)))
    }

    /// What the readers and the callers can know of the data `of`, see `block`.
    fn found(&self, of: Option<u32>, all: &Starts) -> Option<(Found, Starts)> {
        let (starts, on_way) = self.starts(of, all)?;
        let here = self.block_of(of);
        let mut out = Found::default();
        let mut last: Rc<Vec<(u32, Path, Labels)>> = Rc::default();
        for b in 0..self.blocks.len() as u32 {
            // the data is there when the block starts, or after the call
            let mut there = starts[b as usize].is_some();
            let at_start = if there { &starts } else { all };
            let Some(s) = at_start
                .get(b as usize)
                .and_then(|s| s.as_ref())
                .filter(|_| there || here == Some(b))
            else {
                continue;
            };
            self.block(b, &mut State::clone(s), of, |at, s, read| match at {
                // the call can read what it wrote itself
                Moment::Call(si) if of == Some(si) => there = true,
                _ if !there => {}
                Moment::Step(i) if !read.is_none() && self.takes_text(i) => {
                    out.steps.insert(i, read);
                }
                Moment::Call(si) => {
                    let now = self.at_call(si, s);
                    if *last != now {
                        last = Rc::new(now);
                    }
                    if !last.is_empty() {
                        out.calls.insert(si, Rc::clone(&last));
                    }
                }
                _ => {}
            });
        }
        for ((b, p), steps) in &self.joins {
            let to = self.blocks[*p as usize].succs.iter().enumerate();
            let to = to
                .filter(|(_, t)| *t == b)
                .filter_map(|(w, _)| on_way.get(&(*p, w as u32))?.as_ref());
            let Some(s) = to.cloned().reduce(|a, x| Rc::new(meet(&a, &x))) else {
                continue;
            };
            for i in steps {
                let from = self.func.flow.steps[*i as usize].from;
                if let Some(m) = of_place(&s, self.n(from), &Path::EMPTY)
                    .filter(|m| !m.label.is_none() && self.takes_text(*i))
                {
                    out.steps.insert(*i, m.label);
                }
            }
        }
        out.ends = self.ends(of, all, &starts, &on_way);
        (self.work.get() <= WORK).then_some((out, starts))
    }

    /// The checked places below the parameters.
    fn of_caller(&self, s: &State, params: &[(u32, u32)]) -> OfCaller {
        let place = |(k, m): (&Known, &Mark)| {
            let Known::Place(n, p) = k else { return None };
            let (_, pos) = params.iter().find(|(x, _)| x == n)?;
            Some(((*pos, *p), m.clone()))
        };
        s.iter().filter_map(place).collect()
    }
}

/// The mark of the place. A checked place covers what is below it.
fn mark_of(all: &OfCaller, (n, p): &(u32, Path)) -> Option<Mark> {
    let items = p.items();
    (0..=items.len()).find_map(|k| all.get(&(*n, Path::of(&items[..k]))).cloned())
}

/// What a check says of the arguments, for each candidate the same.
fn on_each(all: Option<OfCaller>, now: OfCaller) -> OfCaller {
    let Some(all) = all else { return now };
    let mut out = OfCaller::new();
    for (a, b) in [(&all, &now), (&now, &all)] {
        out.extend(
            a.iter()
                .filter_map(|(k, m)| Some((*k, join(m, &mark_of(b, k)?)))),
        );
    }
    out
}

impl<'a, W: Weight> Local<'a, W> {
    /// See the module. It runs before the constraints are made.
    pub(super) fn find_checked(&mut self, renewed: &'a [Renewed], library: &LibraryWrites) {
        let Some(shared) = self.shared else { return };
        let flow = &self.func.flow;
        let stated = |b: &Block| !b.checks.is_empty() || !b.endings.is_empty();
        if flow.blocks.is_empty() && flow.sites.is_empty() {
            self.checked.reads = self.read_at_once();
        } else if flow.blocks.iter().any(stated)
            || self.gives_a_place()
            || (0..flow.sites.len()).any(|i| self.checks_on_return(i))
        {
            let checked = self.checked_places(shared, renewed, library);
            self.checked = checked.unwrap_or_default();
        }
    }

    /// Does a function that the call can run check a place when it comes back?
    fn checks_on_return(&self, si: usize) -> bool {
        self.func.sites[si]
            .candidates
            .iter()
            .any(|c| match c.callee {
                Callee::Func(f) => self
                    .callees
                    .summary(f)
                    .is_some_and(|s| s.guards.iter().any(|g| g.outcome == RETURNED)),
                Callee::Extern(_) => {
                    let rows = self
                        .cat
                        .rule_named(RuleKind::Guard, self.prog.callee_name(c.callee));
                    rows.iter()
                        .any(|g| self.cat.guards[*g as usize].outcome == RETURNED)
                }
            })
    }

    /// The result of a function without calls that only reads a place of a
    /// parameter.
    fn read_at_once(&self) -> Vec<ReadRow> {
        let flow = &self.func.flow;
        let only_reads = flow
            .steps
            .iter()
            .all(|st| matches!(st.op(), Op::Load | Op::Copy));
        let params = params_of(self.func);
        let place = |(i, n): (usize, &crate::proto::Node)| {
            let (mut at, mut path) = (i as u32, Path::EMPTY);
            for _ in 0..flow.steps.len() {
                let mut into = flow.steps.iter().filter(|st| st.to == at);
                let (Some(st), None) = (into.next(), into.next()) else {
                    break;
                };
                if st.op() == Op::Load {
                    let c = st
                        .content
                        .as_ref()
                        .map(content_of)
                        .filter(|c| holds_one(*c))?;
                    path = below(Path::of(&[c]), path)?;
                }
                at = st.from;
            }
            let (_, arg) = params.iter().find(|(p, _)| *p == at)?;
            Some(ReadRow {
                result: n.index,
                arg: *arg,
                path,
            })
        };
        let results = flow
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| is_plain_result(n));
        if only_reads {
            results.filter_map(place).collect()
        } else {
            Vec::new()
        }
    }

    /// Can a result of the function be the value at a place?
    fn gives_a_place(&self) -> bool {
        let flow = &self.func.flow;
        let mut read: HashSet<u32> = self
            .reads_of_calls(|n| n)
            .values()
            .flatten()
            .map(|(v, _, _)| *v)
            .collect();
        let loads = flow.steps.iter().filter(|st| {
            st.op() == Op::Load
                && st
                    .content
                    .as_ref()
                    .is_some_and(|c| holds_one(content_of(c)))
        });
        read.extend(loads.map(|st| st.to));
        let gives = |st: &crate::proto::Step| {
            is_plain_result(&flow.nodes[st.to as usize]) && read.contains(&st.from)
        };
        flow.steps.iter().any(|st| st.op() == Op::Copy && gives(st))
    }

    /// The results of each call that are the value at a place of an argument.
    fn reads_of_calls(&self, node: impl Fn(u32) -> u32) -> BTreeMap<u32, Vec<(u32, u32, Path)>> {
        let mut out = BTreeMap::new();
        for (si, info) in self.func.sites.iter().enumerate() {
            let site = &self.func.flow.sites[si];
            let known = site.dispatch() == Dispatch::Static || info.closed;
            let Some((first, more)) = info
                .candidates
                .split_first()
                .filter(|_| known && site.kind() == SiteKind::SiteCall)
            else {
                continue;
            };
            let of = |c: &Candidate| match c.callee {
                Callee::Func(g) => self
                    .callees
                    .summary(g)
                    .map(|s| s.reads.as_slice())
                    .unwrap_or_default(),
                Callee::Extern(_) => &[],
            };
            let all = of(first)
                .iter()
                .filter(|r| more.iter().all(|c| of(c).contains(r)));
            let place = |r: &ReadRow| {
                Some((
                    node(*site.results.get(r.result as usize)?),
                    node(*site.args.get(r.arg as usize)?),
                    r.path,
                ))
            };
            let places: Vec<(u32, u32, Path)> =
                all.filter_map(place).filter(|(v, n, _)| v != n).collect();
            if !places.is_empty() {
                out.insert(si as u32, places);
            }
        }
        out
    }

    fn checked_places(
        &self,
        shared: &'a SharedWrites,
        renewed: &'a [Renewed],
        library: &LibraryWrites,
    ) -> Option<Checked<'a, W>> {
        let func = self.func;
        let flow = &func.flow;
        let order = Order::of(func)?;
        let node = one_value(func);
        // the frontend states a guarded copy one time, at the first of its uses
        let placed = |i: usize, st: &crate::proto::Step| {
            st.guard.is_none() && order.has_place(Moment::Step(i as u32))
        };
        let meets = |(i, st): (usize, &crate::proto::Step)| {
            let (from, to) = (node[st.from as usize], node[st.to as usize]);
            (st.op() != Op::Store && from != to && !placed(i, st)).then_some(to)
        };
        let floating: BTreeSet<u32> = flow.steps.iter().enumerate().filter_map(meets).collect();
        // the outcomes that the function asks for
        let mut asked: BTreeSet<Ended> = BTreeSet::new();
        let mut values = false;
        for c in flow.blocks.iter().flat_map(all_checks) {
            match end_of(c, &node) {
                None => values = true,
                Some(e) => {
                    asked.insert(e);
                }
            }
        }
        let given = flow
            .sites
            .iter()
            .enumerate()
            .flat_map(|(i, s)| s.results.iter().enumerate().map(move |(r, n)| (i, r, *n)));
        let errors =
            given.filter(|(_, _, n)| flow.nodes[*n as usize].type_class() == TypeClass::TypeError);
        let errors = errors.map(|(i, r, n)| (node[n as usize], (i as u32, r as u32)));
        let joined = flow
            .blocks
            .iter()
            .flat_map(|b| &b.joined)
            .filter(|j| flow.nodes[j.value as usize].type_class() == TypeClass::TypeError);
        let joined = joined
            .map(|j| node[j.value as usize])
            .map(|n| (n, (JOINED | n, 0)));
        let errors: BTreeMap<u32, (u32, u32)> = errors.chain(joined).collect();
        // an error that is nil is the end of the call that gave it
        let nil = |places: &[(u32, Path, Mark)]| -> Vec<Ended> {
            let given = places
                .iter()
                .filter(|(_, p, m)| p.is_itself() && is_constant(m))
                .filter_map(|(n, _, _)| errors.get(n));
            given.map(|(s, r)| (*s, *r, Outcome::Nil as i32)).collect()
        };
        let rules = Rules::new(self, shared);
        let mut by_call_own: BTreeMap<Ended, Vec<(u32, Path, Mark)>> = BTreeMap::new();
        let mut own = |of: &Self, e: Ended| {
            let places = of.checked_by(e, true, &node, &order, &rules);
            if !places.is_empty() {
                by_call_own.insert(e, places);
            }
        };
        let mut by_return: BTreeMap<u32, Vec<(u32, Path, Mark)>> = BTreeMap::new();
        for si in (0..flow.sites.len()).filter(|i| self.checks_on_return(*i)) {
            let places = self.checked_by(
                (si as u32, 0, RETURNED as i32),
                false,
                &node,
                &order,
                &rules,
            );
            asked.extend(nil(&places));
            by_return.insert(si as u32, places);
            own(self, (si as u32, 0, RETURNED as i32));
        }
        let mut by_call: BTreeMap<Ended, Vec<(u32, Path, Mark)>> = BTreeMap::new();
        let mut work: Vec<Ended> = asked.iter().copied().collect();
        while let Some(e) = work.pop() {
            if e.0 & JOINED != 0 {
                continue;
            }
            let places = self.checked_by(e, false, &node, &order, &rules);
            work.extend(nil(&places).into_iter().filter(|e| asked.insert(*e)));
            if !places.is_empty() {
                by_call.insert(e, places);
                own(self, e);
            }
        }
        let endings = flow.blocks.iter().any(|b| !b.endings.is_empty());
        if by_call.is_empty()
            && by_return.is_empty()
            && !values
            && !endings
            && !self.gives_a_place()
        {
            return None;
        }
        let reads = self.reads_of_calls(|n| node[n as usize]);
        let plain = flow
            .nodes
            .iter()
            .zip(&node)
            .filter(|(n, _)| is_value(n.type_class()))
            .map(|(_, n)| *n)
            .collect();
        let blocks = if flow.blocks.is_empty() {
            Cow::Owned(vec![Block::default()])
        } else {
            Cow::Borrowed(&flow.blocks[..])
        };
        let writes =
            Overwrites::only_writes(self.prog, self.cat, self.fid, self.inline, renewed, &order);
        let is_element = |c: &crate::proto::Content| !holds_one(content_of(c));
        let elements = flow.steps.iter().enumerate().filter(|(i, st)| {
            writes.takes_address(*i as u32) && st.content.as_ref().is_some_and(is_element)
        });
        let elements = elements.map(|(_, st)| if st.op() == Op::Store { st.from } else { st.to });
        let mut elements: BTreeSet<u32> = elements.map(|n| node[n as usize]).collect();
        // a struct that lies in an element is in each element
        loop {
            let of_element = |(i, st): &(usize, &crate::proto::Step)| {
                st.op() == Op::Load
                    && writes.takes_address(*i as u32)
                    && elements.contains(&node[st.from as usize])
            };
            let inner: Vec<u32> = flow
                .steps
                .iter()
                .enumerate()
                .filter(of_element)
                .map(|(_, st)| node[st.to as usize])
                .collect();
            let known = elements.len();
            elements.extend(inner);
            if elements.len() == known {
                break;
            }
        }
        let captured = flow.steps.iter().filter(|st| {
            st.op() == Op::Store
                && st
                    .content
                    .as_ref()
                    .is_some_and(|c| content_of(c).kind() == ContentKind::Capture)
        });
        let captured = captured.map(|st| st.from).collect();
        let mut ways = Ways {
            prog: self.prog,
            cat: self.cat,
            callees: self.callees,
            func,
            fid: self.fid,
            shared,
            order,
            writes,
            plain,
            node,
            floating,
            elements,
            captured,
            by_call,
            by_return,
            by_call_own,
            joins: BTreeMap::new(),
            asked,
            one_of: BTreeSet::new(),
            deferred: (0..)
                .zip(&flow.sites)
                .filter(|(_, s)| s.kind() == SiteKind::SiteDefer)
                .map(|(i, _)| i)
                .collect(),
            blocks,
            reads,
            errors,
            wanted: BTreeSet::new(),
            places: BTreeSet::new(),
            fresh: BTreeSet::new(),
            own: BTreeSet::new(),
            work: Default::default(),
            changes: BTreeMap::new(),
            sure: BTreeSet::new(),
            below: None,
        };
        ways.find_joins();
        ways.find_wanted();
        ways.find_own();
        ways.find_changes(library, || {
            Objects::of(self.prog, self.cat, self.fid, renewed)
        });
        let (all, starts) = ways.found(None, &Starts::new())?;
        let mut out = Checked::default();
        for (e, places) in &ways.by_call {
            for (n, _, m) in places.iter().filter(|(_, p, m)| p.is_itself() && m.value) {
                out.arguments.insert((*e, *n), m.label);
            }
        }
        let params: Vec<(u32, u32)> = params_of(func)
            .into_iter()
            .map(|(n, i)| (ways.n(n), i))
            .collect();
        out.reads = ways.read_places(&starts, &params);
        ways.for_callers(&all.ends, &mut out);
        (out.all, out.starts) = (all, starts);
        out.ways = Some(Box::new(ways));
        Some(out)
    }

    /// The places that the call has checked when it ended so. For a call of
    /// more functions: that each of them checks. `own`: for the data that the
    /// call itself puts there.
    fn checked_by(
        &self,
        (si, result, outcome): Ended,
        own: bool,
        node: &[u32],
        order: &Order,
        rules: &Rules<'_, 'a, W>,
    ) -> Vec<(u32, Path, Mark)> {
        let func = self.func;
        let site = &func.flow.sites[si as usize];
        let info = &func.sites[si as usize];
        if site.kind() != SiteKind::SiteCall || site.dispatch() != Dispatch::Static && !info.closed
        {
            return Vec::new();
        }
        let class = |n: u32| func.flow.nodes[n as usize].type_class();
        let mut all: Option<OfCaller> = None;
        for c in &info.candidates {
            let mut now = OfCaller::new();
            let mut put = |n: u32, p: Path, m: Mark, by_rules: bool| {
                if p.is_itself() && (!m.value || by_rules) && rules.has_parts(n) {
                    return;
                }
                let old = now.entry((node[n as usize], p)).or_insert_with(|| Mark {
                    value: m.value,
                    ..Mark::default()
                });
                old.label = old.label.then(&m.label);
            };
            // a library does not check what it writes
            let rows = if own {
                Vec::new()
            } else {
                self.cat
                    .rule_named(RuleKind::Guard, self.prog.callee_name(c.callee))
                    .to_vec()
            };
            for gi in rows {
                let g = &self.cat.guards[gi as usize];
                let Some(arg) = site
                    .args
                    .get(g.arg as usize)
                    .filter(|_| g.outcome as i32 == outcome)
                else {
                    continue;
                };
                if !g.constants.iter().all(|a| rules.is_constant(si, *a)) {
                    continue;
                }
                // a constant of a type with a method `Error` is an error that is not nil
                if !g.constants.is_empty() && class(*arg) == TypeClass::TypeError {
                    continue;
                }
                let by_rules = !g.rule_args.is_empty();
                let label = g
                    .rule_args
                    .iter()
                    .fold(g.marks, |l, k| l.then(&rules.label(si, *k, 0)));
                if g.each {
                    for n in rules.held(si, g.arg, order) {
                        put(
                            n,
                            Path::EMPTY,
                            Mark {
                                label,
                                value: is_value(class(n)),
                            },
                            by_rules,
                        );
                    }
                } else if !label.is_none() {
                    put(
                        *arg,
                        Path::EMPTY,
                        Mark {
                            label,
                            value: is_value(class(*arg)),
                        },
                        by_rules,
                    );
                }
                for k in &g.field_args {
                    for (n, p, m) in rules.fields(si, *k, &g.field_ctor) {
                        put(n, p, m, true);
                    }
                }
            }
            if let Some(s) = match c.callee {
                Callee::Func(f) => self.callees.summary(f),
                Callee::Extern(_) => None,
            } {
                for g in s
                    .guards
                    .iter()
                    .filter(|g| g.result == result && g.outcome as i32 == outcome)
                {
                    let label = if own { &g.written } else { &g.label };
                    if let Some(arg) = site.args.get(g.arg as usize).filter(|_| !label.is_none()) {
                        put(
                            *arg,
                            g.path,
                            Mark {
                                label: *label,
                                value: g.value,
                            },
                            false,
                        );
                    }
                }
            }
            all = Some(on_each(all, now));
        }
        all.into_iter()
            .flatten()
            .map(|((n, p), m)| (n, p, m))
            .collect()
    }

    /// The label of the value that a step reads from the fact under `key`.
    pub(super) fn read_label(&self, step: u32, key: &RowKey) -> Option<Labels> {
        let is_checked = self.checked.all.steps.contains_key(&step);
        is_checked.then(|| {
            self.checked
                .label(self.read_by(step, key), |f| f.steps.get(&step).cloned())
        })?
    }

    /// The label of an argument of a call that ended so: the value at the
    /// position `arg`.
    pub(super) fn passed_check(&self, g: &crate::proto::Guard) -> Labels {
        let site = &self.func.flow.sites[g.site as usize];
        let (Some(arg), Some(ways)) = (site.args.get(g.arg as usize), &self.checked.ways) else {
            return Labels::none();
        };
        self.checked
            .arguments
            .get(&((g.site, g.result, g.outcome), ways.n(*arg)))
            .cloned()
            .unwrap_or_default()
    }

    /// The checked places below the node of the fact when the call at the site
    /// starts: for all data, and for each call that wrote the data of the fact.
    /// See `label_of`.
    pub(super) fn checked_at(&self, site: u32, key: &RowKey) -> Vec<Vec<(Path, Labels)>> {
        let (Some(ways), Port::Node(n)) = (&self.checked.ways, key.out_port) else {
            return Vec::new();
        };
        if self.checked.all.calls.is_empty() || self.prog.step_of_gid(site).is_some() {
            return Vec::new();
        }
        let (f, si) = self.prog.site_of_gid(site);
        let called = self.called_by(key);
        if f != self.fid || !called.is_known() || !self.checked.all.calls.contains_key(&si) {
            return Vec::new();
        }
        // the fact is at an object: the call reads it with one of these values
        let site = &self.func.flow.sites[si as usize];
        let read = site
            .args
            .iter()
            .chain(&ways.captured)
            .filter(|a| self.object_of(**a) == n);
        let read: BTreeSet<u32> = read.map(|a| ways.n(*a)).collect();
        let places = |of: &Found| -> Vec<Vec<(Path, Labels)>> {
            let all = of.calls.get(&si).map(|c| c.as_slice()).unwrap_or_default();
            let of_value = |n: &u32| {
                all.iter()
                    .filter(|(x, _, _)| x == n)
                    .map(|(_, p, l)| (*p, *l))
                    .collect()
            };
            read.iter().map(of_value).collect()
        };
        let mut out = places(&self.checked.all);
        for m in called.each() {
            match self.checked.after(m) {
                Some(f) => out.extend(places(&f)),
                None => return Vec::new(),
            }
        }
        out
    }

    /// Does the function know a checked place?
    pub(super) fn knows_checks(&self) -> bool {
        self.checked.ways.is_some()
    }

    /// The node of the object that the node is a name of.
    fn object_of(&self, mut n: u32) -> u32 {
        while self.rep[n as usize] != n {
            n = self.rep[n as usize];
        }
        n
    }

    /// Which calls put the data of the fact into an object.
    pub(super) fn called_by(&self, key: &RowKey) -> Since {
        self.called.get(key).copied().unwrap_or(Since::ANY)
    }

    /// The fact under `key` arrives with the data `self.data`. Its readers get
    /// it again when it is new that a call wrote it.
    pub(super) fn note_called(&mut self, key: &RowKey, cost: usize, known: bool) {
        if !self.knows_checks() || !matches!(key.out_port, Port::Node(_)) {
            return;
        }
        let data = self.data;
        let changed = match self.called.get_mut(key) {
            Some(old) => {
                let new = if known { old.join(data) } else { data };
                std::mem::replace(old, new) != new
            }
            None => {
                let new = if known { Since::ANY } else { data };
                self.called.insert(*key, new);
                true
            }
        };
        if changed && known {
            self.push(Work::Fact(*key), cost);
        }
    }

    /// The same for the data that a step reads. A step that reads a text or a
    /// number does not get what a later call writes into the place. A list or a
    /// pointer that a step reads leads to what a later call writes. So does an
    /// address, and the frontend can state a second read of a place where the
    /// order of the reads is free: these are no reads at this moment.
    fn read_by(&self, step: u32, key: &RowKey) -> Since {
        let (called, at) = (self.called_by(key), Moment::Step(step));
        let st = &self.func.flow.steps[step as usize];
        let value = is_value(self.func.flow.nodes[st.to as usize].type_class());
        match &self.checked.ways {
            Some(w)
                if st.op() == Op::Load
                    && value
                    && w.order.has_place(at)
                    && !w.writes.takes_address(step) =>
            {
                called.only(|m| !w.order.has_place(m) || w.order.reaches(m, at))
            }
            _ => called,
        }
    }

    /// The next row takes its data from the fact under `key`: this step moves
    /// it.
    pub(super) fn takes_data(&mut self, key: &RowKey, step: Option<u32>) {
        self.data = step.map_or_else(|| self.called_by(key), |i| self.read_by(i, key));
    }

    /// The next row is new data that no call wrote into an object.
    pub(super) fn brings_data(&mut self) {
        self.data = Since::NEVER;
    }

    /// The next row comes from the call at the site and goes to `to`. `from`:
    /// the fact that it takes, and the row of the callee. A result is a new
    /// place. When it is a place of an argument, as the result of a getter is,
    /// the data that stays at this place was there before the call.
    pub(super) fn data_of_call(
        &mut self,
        site: u32,
        to: Port,
        from: Option<(&RowKey, Option<&Row<W>>)>,
    ) {
        self.data = Since::ANY;
        let (true, Some(Moment::Call(si)), Port::Node(to)) =
            (self.knows_checks(), self.call_moment(site), to)
        else {
            return;
        };
        let s = &self.func.flow.sites[si as usize];
        let is_arg = s.args.iter().any(|a| self.find(*a) == to);
        let result = s.results.iter().copied().find(|r| self.find(*r) == to);
        let by_call = Since::at(Some(Moment::Call(si)));
        let (Some(ways), Some(result), false) = (&self.checked.ways, result, is_arg) else {
            self.data = by_call;
            return;
        };
        let stays = |(_, n, at): &(u32, u32, Path)| match from {
            Some((key, Some(row))) => {
                let of_arg =
                    |a: &u32| Port::Node(self.object_of(*a)) == key.out_port && ways.n(*a) == *n;
                s.args.iter().any(of_arg) && below(*at, row.out_path) == Some(row.in_path)
            }
            _ => false,
        };
        let mut gives = ways
            .reads
            .get(&si)
            .into_iter()
            .flatten()
            .filter(|(v, _, _)| *v == ways.n(result))
            .peekable();
        self.data = match from {
            _ if gives.peek().is_some() && !gives.any(stays) => by_call,
            Some((key, _)) => self.called_by(key),
            None => Since::NEVER,
        };
    }

    /// What the callers get: the checked places, and what is known of the data
    /// that the function itself puts there.
    pub(super) fn checks_for_callers(&mut self) -> Vec<GuardRow> {
        let mut guards = std::mem::take(&mut self.checked.guards);
        if guards.is_empty() {
            return guards;
        }
        let mut facts: BTreeMap<u32, Vec<(RowKey, Since)>> = BTreeMap::new();
        for (n, i) in params_of(self.func) {
            facts.insert(i, Vec::new());
            let at = Port::Node(self.find(n));
            let all = self
                .facts
                .keys()
                .filter(|k| k.out_port == at)
                .map(|k| (*k, self.called_by(k)));
            facts.entry(i).or_default().extend(all);
        }
        for g in &mut guards {
            let e = (g.result, g.outcome as i32);
            let at_end = |f: &Found| match f.ends.get(&e) {
                Some(places) => mark_of(places, &(g.arg, g.path)).map(|m| m.label),
                // the function does not end so after the call
                None => Some(g.label),
            };
            let path = g.path.items();
            let there = |k: &RowKey| {
                k.out_path.items().starts_with(path) || path.starts_with(k.out_path.items())
            };
            let all = facts
                .get(&g.arg)
                .into_iter()
                .flatten()
                .filter(|(k, _)| there(k));
            let known: BTreeSet<Since> = all.map(|(_, called)| *called).collect();
            let labels = known
                .into_iter()
                .map(|called| self.checked.label(called, at_end));
            let written = labels
                .reduce(|a, b| Some(a?.join(&b?)))
                .unwrap_or(Some(g.label));
            g.written = written.unwrap_or_default();
        }
        guards
    }
}

impl<W: Weight> Checked<'_, W> {
    /// What is known of the data that the call at the moment wrote. `None`: it
    /// is not known.
    fn after(&self, at: Moment) -> Option<Rc<Found>> {
        let Moment::Call(si) = at else { return None };
        if let Some(found) = self.after.borrow().get(&si) {
            return found.clone();
        }
        let found = self
            .ways
            .as_ref()
            .and_then(|w| w.found(Some(si), &self.starts))
            .map(|(f, _)| Rc::new(f));
        self.after.borrow_mut().insert(si, found.clone());
        found
    }

    /// The label of data that these calls wrote: what is true of it after each
    /// of them.
    fn label(&self, called: Since, of: impl Fn(&Found) -> Option<Labels>) -> Option<Labels> {
        let all = of(&self.all).filter(|_| called.is_known())?;
        called
            .each()
            .try_fold(all, |all, m| Some(all.join(&of(&*self.after(m)?)?)))
    }
}

/// The label of the data of a fact at `at`, which a row reads at `reads`: what
/// the checks say of the places that the data is at or below.
pub(super) fn label_of(checked: &[Vec<(Path, Labels)>], at: &Path, reads: &Path) -> Option<Labels> {
    let is_at =
        |p: &Path| at.items().starts_with(p.items()) || reads.items().starts_with(p.items());
    let one = |c: &Vec<(Path, Labels)>| {
        c.iter()
            .filter(|(p, _)| is_at(p))
            .map(|(_, l)| *l)
            .reduce(|a, b| a.then(&b))
    };
    checked.iter().map(one).reduce(|a, b| Some(a?.join(&b?)))?
}

impl<'a, W: Weight> Ways<'a, W> {
    /// The steps that give a block the values that it joins. And the other steps
    /// of a block that give one node its value from more nodes: the node gets
    /// one of them, or it is made from all of them.
    fn find_joins(&mut self) {
        for b in 0..self.blocks.len() as u32 {
            let mut copies: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
            for i in self.order.of_block(b).0 {
                let st = &self.func.flow.steps[i as usize];
                if let Some(p) = st.from_block.checked_sub(1) {
                    self.joins.entry((b, p)).or_default().push(i);
                } else if matches!(st.op(), Op::Copy | Op::Derive) && st.guard.is_none() {
                    copies.entry(st.to).or_default().push(i);
                }
            }
            self.one_of
                .extend(copies.into_values().filter(|c| c.len() > 1).flatten());
        }
    }

    /// The steps that can give a checked value a name, at any moment.
    fn find_wanted(&mut self) {
        let flow = &self.func.flow;
        let mut by_value: BTreeMap<u32, Vec<(u32, u32, Path)>> = BTreeMap::new();
        let mut by_place = by_value.clone();
        for e in flow
            .steps
            .iter()
            .filter_map(|st| names_of(st, &self.node, &flow.nodes))
            .chain(self.reads.values().flatten().copied())
        {
            by_value.entry(e.0).or_default().push(e);
            by_place.entry(e.1).or_default().push(e);
        }
        let checks = flow.blocks.iter().flat_map(all_checks);
        let values = checks
            .filter(|c| c.joined || c.outcome() == Outcome::Unspecified)
            .map(|c| (self.n(c.value), Path::EMPTY));
        let called = self
            .by_call
            .values()
            .chain(self.by_return.values())
            .flatten()
            .map(|(n, p, _)| (*n, *p));
        let results = flow
            .steps
            .iter()
            .filter(|st| is_copy(st, &flow.nodes) && is_plain_result(&flow.nodes[st.to as usize]));
        let results = results.map(|st| (self.n(st.from), Path::EMPTY));
        let mut seen: BTreeSet<(u32, Path)> = values.chain(called).chain(results).collect();
        let mut work: Vec<(u32, Path)> = seen.iter().copied().collect();
        while let Some((n, p)) = work.pop().filter(|_| seen.len() < PLACES) {
            let places = by_value
                .get(&n)
                .into_iter()
                .flatten()
                .filter_map(|e| Some((*e, (e.1, below(e.2, p)?))));
            let values = by_place.get(&n).into_iter().flatten();
            let values = values
                .filter_map(|e| Some((*e, (e.0, Path::of(p.items().strip_prefix(e.2.items())?)))));
            for (e, new) in places.chain(values) {
                self.wanted.insert(e);
                if seen.insert(new) {
                    work.push(new);
                }
            }
        }
        self.places = seen;
    }

    /// The objects that the function makes, and what it writes into them before
    /// any other place can hold them.
    fn find_own(&mut self) {
        let flow = &self.func.flow;
        let class = |n: u32| self.class(n);
        let whole = |st: &crate::proto::Step| self.is_whole(st);
        // the nodes that get their value from a call or from a step
        let mut given: BTreeSet<u32> = flow
            .sites
            .iter()
            .flat_map(|s| &s.results)
            .copied()
            .collect();
        given.extend(
            flow.steps
                .iter()
                .filter(|st| st.op() != Op::Store && !whole(st))
                .map(|st| st.to),
        );
        let mut made: BTreeMap<u32, u32> = BTreeMap::new();
        for (i, n) in flow.nodes.iter().enumerate() {
            let is_made = n.kind() == NodeKind::NodeLocal && !given.contains(&(i as u32));
            *made.entry(self.node[i]).or_default() += if is_made { 1 } else { 2 };
        }
        // where the function gives a pointer to another place
        let mut uses: BTreeMap<u32, Vec<Moment>> = BTreeMap::new();
        for (i, st) in flow.steps.iter().enumerate() {
            let reads = match st.op() {
                Op::Load => !self.writes.takes_address(i as u32),
                Op::Copy => class(st.to) == TypeClass::TypeStruct,
                _ => false,
            };
            if !reads {
                uses.entry(self.n(st.from))
                    .or_default()
                    .push(Moment::Step(i as u32));
            }
        }
        for (i, s) in flow.sites.iter().enumerate() {
            let value = (s.dispatch() == Dispatch::FuncValue).then_some(&s.func_value);
            for a in s.args.iter().chain(value) {
                uses.entry(self.n(*a))
                    .or_default()
                    .push(Moment::Call(i as u32));
            }
        }
        let is_first = |(i, st): &(usize, &crate::proto::Step)| {
            let at = Moment::Step(*i as u32);
            let n = self.n(st.to);
            let known = |m: &Moment| {
                !self.order.has_place(*m) || !self.order.has_place(at) || self.order.reaches(*m, at)
            };
            (st.op() == Op::Store || whole(st))
                && made.get(&n) == Some(&1)
                && !uses.get(&n).is_some_and(|u| u.iter().any(known))
        };
        let mut fresh: BTreeSet<u32> = flow
            .steps
            .iter()
            .enumerate()
            .filter(is_first)
            .map(|(i, _)| i as u32)
            .collect();
        let own = |n: &u32| match class(*n) {
            TypeClass::TypeStruct => true,
            TypeClass::TypeStructPointer => made.get(n) == Some(&1) && !uses.contains_key(n),
            _ => false,
        };
        let own: BTreeSet<u32> = (0..flow.nodes.len() as u32)
            .filter(|n| self.n(*n) == *n && own(n))
            .collect();
        let into_own = |st: &crate::proto::Step| {
            (st.op() == Op::Store || whole(st)) && own.contains(&self.n(st.to))
        };
        fresh.extend(
            flow.steps
                .iter()
                .enumerate()
                .filter(|(_, st)| into_own(st))
                .map(|(i, _)| i as u32),
        );
        (self.fresh, self.own) = (fresh, own);
    }

    /// A struct value or an array goes into an object: each part gets a new value.
    fn is_whole(&self, st: &crate::proto::Step) -> bool {
        use TypeClass::*;
        let class = (self.class(st.from), self.class(st.to));
        st.op() == Op::Copy
            && matches!(
                class,
                (TypeStruct, TypeStructPointer) | (TypeCollection, TypePointer)
            )
    }

    /// Does the step store an array into a field? The elements lie in the object,
    /// and a slice of the array shows them.
    fn stores_array(&self, st: &crate::proto::Step) -> bool {
        let into = st
            .content
            .as_ref()
            .map(content_of)
            .filter(|c| st.op() == Op::Store && c.kind() == ContentKind::Field);
        into.is_some_and(|c| self.writes.is_array(c.payload()))
    }

    /// The types behind the pointers of the places. `None`: one of them is not
    /// known.
    fn pointed_types(&self) -> Option<BTreeSet<u32>> {
        let mut out = BTreeSet::new();
        for (n, p) in &self.places {
            for (i, _) in p
                .items()
                .iter()
                .enumerate()
                .filter(|(_, c)| c.kind() == ContentKind::Deref)
            {
                out.insert(match i.checked_sub(1).map(|i| p.items()[i]) {
                    None => self.type_behind(*n)?,
                    Some(before) if before.kind() == ContentKind::Field => {
                        self.shared.type_behind_field(before.payload())?
                    }
                    Some(_) => return None,
                });
            }
        }
        Some(out)
    }

    /// The type behind the pointer: a node can stand for more nodes, and all of
    /// them have this type.
    fn type_behind(&self, n: u32) -> Option<u32> {
        self.shared
            .type_behind(self.func.flow.nodes[n as usize].r#type)
    }

    /// The moments when the items of the places change.
    fn find_changes(&mut self, library: &LibraryWrites, objects: impl Fn() -> Objects<'a>) {
        // without a place, no change matters
        if self.places.is_empty() {
            return;
        }
        let flow = &self.func.flow;
        // what the library functions can write that each call runs
        let mut by_library: BTreeMap<u32, _> = BTreeMap::new();
        let mut known = None;
        for (w, si) in self.writes.can_write.iter().zip(0..) {
            if let Writes::Library(below, direct) = w {
                let objects = known.get_or_insert_with(&objects);
                by_library.insert(si, library.of_call(objects, si, below, *direct));
            }
        }
        let kind = |st: &crate::proto::Step| st.content.as_ref().map(|c| content_of(c).kind());
        let mut items: BTreeSet<Content> = self
            .places
            .iter()
            .flat_map(|(_, p)| p.items())
            .copied()
            .collect();
        items.retain(|c| holds_one(*c));
        // a field gets a new value also with the struct that it is in
        let around: BTreeMap<Content, (BTreeSet<u32>, BTreeSet<u32>)> = items
            .iter()
            .filter(|c| c.kind() == ContentKind::Field)
            .map(|c| (*c, self.shared.around(self.prog, c.payload())))
            .collect();
        let fields: BTreeSet<u32> = around
            .values()
            .flat_map(|(fields, _)| fields)
            .copied()
            .collect();
        let written: BTreeMap<u32, Option<BTreeSet<Moment>>> = fields
            .into_iter()
            .map(|f| {
                let owner = self.prog.fields[f as usize].owner;
                let writes = |si| library.has_field(&by_library[&si], owner, f);
                (f, self.writes.moments_of(Some(f), self.shared, writes))
            })
            .collect();

        let stores = |of: &dyn Fn(&crate::proto::Step) -> bool| -> Vec<u32> {
            let is = |(i, st): &(usize, &crate::proto::Step)| {
                st.op() == Op::Store && of(st) && !self.writes.takes_address(*i as u32)
            };
            flow.steps
                .iter()
                .enumerate()
                .filter(is)
                .map(|(i, _)| i as u32)
                .collect()
        };
        // `of`: a function of the program writes such a place, `library`: a
        // library function that can write these types does
        type Of<'x> = &'x dyn Fn(u32) -> bool;
        type Library<'x> = &'x dyn Fn(&Types) -> bool;
        let calls = |of: Of, library: Library| -> Option<BTreeSet<Moment>> {
            let mut out = BTreeSet::new();
            for (si, w) in self.writes.can_write.iter().enumerate() {
                let writes = match w {
                    Writes::Nothing => false,
                    Writes::Anything => true,
                    Writes::Of(f) => f.iter().any(|f| of(*f)),
                    Writes::Library(f, _) => {
                        f.iter().any(|f| of(*f)) || library(&by_library[&(si as u32)])
                    }
                };
                if writes && self.writes.leaves_code[si] {
                    return None;
                }
                out.extend(writes.then_some(Moment::Call(si as u32)));
            }
            Some(out)
        };
        let steps = |of: Vec<u32>| -> Option<BTreeSet<Moment>> {
            of.into_iter()
                .map(|i| Some(Moment::Step(i)).filter(|m| self.order.has_place(*m)))
                .collect()
        };
        let both = |a: Option<BTreeSet<Moment>>, b: Option<BTreeSet<Moment>>| Some(&a? | &b?);
        // a value behind a pointer, and an element of a list or of a map
        let pointer = stores(&|st| kind(st) == Some(ContentKind::Deref));
        let element = stores(&|st| {
            self.stores_array(st)
                || !matches!(
                    kind(st),
                    Some(ContentKind::Field | ContentKind::Deref | ContentKind::Capture)
                )
        });
        let behind = calls(&|f| self.shared.writes_behind_pointer(f), &is_loose);
        let deref = both(behind, steps(pointer));
        let bytes = (0..flow.sites.len() as u32)
            .filter(|si| writes_bytes(self.prog, self.cat, self.fid, *si))
            .map(Moment::Call)
            .collect();
        let deref_or_bytes = both(deref.clone(), Some(bytes));
        let below = both(
            deref_or_bytes,
            both(
                calls(&|f| self.shared.writes_elements(f), &is_loose),
                steps(element),
            ),
        );
        // a store into a field, when a pointer leads to the field
        let pointed = self.pointed_types();
        let into_pointed = |st: &crate::proto::Step| match kind(st) {
            None | Some(ContentKind::Deref | ContentKind::Capture) => false,
            _ if pointed.is_none() => true,
            Some(ContentKind::Field) => {
                let f = st.content.as_ref().map_or(0, |c| content_of(c).payload());
                pointed
                    .iter()
                    .flatten()
                    .any(|t| self.shared.is_pointed(f, *t))
            }
            _ => pointed
                .iter()
                .flatten()
                .any(|t| self.shared.is_pointed_element(*t)),
        };
        let by_callee = |f: u32| match &pointed {
            None => self.shared.writes_some(f) || self.shared.writes_elements(f),
            Some(all) => all.iter().any(|t| {
                self.shared.writes_pointed(f, *t)
                    || self.shared.is_pointed_element(*t) && self.shared.writes_elements(f)
            }),
        };
        let wholes = flow
            .steps
            .iter()
            .enumerate()
            .filter(|(_, st)| self.is_whole(st))
            .map(|(i, _)| i as u32)
            .collect();
        let named = both(
            steps(stores(&into_pointed)),
            both(steps(wholes), calls(&by_callee, &|t| !t.is_empty())),
        );
        let any_field = both(
            steps(
                crate::variables::writes_of_any_field(self.func)
                    .map(|w| w.0)
                    .collect(),
            ),
            calls(&|f| self.shared.writes_any_field(f), &|_| false),
        );
        let mut changes: BTreeMap<Moment, BTreeSet<Content>> = BTreeMap::new();
        let mut sure = BTreeSet::new();
        for c in items {
            let at = match around.get(&c) {
                None => both(deref.clone(), named.clone()),
                Some((fields, types)) => {
                    let element = |st: &crate::proto::Step| {
                        let of = &flow.nodes[st.from as usize];
                        kind(st) != Some(ContentKind::Field)
                            && of.type_class() == TypeClass::TypeStruct
                            && types.contains(&of.r#type)
                    };
                    let callee = |f: u32| {
                        types
                            .iter()
                            .any(|t| self.shared.writes_struct_elements(f, *t))
                    };
                    let of_type = |set: &Types| types.iter().any(|t| library.has_type(set, *t));
                    let elements = both(steps(stores(&element)), calls(&callee, &of_type));
                    fields
                        .iter()
                        .fold(both(elements, any_field.clone()), |all, f| {
                            both(all, written[f].clone())
                        })
                }
            };
            if let Some(at) = at {
                sure.insert(c);
                at.into_iter().for_each(|m| {
                    changes.entry(m).or_default().insert(c);
                });
            }
        }
        (self.below, self.changes, self.sure) = (below, changes, sure);
    }

    /// The checked places when the call starts. Code that still runs after the
    /// call reads a place later: then nothing can change it after the call. A
    /// deferred call reads it at the end.
    fn at_call(&self, si: u32, s: &State) -> Vec<(u32, Path, Labels)> {
        if self.deferred.contains(&si) {
            return Vec::new();
        }
        let at = Moment::Call(si);
        let later =
            self.site(si).kind() == SiteKind::SiteGo || self.writes.leaves_code[si as usize];
        let stays = |n: u32, p: &Path, m: &Mark| {
            let moments = self.changes.keys().chain(self.below.iter().flatten());
            let comes = |x: &Moment| {
                self.order.reaches(at, *x)
                    || matches!(x, Moment::Call(d) if self.deferred.contains(d))
            };
            !later
                || !moments
                    .copied()
                    .any(|x| self.is_changed(x, n, p, m.value) && comes(&x))
        };
        let places = s.iter().filter_map(|(k, m)| match k {
            Known::Place(n, p) if stays(*n, p, m) => Some((*n, *p, m.label)),
            _ => None,
        });
        places.collect()
    }

    /// The results that are the value at a place of a parameter on each way
    /// out. When the parameter is nil, a constant is right too.
    fn read_places(&self, starts: &[Option<Rc<State>>], params: &[(u32, u32)]) -> Vec<ReadRow> {
        let flow = &self.func.flow;
        type Places = BTreeSet<(u32, Path)>;
        // for each way out: the places that hold the result, the nil parameters
        let mut ways: BTreeMap<u32, Vec<(Places, BTreeSet<u32>)>> = BTreeMap::new();
        let result = |i: u32| {
            let st = &flow.steps[i as usize];
            let to = &flow.nodes[st.to as usize];
            (st.op() == Op::Copy && is_plain_result(to)).then(|| (to.index, self.n(st.from)))
        };
        for (b, start) in starts.iter().enumerate() {
            let Some(start) = start.as_ref().filter(|_| {
                self.order
                    .of_block(b as u32)
                    .0
                    .clone()
                    .any(|i| result(i).is_some())
            }) else {
                continue;
            };
            self.block(b as u32, &mut State::clone(start), None, |at, s, _| {
                let Moment::Step(i) = at else { return };
                let Some((r, from)) = result(i) else { return };
                let mut s = State::clone(s);
                self.run_deferred(b as u32, &mut s);
                let at_param = |(n, p): (u32, Path)| {
                    params
                        .iter()
                        .filter(move |(x, _)| *x == n)
                        .map(move |(_, i)| (*i, p))
                };
                let places = self
                    .names(&s, from, Path::EMPTY)
                    .into_iter()
                    .flat_map(at_param)
                    .collect();
                let is_nil = |n: u32| {
                    !self.plain.contains(&n)
                        && s.get(&Known::Place(n, Path::EMPTY))
                            .is_some_and(is_constant)
                };
                let constant = self.constant(from).is_some();
                let nil = params
                    .iter()
                    .filter(|(n, _)| constant && is_nil(*n))
                    .map(|(_, i)| *i)
                    .collect();
                ways.entry(r).or_default().push((places, nil));
            });
        }
        let mut out = Vec::new();
        // the walk ends early when it is too much work
        if self.work.get() > WORK {
            return out;
        }
        for (result, ways) in ways {
            let all: Places = ways
                .iter()
                .flat_map(|(places, _)| places)
                .copied()
                .collect();
            let on_each = |x: &(u32, Path)| {
                ways.iter()
                    .all(|(places, nil)| places.contains(x) || nil.contains(&x.0))
            };
            out.extend(all.into_iter().filter(on_each).map(|(arg, path)| ReadRow {
                result,
                arg,
                path,
            }));
        }
        out
    }

    /// What is known below the parameters when the function ends, for each
    /// outcome of a result, and when it ends at all.
    fn ends(
        &self,
        of: Option<u32>,
        all: &Starts,
        starts: &Starts,
        on_way: &OnWay,
    ) -> BTreeMap<(u32, i32), OfCaller> {
        let params: Vec<(u32, u32)> = params_of(self.func)
            .into_iter()
            .map(|(n, i)| (self.n(n), i))
            .collect();
        let here = self.block_of(of);
        // the state at the end of a block, when the function comes from the
        // block `p`
        let end = |b: u32, p: Option<u32>| -> Option<State> {
            let mut s = match p {
                _ if here == Some(b) => self.end(b, all, of)?,
                None => self.end(b, starts, of)?,
                Some(p) => {
                    let to = self.blocks[p as usize].succs.iter().enumerate();
                    let ways = to.filter(|(_, t)| **t == b);
                    let ways = ways.filter_map(|(w, _)| on_way.get(&(p, w as u32))?.clone());
                    let on = ways.reduce(|a, x| Rc::new(meet(&a, &x)))?;
                    let mut s = self.arrive(b, p, State::clone(&on));
                    self.block(b, &mut s, of, |_, _, _| {});
                    s
                }
            };
            self.run_deferred(b, &mut s);
            Some(s)
        };
        let mut found: BTreeMap<(u32, i32), OfCaller> = BTreeMap::new();
        let mut add = |e: (u32, i32), now: OfCaller| {
            let old = found.remove(&e);
            found.insert(e, on_each(old, now));
        };
        for (b, block) in (0..).zip(self.blocks.iter()) {
            if let Some(s) = (block.succs.is_empty() && !block.panics)
                .then(|| end(b, None))
                .flatten()
            {
                add((0, RETURNED as i32), self.of_caller(&s, &params));
            }
            let mut ends: BTreeMap<u32, Option<State>> = BTreeMap::new();
            for e in &block.endings {
                let s = ends
                    .entry(e.from)
                    .or_insert_with(|| end(b, e.from.checked_sub(1)));
                let Some(mut s) = s.clone() else { continue };
                if e.only_when.iter().all(|c| self.learn(c, &mut s)) {
                    add((e.result, e.outcome), self.of_caller(&s, &params));
                }
            }
        }
        found
    }

    /// The outcomes that never come, and the checked places for each outcome.
    fn for_callers(&self, ends: &BTreeMap<(u32, i32), OfCaller>, out: &mut Checked<'a, W>) {
        let results: BTreeSet<u32> = self
            .blocks
            .iter()
            .flat_map(|b| &b.endings)
            .map(|e| e.result)
            .collect();
        for r in results {
            let is = |n: &crate::proto::Node| n.kind() == NodeKind::NodeReturn && n.index == r;
            let is_bool = self
                .func
                .flow
                .nodes
                .iter()
                .any(|n| is(n) && n.type_class() == TypeClass::TypeBool);
            let can = if is_bool {
                [Outcome::True, Outcome::False]
            } else {
                [Outcome::Nil, Outcome::NotNil]
            };
            out.never.extend(
                can.into_iter()
                    .filter(|o| !ends.contains_key(&(r, *o as i32)))
                    .map(|o| (r, o)),
            );
        }
        let returned = ends.get(&(0, RETURNED as i32));
        for ((result, outcome), places) in ends {
            let Ok(outcome) = Outcome::try_from(*outcome) else {
                continue;
            };
            for (at, m) in places.iter().filter(|(_, m)| !m.label.is_none()) {
                if outcome != RETURNED && returned.and_then(|r| r.get(at)) == Some(m) {
                    continue;
                }
                let written = Labels::none();
                out.guards.push(GuardRow {
                    result: *result,
                    outcome,
                    arg: at.0,
                    kinds: 0,
                    path: at.1,
                    label: m.label,
                    written,
                    value: m.value,
                });
            }
        }
    }
}

/// What a rule of a validator says of a value that passed it.
enum Rule {
    Label(Labels),
    /// The validator can stop here: the rules after this one say nothing.
    Ends,
}

/// The values that the function gives to its calls, for the rules of a
/// validator: `ValidateStruct(in, Field(&in.ID, is.UUID))`. Only that counts
/// what is sure on each way to the call.
struct Rules<'w, 'a, W: Weight> {
    of: &'w Local<'a, W>,
    shared: &'a SharedWrites,
    /// The steps that give a node its value.
    into: BTreeMap<u32, Vec<u32>>,
    /// The call that gives a node its value.
    made: BTreeMap<u32, u32>,
}

impl<'w, 'a, W: Weight> Rules<'w, 'a, W> {
    fn new(of: &'w Local<'a, W>, shared: &'a SharedWrites) -> Self {
        let flow = &of.func.flow;
        let mut into: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (i, st) in (0..).zip(&flow.steps) {
            into.entry(st.to).or_default().push(i);
        }
        let results =
            |(i, s): (u32, &'a crate::proto::Site)| s.results.iter().map(move |r| (*r, i));
        Rules {
            of,
            shared,
            into,
            made: (0..).zip(&flow.sites).flat_map(results).collect(),
        }
    }

    fn site(&self, si: u32) -> &'a crate::proto::Site {
        &self.of.func.flow.sites[si as usize]
    }

    fn node(&self, n: u32) -> &'a crate::proto::Node {
        &self.of.func.flow.nodes[n as usize]
    }

    /// The steps that give the node its value.
    fn steps_into(&self, n: u32) -> impl Iterator<Item = (u32, &'a crate::proto::Step)> + '_ {
        self.into
            .get(&n)
            .into_iter()
            .flatten()
            .map(|i| (*i, &self.of.func.flow.steps[*i as usize]))
    }

    /// The nodes that the value is a copy of. More than one: it depends on the
    /// way.
    fn sources(&self, n: u32) -> Vec<u32> {
        let (mut seen, mut out) = (vec![n], Vec::new());
        let mut at = 0;
        while let Some(&n) = seen.get(at) {
            at += 1;
            let copies = |st: &crate::proto::Step| {
                st.op() == Op::Copy && st.clear.is_none() && !st.other_value
            };
            let given = self.made.contains_key(&n) || self.node(n).kind() != NodeKind::NodeLocal;
            if given
                || seen.len() > RULE_STEPS
                || !self.into.contains_key(&n)
                || !self.steps_into(n).all(|(_, st)| copies(st))
            {
                out.push(n);
                continue;
            }
            for (_, st) in self.steps_into(n) {
                if !seen.contains(&st.from) {
                    seen.push(st.from);
                }
            }
        }
        out
    }

    /// Can the value have fields or keys, or a method `Value`? What a check says
    /// of a text is not true of them: a validator reads a value with this method,
    /// and looks at the values of a map only. Of a value in an interface the
    /// type is not known.
    fn has_parts(&self, n: u32) -> bool {
        self.sources(n)
            .iter()
            .any(|n| self.is_with_parts(self.node(*n)))
    }

    fn is_with_parts(&self, n: &crate::proto::Node) -> bool {
        n.type_class() == TypeClass::TypeInterface || self.shared.has_parts(n.r#type)
    }

    /// Is the argument a constant, or a list of constants?
    fn is_constant(&self, si: u32, arg: u32) -> bool {
        let is = |n: &u32| {
            self.sources(*n)
                .iter()
                .all(|n| self.node(*n).kind() == NodeKind::NodeConst)
        };
        match self.list(si, arg) {
            Some(l) => !l.more && l.values.iter().all(is),
            None => self.site(si).args.get(arg as usize).is_some_and(is),
        }
    }

    /// The values that the list at the argument begins with.
    fn list(&self, si: u32, arg: u32) -> Option<&'a crate::proto::ListArg> {
        self.site(si).lists.iter().find(|l| l.arg == arg)
    }

    /// The values that are in the list or in the map at the argument when the
    /// call starts.
    fn held(&self, si: u32, arg: u32, order: &Order) -> Vec<u32> {
        match self.list(si, arg) {
            Some(l) => l.values.clone(),
            None => self
                .site(si)
                .args
                .get(arg as usize)
                .map(|a| self.in_map(*a, si, order))
                .unwrap_or_default(),
        }
    }

    /// The values that the function puts into a new map, when nothing else can
    /// write into it before the call and each key is another constant.
    fn in_map(&self, map: u32, call: u32, order: &Order) -> Vec<u32> {
        let func = self.of.func;
        let steps = &func.flow.steps;
        // the names of the map: a conversion gives it another type
        let mut names = vec![map];
        let mut at = 0;
        while let Some(&n) = names.get(at) {
            at += 1;
            let mut copies = self.steps_into(n).filter(|(_, st)| st.op() == Op::Copy);
            let from = copies.next().map(|(_, st)| st.from);
            // which map it is can depend on the way
            if copies.next().is_some() {
                return Vec::new();
            }
            names.extend(from.filter(|n| !names.contains(n)));
        }
        let is_new = |n: &u32| self.node(*n).kind() == NodeKind::NodeLocal;
        let gives_away = |st: &crate::proto::Step| {
            names.contains(&st.from) && !names.contains(&st.to) && st.op() != Op::Load
        };
        let takes = |(i, s): (u32, &crate::proto::Site)| {
            i != call
                && (s
                    .args
                    .iter()
                    .chain([&s.func_value])
                    .any(|a| names.contains(a))
                    || s.results.iter().any(|r| names.contains(r)))
        };
        if !names.iter().all(is_new)
            || steps.iter().any(gives_away)
            || (0..).zip(&func.flow.sites).any(takes)
        {
            return Vec::new();
        }
        let mut out: BTreeMap<Content, Vec<(u32, u32)>> = BTreeMap::new();
        for (i, st) in names
            .iter()
            .flat_map(|n| self.steps_into(*n))
            .filter(|(_, st)| st.op() == Op::Store)
        {
            let Some(c) = st.content.as_ref().map(content_of) else {
                return Vec::new();
            };
            match c.kind() {
                ContentKind::MapKey => {}
                ContentKind::MapValueAt => out.entry(c).or_default().push((i, st.from)),
                _ => return Vec::new(),
            }
        }
        // does the step run before the call on each way?
        let runs = |i: u32| {
            let at = super::super::order::Change {
                at: Moment::Step(i),
                always: true,
            };
            order.has_place(at.at) && order.always_between(&[at], Moment::Start, Moment::Call(call))
        };
        out.into_values()
            .filter(|of| of.len() == 1 && runs(of[0].0))
            .map(|of| of[0].1)
            .collect()
    }

    /// The call that gives the value, with the names of what it calls.
    fn made_by(&self, n: u32) -> Option<(u32, Vec<&'a str>)> {
        let si = *self.made.get(&n)?;
        let names = self.of.func.sites[si as usize]
            .candidates
            .iter()
            .map(|c| self.of.prog.callee_name(c.callee));
        Some((si, names.collect()))
    }

    /// The label of a value that passed all the rules in the argument.
    fn label(&self, si: u32, arg: u32, depth: usize) -> Labels {
        let one = self
            .site(si)
            .args
            .get(arg as usize)
            .map(std::slice::from_ref)
            .unwrap_or_default();
        let mut out = Labels::none();
        for n in self.list(si, arg).map_or(one, |l| &l.values) {
            match self.rule(*n, depth) {
                Rule::Label(l) => out = out.then(&l),
                Rule::Ends => break,
            }
        }
        out
    }

    /// A rule. When it depends on the way: what is true for each of them.
    fn rule(&self, n: u32, depth: usize) -> Rule {
        let mut all: Option<Labels> = None;
        for n in self.sources(n) {
            match self.rule_at(n, depth) {
                Rule::Label(l) => all = Some(all.map_or(l, |all| all.join(&l))),
                Rule::Ends => return Rule::Ends,
            }
        }
        Rule::Label(all.unwrap_or_default())
    }

    fn rule_at(&self, n: u32, depth: usize) -> Rule {
        let node = self.node(n);
        let made = self.made_by(n);
        let mut out = Labels::none();
        let mut known = node.kind() == NodeKind::NodeGlobal;
        for r in &self.of.cat.shape_rules {
            let is = match &made {
                None => !r.call && known && node.symbol == r.value,
                Some((_, names)) => {
                    r.call && !names.is_empty() && names.iter().all(|x| *x == r.value)
                }
            };
            if !is {
                continue;
            }
            if r.ends {
                return Rule::Ends;
            }
            known = true;
            let args = || {
                made.iter()
                    .flat_map(|(si, _)| (0..self.site(*si).args.len() as u32).map(|a| (*si, a)))
            };
            if !r.constants || args().all(|(si, a)| self.is_constant(si, a)) {
                out = out.then(&r.marks);
            }
            if r.through && depth < RULE_DEPTH {
                out = args().fold(out, |l, (si, a)| l.then(&self.label(si, a, depth + 1)));
            }
        }
        // a library gives its own rules; another part of the program can give
        // one that ends the check, and only an interface can hold it
        let library = |(si, _): &(u32, Vec<&str>)| {
            let all = &self.of.func.sites[*si as usize].candidates;
            !all.is_empty() && all.iter().all(|c| matches!(c.callee, Callee::Extern(_)))
        };
        if known
            || node.type_class() != TypeClass::TypeInterface
            || made.as_ref().is_some_and(library)
        {
            Rule::Label(out)
        } else {
            Rule::Ends
        }
    }

    /// The fields that the list of rules checks: each rule is made by a call
    /// `ctor(&x.field, rules...)`.
    fn fields(&self, si: u32, arg: u32, ctor: &str) -> Vec<(u32, Path, Mark)> {
        let mut out = Vec::new();
        for n in self.list(si, arg).iter().flat_map(|l| &l.values) {
            let [n] = self.sources(*n)[..] else { continue };
            let Some((si, names)) = self.made_by(n) else {
                continue;
            };
            if names.is_empty() || names.iter().any(|x| *x != ctor) {
                continue;
            }
            let args = &self.site(si).args;
            let label =
                (1..args.len() as u32).fold(Labels::none(), |l, a| l.then(&self.label(si, a, 0)));
            let Some((n, c, value)) = args
                .first()
                .and_then(|a| self.address(*a))
                .filter(|_| !label.is_none())
            else {
                continue;
            };
            // what a rule says of a whole struct says nothing of its fields
            let class = value.type_class();
            if !matches!(class, TypeClass::TypeStruct | TypeClass::TypeStructPointer)
                && !self.is_with_parts(value)
            {
                out.push((
                    n,
                    Path::of(&[c]),
                    Mark {
                        label,
                        value: is_value(class),
                    },
                ));
            }
        }
        out
    }

    /// The place whose address the node holds, and the value there: the frontend
    /// reads the place into a cell and stores the value back.
    fn address(&self, mut n: u32) -> Option<(u32, Content, &'a crate::proto::Node)> {
        let into = |n: u32, op: Op| {
            self.steps_into(n)
                .map(|(_, st)| st)
                .filter(move |st| st.op() == op)
        };
        // the pointer goes into an interface
        for _ in 0..RULE_STEPS {
            let mut copies = into(n, Op::Copy);
            let (Some(copy), None) = (copies.next(), copies.next()) else {
                break;
            };
            n = copy.from;
        }
        let is = |st: &&crate::proto::Step, k: ContentKind| {
            st.content
                .as_ref()
                .is_some_and(|c| content_of(c).kind() == k)
        };
        let mut cells = into(n, Op::Store).filter(|st| is(st, ContentKind::Deref));
        let (Some(cell), None) = (cells.next(), cells.next()) else {
            return None;
        };
        let mut reads = into(cell.from, Op::Load).filter(|st| is(st, ContentKind::Field));
        let (Some(read), None) = (reads.next(), reads.next()) else {
            return None;
        };
        Some((
            read.from,
            content_of(read.content.as_ref()?),
            self.node(cell.from),
        ))
    }
}
