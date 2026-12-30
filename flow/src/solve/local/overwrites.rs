//! Overwritten places (`Limits::overwrites`).
//!
//! `t.name = "***"; log(t)`: after the store the object does not hold the old
//! name. A fact says that data can be at a place of a node. Here it also knows
//! since when: the moments that brought the data to the node. A reader does not
//! get the data when a store into the same place runs on each way from all of
//! these moments to the reader.
//!
//! The rule must not take away data that can be there. So it is strict:
//!
//! - A store counts only for the node that it goes through, and only when this
//!   node stands for one object at a time: two nodes can be two objects, and a
//!   variable that gets its value from two places can hold either. A store
//!   through a pointer that was read out of a field counts for the owner of the
//!   field too, while the field keeps this pointer.
//! - Data of the caller (`Overwrites::is_of_caller`) stands for all that the
//!   place can hold, also for what comes there through a second name that only
//!   the caller knows. So each write of the field through another node brings
//!   it again, and so does each call that can write the field.
//! - A reader that hands on a reference to the object (`COPIES`) also gives
//!   what comes to the object later.
//! - Data that goes back to the caller is gone only when no other code can see
//!   it in the middle (`Overwrites::shown`).
//!
//! A variable that gets a new value, in the next round of a loop, holds nothing
//! of what the old value held. This is true for a copy and for an object that a
//! call makes. A pointer can be the same object again.
//!
//! The same moments say what comes too late: `log(t); t.name = secret`. A
//! reader takes nothing that comes to the place after it ran. This is not true
//! for a reader that hands on a reference, and for a call that leaves running
//! code behind (a goroutine).

use super::super::order::{Change, Moment, Order};
use super::objects::behind_reference;
use super::*;
use crate::ir::Callee;
use crate::proto::{Block, Dispatch, SiteKind};
use crate::variables::SharedWrites;

/// What the callers of a function need to know.
#[derive(Clone, Default, Eq, PartialEq)]
pub(in super::super) struct Renewed {
    /// The places below the parameters that have a new value each time the
    /// function returns.
    places: BTreeSet<(Port, Path)>,
    /// The parameters that the function gives back as this result.
    given_back: BTreeSet<(Port, u32)>,
    /// The results that are a new object at each call. No other code has it.
    made: BTreeSet<u32>,
    /// The results with a field that can be a start, in an object that holds
    /// only what the program put there.
    filled: BTreeSet<u32>,
    /// The parameters with a field that can be a start, whose object the
    /// function hands to no code that runs at the same time.
    private: BTreeSet<Port>,
    /// The function sees the objects of its callers through its parameters
    /// only: it calls no function value, starts no goroutine and uses no
    /// package variable.
    quiet: bool,
    /// Code that the function starts can still run after it returned.
    runs_on: bool,
    /// The parameters with a function that it calls, itself or in a function
    /// below it. When this function starts a goroutine, code still runs too:
    /// the caller knows which function it gives.
    calls: BTreeSet<u32>,
    /// A library function that it calls, also in a function below it, can write
    /// into an object of the caller.
    pub(super) library: bool,
    /// The function literals that the function makes, by their node.
    pub(super) literals: BTreeMap<u32, u32>,
    /// Code that is not in the program can call the function: an entry point, a
    /// function that is given away as a value. It can call it again with the
    /// same receiver and the same captured variables.
    entry: bool,
}

/// How many moments one fact knows.
const MOMENTS: usize = 3;

/// How many places below the place of a reader are looked at.
const BELOW: usize = 64;

/// The work that one function can spend on the questions to its order. After
/// it each fact stays.
const WORK: usize = 50_000_000;

/// How many path items below the place that it reads a reader copies, and all
/// that lies inside these parts. What lies behind a pointer there it hands on
/// by reference. This reader keeps no reference.
pub(super) const COPIES: usize = usize::MAX;

/// See `COPIES`: a reader that gives a value of the class `c`.
pub(super) fn copied_items(c: TypeClass, keeps: bool) -> usize {
    match c {
        _ if !keeps || is_value(c) => COPIES,
        TypeClass::TypeStruct => 1,
        _ => 0,
    }
}

/// How many path items a reader takes at once, when it gives a value of the
/// class `c`. What it reads can change after that, and its value does not. The
/// other values can read their source later: `bufio.NewReader(&buf)`.
fn taken_items(c: TypeClass, keeps: bool) -> usize {
    match c {
        TypeClass::TypeBytes if !keeps => COPIES,
        _ => copied_items(c, true),
    }
}

/// The moments that brought data to a node.
#[derive(Copy, Clone, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub(super) struct Since {
    /// With `true` for data that came only through another name of the object:
    /// the step or the call that wrote it did not get the object from this node.
    known: [Option<(Moment, bool)>; MOMENTS],
    /// Also at a moment that is not known: the data can be there at each time.
    any: bool,
}

impl Since {
    pub(super) const ANY: Since = Since {
        known: [None; MOMENTS],
        any: true,
    };
    pub(super) const NEVER: Since = Since {
        known: [None; MOMENTS],
        any: false,
    };

    /// `None`: a moment that is not known.
    pub(super) fn at(m: Option<Moment>) -> Since {
        match m {
            Some(m) => Since {
                known: [Some((m, false)), None, None],
                any: false,
            },
            None => Since::ANY,
        }
    }

    pub(super) fn each(&self) -> impl Iterator<Item = Moment> {
        self.known.into_iter().flatten().map(|(m, _)| m)
    }

    /// Is each moment known?
    pub(super) fn is_known(&self) -> bool {
        !self.any
    }

    /// The moments for which this is true.
    pub(super) fn only(self, is: impl Fn(Moment) -> bool) -> Since {
        let mut out = Since {
            any: self.any,
            ..Since::NEVER
        };
        let kept = self.known.into_iter().flatten().filter(|(m, _)| is(*m));
        out.known
            .iter_mut()
            .zip(kept)
            .for_each(|(slot, m)| *slot = Some(m));
        out
    }

    pub(super) fn join(self, other: Since) -> Since {
        if self.any || other.any {
            return Since::ANY;
        }
        if self == other {
            return self;
        }
        let mut all: BTreeMap<Moment, bool> = BTreeMap::new();
        for (m, named) in self.known.into_iter().chain(other.known).flatten() {
            let only_named = all.entry(m).or_insert(named);
            *only_named &= named;
        }
        if all.len() > MOMENTS {
            return Since::ANY;
        }
        let mut out = Since::NEVER;
        out.known
            .iter_mut()
            .zip(all)
            .for_each(|(slot, m)| *slot = Some(m));
        out
    }

    /// The same data at another name of its object.
    pub(super) fn by_name(mut self) -> Since {
        for (_, named) in self.known.iter_mut().flatten() {
            *named = true;
        }
        self
    }
}

/// The fields that a call can write in an object that the caller has too.
pub(super) enum Writes {
    Nothing,
    Anything,
    /// What these functions write.
    Of(Vec<u32>),
    /// The same, and a library function can write into the objects that it gets.
    /// It runs below one of these functions, or with `true` the call runs it.
    Library(Vec<u32>, bool),
}

/// The code that a call runs before it returns.
enum Shows {
    /// It sees no object of the caller.
    Nothing,
    /// It sees the object of this node, and no other one.
    Only(u32),
    Anything,
}

/// What a reader gets of a fact: its input path and its output path.
pub(super) type Left = (Path, Path);

/// What the rows of one callee ask of one fact. Many of them read the same
/// place, and the answer stays while the moments of the fact stay.
#[derive(Default)]
pub(super) struct Asked {
    /// The moments of the fact, and `Local::since_changes` when they were read.
    since: Option<Since>,
    changes: Option<u64>,
    /// `false`: the fact comes too late for no row (see `comes_too_late`).
    pub(super) can_be_late: bool,
    /// The number of the input path that `left` and `label` are for: the rows
    /// of a summary are in the order of their input paths.
    reads: Option<u32>,
    /// See `left_of`: for 0, for 1 and for `COPIES` copied items.
    left: [Option<Option<Left>>; 3],
    /// See `label_of`.
    pub(super) label: Option<Option<Labels>>,
    /// The last answer of `moments_at`, with the moment of the arrival.
    pub(super) now: Option<(Option<Moment>, Since)>,
}

/// The data of a fact at a node.
struct Data {
    /// The place of the data.
    have: Path,
    since: Since,
    /// See `Overwrites::is_of_caller`.
    caller: bool,
    /// All that other code can see of it is known without this fact.
    shown: bool,
}

/// What a function overwrites.
#[derive(Default)]
pub(in super::super) struct Overwrites<'a> {
    /// See `inline_fields`.
    inline: &'a [Inline],
    /// The node that stands for each node.
    node: Vec<u32>,
    /// For each node that stands for one object: the places below it that get
    /// a new value, and when.
    stores: BTreeMap<u32, BTreeMap<Path, Vec<Moment>>>,
    /// When a node gets its object. A node that has none here holds an object
    /// that the function makes, or more than one object.
    begins: BTreeMap<u32, Moment>,
    /// The nodes that then hold nothing of the old value, with the number of
    /// path items for which this is true (see `COPIES`).
    fresh: BTreeMap<u32, usize>,
    /// The nodes whose object the function makes or copies: it knows each name
    /// of it. With the number of path items for which this is true (see
    /// `COPIES`).
    own: BTreeMap<u32, usize>,
    /// The nodes whose object can be there again when the function runs the next
    /// time, with what this run left in it: the receiver of an entry point and
    /// its captured variables, and what the function reads from them.
    kept: BTreeSet<u32>,
    /// The steps that take the address of a place.
    addresses: BTreeSet<u32>,
    /// The reads that stand a second time in a block, each with the first one.
    /// The frontend states them where the language does not say when the program
    /// reads the place: `f(o.name, o.fill())`. The program reads it once, so for
    /// the readers of the value it is there since the first of these steps.
    again: BTreeMap<u32, u32>,
    /// The moments when a node is returned as this result.
    returned: BTreeMap<(u32, u32), Vec<Option<Moment>>>,
    /// The stores into each field, and the copies into a whole struct.
    fields: BTreeMap<u32, Vec<Moment>>,
    wholes: Vec<Moment>,
    /// The stores through a pointer that the function did not make.
    behind: Vec<Moment>,
    /// The reads of each field and of a whole struct (`None`), with the node.
    reads: Vec<(Option<Content>, u32, Moment)>,
    /// For each call: what it can write, what it can see, and whether it can
    /// leave running code behind.
    pub(super) can_write: Vec<Writes>,
    can_see: Vec<Shows>,
    pub(super) leaves_code: Vec<bool>,
    /// For each call: does it give an object of a library, that can keep the
    /// arguments and write into them later (`io.TeeReader(r, &b)`)?
    keeps_arguments: Vec<bool>,
    written: BTreeMap<Option<u32>, Option<Rc<Vec<Moment>>>>,
    /// Only for a function that reads a field that can be a start, or gives an
    /// object with such a field back.
    filling: Filling,
    order: Option<Order>,
    gone: HashMap<(u32, Path, Path, Since, Moment, bool), bool, Fast>,
    work: usize,
}

/// A field and a pointer hold one value at a time.
fn holds_one(c: Content) -> bool {
    matches!(c.kind(), ContentKind::Field | ContentKind::Deref)
}

/// The node that stands for each node of the function.
pub(super) fn one_node(func: &Func) -> Vec<u32> {
    let mut rep: Vec<u32> = (0..func.flow.nodes.len() as u32).collect();
    let find = |rep: &[u32], mut n: u32| {
        while rep[n as usize] != n {
            n = rep[n as usize];
        }
        n
    };
    let apart = objects_apart(func);
    for (_, s) in func
        .flow
        .same
        .iter()
        .enumerate()
        .filter(|(i, _)| !apart.contains(i))
    {
        let (a, b) = (find(&rep, s.a), find(&rep, s.b));
        rep[a.max(b) as usize] = a.min(b);
    }
    (0..rep.len() as u32).map(|n| find(&rep, n)).collect()
}

/// A text, a number or a bool: the reader gets a copy.
pub(super) fn is_value(c: TypeClass) -> bool {
    matches!(
        c,
        TypeClass::TypeString | TypeClass::TypeNumber | TypeClass::TypeBool
    )
}

/// A value that leads to no object of the program that somebody can change.
pub(super) fn is_plain(c: TypeClass) -> bool {
    is_value(c)
        || matches!(
            c,
            TypeClass::TypeBytes | TypeClass::TypeError | TypeClass::TypeContext
        )
}

/// The functions that the call can run. `None`: they are not all known.
/// `literals`: see `Renewed`.
fn targets(func: &Func, site: u32, literals: &BTreeMap<u32, u32>) -> Option<Vec<Callee>> {
    let (s, info) = (&func.flow.sites[site as usize], &func.sites[site as usize]);
    if info.stated {
        // the steps say what the call does
        return Some(Vec::new());
    }
    if s.dispatch() == Dispatch::Static || info.closed {
        return Some(info.candidates.iter().map(|c| c.callee).collect());
    }
    let literal = literals
        .get(&s.func_value)
        .filter(|_| s.dispatch() == Dispatch::FuncValue);
    literal.map(|g| vec![Callee::Func(*g)])
}

/// The code that can still run after a call returned.
#[derive(Default)]
struct RunsOn {
    always: bool,
    /// Only when one of these parameters of the caller holds a function that
    /// leaves such code.
    given: BTreeSet<u32>,
}

/// Can code that the call starts still run after the call returned? A goroutine
/// does, and a function value that goes to unknown code can do it.
fn runs_on(func: &Func, site: u32, renewed: &[Renewed], literals: &BTreeMap<u32, u32>) -> RunsOn {
    let (s, info) = (&func.flow.sites[site as usize], &func.sites[site as usize]);
    let mut out = RunsOn {
        always: s.kind() == SiteKind::SiteGo,
        ..RunsOn::default()
    };
    let gives_function = || {
        s.args
            .iter()
            .any(|a| func.flow.nodes[*a as usize].type_class() == TypeClass::TypeFunction)
    };
    let known = targets(func, site, literals);
    if s.dispatch() == Dispatch::FuncValue && known.is_none() {
        out.calls(func, s.func_value, renewed, literals);
    }
    let of_value = s.dispatch() == Dispatch::FuncValue;
    let all = known.unwrap_or_else(|| match of_value {
        true => Vec::new(),
        false => info.candidates.iter().map(|c| c.callee).collect(),
    });
    for c in all {
        match c {
            Callee::Func(g) => {
                let Some(r) = renewed.get(g as usize) else {
                    continue;
                };
                out.always |= r.runs_on;
                for i in &r.calls {
                    match s.args.get((i + s.has_receiver as u32) as usize) {
                        Some(a) => out.calls(func, *a, renewed, literals),
                        None => out.always = true,
                    }
                }
            }
            Callee::Extern(_) => out.always |= gives_function(),
        }
    }
    out
}

impl RunsOn {
    /// The function in the node is called.
    fn calls(
        &mut self,
        func: &Func,
        node: u32,
        renewed: &[Renewed],
        literals: &BTreeMap<u32, u32>,
    ) {
        let n = &func.flow.nodes[node as usize];
        match (n.kind(), literals.get(&node)) {
            // the variables that a closure captured are behind the parameters:
            // no caller gives them
            (NodeKind::NodeParam, _) if n.index < func.ndecl => {
                self.given.insert(n.index);
            }
            (NodeKind::NodeConst, _) => {}
            (_, Some(g)) => {
                let r = &renewed[*g as usize];
                self.always |= r.runs_on || !r.calls.is_empty();
            }
            _ => self.always = true,
        }
    }
}

/// Does the call see the objects of its callers through its arguments only?
fn is_quiet(func: &Func, site: u32, renewed: &[Renewed]) -> bool {
    let (s, info) = (&func.flow.sites[site as usize], &func.sites[site as usize]);
    let gives_function = s
        .args
        .iter()
        .any(|a| func.flow.nodes[*a as usize].type_class() == TypeClass::TypeFunction);
    s.kind() != SiteKind::SiteGo
        && (s.dispatch() == Dispatch::Static || info.closed)
        && info.candidates.iter().all(|c| match c.callee {
            Callee::Func(g) => renewed.get(g as usize).is_some_and(|r| r.quiet),
            Callee::Extern(_) => !gives_function,
        })
}

/// What the call can write. A function outside of the program writes into its
/// arguments when a catalog row says it, and when there is no row at all.
pub(super) fn writes_of(
    prog: &Program,
    cat: &Catalog,
    f: u32,
    site: u32,
    renewed: &[Renewed],
    literals: &BTreeMap<u32, u32>,
) -> Writes {
    let func = &prog.funcs[f as usize];
    let s = &func.flow.sites[site as usize];
    let info = &func.sites[site as usize];
    let class = |a: &u32| func.flow.nodes[*a as usize].type_class();
    let gets_object = !s.args.iter().all(|a| is_plain(class(a)));
    let gets_function = s.args.iter().any(|a| class(a) == TypeClass::TypeFunction);
    let body = |c: &Candidate| match c.callee {
        Callee::Func(g) if prog.funcs[g as usize].has_body() => Some(g),
        _ => None,
    };
    let targets = targets(func, site, literals).or_else(|| {
        // a rule for the method of a library interface is true for each type
        let method = info.interface_method.as_deref()?;
        let known = method == "(error).Error" || cat.models(method);
        known.then(|| info.candidates.iter().map(|c| c.callee).collect())
    });
    let Some(targets) = targets else {
        // the interface can also hold an object of a library
        return match s.dispatch() == Dispatch::Interface && !gets_function {
            true => Writes::Library(info.candidates.iter().filter_map(body).collect(), true),
            false => Writes::Anything,
        };
    };
    let (mut of, mut below, mut direct) = (Vec::new(), false, false);
    for c in targets {
        match c {
            Callee::Func(g) if prog.funcs[g as usize].has_body() => {
                below |= (gets_object || gets_function) && renewed[g as usize].library;
                of.push(g)
            }
            _ if !gets_object => {}
            _ => {
                for a in s
                    .args
                    .iter()
                    .filter(|a| class(a) == TypeClass::TypeFunction)
                {
                    match literals.get(a) {
                        Some(g) => of.push(*g),
                        None => return Writes::Anything,
                    }
                }
                direct |= library_writes(prog, cat, prog.site_gid(f, site), c)
            }
        }
    }
    match (below || direct, of.is_empty()) {
        (true, _) => Writes::Library(of, direct),
        (false, true) => Writes::Nothing,
        (false, false) => Writes::Of(of),
    }
}

/// Can a library function change an object that it gets? Not when the catalog
/// knows the function, and no row says so.
fn library_writes(prog: &Program, cat: &Catalog, gsite: u32, callee: Callee) -> bool {
    use crate::catalog::{RuleKind, Slot};
    let names = super::super::row_names(prog, cat, gsite, prog.callee_name(callee));
    let into = |i: &u32| !matches!(cat.summaries[*i as usize].to.slot, Slot::Return(_));
    let has = |kind: RuleKind, n: &String| !cat.rule_named(kind, n).is_empty();
    let known = |n: &String| cat.models(n) || has(RuleKind::Prints, n) || has(RuleKind::Guard, n);
    cat.rules_named(RuleKind::Summary, &names).iter().any(into) || !names.iter().any(known)
}

/// Can the call change the bytes of a list that a library function gets?
pub(super) fn writes_bytes(prog: &Program, cat: &Catalog, f: u32, site: u32) -> bool {
    let func = &prog.funcs[f as usize];
    let is_bytes = |a: &u32| func.flow.nodes[*a as usize].type_class() == TypeClass::TypeBytes;
    let library = |c: &crate::ir::Candidate| {
        matches!(c.callee, Callee::Extern(_))
            && library_writes(prog, cat, prog.site_gid(f, site), c.callee)
    };
    func.flow.sites[site as usize].args.iter().any(is_bytes)
        && func.sites[site as usize].candidates.iter().any(library)
}

impl Overwrites<'_> {
    /// Does the field hold an array, whose elements lie in the object?
    pub(super) fn is_array(&self, field: u32) -> bool {
        self.inline.get(field as usize) == Some(&Inline::Array)
    }
}

/// The steps that take the address of a place. The frontend reads the place
/// and stores the same value back at once, for a place that is no struct
/// through a cell. These steps read nothing and change nothing.
fn address_steps(func: &Func) -> BTreeSet<u32> {
    let steps = &func.flow.steps;
    // a call runs between two steps: the program reads the value, and stores it
    // back later
    let mut after_call = BTreeSet::new();
    let (mut step, mut site) = (0, 0);
    let one = [Block {
        steps: steps.len() as u32,
        sites: func.flow.sites.len() as u32,
        ..Block::default()
    }];
    for b in if func.flow.blocks.is_empty() {
        &one[..]
    } else {
        &func.flow.blocks[..]
    } {
        let calls = &func.flow.sites[site..site + b.sites as usize];
        after_call.extend(calls.iter().map(|s| step + s.step as usize));
        (step, site) = (step + b.steps as usize, site + b.sites as usize);
    }
    let at_once = |from: usize, to: usize| after_call.range(from + 1..=to).next().is_none();
    let class = |n: u32| func.flow.nodes[n as usize].type_class();
    let is = |i: usize, op: Op| steps[i].op() == op;
    let back =
        |a: usize, b: usize| steps[a].from == steps[b].to && steps[a].content == steps[b].content;
    let read_again =
        |a: usize, b: usize| steps[a].to == steps[b].from && steps[a].content == steps[b].content;
    let mut out = BTreeSet::new();
    for i in 1..steps.len() {
        if !is(i, Op::Store) {
            continue;
        }
        let pair = is(i - 1, Op::Load)
            && steps[i - 1].to == steps[i].from
            && back(i - 1, i)
            && at_once(i - 1, i);
        if pair && class(steps[i].from) != TypeClass::TypeStruct {
            out.extend([i as u32 - 1, i as u32]);
        }
        let cell = i >= 3
            && is(i - 1, Op::Load)
            && is(i - 2, Op::Store)
            && is(i - 3, Op::Load)
            && steps[i - 1].to == steps[i].from
            && steps[i - 3].to == steps[i - 2].from
            && read_again(i - 2, i - 1)
            && back(i - 3, i)
            && at_once(i - 3, i);
        if cell {
            out.extend((i - 3..=i).map(|x| x as u32));
        }
    }
    out
}

/// See `Overwrites::again`.
fn second_reads(func: &Func) -> BTreeMap<u32, u32> {
    let steps = &func.flow.steps;
    let mut out = BTreeMap::new();
    let mut from = 0;
    for b in &func.flow.blocks {
        let to = from + b.steps as usize;
        let mut known = HashMap::new();
        for (i, st) in steps.iter().enumerate().take(to).skip(from) {
            if matches!(st.op(), Op::Load | Op::Copy) {
                let read = (st.from, st.to, st.content.as_ref().map(content_of));
                let first = *known.entry(read).or_insert(i as u32);
                if first != i as u32 {
                    out.insert(i as u32, first);
                }
            }
        }
        from = to;
    }
    out
}

/// The nodes with a new object from a call, and how many path items of it no
/// other code has (see `COPIES`): each target makes the object of this result.
pub(super) fn new_objects(
    prog: &Program,
    cat: &Catalog,
    f: u32,
    renewed: &[Renewed],
) -> BTreeMap<u32, usize> {
    use crate::catalog::{RuleKind, Slot};
    let func = &prog.funcs[f as usize];
    let class = |n: u32| func.flow.nodes[n as usize].type_class();
    let mut out = BTreeMap::new();
    for ((s, info), si) in func.flow.sites.iter().zip(&func.sites).zip(0..) {
        let known = s.dispatch() == Dispatch::Static || info.closed;
        if !known || info.candidates.is_empty() || s.results.iter().all(|r| is_plain(class(*r))) {
            continue;
        }
        let of = |c: &Candidate| -> BTreeMap<u32, usize> {
            match c.callee {
                Callee::Func(g) => {
                    let made = renewed.get(g as usize).map(|r| &r.made);
                    made.into_iter().flatten().map(|j| (*j, 1)).collect()
                }
                Callee::Extern(_) => {
                    let gsite = prog.site_gid(f, si);
                    let names =
                        super::super::row_names(prog, cat, gsite, prog.callee_name(c.callee));
                    let rows = cat.rules_named(RuleKind::Summary, &names).into_iter();
                    let rows = rows.map(|i| &cat.summaries[i as usize]);
                    rows.filter(|r| r.copy && r.to.path.is_itself())
                        .filter_map(|r| match r.to.slot {
                            Slot::Return(j) => Some((j, COPIES)),
                            _ => None,
                        })
                        .collect()
                }
            }
        };
        let mut all = info.candidates.iter().map(of);
        let mut made = all.next().unwrap_or_default();
        for next in all {
            made.retain(|j, _| next.contains_key(j));
            made.iter_mut().for_each(|(j, d)| *d = (*d).min(next[j]));
        }
        out.extend(
            made.into_iter()
                .filter_map(|(j, d)| Some((*s.results.get(j as usize)?, d))),
        );
    }
    out
}

/// See `Overwrites::kept`.
fn kept_objects(func: &Func, node: &[u32]) -> BTreeSet<u32> {
    let flow = &func.flow;
    let is_root = |n: &crate::proto::Node| {
        n.kind() == NodeKind::NodeReceiver
            || n.kind() == NodeKind::NodeParam && n.index >= func.ndecl
    };
    let roots = flow.nodes.iter().zip(node).filter(|(n, _)| is_root(n));
    let mut out: BTreeSet<u32> = roots.map(|(_, rep)| *rep).collect();
    let mut known = 0;
    while known != out.len() {
        known = out.len();
        for st in flow.steps.iter().filter(|st| st.op() != Op::Store) {
            let object = !is_value(flow.nodes[st.to as usize].type_class());
            if object && out.contains(&node[st.from as usize]) {
                out.insert(node[st.to as usize]);
            }
        }
    }
    out
}

/// The results that are a new object at each call. The function makes the
/// object, or gets it new from a call (`new`), and it gives it to no other
/// object, variable or call.
fn made_results(func: &Func, node: &[u32], new: &BTreeMap<u32, usize>) -> BTreeSet<u32> {
    let flow = &func.flow;
    let class = |n: u32| flow.nodes[n as usize].type_class();
    let is_const = |n: u32| flow.nodes[n as usize].kind() == NodeKind::NodeConst;
    let mut out = BTreeSet::new();
    for (i, n) in flow.nodes.iter().enumerate() {
        if n.kind() != NodeKind::NodeReturn || n.type_class() != TypeClass::TypeStructPointer {
            continue;
        }
        let rep = node[i];
        let is = |x: &u32| node[*x as usize] == rep;
        let of_calls = flow.sites.iter().any(|s| {
            let results = s.results.iter().filter(|r| !new.contains_key(r));
            s.args.iter().chain(results).chain([&s.func_value]).any(is)
        });
        let of_steps = flow
            .steps
            .iter()
            .any(|st| match (is(&st.from), is(&st.to)) {
                (true, true) | (false, false) => false,
                (true, false) => match st.op() {
                    Op::Load => !is_value(class(st.to)),
                    Op::Copy => class(st.to) != TypeClass::TypeStruct,
                    _ => true,
                },
                (false, true) => {
                    st.op() != Op::Store
                        && !is_const(st.from)
                        && class(st.from) != TypeClass::TypeStruct
                }
            });
        let members = flow
            .nodes
            .iter()
            .enumerate()
            .filter(|(k, _)| node[*k] == rep);
        let local = members.clone().all(|(k, m)| {
            matches!(m.kind(), NodeKind::NodeLocal | NodeKind::NodeReturn)
                || new.contains_key(&(k as u32))
        });
        let by_calls = new.keys().filter(|k| is(k)).count() as u32;
        let here = || allocations(func, node).get(&rep).copied().unwrap_or(0);
        if !of_calls && !of_steps && local && by_calls + here() == 1 {
            out.insert(n.index);
        }
    }
    out
}

/// How many objects the function makes at each node: the local nodes that no
/// step and no call gives a value. A struct that comes into an object as a whole
/// (`c := *u`) is what the object holds, and not where it comes from.
pub(super) fn allocations(func: &Func, node: &[u32]) -> BTreeMap<u32, u32> {
    let flow = &func.flow;
    let class = |n: u32| flow.nodes[n as usize].type_class();
    let fills = |st: &crate::proto::Step| {
        st.op() == Op::Copy
            && class(st.from) == TypeClass::TypeStruct
            && class(st.to) == TypeClass::TypeStructPointer
    };
    let mut defined: BTreeSet<u32> = flow
        .sites
        .iter()
        .flat_map(|s| s.results.iter().copied())
        .collect();
    defined.extend(
        flow.steps
            .iter()
            .filter(|st| st.op() != Op::Store && !fills(st))
            .map(|st| st.to),
    );
    let mut out = BTreeMap::new();
    for (i, n) in flow.nodes.iter().enumerate() {
        if n.kind() == NodeKind::NodeLocal && !defined.contains(&(i as u32)) {
            *out.entry(node[i]).or_default() += 1;
        }
    }
    out
}

/// Does a copy of so many items (see `COPIES`) hold the place `deep` items below
/// `from`? `path` is the way to it.
fn holds_copy(inline: &[Inline], path: &Path, from: usize, deep: usize, copies: usize) -> bool {
    let inside =
        || copies >= deep || copies > 0 && !behind_reference(inline, path, from, from + deep);
    copies == COPIES || !path.rest() && inside()
}

impl<'a> Overwrites<'a> {
    /// `renewed`: what the functions below renew. `literals`: see `Renewed`.
    /// `later`: count a deferred call as a store at the place where the code
    /// defers it. `asks`: the caller will ask `holds_own`.
    fn of(
        prog: &Program,
        cat: &Catalog,
        f: u32,
        (shared, inline): (&SharedWrites, &'a [Inline]),
        (renewed, literals): (&[Renewed], &BTreeMap<u32, u32>),
        (later, asks): (bool, bool),
    ) -> Overwrites<'a> {
        let func = &prog.funcs[f as usize];
        let flow = &func.flow;
        let mut out = Overwrites {
            inline,
            ..Overwrites::default()
        };
        let holds = |st: &crate::proto::Step| {
            st.op() == Op::Store && st.content.as_ref().map(content_of).is_some_and(holds_one)
        };
        let class = |n: u32| flow.nodes[n as usize].type_class();
        let whole = |st: &crate::proto::Step| {
            st.op() == Op::Copy
                && st.clear.is_none()
                && st.guard.is_none()
                && class(st.from) == TypeClass::TypeStruct
                && class(st.to) == TypeClass::TypeStructPointer
        };
        let calls: Vec<(u32, BTreeSet<(Port, Path)>)> = func
            .sites
            .iter()
            .enumerate()
            .filter_map(|(si, info)| {
                let s = &flow.sites[si];
                let runs =
                    s.kind() == SiteKind::SiteCall || later && s.kind() == SiteKind::SiteDefer;
                let known = s.dispatch() == Dispatch::Static || info.closed;
                let mut all = info.candidates.iter().map(|c| match c.callee {
                    Callee::Func(g) => renewed
                        .get(g as usize)
                        .map(|r| &r.places)
                        .filter(|p| !p.is_empty()),
                    Callee::Extern(_) => None,
                });
                let first = all
                    .next()
                    .flatten()
                    .filter(|_| runs && known && !info.row_only)?
                    .clone();
                let both = all.try_fold(first, |a, b| Some(&a & b?))?;
                (!both.is_empty()).then_some((si as u32, both))
            })
            .collect();
        if !asks && calls.is_empty() && !flow.steps.iter().any(|st| holds(st) || whole(st)) {
            return out;
        }
        let Some(order) = Order::of(func) else {
            return out;
        };
        out.node = one_node(func);
        out.addresses = address_steps(func);
        out.again = second_reads(func);
        let placed = |si: usize| Some(Moment::Step(si as u32)).filter(|m| order.has_place(*m));
        out.note_writes(prog, cat, f, (renewed, literals), placed);
        let node = std::mem::take(&mut out.node);

        // the messages that the steps of a stream call take from the stream: a
        // new one each time
        let messages: BTreeSet<u32> = flow
            .steps
            .iter()
            .filter(|st| st.op() == Op::Load && of_stated_call(func, st.to))
            .map(|st| st.to)
            .collect();
        // when each node gets its object
        let mut gets: BTreeMap<u32, Vec<Option<Moment>>> = BTreeMap::new();
        for (i, n) in flow.nodes.iter().enumerate() {
            let at = match n.kind() {
                NodeKind::NodeResult if messages.contains(&(i as u32)) => continue,
                NodeKind::NodeParam | NodeKind::NodeReceiver => Some(Moment::Start),
                NodeKind::NodeResult => Some(Moment::Call(n.site)),
                NodeKind::NodeLocal | NodeKind::NodeReturn => continue,
                _ => None,
            };
            gets.entry(node[i]).or_default().push(at);
        }
        let mut stores: BTreeSet<(u32, Path, Moment)> = BTreeSet::new();
        let mut inside: BTreeMap<u32, (u32, Content)> = BTreeMap::new();
        let mut references: BTreeSet<(u32, Content)> = BTreeSet::new();
        // the pointers that are read out of a field
        let mut read: BTreeMap<u32, (u32, Content, Moment)> = BTreeMap::new();
        // the nodes that get a part before they get the rest: the next version
        // of a struct, with a new value in one field
        let mut versions: BTreeSet<u32> = BTreeSet::new();
        for (si, st) in flow.steps.iter().enumerate() {
            let (from, to) = (node[st.from as usize], node[st.to as usize]);
            let c = st.content.as_ref().map(content_of);
            if st.op() == Op::Store && !gets.contains_key(&to) {
                versions.insert(to);
            }
            match (st.op(), c) {
                (Op::Store, Some(c)) if out.addresses.contains(&(si as u32)) => {
                    match (from == to, holds_one(c)) {
                        (true, _) => {}
                        (_, true) => {
                            inside.insert(from, (to, c));
                        }
                        // one name for the elements of a list
                        (_, false) => gets.entry(from).or_default().push(None),
                    }
                }
                (Op::Store, Some(c)) if holds_one(c) => {
                    stores.extend(placed(si).map(|m| (to, Path::of(&[c]), m)));
                    if class(st.from) != TypeClass::TypeStruct {
                        references.insert((to, c));
                    }
                }
                (Op::Store, _) => {}
                _ if whole(st) => stores.extend(placed(si).map(|m| (to, Path::EMPTY, m))),
                (Op::Copy, _) if from == to => {
                    if placed(si).is_none() {
                        gets.entry(to).or_default().push(None);
                    }
                    let n = &flow.nodes[st.to as usize];
                    if n.kind() == NodeKind::NodeReturn {
                        out.returned
                            .entry((to, n.index))
                            .or_default()
                            .push(placed(si));
                    }
                }
                // `return nil`: the object is not read there
                (Op::Copy, _)
                    if flow.nodes[st.from as usize].kind() == NodeKind::NodeConst
                        && flow.nodes[st.to as usize].kind() == NodeKind::NodeReturn => {}
                _ => {
                    gets.entry(to).or_default().push(placed(si));
                    if let (Op::Load, Some(c), Some(at)) = (st.op(), c, placed(si)) {
                        if c.kind() == ContentKind::Field
                            && class(st.to) == TypeClass::TypeStructPointer
                            && !messages.contains(&st.to)
                        {
                            read.insert(to, (from, c, at));
                        }
                    }
                }
            }
        }
        for (si, renews) in calls {
            let s = &flow.sites[si as usize];
            for (port, path) in renews {
                let arg = match port {
                    Port::Receiver if s.has_receiver => s.args.first(),
                    Port::Param(i) => s.args.get(i as usize + s.has_receiver as usize),
                    _ => None,
                };
                stores.extend(arg.map(|a| (node[*a as usize], path, Moment::Call(si))));
            }
        }
        // an object that the function makes at a node that also gets its value
        // from another place is a second object
        let allocated = allocations(func, &node);
        let one = |n: u32| match (gets.get(&n).map_or(&[][..], |g| &g[..]), allocated.get(&n)) {
            ([], a) => a.is_none_or(|a| *a == 1),
            ([Some(_)], None) => true,
            _ => false,
        };
        inside.retain(|n, at| one(*n) && one(at.0) && !references.contains(at));
        read.retain(|n, at| one(*n) && one(at.0) && !inside.contains_key(n));
        stores.retain(|s| one(s.0));

        // a store into a part is a store into the object, and the reverse
        let mut parts: BTreeMap<u32, Vec<(u32, Content)>> = BTreeMap::new();
        inside
            .iter()
            .for_each(|(n, (of, c))| parts.entry(*of).or_default().push((*n, *c)));
        let mut work: Vec<(u32, Path, Moment)> = stores.iter().copied().collect();
        while let Some((n, path, at)) = work.pop() {
            let mut more = Vec::new();
            if let Some((of, c)) = inside.get(&n) {
                if let (p, false) = Path::of(&[*c]).concat(path) {
                    more.push((*of, p));
                }
            }
            if let Some((of, c, loaded)) = read.get(&n) {
                let changes = out.writes(Some(c.payload()), shared);
                out.work += changes.as_ref().map_or(0, |c| c.len()) * order.blocks();
                let again = [Change {
                    at: *loaded,
                    always: true,
                }];
                let other = |x: &Moment| {
                    *x != at && order.reaches(*loaded, *x) && order.keeps(&again, *x, at).is_some()
                };
                if let ((p, false), true) = (Path::of(&[*c]).concat(path), out.work <= WORK) {
                    if changes.is_some_and(|c| !c.iter().any(other)) {
                        more.push((*of, p));
                    }
                }
            }
            for (part, c) in parts.get(&n).into_iter().flatten() {
                match path.items().first() {
                    None => more.push((*part, Path::EMPTY)),
                    Some(x) if x == c => more.push((*part, path.suffix(1))),
                    _ => {}
                }
            }
            for (n, p) in more {
                if stores.insert((n, p, at)) {
                    work.push((n, p, at));
                }
            }
        }
        out.work = 0;
        if stores.is_empty() && !asks {
            return Overwrites::default();
        }
        for (n, path, at) in stores {
            out.stores
                .entry(n)
                .or_default()
                .entry(path)
                .or_default()
                .push(at);
        }
        let begin = |mut n: u32| {
            while let Some((of, _)) = inside.get(&n) {
                n = *of;
            }
            gets.get(&n).and_then(|g| g[0])
        };
        for n in gets.keys().filter(|n| one(**n)) {
            out.begins.extend(begin(*n).map(|m| (*n, m)));
        }
        out.note_own(func, &node, new_objects(prog, cat, f, renewed), &messages);
        if renewed[f as usize].entry {
            out.kept = kept_objects(func, &node);
        }
        for n in allocated.keys().filter(|n| !gets.contains_key(n)) {
            out.own.entry(*n).or_insert(1);
        }
        out.own.retain(|n, _| one(*n));
        out.fresh
            .retain(|n, _| one(*n) && !versions.contains(n) && !inside.contains_key(n));
        out.fresh
            .retain(|n, _| out.begins.get(n).is_some_and(|m| *m != Moment::Start));
        if asks {
            out.filling = Filling::of(func, &node);
        }
        out.node = node;
        out.order = Some(order);
        out
    }

    /// Only what the steps and the calls write, for a function that may
    /// overwrite nothing.
    /// The writes of a deferred call stand at the `defer` statement here.
    pub(super) fn only_writes(
        prog: &Program,
        cat: &Catalog,
        f: u32,
        inline: &'a [Inline],
        renewed: &[Renewed],
        order: &Order,
    ) -> Overwrites<'a> {
        let func = &prog.funcs[f as usize];
        let mut out = Overwrites {
            inline,
            ..Overwrites::default()
        };
        out.node = one_node(func);
        out.addresses = address_steps(func);
        out.again = second_reads(func);
        let placed = |si: usize| Some(Moment::Step(si as u32)).filter(|m| order.has_place(*m));
        let literals = &renewed[f as usize].literals;
        out.note_writes(prog, cat, f, (renewed, literals), placed);
        for (si, s) in (0..).zip(&func.flow.sites) {
            if s.kind() == SiteKind::SiteDefer {
                out.can_write[si as usize] = writes_of(prog, cat, f, si, renewed, literals);
            }
        }
        out
    }

    /// Does the step take the address of a place?
    pub(super) fn takes_address(&self, step: u32) -> bool {
        self.addresses.contains(&step)
    }

    /// The nodes that hold a copy, or an object that a call makes for them.
    /// `new`: see `new_objects`. `messages`: the nodes with a new message from a
    /// stream.
    fn note_own(
        &mut self,
        func: &Func,
        node: &[u32],
        new: BTreeMap<u32, usize>,
        messages: &BTreeSet<u32>,
    ) {
        let flow = &func.flow;
        for n in messages {
            self.fresh.insert(node[*n as usize], usize::MAX);
            self.own.insert(node[*n as usize], COPIES);
        }
        let mut classes: BTreeMap<u32, BTreeSet<TypeClass>> = BTreeMap::new();
        for (i, n) in flow.nodes.iter().enumerate() {
            classes.entry(node[i]).or_default().insert(n.type_class());
        }
        for (n, c) in classes {
            if c.iter().all(|c| is_value(*c)) {
                self.fresh.insert(n, usize::MAX);
            } else if c.iter().all(|c| *c == TypeClass::TypeStruct) {
                self.fresh.insert(n, 1);
                self.own.entry(n).or_insert(1);
            }
        }
        for (n, depth) in new {
            self.fresh.insert(node[n as usize], usize::MAX);
            self.own.entry(node[n as usize]).or_insert(depth);
        }
    }

    /// The moments when the function, and the code that it calls, can write a
    /// field and see an object.
    fn note_writes(
        &mut self,
        prog: &Program,
        cat: &Catalog,
        f: u32,
        (renewed, literals): (&[Renewed], &BTreeMap<u32, u32>),
        placed: impl Fn(usize) -> Option<Moment>,
    ) {
        let func = &prog.funcs[f as usize];
        let flow = &func.flow;
        let class = |n: u32| flow.nodes[n as usize].type_class();
        let made = allocations(func, &self.node);
        for (si, st) in flow
            .steps
            .iter()
            .enumerate()
            .filter(|(si, _)| !self.addresses.contains(&(*si as u32)))
        {
            let Some(at) = placed(si) else { continue };
            let c = st.content.as_ref().map(content_of);
            let to_whole = class(st.to) == TypeClass::TypeStructPointer;
            let made = made.contains_key(&self.node[st.to as usize]);
            match (st.op(), c) {
                (Op::Store, Some(c)) if c.kind() == ContentKind::Field => {
                    self.fields.entry(c.payload()).or_default().push(at);
                }
                (Op::Store, Some(c)) if c.kind() == ContentKind::Deref && !made => {
                    self.behind.push(at)
                }
                (Op::Copy, _) if class(st.from) == TypeClass::TypeStruct && to_whole => {
                    self.wholes.push(at)
                }
                (Op::Copy, _)
                    if class(st.to) == TypeClass::TypeStruct
                        && class(st.from) == TypeClass::TypeStructPointer =>
                {
                    self.reads.push((None, self.node[st.from as usize], at));
                }
                (Op::Load, Some(c)) => self.reads.push((Some(c), self.node[st.from as usize], at)),
                _ => {}
            }
        }
        for (si, s) in flow.sites.iter().enumerate() {
            let site = si as u32;
            // a deferred call writes when the function ends
            let deferred = func.flow.sites[site as usize].kind() == SiteKind::SiteDefer;
            self.can_write.push(if deferred {
                Writes::Nothing
            } else {
                writes_of(prog, cat, f, site, renewed, literals)
            });
            // which function a parameter holds is not known here
            let runs = runs_on(func, site, renewed, literals);
            self.leaves_code.push(runs.always || !runs.given.is_empty());
            let mut called = func.sites[si].candidates.iter();
            let library =
                !func.sites[si].stated && called.any(|c| matches!(c.callee, Callee::Extern(_)));
            self.keeps_arguments
                .push(library && s.results.iter().any(|r| !is_plain(class(*r))));
            let objects: BTreeSet<u32> = s
                .args
                .iter()
                .filter(|a| !is_plain(class(**a)))
                .map(|a| self.node[*a as usize])
                .collect();
            let shows = match (
                s.kind() == SiteKind::SiteDefer,
                is_quiet(func, site, renewed),
                objects.len(),
            ) {
                (true, _, _) => Shows::Nothing,
                (_, false, _) => Shows::Anything,
                (_, _, 0) => Shows::Nothing,
                (_, _, 1) => Shows::Only(*objects.first().unwrap()),
                _ => Shows::Anything,
            };
            self.can_see.push(shows);
        }
    }

    /// The moments when the field can get a value, in some object. `None` for
    /// the field: when any field can get one. `None`: at each moment.
    pub(super) fn writes(
        &mut self,
        field: Option<u32>,
        shared: &SharedWrites,
    ) -> Option<Rc<Vec<Moment>>> {
        if let Some(known) = self.written.get(&field) {
            return known.clone();
        }
        // a library function can also write an object that it got before
        let out = self.moments_of(field, shared, |_| true);
        let out = out.map(|m| Rc::new(m.into_iter().collect()));
        self.written.insert(field, out.clone());
        out
    }

    /// The same. `library`: can a library function write the field that runs in
    /// this call?
    pub(super) fn moments_of(
        &self,
        field: Option<u32>,
        shared: &SharedWrites,
        library: impl Fn(u32) -> bool,
    ) -> Option<BTreeSet<Moment>> {
        let mut all: BTreeSet<Moment> = self.wholes.iter().copied().collect();
        match field {
            Some(f) => all.extend(self.fields.get(&f).into_iter().flatten()),
            None => all.extend(self.fields.values().flatten()),
        }
        if field.is_none_or(|f| shared.has_address(f)) {
            all.extend(&self.behind);
        }
        let mut out = Some(());
        for (si, w) in self.can_write.iter().enumerate() {
            let by = |g: &u32| match field {
                Some(f) => shared.writes(Some(*g), f),
                None => shared.writes_some(*g),
            };
            let writes = match w {
                Writes::Nothing => false,
                Writes::Anything => true,
                Writes::Of(of) => of.iter().any(by),
                Writes::Library(of, _) => of.iter().any(by) || library(si as u32),
            };
            if writes {
                all.insert(Moment::Call(si as u32));
                out = out.filter(|_| !self.leaves_code[si]);
            }
        }
        out.map(|_| all)
    }

    pub(super) fn is_active(&self) -> bool {
        self.order.is_some()
    }

    /// Does the place lie inside an object that the function makes or copies?
    /// Then the function knows each name of the place.
    fn owns(&self, n: u32, z: &Path) -> bool {
        (self.own.get(&n)).is_some_and(|d| holds_copy(self.inline, z, 0, z.len(), *d))
    }

    /// Does a reader of the place `reads` hand on an object that holds the
    /// place `z`? A reader of the place itself, or of a place below it, gets the
    /// new value. See `COPIES`.
    fn hands_on(&self, z: &Path, reads: &Path, copies: usize) -> bool {
        let new_value = z.len() <= reads.len() && !reads.is_itself();
        !new_value && !self.copies_place(z, reads, copies)
    }

    /// Does the node hold nothing of its old value at the place, after it got a
    /// new one?
    fn is_fresh(&self, n: u32, place: &Path) -> bool {
        self.fresh
            .get(&n)
            .is_some_and(|d| holds_copy(self.inline, place, 0, place.len(), *d))
    }

    /// Does the reader copy the place `z`? See `hands_on`.
    fn copies_place(&self, z: &Path, reads: &Path, copies: usize) -> bool {
        let deep = z.len().saturating_sub(reads.len()).max(1);
        holds_copy(self.inline, z, reads.len(), deep, copies)
    }

    /// Does the fact, at its node `n`, say what a caller has at the place `z`
    /// of the object? Such data stands for all that the place can hold in the
    /// caller. Data that the function itself put there does not, and a value
    /// that is made from what the caller has is such data.
    fn is_of_caller(&self, n: u32, key: &RowKey, z: &Path) -> bool {
        let made = matches!(key.in_port, Port::Src(..) | Port::Endpoint(..)) || !key.keeps;
        if made || self.owns(n, z) {
            return false;
        }
        let have = key.out_path.items();
        z.len() > have.len()
            || key
                .in_path
                .items()
                .ends_with(&have[z.len().saturating_sub(1)..])
    }

    /// The moments that bring the data to the place `z` again, by a way that no
    /// fact shows. `None`: that can be at each moment.
    fn comes_again(
        &mut self,
        n: u32,
        z: &Path,
        caller: bool,
        shared: Option<&SharedWrites>,
    ) -> Option<Vec<Moment>> {
        if self.owns(n, z) {
            return Some(Vec::new());
        }
        // another object in a field on the way to the place
        let items = z.items();
        let fields: BTreeSet<Option<u32>> = match (caller, items.len()) {
            (true, 0) => [None].into(),
            (true, _) => items.iter().map(field_of).collect(),
            (false, k) => items[..k.saturating_sub(1)].iter().map(field_of).collect(),
        };
        let mut out = Vec::new();
        for f in fields {
            out.extend(self.writes(f, shared?)?.iter());
        }
        Some(out)
    }

    /// The moments when other code can see the data at the place `have` of the
    /// node: it reads the field through another node, or a call can do it.
    fn shown(&self, n: u32, have: &Path) -> Vec<Moment> {
        let calls = self.can_see.iter().enumerate().filter(|(_, s)| match s {
            Shows::Nothing => false,
            Shows::Only(x) => *x != n,
            Shows::Anything => true,
        });
        let reads = self
            .reads
            .iter()
            .filter(|(c, x, _)| *x != n && c.is_none_or(|c| have.items().contains(&c)));
        calls
            .map(|(si, _)| Moment::Call(si as u32))
            .chain(reads.map(|r| r.2))
            .collect()
    }

    /// Is there a change that renews the place `z` of the node, for data at
    /// the place `have`?
    fn has_change(&self, n: u32, z: &Path, have: &Path) -> bool {
        z.is_itself() && self.is_fresh(n, have)
            || self.stores.get(&n).is_some_and(|s| s.contains_key(z))
    }

    /// The stores that give the place `z` of the node a new value.
    fn changes(&self, n: u32, z: &Path) -> Vec<Change> {
        let of = |i: usize| {
            self.stores
                .get(&n)
                .and_then(|s| s.get(&Path::of(&z.items()[..i])))
        };
        (0..=z.len())
            .filter_map(of)
            .flatten()
            .map(|at| Change {
                at: *at,
                always: true,
            })
            .collect()
    }

    /// Does the place get a new value each time the function runs?
    fn always_renews(&mut self, n: u32, z: &Path, ends: &[Moment]) -> bool {
        let changes = self.changes(n, z);
        let Some(order) = self.order.as_ref().filter(|_| self.work <= WORK) else {
            return false;
        };
        self.work += (order.blocks() + changes.len()) * ends.len();
        let mut ends = ends
            .iter()
            .filter(|t| order.reaches(Moment::Start, **t))
            .peekable();
        ends.peek().is_some() && ends.all(|t| order.always_between(&changes, Moment::Start, *t))
    }

    /// Does the place `z` of the node, which holds the data `data`, get a new
    /// value on each way from the moments that brought the data to the moments
    /// `to`?
    fn renews(
        &mut self,
        n: u32,
        z: &Path,
        data: &Data,
        to: &[Moment],
        shared: Option<&SharedWrites>,
    ) -> bool {
        let Data {
            have,
            since,
            caller,
            shown,
        } = data;
        let caller = *caller;
        if since.any || self.work > WORK || to.is_empty() {
            return false;
        }
        let at_end = matches!(to[0], Moment::End(_));
        let known = (to.len() == 1 && !at_end)
            .then(|| (n, *z, Path::of(have.items()), *since, to[0], caller));
        if let Some(out) = known.and_then(|k| self.gone.get(&k)) {
            return *out;
        }
        let place = if have.len() < z.len() { z } else { have };
        let mut changes = self.changes(n, z);
        if self.is_fresh(n, place) {
            changes.extend(self.begins.get(&n).map(|at| Change {
                at: *at,
                always: true,
            }));
        }
        let again = self.comes_again(n, z, caller, shared);
        // what the caller gets back: other code can have seen it in the middle
        let shown = match at_end && !shown && !self.owns(n, place) {
            true => self.shown(n, have),
            false => Vec::new(),
        };
        let (Some(order), Some(again), false) = (&self.order, again, changes.is_empty()) else {
            return false;
        };
        self.work += order.blocks() * (again.len() + shown.len())
            + (order.blocks() + changes.len()) * to.len();
        let brings = |m: &Moment| {
            !changes.iter().any(|c| c.at == *m) && since.each().any(|a| order.reaches(a, *m))
        };
        let again: Vec<Moment> = again.into_iter().filter(brings).collect();
        self.work += order.blocks() * again.len() * (shown.len() + to.len());
        let from = || since.each().chain(again.iter().copied());
        let gone = |a: Moment| {
            to.iter()
                .all(|t| !order.reaches(a, *t) || order.always_between(&changes, a, *t))
        };
        // Data that comes to the place only after the reader is not read. But the
        // caller can also see the object when a panic ends the function.
        let comes = |a: Moment| to.iter().any(|t| order.reaches(a, *t));
        let comes = match at_end {
            true => since.each().all(comes),
            false => since.each().any(comes),
        };
        let out = self.work <= WORK
            && comes
            && from().all(gone)
            && !shown
                .iter()
                .any(|x| from().any(|a| a == *x || order.keeps(&changes, a, *x).is_some()));
        self.gone.extend(known.map(|k| (k, out)));
        out
    }

    /// Does the data come to the node only after the moment `at`? `once`: the
    /// call at `at` runs one time. It knows itself if it reads what it wrote,
    /// when it uses one name of the object.
    fn comes_after(&self, since: &Since, at: Moment, once: bool) -> bool {
        let Some(order) = &self.order else {
            return false;
        };
        let mut known = since.known.iter().flatten();
        !since.any && known.all(|(m, named)| (once && !named || *m != at) && !order.reaches(*m, at))
    }

    /// Can the data come after one of the moments `to` to the object that the
    /// node `n` has then?
    fn comes_later(&self, n: u32, since: &Since, to: &[Moment]) -> bool {
        let Some(order) = &self.order else {
            return true;
        };
        let new = self.fresh.get(&n).filter(|d| **d == usize::MAX);
        let begins = new.and_then(|_| self.begins.get(&n)).map(|at| Change {
            at: *at,
            always: true,
        });
        let of_next = |t: Moment, m: Moment| {
            begins.is_some_and(|b| b.at == m || order.always_between(&[b], t, m))
        };
        let later = |t: Moment, m: Moment| order.reaches(t, m) && !of_next(t, m);
        since.any || to.iter().any(|t| since.each().any(|m| later(*t, m)))
    }

    /// The moment since when the readers have what comes at `at`. See `again`.
    fn there_since(&self, at: Moment) -> Moment {
        match at {
            Moment::Step(i) => Moment::Step(*self.again.get(&i).unwrap_or(&i)),
            _ => at,
        }
    }

    /// The moments that bring the data of a fact further, when a step or a
    /// call at `at` takes it from a node that has it since `since`. What comes
    /// to an object after the step comes to each name of it at that moment.
    fn passed_on(&self, since: Since, at: Option<Moment>) -> Since {
        let (Some(order), Some(at), false) = (&self.order, at, since.any) else {
            return Since::ANY;
        };
        let mut out = Since::NEVER;
        for m in since.each() {
            let before = m == at || order.reaches(m, at);
            if before {
                out = out.join(Since::at(Some(self.there_since(at))));
            }
            if !before || order.reaches(at, m) {
                out = out.join(Since::at(Some(m)).by_name());
            }
        }
        out
    }
}

/// The number of a field. `None`: another part of an object.
fn field_of(c: &Content) -> Option<u32> {
    (c.kind() == ContentKind::Field).then(|| c.payload())
}

impl Renewed {
    fn of(
        prog: &Program,
        cat: &Catalog,
        f: u32,
        known: (&SharedWrites, &[Inline]),
        (below, messages): (&[Renewed], &BTreeSet<u32>),
        literals: BTreeMap<u32, u32>,
    ) -> Renewed {
        let func = &prog.funcs[f as usize];
        let sites = || 0..func.flow.sites.len() as u32;
        let global =
            |n: &crate::proto::Node| n.kind() == NodeKind::NodeGlobal && !is_value(n.type_class());
        let mut runs = RunsOn::default();
        for r in sites().map(|s| runs_on(func, s, below, &literals)) {
            runs.always |= r.always;
            runs.given.extend(r.given);
        }
        let library = sites().any(|s| {
            let writes = writes_of(prog, cat, f, s, below, &literals);
            matches!(writes, Writes::Anything | Writes::Library(..))
        });
        let mut out = Renewed {
            library,
            quiet: sites().all(|s| is_quiet(func, s, below)) && !func.flow.nodes.iter().any(global),
            runs_on: runs.always,
            calls: runs.given,
            literals,
            ..Renewed::default()
        };
        let gives_object =
            |n: &crate::proto::Node| n.kind() == NodeKind::NodeReturn && !is_plain(n.type_class());
        let mut node = Vec::new();
        if func.flow.nodes.iter().any(gives_object) {
            node = one_node(func);
            out.made = made_results(func, &node, &new_objects(prog, cat, f, below));
        }
        let gives_message =
            |n: &crate::proto::Node| gives_object(n) && messages.contains(&n.r#type);
        let takes_message = |n: &crate::proto::Node| {
            matches!(n.kind(), NodeKind::NodeParam | NodeKind::NodeReceiver)
                && messages.contains(&n.r#type)
        };
        let mut nodes = func.flow.nodes.iter();
        let asks = nodes.any(|n| gives_message(n) || takes_message(n));
        let mut o = Overwrites::of(prog, cat, f, known, (below, &out.literals), (true, asks));
        if asks {
            let code = Code {
                prog,
                cat,
                f,
                shared: known.0,
                renewed: below,
            };
            for (n, i) in func.flow.nodes.iter().zip(0..) {
                if gives_message(n) && o.gives_own(&code, i) {
                    out.filled.insert(n.index);
                }
                if takes_message(n) && !o.is_shared(&code, o.node[i as usize], None) {
                    out.private.insert(match n.kind() {
                        NodeKind::NodeReceiver => Port::Receiver,
                        _ => Port::Param(n.index),
                    });
                }
            }
        }
        let ends = o.order.as_ref().and_then(|o| o.ends()).unwrap_or_default();
        if ends.is_empty() {
            return out;
        }
        if node.is_empty() {
            node = one_node(func);
        }
        for (i, n) in func.flow.nodes.iter().enumerate() {
            let port = match n.kind() {
                NodeKind::NodeParam => Port::Param(n.index),
                NodeKind::NodeReceiver => Port::Receiver,
                _ => continue,
            };
            let paths: Vec<Path> = o
                .stores
                .get(&node[i])
                .into_iter()
                .flat_map(|s| s.keys())
                .copied()
                .collect();
            for p in paths {
                // only the old data counts: a new value has a row of its own
                if o.always_renews(node[i], &p, &ends) {
                    out.places.insert((port, p));
                }
            }
            let back = func.flow.nodes.iter().enumerate();
            let back =
                back.filter(|(r, x)| x.kind() == NodeKind::NodeReturn && node[*r] == node[i]);
            out.given_back.extend(back.map(|(_, x)| (port, x.index)));
        }
        out
    }
}

/// For each function what its callers need to know. `comps`: the components of
/// the call graph, callees first. A chain of calls that comes back to its start
/// proves nothing by itself.
pub(in super::super) fn renewed(
    prog: &Program,
    cat: &Catalog,
    known: (&SharedWrites, &[Inline]),
    comps: &[Vec<u32>],
) -> Vec<Renewed> {
    let mut out: Vec<Renewed> = vec![Renewed::default(); prog.funcs.len()];
    let functions: HashMap<&str, u32> = prog
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| (f.iid.as_str(), i as u32))
        .collect();
    // the types with a field that a rule names as a start, and their pointers
    let fields = cat.sources.iter().filter_map(|s| s.field.as_ref());
    let names: BTreeSet<&str> = fields
        .map(|f| prog.types[f.type_id as usize].as_str())
        .collect();
    let messages: BTreeSet<u32> = (prog.types.iter().zip(0..))
        .filter(|(t, _)| names.contains(t.trim_start_matches('*')))
        .map(|(_, i)| i)
        .collect();
    let literals = |f: u32| -> BTreeMap<u32, u32> {
        let nodes = prog.funcs[f as usize].flow.nodes.iter().enumerate();
        let of = nodes.filter(|(_, n)| n.kind() == NodeKind::NodeFuncRef);
        of.filter_map(|(i, n)| Some((i as u32, *functions.get(n.func.as_str())?)))
            .collect()
    };
    for comp in comps {
        let inside: BTreeSet<u32> = comp.iter().copied().collect();
        let mut callers: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
        for f in comp.iter().filter(|_| comp.len() > 1) {
            let sites = prog.funcs[*f as usize].sites.iter();
            let called = sites.flat_map(|s| &s.candidates).map(|c| c.callee);
            // it also asks what the functions do that it only hands on
            let given = literals(*f).into_values().map(Callee::Func);
            for c in called.chain(given) {
                match c {
                    Callee::Func(g) if inside.contains(&g) => {
                        callers.entry(g).or_default().insert(*f);
                    }
                    _ => {}
                }
            }
        }
        let mut work = inside;
        while let Some(f) = work.pop_first() {
            let new = Renewed::of(prog, cat, f, known, (&out, &messages), literals(f));
            if new != out[f as usize] {
                out[f as usize] = new;
                work.extend(callers.get(&f).into_iter().flatten());
            }
        }
    }
    let mut called = vec![false; prog.funcs.len()];
    let mut given: BTreeSet<u32> = BTreeSet::new();
    for f in &prog.funcs {
        for c in f.sites.iter().flat_map(|s| &s.candidates) {
            if let Callee::Func(g) = c.callee {
                called[g as usize] = true;
            }
        }
        let values = f
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeFuncRef);
        given.extend(values.filter_map(|n| functions.get(n.func.as_str())));
    }
    for ((f, new), i) in prog.funcs.iter().zip(&mut out).zip(0..) {
        new.entry = !f.endpoints.is_empty() || !called[i as usize] || given.contains(&i);
    }
    out
}

/// The program around a function.
struct Code<'c> {
    prog: &'c Program,
    cat: &'c Catalog,
    f: u32,
    shared: &'c SharedWrites,
    renewed: &'c [Renewed],
}

impl Code<'_> {
    fn func(&self) -> &Func {
        &self.prog.funcs[self.f as usize]
    }

    /// The rules that say what a library function does with its arguments.
    fn rows(&self, site: u32, callee: Callee) -> impl Iterator<Item = &crate::catalog::Summary> {
        let gsite = self.prog.site_gid(self.f, site);
        let name = self.prog.callee_name(callee);
        let names = super::super::row_names(self.prog, self.cat, gsite, name);
        let rows = (self.cat).rules_named(crate::catalog::RuleKind::Summary, &names);
        rows.into_iter().map(|i| &self.cat.summaries[i as usize])
    }

    /// The results that stand for the object that the call gets as this
    /// argument: a rule gives the whole argument to the whole result.
    fn stands_for(&self, site: u32, arg: u32) -> Vec<u32> {
        use crate::catalog::Slot;
        let candidates = self.func().sites[site as usize].candidates.iter();
        let library = candidates.filter(|c| matches!(c.callee, Callee::Extern(_)));
        let rows = library.flat_map(|c| self.rows(site, c.callee));
        let whole = rows.filter(|r| r.from.path.is_itself() && r.to.path.is_itself());
        whole
            .filter_map(|r| match (&r.from.slot, &r.to.slot) {
                (Slot::Arg(i), Slot::Return(j)) if *i == arg => Some(*j),
                _ => None,
            })
            .collect()
    }

    /// Does the called function make the object of this result, and fill it only
    /// with what the program gives it? For a library function a rule says what
    /// it puts into a field of its new object.
    fn makes(&self, site: u32, result: u32) -> bool {
        use crate::catalog::Slot;
        let func = self.func();
        let fills = |r: &crate::catalog::Summary| {
            let first = r.to.path.items().first();
            matches!(r.to.slot, Slot::Return(k) if k == result)
                && first.is_some_and(|c| c.kind() == ContentKind::Field)
        };
        let known = func.flow.sites[site as usize].dispatch() == Dispatch::Static
            || func.sites[site as usize].closed;
        let candidates = &func.sites[site as usize].candidates;
        let makes = |c: &Candidate| match c.callee {
            Callee::Func(g) => {
                known && (self.renewed.get(g as usize)).is_some_and(|r| r.filled.contains(&result))
            }
            Callee::Extern(_) => self.rows(site, c.callee).any(fills),
        };
        !candidates.is_empty() && candidates.iter().all(makes)
    }
}

/// Does the step read a field that a rule names as a start?
fn reads_start(prog: &Program, cat: &Catalog, st: &crate::proto::Step) -> bool {
    let c = st.content.as_ref().map(content_of);
    let Some(c) = c.filter(|c| c.kind() == ContentKind::Field && st.op() == Op::Load) else {
        return false;
    };
    let is_of = |i: &u32| {
        let field = cat.sources[*i as usize].field.as_ref();
        field.is_some_and(|f| st.decl_types.contains(&f.type_id))
    };
    let rules = || {
        cat.field_sources
            .get(&prog.fields[c.payload() as usize].name)
    };
    !st.decl_types.is_empty() && rules().is_some_and(|r| r.iter().any(is_of))
}

/// Does the function call a method that a rule names as a start of what its
/// object holds?
fn calls_getter(prog: &Program, cat: &Catalog, f: u32) -> bool {
    let sites = prog.funcs[f as usize].sites.iter().zip(0..);
    let mut called = sites.flat_map(|(s, si)| s.candidates.iter().map(move |c| (c.callee, si)));
    called.any(|(callee, si)| {
        let name = prog.callee_name(callee);
        let names = super::super::row_names(prog, cat, prog.site_gid(f, si), name);
        let rules = cat.rules_named(crate::catalog::RuleKind::Source, &names);
        rules.iter().any(|i| cat.sources[*i as usize].getter)
    })
}

/// Is the node a result of a call whose steps say all that it does?
pub(super) fn of_stated_call(func: &Func, n: u32) -> bool {
    let n = &func.flow.nodes[n as usize];
    n.kind() == NodeKind::NodeResult && func.sites[n.site as usize].stated
}

/// How a function fills the objects that it makes.
#[derive(Default)]
struct Filling {
    /// The steps that give a node a whole struct, or the next version of one.
    copies: BTreeMap<u32, Vec<u32>>,
    /// The nodes that get their object in no other way.
    copied: BTreeSet<u32>,
    /// The nodes that stand for one version of an object that no other code has:
    /// a store into it makes the next version.
    versions: BTreeSet<u32>,
    /// The nodes with a struct that is no pointer.
    values: BTreeSet<u32>,
    /// The nodes with an object, a list or a map that the function makes.
    own: BTreeSet<u32>,
}

impl Filling {
    fn of(func: &Func, node: &[u32]) -> Filling {
        let flow = &func.flow;
        let class = |n: u32| flow.nodes[n as usize].type_class();
        let is_struct = |n: u32| {
            matches!(
                class(n),
                TypeClass::TypeStruct | TypeClass::TypeStructPointer
            )
        };
        let ends = |st: &crate::proto::Step| (node[st.from as usize], node[st.to as usize]);
        let copies: Vec<(u32, &crate::proto::Step)> = (0..)
            .zip(&flow.steps)
            .filter(|(_, st)| st.op() == Op::Copy && st.guard.is_none())
            .filter(|(_, st)| is_struct(st.from) && is_struct(st.to) && ends(st).0 != ends(st).1)
            .collect();
        let mut out = Filling::default();
        for (_, st) in copies.iter().filter(|(_, st)| st.clear.is_some()) {
            out.versions.extend([ends(st).0, ends(st).1]);
        }
        // where two ways meet, there is a version with a copy from each way
        let pointers = |st: &crate::proto::Step| {
            [st.from, st.to].map(class) == [TypeClass::TypeStructPointer; 2]
        };
        let mut known = 0;
        while known != out.versions.len() {
            known = out.versions.len();
            for (_, st) in copies.iter().filter(|(_, st)| pointers(st)) {
                let (a, b) = ends(st);
                if out.versions.contains(&a) || out.versions.contains(&b) {
                    out.versions.extend([a, b]);
                }
            }
        }
        for (i, st) in &copies {
            let to = ends(st).1;
            if !pointers(st) || out.versions.contains(&to) {
                out.copies.entry(to).or_default().push(*i);
            }
        }
        let mut other: BTreeSet<u32> = BTreeSet::new();
        for (n, i) in flow.nodes.iter().zip(node) {
            match n.kind() {
                NodeKind::NodeLocal | NodeKind::NodeReturn => {}
                NodeKind::NodeConst | NodeKind::NodeFuncRef => {}
                _ => {
                    other.insert(*i);
                }
            }
            if n.type_class() == TypeClass::TypeStruct {
                out.values.insert(*i);
            }
        }
        for (n, i) in flow.nodes.iter().zip(node) {
            if n.type_class() != TypeClass::TypeStruct {
                out.values.remove(i);
            }
        }
        out.own = node
            .iter()
            .copied()
            .filter(|n| !other.contains(n))
            .collect();
        let mut known = usize::MAX;
        while known != out.own.len() {
            known = out.own.len();
            for st in flow.steps.iter().filter(|st| st.op() != Op::Store) {
                let (a, b) = ends(st);
                if a != b && (st.op() == Op::Load || !out.own.contains(&a)) {
                    out.own.remove(&b);
                }
            }
        }
        let of_copies: BTreeSet<u32> = copies.iter().map(|(i, _)| *i).collect();
        for (i, st) in (0..).zip(&flow.steps) {
            let (a, b) = ends(st);
            let copy = of_copies.contains(&i) && (!pointers(st) || out.versions.contains(&b));
            if st.op() != Op::Store && a != b && !copy {
                other.insert(b);
            }
        }
        out.copied = out.copies.keys().copied().collect();
        out.copied.retain(|n| !other.contains(n));
        out
    }
}

impl Overwrites<'_> {
    /// Does the object of the node hold at the moment `at` only what the program
    /// put there: in the field `c`, or in each field?
    fn holds_own(&mut self, code: &Code, n: u32, c: Option<Content>, at: Moment) -> bool {
        let mut work = vec![(n, at)];
        let mut seen = BTreeSet::new();
        while let Some((n, at)) = work.pop() {
            if seen.insert((n, at)) {
                match self.comes_from(code, n, c, at) {
                    Some(from) => work.extend(from),
                    None => return false,
                }
            }
        }
        true
    }

    /// Does each `return` give an object as this result that holds only what the
    /// program put there?
    fn gives_own(&mut self, code: &Code, result: u32) -> bool {
        let flow = &code.func().flow;
        let mut all = Vec::new();
        for (st, i) in flow.steps.iter().zip(0..).filter(|(st, _)| st.to == result) {
            let from = &flow.nodes[st.from as usize];
            match (st.op(), from.kind()) {
                (Op::Store, _) | (Op::Copy, NodeKind::NodeConst) => {}
                (Op::Copy, _) => all.push((st.from, Moment::Step(i))),
                _ => return false,
            }
        }
        let known = |m: &Moment| self.order.as_ref().is_some_and(|o| o.has_place(*m));
        !all.is_empty()
            && all.iter().all(|(_, m)| known(m))
            && all.into_iter().all(|(n, at)| {
                let n = self.node[n as usize];
                self.holds_own(code, n, None, at)
            })
    }

    /// Where the field of the object at the node has its value from, at the
    /// moment `at`: what the program put there, or what the nodes of the answer
    /// held at these moments. `None`: it can also come from outside.
    fn comes_from(
        &mut self,
        code: &Code,
        n: u32,
        c: Option<Content>,
        at: Moment,
    ) -> Option<Vec<(u32, Moment)>> {
        let flow = &code.func().flow;
        let order = self.order.as_ref()?;
        let copies = self.filling.copies.get(&n).cloned().unwrap_or_default();
        let is_version = |n: &u32| self.filling.versions.contains(n);
        // each copy with its moment; a version stays as it is
        let copied = copies.iter().filter_map(|i| {
            let st = &flow.steps[*i as usize];
            let (from, m) = (self.node[st.from as usize], Moment::Step(*i));
            let new_value = st.clear.is_some() && st.clear.as_ref().map(content_of) == c;
            let place = match is_version(&from) {
                true => Some(Moment::Start),
                false => Some(m).filter(|m| order.has_place(*m)),
            };
            (!new_value).then_some(place.map(|p| (from, p)))
        });
        let copied: Option<Vec<(u32, Moment)>> = copied.collect();
        let only_copies = self.filling.copied.contains(&n);
        if is_version(&n) && (only_copies || self.filling.own.contains(&n)) {
            return copied;
        }
        let stores = |z: Path| {
            let of_node = self.stores.get(&n);
            of_node.and_then(|s| s.get(&z)).cloned().unwrap_or_default()
        };
        let begins = self.begins.get(&n).copied();
        let made = only_copies
            || match begins {
                None => self.own.contains_key(&n),
                Some(Moment::Call(si)) => {
                    let mut results = flow.sites[si as usize].results.iter();
                    let j = results.position(|r| self.node[*r as usize] == n);
                    j.is_some_and(|j| code.makes(si, j as u32))
                }
                Some(_) => false,
            };
        let whole = stores(Path::EMPTY);
        let mut changes = c.map_or(Vec::new(), |c| stores(Path::of(&[c])));
        let new_struct = |i: &&u32| only_copies || whole.contains(&Moment::Step(**i));
        changes.extend(copies.iter().filter(new_struct).map(|i| Moment::Step(*i)));
        if !made && changes.is_empty() {
            return None;
        }
        let changes: Vec<Change> = changes
            .into_iter()
            .map(|at| Change { at, always: true })
            .collect();
        let is_value = self.filling.values.contains(&n);
        let given = match made && !is_value {
            true => self.gives_away(code, n),
            false => Vec::new(),
        };
        let writes = self.writes(c.map(|c| c.payload()), code.shared)?;
        let order = self.order.as_ref()?;
        let since = begins.unwrap_or(Moment::Start);
        // what else writes the field: for a new object, only code that got it
        let other = |m: &&Moment| {
            let new = changes.iter().any(|x| x.at == **m) || **m == since;
            let got_it = || given.iter().any(|g| g == *m || order.reaches(*g, **m));
            !new && order.reaches(**m, at) && (!made || got_it())
        };
        let mut from: Vec<Moment> = writes.iter().filter(other).copied().collect();
        from.extend((!made).then_some(since));
        let asked = from.len() + copies.len() + writes.len() * (1 + given.len());
        self.work += (order.blocks() + changes.len()) * asked;
        if self.work > WORK || !from.iter().all(|a| order.always_between(&changes, *a, at)) {
            return None;
        }
        let reads = |m: Moment| order.reaches(m, at) && !order.always_between(&changes, m, at);
        let mut out = Vec::new();
        for i in copies.iter().filter(new_struct) {
            let m = Moment::Step(*i);
            if !order.has_place(m) {
                return None;
            }
            if reads(m) {
                out.push((self.node[flow.steps[*i as usize].from as usize], m));
            }
        }
        (is_value || !self.is_shared(code, n, Some(at))).then_some(out)
    }

    /// The moments when the function gives the object of the node to other code:
    /// it stores the object somewhere, or a call gets it that can write.
    fn gives_away(&self, code: &Code, n: u32) -> Vec<Moment> {
        let flow = &code.func().flow;
        let node = |x: &u32| self.node[*x as usize];
        let class = |x: u32| flow.nodes[x as usize].type_class();
        // the parts of the object whose address the function takes
        let mut parts: BTreeSet<u32> = [n].into();
        let mut known = 0;
        while known != parts.len() {
            known = parts.len();
            for i in &self.addresses {
                let st = &flow.steps[*i as usize];
                if parts.contains(&node(&st.from)) {
                    parts.insert(node(&st.to));
                }
            }
        }
        // what a library gives for the object can stand for it, as
        // `reflect.ValueOf(o)` does
        let mut handles = parts.clone();
        let mut known = 0;
        while known != handles.len() {
            known = handles.len();
            for ((si, s), keeps) in (0..).zip(&flow.sites).zip(&self.keeps_arguments) {
                let args = (0..).zip(&s.args);
                let given: Vec<u32> = args
                    .filter(|(_, a)| *keeps && handles.contains(&node(a)))
                    .flat_map(|(i, _)| code.stands_for(si, i))
                    .collect();
                handles.extend(given.iter().map(|j| node(&s.results[*j as usize])));
            }
        }
        let is = |x: &u32| parts.contains(&node(x));
        let stored = flow.steps.iter().zip(0..).filter(|(st, _)| {
            matches!(st.op(), Op::Store | Op::Copy)
                && is(&st.from)
                && !is(&st.to)
                && [st.from, st.to]
                    .iter()
                    .all(|x| class(*x) != TypeClass::TypeStruct)
        });
        let given = flow.sites.iter().zip(0..).filter(|(s, si)| {
            let writes = &self.can_write[*si as usize];
            !matches!(writes, Writes::Nothing) && s.args.iter().any(|a| handles.contains(&node(a)))
        });
        stored
            .map(|(_, i)| Moment::Step(i))
            .chain(given.map(|(_, i)| Moment::Call(i)))
            .collect()
    }

    /// Can code that runs at the same time have the object of the node before the
    /// moment `at` (`None`: before the end)? The function puts the object, or
    /// something that holds it, into a channel or into another place that it did
    /// not make, or it calls a function that can do this.
    fn is_shared(&mut self, code: &Code, n: u32, at: Option<Moment>) -> bool {
        let func = code.func();
        let flow = &func.flow;
        let Some(order) = &self.order else {
            return true;
        };
        let class = |x: u32| flow.nodes[x as usize].type_class();
        let node = |x: u32| self.node[x as usize];
        let before = |m: Moment| at.is_none_or(|at| !order.has_place(m) || order.reaches(m, at));
        let mut holds: BTreeSet<u32> = [n].into();
        let mut work = vec![n];
        while let Some(h) = work.pop() {
            self.work += flow.steps.len() + flow.sites.len();
            if self.work > WORK {
                return true;
            }
            for (st, i) in flow.steps.iter().zip(0..) {
                let copy = class(st.from) == TypeClass::TypeStruct || is_plain(class(st.to));
                let part = st.op() == Op::Load || class(st.to) == TypeClass::TypeStruct;
                if node(st.from) != h || h == n && (copy || part) || holds.contains(&node(st.to)) {
                    continue;
                }
                let goes_out = st.op() == Op::Store && !self.filling.own.contains(&node(st.to));
                if goes_out && before(Moment::Step(i)) {
                    return true;
                }
                if !goes_out && !is_plain(class(st.to)) {
                    holds.insert(node(st.to));
                    work.push(node(st.to));
                }
            }
            for ((s, info), i) in flow.sites.iter().zip(&func.sites).zip(0..) {
                let stores = |c: &Candidate, at: u32| match c.callee {
                    Callee::Func(g) => {
                        let port = match s.has_receiver {
                            true if at == 0 => Port::Receiver,
                            first => Port::Param(at - first as u32),
                        };
                        let private = &code.renewed[g as usize].private;
                        (s.kind() != SiteKind::SiteCall || !private.contains(&port))
                            && (code.shared.writes_some(g) || code.shared.writes_elements(g))
                    }
                    Callee::Extern(_) => false,
                };
                let mut args = (0..).zip(&s.args).filter(|(_, a)| node(**a) == h);
                if args.any(|(at, _)| info.candidates.iter().any(|c| stores(c, at)))
                    && before(Moment::Call(i))
                {
                    return true;
                }
            }
        }
        false
    }
}

impl<'a, W: Weight> Local<'a, W> {
    pub(super) fn find_overwrites(&mut self, renewed: &'a [Renewed]) {
        if let Some(shared) = self.shared {
            let below = (renewed, &renewed[self.fid as usize].literals);
            let mut steps = self.func.flow.steps.iter();
            let asks = steps.any(|st| reads_start(self.prog, self.cat, st))
                || calls_getter(self.prog, self.cat, self.fid);
            self.overwrites = Overwrites::of(
                self.prog,
                self.cat,
                self.fid,
                (shared, self.inline),
                below,
                (false, asks),
            );
            self.renewed = renewed;
        }
    }

    /// Forget the answers for another input path, and when the moments of a fact
    /// changed: a row can write into the place that it reads.
    pub(super) fn ask_again(
        &self,
        asked: &mut Asked,
        number: u32,
        key: &RowKey,
        at: Option<Moment>,
    ) {
        if asked.reads.replace(number) != Some(number) {
            (asked.left, asked.label) = ([None; 3], None);
        }
        if asked.changes == Some(self.since_changes) {
            return;
        }
        asked.changes = Some(self.since_changes);
        let since = self.since_of(key);
        if asked.since.replace(since) != Some(since) {
            asked.left = [None; 3];
            // a call that runs one time asks for less than one that can run again
            asked.can_be_late = at.is_some_and(|at| {
                self.overwrites.is_active() && self.overwrites.comes_after(&since, at, true)
            });
        }
    }

    /// `left_of` for the input path of `ask_again`. After the last of its work
    /// each question gets another answer, so no old one counts.
    pub(super) fn left_for(
        &mut self,
        asked: &mut Asked,
        key: &RowKey,
        reads: &Path,
        at: Option<Moment>,
        how: (usize, bool),
    ) -> Option<Left> {
        let i = how.0.min(2);
        if let Some(known) = asked.left[i].filter(|_| self.overwrites.work <= WORK) {
            return known;
        }
        let left = self.left_of(key, reads, at.as_slice(), how);
        asked.left[i] = Some(left);
        left
    }

    /// Does the data of the fact under `key` come too late for the row `row` of
    /// the instance, which runs at `at`? A row that hands an object on is a
    /// second name of the object: it also gives what comes later.
    pub(super) fn comes_too_late(
        &self,
        key: &RowKey,
        inst: usize,
        row: &Row<W>,
        at: Option<Moment>,
    ) -> bool {
        let Some(at) = at else {
            return false;
        };
        let leaves_code = match at {
            Moment::Call(si) => self.overwrites.leaves_code.get(si as usize),
            _ => None,
        };
        let i = &self.insts[inst];
        let takes = match row.out_port {
            Port::Sink(..) | Port::SinkClass(_) if i.kind == InstKind::Body => COPIES,
            _ if self.is_copy_rule(row) => COPIES,
            Port::Return(j) if row.out_path.is_itself() => {
                (i.results.get(j as usize)).map_or(0, |n| taken_items(self.class_of(*n), row.keeps))
            }
            _ => 0,
        };
        // the target of the call itself runs one time, a callback of a library
        // can run again
        let node = |a: &u32| self.overwrites.node.get(*a as usize).copied();
        let same = i.args.iter().filter_map(node);
        let same = same.filter(|n| Port::Node(*n) == key.out_port);
        let once = i.kind == InstKind::Body && i.open_root.is_none() && same.count() == 1;
        leaves_code == Some(&false) && self.is_too_late(key, row, (at, once), takes)
    }

    /// Does the data of the fact come to its place only after the moment `at`,
    /// when a reader took a copy of the place? `takes`: see `taken_items`,
    /// `once`: see `comes_after`.
    pub(super) fn is_too_late(
        &self,
        key: &RowKey,
        row: &Row<W>,
        (at, once): (Moment, bool),
        takes: usize,
    ) -> bool {
        takes > 0
            && self.overwrites.is_active()
            && (self.overwrites).copies_place(&key.out_path, &row.in_path, takes)
            && self.overwrites.comes_after(&self.since_of(key), at, once)
    }

    /// Did the fact come to its node with this load only? Then the place that
    /// the load reads has it already, and nothing goes back.
    pub(super) fn came_with(&self, key: &RowKey, load: u32) -> bool {
        let is = |m| self.since_of(key) == Since::at(Some(self.overwrites.there_since(m)));
        self.overwrites.is_active() && self.step_moment(load).is_some_and(is)
    }

    /// Since when the data of the fact is at its node.
    pub(super) fn since_of(&self, key: &RowKey) -> Since {
        if let Some(s) = self.since.get(key) {
            return *s;
        }
        let Port::Node(n) = key.out_port else {
            return Since::ANY;
        };
        Since::at(self.overwrites.begins.get(&n).copied())
    }

    /// The fact under `key` arrives, with the moments of `now`. A fact that is
    /// known goes to its readers again when it can be there earlier or later.
    pub(super) fn note_since(&mut self, key: &RowKey, cost: usize) {
        if (self.overwrites.is_active() || self.knows_checks())
            && matches!(key.out_port, Port::Node(_))
        {
            self.note_since_of(key, cost, self.facts.contains_key(key));
        }
    }

    /// `note_since`, when it is clear if the fact is known.
    pub(super) fn note_since_of(&mut self, key: &RowKey, cost: usize, known: bool) {
        self.note_called(key, cost, known);
        if !self.overwrites.is_active() || !matches!(key.out_port, Port::Node(_)) {
            return;
        }
        let old = self.since_of(key);
        let mut new = if known { old.join(self.now) } else { self.now };
        // what this run leaves in such an object is there when the next run
        // starts
        if let Port::Node(n) = key.out_port {
            if self.overwrites.kept.contains(&n) {
                let begins = Since::at(self.overwrites.begins.get(&n).copied());
                if new != begins {
                    new = new.join(Since::at(Some(Moment::Start)));
                }
            }
        }
        if new == old {
            return;
        }
        self.since.insert(*key, new);
        self.since_changes += 1;
        if known {
            self.push(Work::Fact(*key), cost);
        }
    }

    /// Since when the data is there that a step or a call takes from the fact
    /// under `key`. `None` for a fact that starts at a result: it tells where
    /// an object is, and the next place has the object since the step.
    pub(super) fn since_from(&self, key: &RowKey) -> Option<Since> {
        let data = self.overwrites.is_active() && !matches!(key.in_port, Port::Return(_));
        data.then(|| self.since_of(key))
    }

    /// Insert a row that a step or a call at `at` makes. `from`: since when the
    /// data is there that it takes; `None`: a new value.
    pub(super) fn insert_at(
        &mut self,
        r: Row<W>,
        write: Write,
        at: Option<Moment>,
        from: Option<Since>,
    ) {
        let now = self.moments_at(at, from);
        self.insert_since(r, write, now);
    }

    /// The moments of a row that arrives at `at`. `from`: see `insert_at`.
    pub(super) fn moments_at(&self, at: Option<Moment>, from: Option<Since>) -> Since {
        match from {
            Some(since) => self.overwrites.passed_on(since, at),
            None => Since::at(at.map(|m| self.overwrites.there_since(m))),
        }
    }

    /// Insert a row whose data is there since `now`.
    pub(super) fn insert_since(&mut self, r: Row<W>, write: Write, now: Since) {
        if self.overwrites.is_active() {
            self.now = now;
        }
        self.insert_written(r, write);
        self.now = Since::ANY;
    }

    /// Insert a row that gives the data of the fact `from` to another name of
    /// the same place.
    pub(super) fn insert_alias(&mut self, r: Row<W>, write: Write, from: &RowKey) {
        if self.overwrites.is_active() && !matches!(from.in_port, Port::Return(_)) {
            self.now = self.since_of(from).by_name();
        }
        self.insert_written(r, write);
        self.now = Since::ANY;
    }

    /// The moment when the data of a call at the site arrives at `to`. `None`:
    /// it is not known. Code that still runs after the call can write later
    /// into an argument, and into an object that the call gives. A value is
    /// there when the call returns.
    pub(super) fn arrives_at(&mut self, site: u32, to: Port) -> Option<Moment> {
        let at = self.call_moment(site)?;
        let Moment::Call(si) = at else { return None };
        let is = |of: &[bool]| of.get(si as usize).is_some_and(|x| *x);
        let (runs_on, keeps) = (
            is(&self.overwrites.leaves_code),
            is(&self.overwrites.keeps_arguments),
        );
        if !runs_on && !keeps {
            return Some(at);
        }
        let results = &self.func.flow.sites[si as usize].results;
        let result = results
            .iter()
            .copied()
            .find(|r| to == Port::Node(self.find(*r)));
        result
            .filter(|r| !runs_on || is_value(self.class_of(*r)))
            .map(|_| at)
    }

    /// Can code that still runs after a call at the site read the object at the
    /// node `n` later?
    pub(super) fn reads_later(&self, site: u32, n: Port) -> bool {
        let (Some(Moment::Call(si)), Port::Node(n)) = (self.call_moment(site), n) else {
            return false;
        };
        self.overwrites
            .leaves_code
            .get(si as usize)
            .is_some_and(|l| *l)
            && !is_value(self.class_of(n))
    }

    /// The moment of the step, when it reads or writes. `None`: it is not
    /// known, or the frontend can use the result of the step at a place that
    /// does not come after it.
    pub(super) fn step_moment(&self, step: u32) -> Option<Moment> {
        let order = self.overwrites.order.as_ref()?;
        let at = Moment::Step(step);
        (order.has_place(at) && self.func.flow.steps[step as usize].guard.is_none()).then_some(at)
    }

    /// The moment when the constraint of `how` reads its fact at the port `at`,
    /// and whether it can read it later too. `None`: it is not known, or it is a
    /// second name of a place and reads nothing.
    pub(super) fn reads_at(&self, how: &How, at: Port) -> Option<(Moment, bool)> {
        match how {
            How::Step { func, step } if *func == self.fid && !self.is_address(*step) => {
                self.step_moment(*step).map(|m| (m, false))
            }
            How::Model { site, .. } if self.prog.step_of_gid(*site).is_none() => self
                .call_moment(*site)
                .map(|m| (m, self.reads_later(*site, at))),
            _ => None,
        }
    }

    /// The places below the field that the step reads which got a new value
    /// since the function has the object: `req.Msg.Id = ""`. A start at the
    /// field brings nothing there.
    pub(super) fn renewed_below(&mut self, step: u32, start: Port) -> Vec<Path> {
        let st = &self.func.flow.steps[step as usize];
        let (Some(at), Some(c)) = (self.step_moment(step), &st.content) else {
            return Vec::new();
        };
        let field = Path::of(&[content_of(c)]);
        let key = RowKey {
            in_port: start,
            in_path: Path::EMPTY,
            out_port: Port::Node(self.overwrites.node[st.from as usize]),
            out_path: field,
            keeps: false,
        };
        self.gone_below(&key, &field, &[at], (0, false))
            .unwrap_or_default()
    }

    /// Does the step read a field that holds what the program itself put there?
    /// The program makes the object, or it gave the field a new value. Then the
    /// field brings nothing from outside: no rule for the field starts there.
    pub(super) fn reads_own_value(&mut self, step: u32) -> bool {
        let st = &self.func.flow.steps[step as usize];
        let c = st.content.as_ref().map(content_of);
        let c = c.filter(|c| c.kind() == ContentKind::Field);
        let (Some(at), Some(c), Some(shared)) = (self.step_moment(step), c, self.shared) else {
            return false;
        };
        let code = Code {
            prog: self.prog,
            cat: self.cat,
            f: self.fid,
            shared,
            renewed: self.renewed,
        };
        let n = self.overwrites.node[st.from as usize];
        self.overwrites.holds_own(&code, n, Some(c), at)
    }

    /// Does the object hold only what the program itself put there, when the call
    /// at the site gets it? Then a getter brings nothing from outside.
    pub(super) fn is_own_object(&mut self, site: u32, object: Option<&u32>) -> bool {
        let n = object.and_then(|o| self.overwrites.node.get(*o as usize).copied());
        let (Some(at), Some(n), Some(shared)) = (self.call_moment(site), n, self.shared) else {
            return false;
        };
        let code = Code {
            prog: self.prog,
            cat: self.cat,
            f: self.fid,
            shared,
            renewed: self.renewed,
        };
        self.overwrites.holds_own(&code, n, None, at)
    }

    /// The fact under `key` takes in other facts: since when it has their data
    /// is not known.
    pub(super) fn forget_since(&mut self, key: &RowKey) {
        self.now = Since::ANY;
        self.data = Since::ANY;
        if let Some(cost) = self.facts.get(key).map(Self::cost) {
            self.note_called(key, cost, true);
        }
        if !self.overwrites.is_active() || self.since_of(key) == Since::ANY {
            return;
        }
        if let Some(cost) = self.facts.get(key).map(Self::cost) {
            self.note_since_of(key, cost, true);
        }
    }

    /// Does the step take the address of a place?
    pub(super) fn is_address(&self, step: u32) -> bool {
        self.overwrites.takes_address(step)
    }

    /// See `COPIES`: for the constraint of `how`, which gives the row `row`.
    pub(super) fn copied_at(&self, how: &How, row: &Row<W>) -> usize {
        match (how, row.out_port) {
            (_, Port::Sink(..) | Port::SinkClass(_)) => COPIES,
            _ if self.makes_copy(how) => COPIES,
            (How::Step { step, .. }, _) => copied_items(self.class_at(*step), row.keeps),
            (_, Port::Node(n)) if row.out_path.is_itself() => {
                copied_items(self.class_of(n), row.keeps)
            }
            _ => copied_items(TypeClass::TypeOpaque, row.keeps),
        }
    }

    /// The class of the value that a step moves.
    fn class_at(&self, step: u32) -> TypeClass {
        let class = |n: u32| self.func.flow.nodes[n as usize].type_class();
        let st = &self.func.flow.steps[step as usize];
        match st.op() {
            Op::Store => class(st.from),
            Op::Copy if class(st.from) == TypeClass::TypeStruct => TypeClass::TypeStruct,
            _ => class(st.to),
        }
    }

    /// See `taken_items`: for the constraint of `how`, which gives the row `row`.
    pub(super) fn taken_at(&self, how: &How, row: &Row<W>) -> usize {
        match (how, row.out_port) {
            (_, Port::Sink(..) | Port::SinkClass(_)) => COPIES,
            _ if self.makes_copy(how) => COPIES,
            (How::Step { step, .. }, _) => taken_items(self.class_at(*step), row.keeps),
            _ => 0,
        }
    }

    /// See `COPIES`: for the row `row` of the callee of an instance.
    pub(super) fn copied_by(&self, inst: usize, row: &Row<W>) -> usize {
        let c = match row.out_port {
            Port::Sink(..) | Port::SinkClass(_) => return COPIES,
            _ if self.is_copy_rule(row) => return COPIES,
            Port::Return(j) if row.out_path.is_itself() => self.insts[inst]
                .results
                .get(j as usize)
                .map(|n| self.class_of(*n)),
            _ => None,
        };
        copied_items(c.unwrap_or(TypeClass::TypeOpaque), row.keeps)
    }

    /// What is left of the facts that go to the caller, by their key and the
    /// port there (see `left_of`), where it is less than the fact.
    pub(super) fn left_at_end(&mut self) -> HashMap<(RowKey, Port), Option<Left>, Fast> {
        let mut out: HashMap<(RowKey, Port), Option<Left>, Fast> = Default::default();
        let ends = self.ends_at();
        let nodes: Vec<u32> = self.overwrites.stores.keys().copied().collect();
        for n in nodes {
            for role in self.roles.get(&n).cloned().unwrap_or_default() {
                let (port, to, copies) = match role {
                    Role::Return(j) => (
                        Port::Return(j),
                        self.returns_at(n, j),
                        copied_items(self.class_of(n), true),
                    ),
                    Role::Param(i, _) => (Port::ArgOut(i), ends.clone(), 0),
                    Role::Receiver(_) => (Port::ReceiverOut, ends.clone(), 0),
                    Role::Global(_) => continue,
                };
                for key in self.at[n as usize].clone() {
                    let left = self.left_of(&key, &Path::EMPTY, &to, (copies, false));
                    if left != Some((key.in_path, key.out_path)) {
                        out.insert((key, port), left);
                    }
                }
            }
        }
        out
    }

    /// What is left of the fact for a reader of the place `reads` at the
    /// moments `to`: its paths, without the places that have a new value (see
    /// `without`). `None`: nothing. `copies`: see `COPIES`. `late`: the reader can read the
    /// object later too. What a global holds can change at each moment.
    pub(super) fn left_of(
        &mut self,
        key: &RowKey,
        reads: &Path,
        to: &[Moment],
        how: (usize, bool),
    ) -> Option<Left> {
        match self.gone_below(key, reads, to, how) {
            Some(gone) if gone.is_empty() => Some((key.in_path, key.out_path)),
            gone => Some(Self::without(key, gone?)),
        }
    }

    /// The places below the output path of the fact that have a new value at the
    /// moments `to`. `None`: the whole value is a new one. See `left_of`.
    fn gone_below(
        &mut self,
        key: &RowKey,
        reads: &Path,
        to: &[Moment],
        (copies, late): (usize, bool),
    ) -> Option<Vec<Path>> {
        let all = Some(Vec::new());
        let Port::Node(n) = key.out_port else {
            return all;
        };
        let stores = self.overwrites.stores.contains_key(&n);
        if to.is_empty()
            || matches!(key.in_port, Port::Global(_) | Port::Return(_))
            || !stores && !self.since.contains_key(key)
        {
            return all;
        }
        let since = self.since_of(key);
        if since.any {
            return all;
        }
        let shared = self.shared;
        let later = !matches!(to[0], Moment::End(_)) && self.overwrites.comes_later(n, &since, to);
        let have = key.out_path;
        let place = if have.len() >= reads.len() {
            have
        } else {
            *reads
        };
        for i in 0..=place.len() {
            let z = Path::of(&place.items()[..i]);
            if !self.overwrites.has_change(n, &z, &have) {
                continue;
            }
            let caller = self.overwrites.is_of_caller(n, key, &z);
            if (late || self.overwrites.hands_on(&z, reads, copies)) && (caller || later) {
                continue;
            }
            let data = Data {
                have,
                since,
                caller,
                shown: false,
            };
            if self.overwrites.renews(n, &z, &data, to, shared) {
                return None;
            }
        }
        if !stores {
            return all;
        }
        let place = Path::of(place.items());
        let below = self.overwrites.stores[&n].range(place.first_below()..place);
        let below: Vec<Path> = below.map(|(p, _)| *p).take(BELOW).collect();
        let mut gone = Vec::new();
        for z in below {
            let caller = self.overwrites.is_of_caller(n, key, &z);
            if (late || self.overwrites.hands_on(&z, reads, copies)) && (caller || later) {
                continue;
            }
            let data = Data {
                have,
                since,
                caller,
                shown: false,
            };
            if self.overwrites.renews(n, &z, &data, to, shared) {
                gone.push(z.suffix(have.len()));
            }
        }
        Some(gone)
    }

    /// The paths of the fact without the places `gone` below its output path. The
    /// input path tells it for a fact that keeps the value. For the other facts
    /// the place of the data below the output path is not known, and it is none
    /// of these.
    fn without(key: &RowKey, gone: impl IntoIterator<Item = Path>) -> Left {
        if key.keeps && !key.out_path.rest() {
            (key.in_path.leave_out(gone), key.out_path)
        } else {
            (key.in_path, key.out_path.leave_out(gone))
        }
    }

    /// `p := reset(o)`: the callee gives its argument back, after it renewed a
    /// place of it. What is left of the fact at the argument for the result:
    /// see `left_of`.
    pub(super) fn left_by_callee(
        &self,
        inst: usize,
        port: Port,
        key: &RowKey,
        row: &Row<W>,
        at: Option<Moment>,
    ) -> Option<Left> {
        let all = Some((key.in_path, key.out_path));
        let i = &self.insts[inst];
        let (Port::Return(j), Some(at), Port::Node(n)) = (row.out_port, at, key.out_port) else {
            return all;
        };
        if i.kind != InstKind::Body {
            return all;
        }
        let Some(r) = self
            .renewed
            .get(i.callee as usize)
            .filter(|r| r.given_back.contains(&(port, j)))
        else {
            return all;
        };
        let since = self.since_of(key);
        let own_data = matches!(key.in_port, Port::Src(..) | Port::Endpoint(..));
        let whole = row.keeps && row.in_path.is_itself() && row.out_path.is_itself();
        if !whole
            || !own_data
            || since.each().any(|m| m == at)
            || self.overwrites.comes_later(n, &since, &[at])
        {
            return all;
        }
        let have = key.out_path;
        let places = || r.places.iter().filter(|(p, _)| *p == port).map(|(_, z)| z);
        if places().any(|z| have.items().starts_with(z.items())) {
            return None;
        }
        let below = places().filter(|z| z.items().starts_with(have.items()));
        Some(Self::without(key, below.map(|z| z.suffix(have.len()))))
    }

    /// `old := o.list; o.list = nil; return old`: does the callee of an instance
    /// put a new value into the place of its argument each time it runs? Then the
    /// object that it takes out there is no part of the argument any more.
    pub(super) fn lets_go(&self, inst: usize, port: Port, place: &Path) -> bool {
        let i = &self.insts[inst];
        let out = match port {
            Port::Param(k) => Port::ArgOut(k),
            Port::Receiver => Port::ReceiverOut,
            _ => return false,
        };
        let renews = |r: &Renewed| {
            r.places
                .iter()
                .any(|(p, z)| *p == port && place.items().starts_with(z.items()))
        };
        let meets =
            |p: &Path| p.items().starts_with(place.items()) || place.items().starts_with(p.items());
        // a row says that the callee puts the old object back
        let back = |r: &Row<W>| {
            r.in_port == port && r.out_port == out && meets(&r.in_path) && meets(&r.out_path)
        };
        i.kind == InstKind::Body
            && self.renewed.get(i.callee as usize).is_some_and(renews)
            && !i.rows.iter().any(back)
    }

    /// The facts with old data of the caller that the function puts back into a
    /// place that it renews (`c := *o; *o = c`). The caller must hear of it. Data
    /// that a new value replaces after that is not there at the end.
    pub(super) fn put_back(&mut self) -> HashSet<RowKey, Fast> {
        let mut out: HashSet<RowKey, Fast> = Default::default();
        if self
            .renewed
            .get(self.fid as usize)
            .is_none_or(|r| r.places.is_empty())
        {
            return out;
        }
        let (ends, shared) = (self.ends_at(), self.shared);
        let nodes: Vec<u32> = self.roles.keys().copied().collect();
        for n in nodes {
            for key in self.at[n as usize].clone() {
                let Some(since) = self
                    .since
                    .get(&key)
                    .copied()
                    .filter(|s| *s != Since::at(Some(Moment::Start)))
                else {
                    continue;
                };
                let have = key.out_path;
                // The caller knows that its own data was there at the start. What
                // comes to the place through another name has a row of its own.
                let data = Data {
                    have,
                    since,
                    caller: false,
                    shown: key.in_path == have,
                };
                let o = &mut self.overwrites;
                let replaced = (0..=have.len())
                    .map(|i| Path::of(&have.items()[..i]))
                    .any(|z| o.has_change(n, &z, &have) && o.renews(n, &z, &data, &ends, shared));
                if !replaced {
                    out.insert(key);
                }
            }
        }
        out
    }

    /// The moments when the function returns the node as the result `j`. Empty:
    /// they are not known.
    pub(super) fn returns_at(&self, n: u32, j: u32) -> Vec<Moment> {
        let all = self.overwrites.returned.get(&(n, j)).map_or(&[][..], |m| m);
        all.iter()
            .copied()
            .collect::<Option<_>>()
            .unwrap_or_default()
    }

    /// The moments when the function ends. Empty: they are not known.
    pub(super) fn ends_at(&self) -> Vec<Moment> {
        self.overwrites
            .order
            .as_ref()
            .and_then(|o| o.ends())
            .unwrap_or_default()
    }
}
