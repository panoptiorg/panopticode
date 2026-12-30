//! The local solve of one function: seeds, a worklist of facts, and the
//! consumers that apply one row to a fact. A fact is a row from an input
//! port (the origin) to a node of the function; the transfer of a step and
//! the composition with a callee row are both `compose`.

use super::*;
use crate::algebra::Fast;
use crate::argument_keys;
use crate::ir::{content_of, Candidate, Func};
use crate::proto::{ConstTestKind, DeriveHow, Dispatch, Op, TypeClass};
use crate::say;
use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;

mod checked;
mod covered;
mod library;
mod objects;
mod overwrites;
mod sink_rows;
mod sinks_at_call;
mod structs;

use super::frames::{member_groups, Lists};
use super::order::Moment;
use super::signatures::{self, OpenSignatures, Signatures};
use crate::function_types::FunctionTypes;
use checked::Checked;
pub(super) use library::{with_function_values, LibraryWrites};
pub(super) use objects::{inline_fields, Inline};
use objects::{Hold, Objects, Write};
pub(super) use overwrites::{renewed, Renewed};
use overwrites::{Asked, Overwrites, Since};
pub(super) use sinks_at_call::ReportedClasses;
pub(crate) use structs::package_of;
use structs::Inside;
pub(super) use structs::Structs;

#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Debug)]
enum Work {
    /// Each constraint at the node of the fact.
    Fact(RowKey),
    /// Only the constraints that use the writes behind the fact: a write is
    /// new, the fact is not.
    Written(RowKey),
    Pair(RowKey, usize),
}

/// A `RowKey` ordered by the rank (`rank_key`: path length, then the whole
/// key), so a set of these hands out the worst-ranked key of a pair as its
/// last element in O(log n) — the eviction trade and the fair share read
/// it there instead of scanning the pair.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct RankedKey(RowKey);

impl Ord for RankedKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        rank_key(&self.0).cmp(&rank_key(&other.0))
    }
}

impl PartialOrd for RankedKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone)]
enum Cons<W> {
    /// Apply a step row (also an export row into a terminal port).
    Step {
        row: Row<W>,
        how: How,
        clear: Option<Content>,
    },
    /// Apply the callee rows that start at `port`; look for function values.
    Arg { inst: usize, port: Port },
    /// The read of a variable that the closure `of` captured, out of the
    /// value at this node: a step row that says nothing about an object that
    /// cannot be this closure (see `can_be`).
    Capture { row: Row<W>, how: How, of: u32 },
    /// A call of the function value that reaches this node.
    FuncValue { site: u32 },
    /// The way of a write to another name of the same object. It applies to
    /// a fact that a write made (see `LocalSolver::written`), when the
    /// written place is at least `min` items below the node. `shift` is the
    /// change of this depth. With `refs` the two names are copies: they share
    /// only what is behind a reference that this item of the path, or one
    /// after it, holds. The way is open when the places of `holds` keep their
    /// objects up to the write. The old data under `clear` does not pass.
    Object {
        row: Row<W>,
        how: How,
        min: u8,
        refs: Option<u8>,
        shift: i8,
        holds: [Option<Hold>; 2],
        clear: Option<Content>,
    },
}

/// The facts of a solve, by their key.
struct Facts<W>(HashMap<RowKey, Row<W>, Fast>);

impl<W> Facts<W> {
    /// The facts in the order of their keys. The result of a solve must not
    /// depend on the order of a hash table.
    fn in_order(&self) -> impl Iterator<Item = &Row<W>> {
        let mut all: Vec<(&RowKey, &Row<W>)> = self.0.iter().collect();
        all.sort_unstable_by(|a, b| a.0.cmp(b.0));
        all.into_iter().map(|(_, r)| r)
    }
}

impl<W> std::ops::Deref for Facts<W> {
    type Target = HashMap<RowKey, Row<W>, Fast>;
    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<W> std::ops::DerefMut for Facts<W> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// Where the rows of an instance came from. It names the kind of the
/// constraint applications of the instance in the run measurement.
#[derive(Copy, Clone, Eq, PartialEq)]
enum InstKind {
    /// A callee with a body: the rows of its summary.
    Body,
    /// A callee without a body that a catalog row models.
    Model,
    /// A callee without a body and without a catalog row: the typed default.
    Default,
}

/// The rows of a callee, in their order, and which of them a port needs. A
/// value that arrives at one port of a large callee reads only these.
#[derive(Clone)]
struct CalleeRows<W> {
    rows: Vec<Row<W>>,
    /// The rows that start at a port.
    from: BTreeMap<Port, Starts>,
    /// The rows that start or end at an open call of a function value which
    /// hangs at a port.
    calls: BTreeMap<Port, Vec<u32>>,
    /// The open calls that hang at a port.
    open: BTreeMap<Port, OpenCalls<W>>,
    /// A row that gives data to a function value proves the call of the value
    /// (a catalog row says so). In the rows of a body only the result of the
    /// call is the proof.
    given_is_called: bool,
    /// The known answers of `from`. Many facts at a node have the same path.
    taken: std::cell::RefCell<HashMap<(Port, Path), Taken, Fast>>,
}

/// Rows of a callee: the place of each one, and the number of its input path.
type Taken = Rc<[(u32, u32)]>;

/// The rows of a callee that start at one port, in their order, each with the
/// number of its input path in `paths`.
#[derive(Clone, Default)]
struct Starts {
    rows: Vec<(u32, u32)>,
    paths: Vec<Path>,
    known: BTreeMap<Path, u32>,
}

/// The rows of a callee that prove the call of the function value at one
/// location: their joined weight, the place of the last one, and the proofs in
/// the order of the rows, each with the place of its row.
#[derive(Clone)]
struct Proven<W> {
    w: Option<W>,
    last: u32,
    proofs: Vec<(u32, DerivId)>,
}

/// The open calls of a callee whose function values hang at one port.
#[derive(Clone)]
struct OpenCalls<W> {
    /// The locations that the rows name.
    named: BTreeSet<Path>,
    /// The locations at which the rows prove the call of the value.
    proven: BTreeMap<Path, Proven<W>>,
    /// The rows that start at a call of the value, by its location.
    starts: BTreeMap<Path, Vec<u32>>,
    /// The places of the open calls that get data, by the location of the
    /// value.
    with_data: BTreeMap<Path, BTreeSet<Port>>,
    /// The open calls that give a value to a parameter of the function.
    give: BTreeSet<Port>,
}

impl<W> OpenCalls<W> {
    fn new() -> OpenCalls<W> {
        OpenCalls {
            named: BTreeSet::new(),
            proven: BTreeMap::new(),
            starts: BTreeMap::new(),
            with_data: BTreeMap::new(),
            give: BTreeSet::new(),
        }
    }
}

impl<W: Weight> CalleeRows<W> {
    fn new(rows: Vec<Row<W>>, given_is_called: bool) -> CalleeRows<W> {
        let mut out = CalleeRows {
            rows: Vec::new(),
            from: BTreeMap::new(),
            calls: BTreeMap::new(),
            open: BTreeMap::new(),
            given_is_called,
            taken: Default::default(),
        };
        for (i, r) in rows.iter().enumerate() {
            out.note(i as u32, r);
        }
        out.rows = rows;
        out
    }

    fn note(&mut self, i: u32, r: &Row<W>) {
        self.taken.get_mut().clear();
        let from = self.from.entry(r.in_port).or_default();
        let next = from.paths.len() as u32;
        let path = *from.known.entry(r.in_path).or_insert(next);
        if path == next {
            from.paths.push(r.in_path);
        }
        from.rows.push((i, path));
        let at = |p| match p {
            Port::Fn(b, ..) => Some(base_port(b)),
            _ => None,
        };
        let (a, b) = (at(r.in_port), at(r.out_port));
        for p in [a, b.filter(|_| a != b)].into_iter().flatten() {
            self.calls.entry(p).or_default().push(i);
        }
        for (at, p, start) in [(2 * i, r.in_port, true), (2 * i + 1, r.out_port, false)] {
            let Port::Fn(base, loc, conts) = p else {
                continue;
            };
            let open = self
                .open
                .entry(base_port(base))
                .or_insert_with(OpenCalls::new);
            open.named.insert(loc);
            if start {
                open.starts.entry(loc).or_default().push(i);
            } else {
                open.with_data.entry(loc).or_default().insert(p);
                if conts.iter().any(|c| matches!(c, Some(Cont::Parameter(_)))) {
                    open.give.insert(p);
                }
            }
            if self.given_is_called || conts.iter().flatten().any(|c| c.is_result()) {
                let to = open.proven.entry(loc).or_insert(Proven {
                    w: None,
                    last: at,
                    proofs: Vec::new(),
                });
                to.last = at;
                for g in &r.groups {
                    to.w = Some(to.w.as_ref().map_or_else(|| g.w.clone(), |w| w.join(&g.w)));
                    to.proofs.push((at, g.proof));
                }
            }
        }
    }

    fn push(&mut self, r: Row<W>) {
        self.note(self.rows.len() as u32, &r);
        self.rows.push(r);
    }

    fn iter(&self) -> impl Iterator<Item = &Row<W>> {
        self.rows.iter()
    }

    fn some<'r>(&'r self, which: Option<&'r Vec<u32>>) -> impl Iterator<Item = &'r Row<W>> {
        which.into_iter().flatten().map(|&i| &self.rows[i as usize])
    }

    /// The rows that start at the port and can take a value that sits at
    /// `path` below it, each with the number of its input path. The other rows
    /// start at another part of the object.
    fn from(&self, port: Port, path: Path) -> Taken {
        if let Some(known) = self.taken.borrow().get(&(port, path)) {
            return Rc::clone(known);
        }
        let from = self.from.get(&port);
        let takes: Vec<bool> = from
            .into_iter()
            .flat_map(|s| &s.paths)
            .map(|p| p.meets(path))
            .collect();
        let rows = from.into_iter().flat_map(|s| &s.rows);
        let out: Taken = rows.filter(|(_, p)| takes[*p as usize]).copied().collect();
        self.taken
            .borrow_mut()
            .insert((port, path), Rc::clone(&out));
        out
    }

    /// The rows that start or end at an open call under the port.
    fn calls(&self, port: Port) -> impl Iterator<Item = &Row<W>> {
        self.some(self.calls.get(&port))
    }
}

/// What the types say about the object of a node.
#[derive(Copy, Clone)]
enum Object {
    Unknown,
    /// `own`: the program has the code of the package of the struct.
    Struct {
        object: u32,
        own: bool,
    },
    Several,
}

/// The input port that holds the function value of an open call.
fn base_port(b: Base) -> Port {
    match b {
        Base::Param(i) => Port::Param(i),
        Base::Receiver => Port::Receiver,
    }
}

struct Inst<W> {
    site: u32,
    callee: u32,
    kind: InstKind,
    args: Vec<u32>,
    results: Vec<u32>,
    has_receiver: bool,
    extra: W,
    /// Shared: a fact that arrives reads the rows while it adds new facts.
    rows: Rc<CalleeRows<W>>,
    hidden: BTreeMap<Port, u32>,
    barriers: Vec<(Port, KindSet)>,
    /// The opening that made this instance: the place its chain started at
    /// (the site) and the depth of the chain. `None` for the instances of
    /// the static call sites. A binding that comes through an instance of
    /// an opening keys by the place of the chain root, so a value that is
    /// reached again inside its own opening is opened once.
    open_root: Option<(u32, u32)>,
    /// The open port and the function of the opening that made this
    /// instance.
    opened_as: Option<(Port, u32)>,
}

/// What a write on a parameter or receiver means to the caller.
#[derive(Copy, Clone, Eq, PartialEq)]
enum Writes {
    /// The parameter is a copy (a number, a string, a struct value): a write
    /// on it stays in the function.
    Local,
    /// The parameter is a reference (a pointer, a collection, a map, an
    /// interface): the caller sees each write.
    Reference,
    /// The parameter is a struct value: a write on one of its own fields is a
    /// write on the copy, but a write behind a reference that the struct holds
    /// (a pointer, a collection, a map inside it) reaches the caller.
    OwnFields,
    /// The parameter is a context: no function changes it, but the caller sees
    /// a write into an object that it holds.
    Context,
    /// The parameter is a function value: the caller sees a write into a
    /// variable that the function captured.
    Captured,
}

impl Writes {
    /// `objects`: also the parts of a list of bytes and of a function value
    /// are places that others can see.
    fn of(c: TypeClass, objects: bool) -> Writes {
        match c {
            TypeClass::TypeBytes if objects => Writes::Reference,
            TypeClass::TypeFunction if objects => Writes::Captured,
            TypeClass::TypeStruct => Writes::OwnFields,
            TypeClass::TypeContext => Writes::Context,
            c if reference_like(c) => Writes::Reference,
            _ => Writes::Local,
        }
    }

    /// Does the caller see a fact that ends at `path` in the parameter?
    fn exports(self, path: &Path) -> bool {
        match self {
            Writes::Local | Writes::Context => false,
            Writes::Reference => true,
            Writes::Captured => match path.items().first() {
                Some(c) => c.kind() == ContentKind::Capture,
                None => path.rest(),
            },
            // one field of the struct, closed: a write on the copy
            Writes::OwnFields => {
                path.len() >= 2
                    || (path.len() == 1 && path.rest())
                    || path
                        .items()
                        .first()
                        .is_some_and(|c| c.kind() != ContentKind::Field)
            }
        }
    }
}

#[derive(Copy, Clone)]
enum Role {
    Return(u32),
    Param(u32, Writes),
    Receiver(Writes),
    Global(u32),
}

use super::places::{leads_to, Found, Held, Place, ValueCall, Want, BIG_TABLE, TABLE_FUNCTIONS};

static NOTHING_ASKED: BTreeSet<(u32, Path)> = BTreeSet::new();
static NO_PLACES: BTreeSet<Place> = BTreeSet::new();
static NO_CLASSES: std::sync::LazyLock<ReportedClasses> =
    std::sync::LazyLock::new(ReportedClasses::default);
static NO_STRUCTS: std::sync::LazyLock<Structs> = std::sync::LazyLock::new(Structs::default);

/// What is known of a function value that a call needs.
#[derive(Default)]
struct Need {
    /// The calls of this function that call the value.
    calls: Vec<usize>,
    funcs: usize,
    open: bool,
    unknown: bool,
    from: BTreeSet<Place>,
    /// The signature of the calls. The outer `None`: no call yet.
    call: Option<signatures::Call>,
    /// A rule names the place. Its field is a name of the rules that objects
    /// of all kinds have, so the field alone does not tell the object.
    of_rule: bool,
}

impl Need {
    fn note(&mut self, call: signatures::Call) {
        self.call = Some(match self.call.take() {
            Some(old) => signatures::join(old, call),
            None => call,
        });
    }
}

/// The results of the calls without a body, and the steps that lead to a
/// node: the node before, and what the step reads from it.
#[derive(Default)]
struct UnknownObjects {
    results: BTreeSet<u32>,
    ways: BTreeMap<u32, Vec<(u32, Option<Content>)>>,
}

/// The field that holds the value: the innermost one on the path.
pub(super) fn last_field(path: &Path) -> Option<Content> {
    path.items()
        .iter()
        .rev()
        .find(|c| c.kind() == ContentKind::Field)
        .copied()
}

/// The function values that a function calls and its caller gives.
fn open_values<W: Weight>(s: &Summary<W>) -> BTreeSet<(Base, Path)> {
    s.rows.iter().flat_map(open_ends).collect()
}

/// The function values that a row calls, by the place where they come in.
fn open_ends<W: Weight>(r: &Row<W>) -> impl Iterator<Item = (Base, Path)> {
    [r.in_port, r.out_port].into_iter().filter_map(|p| match p {
        Port::Fn(b, path, _) if !path.rest() => Some((b, path)),
        _ => None,
    })
}

/// The prefix head of a path at width `k`: the first `k` items plus `.*`.
/// A path that is already open (`rest`) or empty stays as it is: the
/// widened form of a limit must cover the arrival, and an empty side
/// covers everything below the root already.
fn head_k(p: Path, k: usize) -> Path {
    if p.rest() || p.len() == 0 {
        return p;
    }
    let items = p.items();
    let m = k.min(items.len());
    Path::from_items(&items[..m], true).0
}

/// The labels of a row that stands for more than one row of a pair: its input
/// path is shorter, and the value there can have parts.
fn of_joined_row(labels: &Labels) -> Labels {
    Labels {
        no_parts: false,
        itself_only: false,
        ..*labels
    }
}

/// Did a limit cut a path of the row or of a row before it?
fn has_cut<W: Weight>(r: &Row<W>) -> bool {
    const CUT: u32 = 8;
    let cut = |s: &[Guess]| s.iter().any(|g| guess_kind_bit(g) & CUT != 0);
    r.groups.iter().any(|g| g.w.some_set(&mut |s| cut(s)))
}

/// Does the row carry the `Widened` guess — the mark of a limit cut? A
/// widened fact is the overflow form of a budget: it takes no exact slot
/// at its node, so the widened rows of the summaries do not push the
/// consumer's own exact facts out of the node budget.
fn row_is_wide<W: Weight>(r: &Row<W>) -> bool {
    r.groups
        .iter()
        .any(|g| g.w.cheapest().iter().any(|&g| matches!(g, Guess::Widened)))
}

/// The stored fact that holds an arrival.
enum Known {
    /// The moment and the write of the arrival still count.
    By(RowKey),
    /// The wide fact of a limit, which takes in arrivals of each moment.
    ByCut(RowKey),
}

pub(super) struct Local<'a, W: Weight> {
    prog: &'a Program,
    cat: &'a Catalog,
    limits: &'a Limits,
    callees: Callees<'a, W>,
    arena: &'a mut Arena,
    /// The long-lived arena of the run: the proofs of the summary rows of
    /// the callees live here and are copied into the arena of this solve
    /// when the rows are read.
    long_arena: &'a Arena,
    /// The proof ids of the summary rows of one callee, copied into the
    /// arena of this solve: the copy of a callee is made once per solve.
    callee_proof_maps: BTreeMap<u32, std::collections::BTreeMap<DerivId, DerivId>>,
    stats: &'a mut Stats,
    progress: &'a mut Option<Progress>,
    /// The output-only trace recording; `None` when no trace was asked for.
    trace: &'a mut Option<crate::trace::Trace>,
    fid: u32,
    func: &'a Func,
    all: KindSet,
    rep: Vec<u32>,
    nodes: u32,
    facts: Facts<W>,
    /// The facts that a write made. Empty without `Limits::object_writes`.
    written: HashMap<RowKey, Write, Fast>,
    /// The write of the row that `insert` stores now.
    cur_write: Write,
    overwrites: Overwrites<'a>,
    /// What the checks of the function tell of the values that it reads.
    checked: Checked<'a, W>,
    /// Which calls put the data of a fact into an object. Empty for a function
    /// that knows no checked place.
    called: HashMap<RowKey, Since, Fast>,
    /// The same for the row that is inserted now.
    data: Since,
    /// Since when the data of a fact is at its node, when it is not since the
    /// node has its object. Empty for a function that overwrites nothing.
    since: HashMap<RowKey, Since, Fast>,
    /// How often `since` changed. See `Asked`.
    since_changes: u64,
    /// For the facts whose output path leaves out places, by the key with the
    /// whole path: the last such path (see `join_left_out`).
    left_out: HashMap<RowKey, Path, Fast>,
    /// The same of the row that `insert` stores now.
    now: Since,
    /// The facts in the work queue, each with its lowest cost there: all
    /// constraints wait, or only those that use writes.
    waits: HashMap<RowKey, usize, Fast>,
    waits_written: HashMap<RowKey, usize, Fast>,
    /// Empty without `Limits::object_writes`.
    objects: Objects,
    /// The members of the sink-class rows of this function, per
    /// (input port, input path, class). Kept in step with the keys of the
    /// class-row facts.
    frames: BTreeMap<SinkFrameKey, Vec<SinkMemberEntry<W>>>,
    at: Vec<Vec<RowKey>>,
    cons_at: Vec<Vec<usize>>,
    cons: Vec<Cons<W>>,
    insts: Vec<Inst<W>>,
    heap: BinaryHeap<Reverse<(usize, u64, Work)>>,
    seq: u64,
    /// Work items pushed on the heap, counted for the per-function record.
    heap_pushes: u64,
    /// The stats counters when the solve of this function started, for the
    /// deltas of the per-function record.
    stats0: (u64, u64, u64, u64, u64),
    /// Summary rows of callees that the instances of this function read.
    callee_rows: u64,
    /// Rows of callee summaries that the setup consulted (body callees).
    callee_rows_read: u64,
    /// The largest callee summary that the setup read: its row count and
    /// its callee id.
    max_callee_rows: u64,
    max_callee: u32,
    /// Exact wall time of the setup sub-parts and of the export sub-parts.
    setup_nodes_ns: u64,
    setup_steps_ns: u64,
    setup_sites_ns: u64,
    setup_catalog_ns: u64,
    setup_callee_rows_ns: u64,
    export_rows_ns: u64,
    export_guards_ns: u64,
    export_frames_ns: u64,
    /// The whole export: the last boundary of the sub-parts (the sub-parts
    /// share one clock start, so this is their sum).
    export_total_ns: u64,
    /// Rows that the export re-keyed (each is a row copy with its proofs).
    export_copies: u64,
    /// The deriv_alloc probe count when the solve of this function started.
    derivs0: u64,
    /// The catalog pattern counts when the solve of this function started,
    /// for the deltas of the per-function record.
    pattern0: (u64, u64),
    /// The generic-fallback match count when the solve of this function
    /// started, for the delta of the run stat.
    generic0: u64,
    once: BTreeSet<(u32, Port, u32)>,
    /// The open ports of an instance that continue as open ports of this
    /// function, with the cheapest weight of the binding so far.
    carried: BTreeMap<(u32, Port, Port), W>,
    /// The keys of the openings that this solve made: (the place the chain
    /// of openings started at, the open port with its location, the
    /// function). An opening is made once per key; a second arrival adds a
    /// weight at most. Past a bound the key runs as the bodyless default
    /// instead of an instance. This is still bounded: the stall came from
    /// `make_instance` (each new instance opens more values, so the
    /// instances and their hidden ports grow without end); past the bound
    /// no instance is made, so the arrivals come from the instances made
    /// before the bound — a finite set — and the location of a port is a
    /// path cut at K items, so the (instance, hidden port) pairs that can
    /// arrive are finite. The default adds a fixed number of rows and
    /// nodes per key.
    openings: BTreeSet<(u32, Port, u32)>,
    /// With `Limits::exact_callbacks`: the instance of each opening. The key
    /// is the place that the chain of openings started at, the opening
    /// before this one in the chain, the open port and the function. The
    /// flag says that no guess is on the way of the value to the call.
    opened: BTreeMap<(u32, Option<(Port, u32)>, Port, u32), (usize, bool)>,
    /// The bindings that an opening holds: the instance with the open port,
    /// the port, the function, the node of the value, its place there, and
    /// the flag of `opened`.
    opened_for: BTreeSet<(usize, Port, u32, u32, Path, bool)>,
    /// Nodes made after the setup. The openings are the only maker of
    /// nodes mid-solve; the last guard stops the openings when the count
    /// passes the budget.
    nodes_made: u64,
    /// The made nodes when the setup ended, for the delta of the stats.
    nodes_made0: u64,
    /// Whether the function has a receiver, computed once for the solve.
    has_recv: bool,
    /// The last guard fired: no opening makes a body copy any more (the
    /// state, once per solve).
    open_stopped: bool,
    /// The distinct open call ports this solve carried into its rows: the
    /// bound is a bound on this SET (a state of the summary), not on the
    /// rows or their order of arrival.
    open_ports: BTreeSet<Port>,
    /// For each open port, the callee and the call position that the
    /// `calls` guess names if the bound cut it: the smallest arrival, so
    /// the guess does not depend on the order of arrival either.
    open_port_info: BTreeMap<Port, (u32, u32)>,
    /// The places that call one open function value with data: the call
    /// sites of this function, and the instances whose function calls it;
    /// and the largest number of arguments with data.
    open_calls: BTreeMap<(Base, Path), (BTreeSet<(bool, u32)>, usize)>,
    /// The budget of the last guard: a bound on the made nodes, computed
    /// from the static size of the function.
    open_node_budget: u64,
    /// The (input port, output port) pairs that a limit pushed to the deep
    /// form: even the one-item head of an overflow arrival did not fit the
    /// overflow budget. Later arrivals at a deep pair join its deep row.
    pair_widened: HashSet<(Port, Port), Fast>,
    /// The exact keys stored per (input port, output port) pair, ordered
    /// by the rank (path length, then the whole key), so the worst-ranked
    /// key of a pair is its last element. The pair budget bounds this
    /// set; an arrival that runs over is widened by prefix and never
    /// takes an exact slot here.
    pair_exact: BTreeMap<(Port, Port), BTreeSet<RankedKey>>,
    /// The pair sizes of `pair_exact`, largest first and ties by the pair
    /// key order, so the fair-share victim is one index lookup instead of
    /// a walk over every pair. Updated by `pair_exact_insert` and
    /// `pair_exact_remove` and read nowhere else.
    exact_counts: BTreeSet<(std::cmp::Reverse<usize>, (Port, Port))>,
    /// The order-free prefix depth of each (input port, output port)
    /// pair: the number of leading path items its wide rows keep. The
    /// depth starts at the arrival's own length and only goes down, so
    /// the final rows depend only on the arrival set, not on the order.
    pair_depth: BTreeMap<(Port, Port), u32>,
    /// The wide-row keys stored per pair at the current depth, for the
    /// re-widening when the depth drops.
    pair_wide: BTreeMap<(Port, Port), Vec<RowKey>>,
    sink_rows: sink_rows::Count,
    /// The base-collapse keys per (input port, output port) pair, ordered
    /// by the rank as `pair_exact` is. The unmarked node-overflow rows
    /// are wide forms of the pair. They take no exact slot (a limit never
    /// takes the place of an exact row) and this set bounds them at the
    /// pair's own budget — the capacity the collapsed rows had (they
    /// shared the pair's exact slots); a base arrival that runs over goes
    /// through the pair's own overflow forms.
    pair_base: BTreeMap<(Port, Port), BTreeSet<RankedKey>>,
    /// The pair sizes of `pair_base`, as `exact_counts` is for
    /// `pair_exact`.
    base_counts: BTreeSet<(std::cmp::Reverse<usize>, (Port, Port))>,
    /// Pairs that a limit touched at least once (the event counts once).
    pair_overflowed: BTreeSet<(Port, Port)>,
    /// Keys this solve has evicted. The solve re-derives an evicted key
    /// from the prefix row built at its eviction; the set remembers that
    /// the key had its chance at an exact slot, so a re-arrival goes to
    /// the overflow forms instead of trading again.
    evicted: HashSet<RowKey, Fast>,
    /// Stored output paths of the node's exact facts, for the node limit.
    /// The budget bounds the exact content of a node; the widened facts
    /// are the overflow form and take no slot here (they already carry
    /// the cut, and the widened rows of the summaries — one collapsed
    /// path per node in the base engine, many suffix rows in the ladder —
    /// must not push the consumer's own exact facts out).
    node_paths: BTreeMap<u32, BTreeSet<Path>>,
    /// The paths that hold function values, when calls take them exactly:
    /// a table of functions is read by its keys, and has its own limit.
    node_functions: BTreeMap<u32, BTreeSet<Path>>,
    /// Nodes that the node limit collapsed (the event counts once).
    node_collapsed: BTreeSet<u32>,
    /// The order-free prefix depth per node: the number of
    /// leading path items the node's widened paths keep. The depth starts
    /// at the arrival's own length and only goes down, so the widened
    /// paths of a node depend only on the arrival set.
    node_depth: BTreeMap<u32, u32>,
    /// The wide-path keys stored per node, for the re-widening when the
    /// depth drops.
    node_wide: BTreeMap<u32, Vec<RowKey>>,
    /// The representatives of the call arguments of the function, computed
    /// once at the first `cut_binds_a_call` (the unions of the setup fix
    /// them; the path compression changes no representative).
    arg_reps: Option<BTreeSet<u32>>,
    roles: BTreeMap<u32, Vec<Role>>,
    /// The function values that sit in shared places at the start.
    place_seeds: &'a [super::places::PlaceSeed],
    /// The seeds of all functions of the program.
    all_seeds: &'a [Vec<super::places::PlaceSeed>],
    /// See `runs_there`: for each callee what its places gave to it.
    runs_in: BTreeMap<u32, BTreeSet<(Port, Path, u32)>>,
    /// The functions of `place_seeds` that are one of many at their place.
    of_a_big_table: BTreeSet<u32>,
    /// The calls below an unknown object that asked for a function before.
    asked: &'a BTreeSet<(u32, Path)>,
    /// See `Places::carried`.
    callers_know: &'a BTreeSet<Place>,
    /// The function values that arrived in shared places.
    function_puts: BTreeMap<Place, BTreeMap<Held, bool>>,
    /// The same by object: the port and the path to it.
    function_objects: BTreeMap<Place, BTreeMap<(Port, Path), BTreeSet<Held>>>,
    /// See `inline_fields`.
    inline: &'a [Inline],
    structs: &'a Structs,
    reported_classes: &'a ReportedClasses,
    signatures: Option<&'a Signatures>,
    function_types: Option<&'a FunctionTypes>,
    /// The signatures of the open calls of this function.
    open_signatures: OpenSignatures,
    /// The pairs of an input and an output port that have a fact with an
    /// open output path.
    open_pairs: HashSet<(Port, Port), Fast>,
    /// The guess of a path that a limit cut.
    widened_guess: W,
    /// The next row that `insert` takes brings nothing new (see `held_by`).
    held: Option<Known>,
    /// The variables that opened functions captured, and the structs that
    /// their types lead to.
    captured: BTreeMap<u32, u32>,
    /// For each node the struct that it holds or leads to (`struct_paths`).
    object_of: Vec<Object>,
    shared: Option<&'a crate::variables::SharedWrites>,
    /// For each function what its callers need to know (`overwrites`).
    renewed: &'a [Renewed],
    concrete: Vec<u32>,
    /// The concrete type of each node with its class, made when a rule asks.
    can_be_text: std::cell::OnceCell<Vec<bool>>,
    /// For each node, the nodes that a copy step reads into it, and whether
    /// another kind of step writes it. Built when a keyed row needs it.
    copy_origins: Option<argument_keys::Origins>,
    /// For each node, the classes of the values it can hold: the node's own
    /// class, or — when only copy steps write it — the classes of its copy
    /// origins (an implicit conversion to an interface holds the value that
    /// was copied into it). Built when the first type barrier asks.
    value_classes: Option<Vec<Vec<TypeClass>>>,
    /// The known answers of `node_barrier_stamp`, two for each node, each with
    /// the type that it was given for.
    stamps: Vec<Option<(u32, Option<Labels>)>>,
    /// The last answer of `call_moment`, with its site.
    last_call: std::cell::Cell<Option<(u32, Option<Moment>)>>,
    /// Per-function counters for the progress line, reset at the start of
    /// each solve: the openings this solve made, reused, and defaulted, and
    /// the instances it made.
    fn_openings: u64,
    fn_openings_reused: u64,
    fn_instances: u64,
    fn_defaulted: u64,
    /// Function-value facts this solve dropped at a widening (the
    /// per-function part of `fn_value_facts_dropped_at_widen`).
    fn_drops: u64,
    /// The nodes of the function when the setup ended (the static parts:
    /// the solve makes nodes only after it). With `nodes_made0` it is the
    /// base of the made-node delta of the progress line.
    fn_static_nodes: u32,
    /// The facts bound of this solve: `facts_per_static * S` with S the
    /// static size of the function. Over it the solve stops (the check
    /// sits at the fact insertion).
    bound: u64,
    /// Set once when the facts cross the bound; the run loop stops.
    bound_hit: bool,
    /// The work of this solve and its bound (`Limits::work_per_solve`).
    work: u64,
    work_bound: u64,
    /// Set once when the memory limit is crossed in this function; the run
    /// loop stops like at the bound. The flag is per function: the next
    /// function solves from its own state.
    memory_hit: bool,
    /// Every call of a function value runs as the bodyless default with
    /// the `calls` guess, and no opening makes an instance: the re-solve
    /// of a function whose first solve crossed the facts bound.
    openings_off: bool,
}

/// A function solve that takes longer is named on stderr, with its parts.
const SLOW_SOLVE_NS: u64 = 1_000_000_000;
/// The facts that a function can have with the object writes before its plain
/// solve is known: this many, and this many for each part of the function.
const OBJECT_FACTS: u64 = 2000;
const OBJECT_FACTS_PER_STATIC: u64 = 8;

/// The facts that a function can have for the rows of its callees: this many
/// for each row, and never more than the rows that a function can have. A
/// small function that calls a large one has as many facts as the large one
/// has rows.
const FACTS_PER_CALLEE_ROW: u64 = 16;

/// The functions that a place with very many functions gives.
fn of_a_big_table(seeds: &[super::places::PlaceSeed]) -> BTreeSet<u32> {
    let mut at: BTreeMap<(Port, Path), BTreeSet<u32>> = BTreeMap::new();
    for s in seeds {
        at.entry((s.at, s.path)).or_default().insert(s.func);
    }
    at.into_values()
        .filter(|f| f.len() > BIG_TABLE)
        .flatten()
        .collect()
}

/// The bound on the facts of a solve is `facts_per_static * S` with S the
/// static size: well above what a solve of a usual function needs, while a solve whose facts grow without their
/// nodes (the reopened openings) crosses it. `rows` is the number of the rows
/// of the callees.
fn facts_bound(limits: &Limits, size: u64, rows: u64) -> u64 {
    let of_rows = if limits.function_places {
        (FACTS_PER_CALLEE_ROW * rows).min(limits.rows_per_function as u64)
    } else {
        0
    };
    let all = limits.facts_per_static.saturating_mul(size) + of_rows;
    match limits.object_facts {
        _ if !limits.object_writes => all,
        0 => all.min(OBJECT_FACTS + OBJECT_FACTS_PER_STATIC * size),
        n => all.min(n),
    }
}

/// The limits for the functions of an installed library: paths of a node, paths of a pair, overflow
/// rows of a pair, rows of a function. The program needs to know where a value
/// goes in a library, but not each place in its inner objects, and all rows of
/// a library function come back at each of its calls.
const LIBRARY_LIMITS: (usize, u32, usize, usize) = (16, 32, 8, 1024);

/// The memory is checked once in this number of steps of the solves.
pub(super) const MEMORY_CHECK: u64 = 4096;

/// The static size of a function: nodes, sites and function values.
pub(super) fn static_size(func: &Func) -> u64 {
    let refs = func
        .flow
        .nodes
        .iter()
        .filter(|x| x.kind() == NodeKind::NodeFuncRef)
        .count();
    let candidates: usize = func.sites.iter().map(|s| s.candidates.len()).sum();
    (func.flow.nodes.len() + func.flow.sites.len() + refs + candidates).max(1) as u64
}

impl<'p, W: Weight> Solver<'p, W> {
    pub(super) fn solve_function(&mut self, f: u32, rounds: usize) -> Summary<W> {
        let writes = self.limits.object_writes;
        self.limits.object_writes = writes && !self.writes_off[self.at(f)];
        self.limits.object_facts = self.writes_bound[self.at(f)];
        let l = &self.limits;
        let full = (
            l.paths_per_node,
            l.paths_per_pair,
            l.overflow_rows_per_pair,
            l.rows_per_function,
        );
        if self.prog.funcs[f as usize].is_library {
            let (node, pair, overflow, rows) = LIBRARY_LIMITS;
            let l = &mut self.limits;
            l.paths_per_node = node.min(full.0);
            l.paths_per_pair = pair.min(full.1);
            l.overflow_rows_per_pair = overflow.min(full.2);
            l.rows_per_function = rows.min(full.3);
        }
        let out = self.solve_bounded(f, rounds);
        let l = &mut self.limits;
        (
            l.paths_per_node,
            l.paths_per_pair,
            l.overflow_rows_per_pair,
            l.rows_per_function,
        ) = full;
        l.object_writes = writes;
        out
    }

    /// The solve with the object writes had too many facts for its size. When
    /// an object has many names, the object writes multiply the facts of a
    /// function. The function gets the room that each function has for its
    /// rows. One that needs more is solved without the object writes.
    fn solve_with_less_writes(&mut self, f: u32, rounds: usize) -> Summary<W> {
        let i = self.at(f);
        let room = self.limits.rows_per_function as u64;
        if self.bound_state[i] == 0 && self.writes_bound[i] == 0 && room > 0 {
            self.writes_bound[i] = room;
            self.limits.object_facts = room;
            let (summary, ft, crossed, _, _, memory_stopped) = self.solve_once(f, rounds, false);
            if (!crossed && !memory_stopped) || self.is_stopped {
                self.fn_times.push(ft);
                return summary;
            }
        }
        self.limits.object_writes = false;
        self.stats.functions_resolved_without_object_writes += 1;
        self.writes_off[i] = true;
        self.solve_bounded(f, rounds)
    }

    fn solve_bounded(&mut self, f: u32, rounds: usize) -> Summary<W> {
        // The facts-bound state of the function, reached once (the check
        // sits at the fact insertion): 0 = not crossed, 1 = solved again
        // without the openings, 2 = defaulted. The facts of a solve only
        // grow, so the crossing is an order-free decision: if the complete
        // solve would pass the bound, every order of the work crosses it
        // at some point, and the second solve does not depend on the
        // first — it starts from the same static state. A defaulted
        // function returns its stored summary: the default does not read
        // the callee summaries, so the later rounds change nothing in it.
        let at = self.at(f);
        if self.bound_state[at] == 2 {
            if let Some(s) = &self.bound_default_summaries[at] {
                return s.clone();
            }
        }
        if self.bound_state[at] > 2 {
            return self.solve_coarse(f, rounds, None);
        }
        let without0 = self.bound_state[at] == 1;
        let (summary, ft, crossed, wall_ns, facts_crossing, memory_stopped) =
            self.solve_once(f, rounds, without0);
        if self.is_stopped {
            self.fn_times.push(ft);
            return summary;
        }
        if memory_stopped {
            // The same path as the solve bound: the summary is the bodyless
            // default of the function with the `SolveBound` guess, the
            // local state is dropped with the solve, and the run goes on
            // with the next function — the whole run does not stop. The
            // without-openings re-solve would cross the limit again (the
            // peak resident set does not come back down), so there is none.
            let mut ft = ft;
            ft.bound_defaulted = true;
            self.record_sinks_unsolved(f);
            let def = self.bound_default_summary(f);
            self.stats
                .functions_defaulted_by_memory
                .push(self.prog.funcs[f as usize].name.clone());
            self.bound_state[at] = 2;
            self.bound_default_summaries[at] = Some(def.clone());
            say!(
                "flow: function {} is defaulted to its bodyless default with the solve-bound guess (the solve crossed the memory limit)",
                self.prog.funcs[f as usize].name
            );
            self.fn_times.push(ft);
            return def;
        }
        if !crossed {
            self.fn_times.push(ft);
            return summary;
        }
        if ft.over_work && self.coarse_steps {
            // Without the object writes it would lose more than with short paths.
            return self.bound_crossed_again(f, rounds, ft);
        }
        if self.limits.object_writes {
            return self.solve_with_less_writes(f, rounds);
        }
        if without0 {
            // The without-openings solve also crossed: the summary is the
            // bodyless default of the function with the `SolveBound`
            // guess. The frames of the stopped solve depend on the work
            // order up to the stop, so the function keeps none of them;
            // the internal findings are lost, and the sink sites it held
            // are stated in the stats (`sinks_unsolved_by_bound`), not
            // silently.
            let mut ft = ft;
            ft.fn_facts_second = ft.facts;
            return self.bound_crossed_again(f, rounds, ft);
        }
        // First crossing: the state is reached once. The solve stopped and
        // its facts are dropped; the function is solved again from the
        // start with the openings off: every call of a function value runs
        // as the bodyless default with the `calls` guess, and no instance
        // is made by an opening.
        self.stats.functions_resolved_without_openings += 1;
        self.bound_state[at] = 1;
        let (summary2, mut ft2, crossed2, _, _, _) = self.solve_once(f, rounds, true);
        ft2.fn_facts_crossing = facts_crossing;
        ft2.fn_wall_ns_first = wall_ns;
        if crossed2 && !self.is_stopped {
            ft2.fn_facts_second = ft2.facts;
            return self.bound_crossed_again(f, rounds, ft2);
        }
        ft2.fn_facts_second = ft2.facts;
        self.fn_times.push(ft2);
        summary2
    }

    /// The without-openings solve also crossed the facts bound (`ft` is its
    /// record): the solves with smaller limits when they are on, else the
    /// bodyless default of the function with the `SolveBound` guess. One
    /// function for both places, out of line: `solve_function` stays small
    /// on the stack.
    #[inline(never)]
    fn bound_crossed_again(&mut self, f: u32, rounds: usize, ft: super::FnTime) -> Summary<W> {
        let mut ft = ft;
        let at = self.at(f);
        if self.coarse_steps {
            self.bound_state[at] = 3;
            return self.solve_coarse(f, rounds, Some(ft));
        }
        ft.bound_defaulted = true;
        self.record_sinks_unsolved(f);
        let def = self.bound_default_summary(f);
        self.stats.functions_defaulted_by_bound += 1;
        self.bound_state[at] = 2;
        self.bound_default_summaries[at] = Some(def.clone());
        say!(
            "flow: function {} is defaulted to its bodyless default with the solve-bound guess (the without-openings solve also crossed the facts bound)",
            self.prog.funcs[f as usize].name
        );
        self.fn_times.push(ft);
        def
    }

    /// The solves with smaller limits, from the step the function has
    /// reached. The step only goes forward, so a function in a recursive
    /// component settles on one step. Over the last step the function is
    /// defaulted. `last` is the record of the solve that crossed before.
    fn solve_coarse(&mut self, f: u32, rounds: usize, last: Option<super::FnTime>) -> Summary<W> {
        let mut last = last;
        let at = self.at(f);
        while let Some(&(node, pair, overflow, rows, off)) =
            super::COARSE_STEPS.get(self.bound_state[at] as usize - 3)
        {
            let l = &mut self.limits;
            let keep = (
                l.paths_per_node,
                l.paths_per_pair,
                l.overflow_rows_per_pair,
                l.rows_per_function,
            );
            l.paths_per_node = node.min(keep.0);
            l.paths_per_pair = pair.min(keep.1);
            l.overflow_rows_per_pair = overflow.min(keep.2);
            l.rows_per_function = rows.min(keep.3);
            let (summary, ft, crossed, _, _, memory_stopped) = self.solve_once(f, rounds, off);
            let l = &mut self.limits;
            (
                l.paths_per_node,
                l.paths_per_pair,
                l.overflow_rows_per_pair,
                l.rows_per_function,
            ) = keep;
            if self.is_stopped {
                self.fn_times.push(ft);
                return summary;
            }
            if !crossed && !memory_stopped {
                if last.is_some() {
                    self.stats.functions_solved_coarse += 1;
                    say!(
                        "flow: function {} is solved with smaller limits: {node} paths of a node, {pair} paths of a pair, function values {}",
                        self.prog.funcs[f as usize].name,
                        if off { "closed" } else { "open" }
                    );
                }
                self.fn_times.push(ft);
                return summary;
            }
            last = Some(ft);
            if memory_stopped {
                // the peak resident set does not come back down: no more steps
                self.stats
                    .functions_defaulted_by_memory
                    .push(self.prog.funcs[f as usize].name.clone());
                break;
            }
            self.bound_state[at] += 1;
        }
        let mut ft = last.expect("a solve crossed before the default");
        ft.bound_defaulted = true;
        self.record_sinks_unsolved(f);
        let def = self.bound_default_summary(f);
        self.stats.functions_defaulted_by_bound += 1;
        self.bound_state[at] = 2;
        self.bound_default_summaries[at] = Some(def.clone());
        say!(
            "flow: function {} is defaulted to its bodyless default with the solve-bound guess (no solve with smaller limits ended under the facts bound and the memory limit)",
            self.prog.funcs[f as usize].name
        );
        self.fn_times.push(ft);
        def
    }

    /// One solve of the function: the whole per-function work, from the
    /// state setup to the export of the summary. `openings_off` runs every
    /// call of a function value as the bodyless default with the `calls`
    /// guess. Returns the summary, its FnTime record, whether the solve
    /// crossed the facts bound, its wall time and its facts at the
    /// crossing (0 when it did not cross).
    fn solve_once(
        &mut self,
        f: u32,
        rounds: usize,
        openings_off: bool,
    ) -> (Summary<W>, super::FnTime, bool, u64, usize, bool) {
        // one clock start for the whole solve; the parts are boundaries on
        // it, so the clock reads stay inside the parts that follow them and
        // the parts tile the wall time of the function solve
        let t0 = std::time::Instant::now();
        let at = self.at(f);
        let Solver {
            prog,
            cat,
            limits,
            summaries,
            open_signatures,
            others,
            arena,
            stats,
            progress,
            times,
            trace,
            places,
            setup,
            bound_state,
            ..
        } = self;
        let others = others.as_deref();
        let callees = Callees {
            summaries,
            open: open_signatures,
            others,
        };
        let (setup, seeds, carried) = match others {
            Some(o) => o.known_before(),
            None => (&*setup, places.seeds.as_slice(), &places.carried),
        };
        // the derivations of this solve are built in an arena of this solve;
        // at the export only what the kept rows and members reach is copied
        // into the long-lived arena, with the ids mapped — the derivations
        // of rounds that were replaced, of facts that did not reach a
        // summary, and of arrivals that changed nothing do not stay
        let mut scratch = Arena::default();
        let long_arena: &Arena = arena;
        let mut l = Local::new(
            prog,
            cat,
            limits,
            callees,
            &mut scratch,
            long_arena,
            stats,
            progress,
            trace,
            f,
        );
        l.openings_off = openings_off;
        l.inline = &setup.inline_fields;
        l.shared = Some(&setup.shared_writes);
        l.place_seeds = &seeds[f as usize];
        l.all_seeds = seeds;
        l.structs = &setup.structs;
        l.reported_classes = &setup.reported_classes;
        l.signatures = l.limits.exact_signatures.then_some(&setup.signatures);
        l.function_types = setup.function_types.as_ref();
        let size = static_size(l.func) + l.place_seeds.len() as u64;
        l.bound = facts_bound(l.limits, size, 0);
        l.open_node_budget += 64 * l.place_seeds.len() as u64;
        l.of_a_big_table = of_a_big_table(l.place_seeds);
        if l.limits.overwrites {
            l.find_overwrites(&setup.renewed);
        }
        if l.limits.checked_places {
            l.find_checked(&setup.renewed, &setup.library_writes);
        }
        l.asked = &places.asked[at];
        l.callers_know = carried;
        let state_ns = t0.elapsed().as_nanos() as u64;
        l.setup();
        let rows = l.insts.iter().map(|i| i.rows.rows.len() as u64).sum();
        l.bound = facts_bound(l.limits, size, rows);
        l.nodes_made0 = l.nodes_made;
        l.fn_static_nodes = l.nodes;
        let last_step = 2 + super::COARSE_STEPS.len();
        let free = prog.funcs[f as usize].language.free_arguments;
        let left = self.work_left.filter(|_| !free);
        let most = match free {
            true => limits.work_per_solve,
            // one function may need no more than functions that call each other
            false if self.coarse_steps => self.work_of_one.unwrap_or(limits.work_per_group),
            false => 0,
        };
        if let Some(left) = left {
            l.work_bound = left;
        } else if most > 0 && (bound_state[at] as usize) < last_step {
            l.work_bound = most;
        }
        let setup_ns = t0.elapsed().as_nanos() as u64;
        l.run();
        let over_work = l.work > l.work_bound;
        self.work_done += l.work;
        self.work_left = self.work_left.map(|left| left.saturating_sub(l.work));
        self.is_stopped = over_work && left.is_some();
        let applies = l.stats.local_applies - l.stats0.1;
        let composed = l.work - applies;
        let work_ns = t0.elapsed().as_nanos() as u64;
        let crossed = l.bound_hit;
        let memory_hit = l.memory_hit;
        let facts_crossing = if crossed { l.facts.len() } else { 0 };
        if crossed {
            // the census reads the facts of the stopped solve before they
            // are dropped; one entry per crossing, in the stats only
            l.bound_census(if openings_off { 2 } else { 1 });
        }
        let mut ft = l.pre_export();
        ft.setup_state_ns = state_ns;
        ft.over_work = over_work;
        ft.setup_ns = setup_ns;
        ft.work_ns = work_ns - setup_ns;
        ft.rounds = rounds;
        if memory_hit
            || self.is_stopped
            || (crossed && limits.object_writes)
            || callees.is_missing()
        {
            // The memory stop: the summary is the bodyless default the
            // caller builds from the function alone. The export of the
            // stopped state would walk every fact and copy proof chains
            // that can run deeper than the stack — the crash the guard
            // exists to prevent — and its result is discarded, so there
            // is none: the state is dropped and the run goes on.
            drop(l);
            let wall_ns = t0.elapsed().as_nanos() as u64;
            times.outside_ns.set(times.outside_ns.get() + wall_ns);
            ft.wall_ns = wall_ns;
            ft.rows = 0;
            ft.frames = 0;
            ft.frame_members = 0;
            return (
                Summary {
                    rows: Vec::new(),
                    guards: Vec::new(),
                    never: Vec::new(),
                    reads: Vec::new(),
                    frames: Default::default(),
                },
                ft,
                crossed,
                wall_ns,
                facts_crossing,
                memory_hit,
            );
        }
        let summary = l.export();
        let found = l.find_places(&summary);
        let open_calls = std::mem::take(&mut l.open_signatures);
        // the export time is the last boundary of the sub-parts: the clock
        // reads of the timers stay inside the parts they measure
        ft.export_ns = l.export_total_ns;
        ft.export_rows_ns = l.export_rows_ns;
        ft.export_guards_ns = l.export_guards_ns;
        ft.export_frames_ns = l.export_frames_ns;
        ft.export_copies = l.export_copies;

        let b_export = t0.elapsed().as_nanos() as u64;
        // the drop of the per-function state is not setup, work loop or
        // export; it goes to the time outside the function solves
        drop(l);
        if let Some(of) = open_signatures.get_mut(at) {
            *of = open_calls;
        }
        let summary = {
            let mut map = std::collections::BTreeMap::new();
            let mut summary = summary;
            for r in &mut summary.rows {
                for g in &mut r.groups {
                    g.proof = arena.copy_chain(&scratch, g.proof, &mut map);
                    if g.via != DerivId::NONE {
                        g.via = arena.copy_chain(&scratch, g.via, &mut map);
                    }
                }
            }
            // The runs that share their groups go on to share them. The old
            // groups stay until the end, so that an address names one of them.
            let mut moved: HashMap<*const Group<W>, [Arc<[Group<W>]>; 2], Fast> =
                HashMap::default();
            for run in summary.frames.values_mut().flat_map(|f| &mut f.runs) {
                let [_, new] = moved.entry(run.groups.as_ptr()).or_insert_with(|| {
                    let mut copy = |id| arena.copy_chain(&scratch, id, &mut map);
                    let groups = run.groups.iter();
                    let new = groups
                        .map(|g| Group {
                            proof: copy(g.proof),
                            via: copy(g.via),
                            ..g.clone()
                        })
                        .collect();
                    [Arc::clone(&run.groups), new]
                });
                run.groups = Arc::clone(new);
            }
            summary
        };
        let wall_ns = t0.elapsed().as_nanos() as u64;
        times
            .outside_ns
            .set(times.outside_ns.get() + (wall_ns - b_export));
        ft.wall_ns = wall_ns;
        ft.rows = summary.rows.len();
        ft.frames = summary.frames.len();
        ft.frame_members = summary.frames.values().map(|f| f.size()).sum();
        if wall_ns > SLOW_SOLVE_NS {
            let ms = |ns: u64| ns / 1_000_000;
            say!(
                "flow: slow solve of {}: {} ms (state {}, setup {}, work {}, export {}, copy {}), rows {}, frame members {}, applies {}, composed {}",
                prog.funcs[f as usize].name,
                ms(wall_ns),
                ms(state_ns),
                ms(setup_ns - state_ns),
                ms(work_ns - setup_ns),
                ms(b_export - work_ns),
                ms(wall_ns - b_export),
                ft.rows,
                ft.frame_members,
                applies,
                composed,
            );
        }
        self.places_done(f, found);
        (summary, ft, crossed, wall_ns, facts_crossing, memory_hit)
    }

    /// The summary of a function whose without-openings solve also crossed
    /// the facts bound: the bodyless default of the function — the rows
    /// the typed default gives at a call of it, with the `SolveBound` guess
    /// on every row — and the frames of the crossing solve, whose member
    /// groups carry the guess too, so an internal finding names the bound
    /// instead of dropping silently. The guess kind is `SolveBound`, not
    /// `Untyped`: `Untyped` says the callee has no types (a claim about the
    /// input), the bound guess says the solve stopped (a claim about the
    /// analysis); a `--drop-guess solve-bound` can score without it.
    /// The sink sites of a function that the facts bound defaulted. The
    /// frames of the stopped solve depend on the work order up to the
    /// stop, so a defaulted function keeps none of them; each sink site
    /// (file:line, callee, class) the stopped solve held is stated in the
    /// stats, so the loss of the internal findings is visible.
    fn record_sinks_unsolved(&mut self, f: u32) {
        let func = &self.prog.funcs[f as usize];
        let file = func.file.clone();
        let mut sink_sites: Vec<String> = Vec::new();
        for (si, site) in func.sites.iter().enumerate() {
            for c in &site.candidates {
                let name = self.prog.callee_name(c.callee).to_string();
                let names =
                    super::row_names(self.prog, self.cat, self.prog.site_gid(f, si as u32), &name);
                let mut classes: BTreeSet<&str> = BTreeSet::new();
                for i in self.cat.sinks_named(&names) {
                    classes.insert(self.cat.sinks[i as usize].class.as_str());
                    // the row's family: the sinks_of classes fire the same
                    // row (the solve carries it once)
                    for (cl, _) in &self.cat.sinks[i as usize].family {
                        classes.insert(cl.as_str());
                    }
                }
                if classes.is_empty() {
                    continue;
                }
                let line = func.flow.sites.get(si).map_or(0, |s| s.line);
                let class = classes.into_iter().collect::<Vec<_>>().join(",");
                sink_sites.push(format!("{file}:{line} {name} class {class}"));
                break;
            }
        }
        self.stats.sinks_unsolved_by_bound.append(&mut sink_sites);
    }

    fn bound_default_summary(&mut self, f: u32) -> Summary<W> {
        let cid = self.prog.callee_id(crate::ir::Callee::Func(f));
        let all = self.cat.all_kinds();
        let func = &self.prog.funcs[f as usize];
        let has_recv = func
            .flow
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::NodeReceiver);
        // the positions of a call of this function: the receiver first when
        // there is one, then the parameters, each with the class of its node
        let mut positions: Vec<(Port, TypeClass)> = Vec::new();
        if has_recv {
            let c = func
                .flow
                .nodes
                .iter()
                .find(|n| n.kind() == NodeKind::NodeReceiver)
                .map(|n| n.type_class())
                .unwrap_or(TypeClass::TypeOpaque);
            positions.push((Port::Receiver, c));
        }
        let mut params: Vec<(u32, TypeClass)> = func
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeParam)
            .map(|n| (n.index, n.type_class()))
            .collect();
        params.sort();
        positions.extend(params.iter().map(|(i, c)| (Port::Param(*i), *c)));
        let rets: Vec<(u32, TypeClass)> = func
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeReturn)
            .map(|n| (n.index, n.type_class()))
            .collect();
        // the typed default, gated by the same rule as `model_rows`, with
        // the bound guess on top
        let mut rows = Vec::new();
        for (pi, pc) in &positions {
            for (j, rc) in &rets {
                let typed = *pc != TypeClass::TypeOpaque && *rc != TypeClass::TypeOpaque;
                if !default_passes(*pc, *rc, self.limits.wrapped_errors) {
                    continue;
                }
                let mut w = W::guess(Guess::Leaf {
                    callee: cid,
                    i: param_index(has_recv, pi),
                    j: *j,
                });
                if !typed {
                    w = w.times(&W::guess(Guess::Untyped(cid)));
                }
                w = w.times(&W::guess(Guess::SolveBound(cid)));
                let proof = self.arena.alloc(
                    How::Default {
                        callee: cid,
                        i: param_index(has_recv, pi),
                        j: *j,
                    },
                    DerivId::NONE,
                );
                let g = Group {
                    mask: all,
                    w,
                    proof,
                    via: DerivId::NONE,
                };
                rows.push(Row::new(
                    *pi,
                    Path::DEEP,
                    Port::Return(*j),
                    Path::EMPTY,
                    false,
                    vec![g],
                ));
            }
        }
        // the leaf_out part: writes into the receiver or a pointer argument
        let classes: Vec<TypeClass> = positions.iter().map(|(_, c)| *c).collect();
        for (a, t) in leaf_out_pairs(has_recv, &classes) {
            let mut w = W::guess(Guess::LeafOut {
                callee: cid,
                arg: a,
                target: t,
            });
            w = w.times(&W::guess(Guess::SolveBound(cid)));
            let proof = self.arena.alloc(
                How::DefaultOut {
                    callee: cid,
                    arg: a,
                    target: t,
                },
                DerivId::NONE,
            );
            let g = Group {
                mask: all,
                w,
                proof,
                via: DerivId::NONE,
            };
            rows.push(Row::new(
                Port::at_position(has_recv, a),
                Path::DEEP,
                Port::out_at_position(has_recv, t),
                Path::EMPTY,
                false,
                vec![g],
            ));
        }
        // The defaulted function keeps no frames: the frames of the
        // stopped solve depended on the work order up to the stop, and
        // the sink sites it held are stated in `sinks_unsolved_by_bound`.
        Summary {
            rows,
            guards: Vec::new(),
            never: Vec::new(),
            reads: Vec::new(),
            frames: Default::default(),
        }
    }
}

/// The argument position of a summary in port: the receiver is position 0
/// when there is one, a `Param(i)` position is `i + 1`.
fn param_index(has_recv: bool, p: &Port) -> u32 {
    match p {
        Port::Receiver => 0,
        Port::Param(i) => *i + has_recv as u32,
        _ => 0,
    }
}

fn is_data(c: TypeClass) -> bool {
    matches!(
        c,
        TypeClass::TypeString
            | TypeClass::TypeBytes
            | TypeClass::TypeStruct
            | TypeClass::TypeStructPointer
            | TypeClass::TypeCollection
            | TypeClass::TypeMap
            | TypeClass::TypeInterface
            | TypeClass::TypeOpaque
            | TypeClass::TypeFunction
            | TypeClass::TypePointer
    )
}

fn holds_taint(c: TypeClass) -> bool {
    !matches!(
        c,
        TypeClass::TypeNumber | TypeClass::TypeBool | TypeClass::TypeContext | TypeClass::TypeError
    )
}

/// The default of a call without a body and without a row: can the argument
/// reach the result? An error comes out of a function wrapped or converted
/// (`wrapped_errors`). A value of another class does not reach an error: most
/// errors say what failed and not with which data.
fn default_passes(arg: TypeClass, result: TypeClass, wrapped_errors: bool) -> bool {
    if arg == TypeClass::TypeOpaque || result == TypeClass::TypeOpaque {
        return arg != TypeClass::TypeContext && holds_taint(result);
    }
    let data = is_data(result) && holds_taint(result);
    if arg == TypeClass::TypeError {
        return wrapped_errors && (data || result == TypeClass::TypeError);
    }
    data && is_data(arg) && arg != TypeClass::TypeFunction
}

fn reference_like(c: TypeClass) -> bool {
    matches!(
        c,
        TypeClass::TypeStruct
            | TypeClass::TypeStructPointer
            | TypeClass::TypeCollection
            | TypeClass::TypeMap
            | TypeClass::TypePointer
            | TypeClass::TypeInterface
            | TypeClass::TypeOpaque
    )
}

/// The row with the weight `w` on each group.
fn weigh<W: Weight>(mut r: Row<W>, w: &W) -> Row<W> {
    for g in &mut r.groups {
        g.w = g.w.times(w);
    }
    r
}

/// Does the content stay at its path?
fn same_path<W: Weight>(r: &Row<W>) -> bool {
    r.keeps && r.in_path.whole() == r.out_path
}

/// Does the row say that an argument holds after the call what it held
/// before?
fn same_place<W: Weight>(r: &Row<W>) -> bool {
    same_path(r)
        && match (r.in_port, r.out_port) {
            (Port::Param(i), Port::ArgOut(k)) => i == k,
            (Port::Receiver, Port::ReceiverOut) => true,
            _ => false,
        }
}

/// The pairs of `flow.same` (by index) that do not hold one object at all
/// times. The frontend states the pair for each copy of a pointer.
///
/// One constant node stands for every nil of its type, and it holds no
/// object. A variable that gets a pointer from two places holds one of two
/// objects: a read sees both, and a write through the variable goes to both
/// (`object_steps`), but the two are not one object. In a loop that goes from
/// an object to the next one (`x = x.next`) the variable and the next object
/// stay one, or the path to the place of a write would grow with each turn.
fn objects_apart(func: &Func) -> BTreeSet<usize> {
    let flow = &func.flow;
    let mut out = BTreeSet::new();
    if flow.same.is_empty() {
        return out;
    }
    let is_const = |n: u32| flow.nodes[n as usize].kind() == NodeKind::NodeConst;
    let pairs: BTreeSet<(u32, u32)> = flow
        .same
        .iter()
        .map(|s| (s.a.min(s.b), s.a.max(s.b)))
        .collect();
    let mut into: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for st in flow
        .steps
        .iter()
        .filter(|st| st.op() == Op::Copy && !is_const(st.from))
    {
        if pairs.contains(&(st.from.min(st.to), st.from.max(st.to))) {
            into.entry(st.to).or_default().insert(st.from);
        }
    }
    into.retain(|_, from| from.len() > 1);
    // the values that come out of a value: with `true` where a load or a call
    // is on the way
    let mut next: BTreeMap<u32, Vec<(u32, bool)>> = BTreeMap::new();
    if !into.is_empty() {
        for st in &flow.steps {
            match st.op() {
                Op::Copy | Op::Derive => next.entry(st.from).or_default().push((st.to, false)),
                Op::Load => next.entry(st.from).or_default().push((st.to, true)),
                _ => {}
            }
        }
        for site in &flow.sites {
            for a in &site.args {
                next.entry(*a)
                    .or_default()
                    .extend(site.results.iter().map(|r| (*r, true)));
            }
        }
    }
    let goes_on = |start: u32| -> BTreeSet<u32> {
        let mut seen = BTreeSet::from([(start, false)]);
        let mut todo = vec![(start, false)];
        while let Some((n, far)) = todo.pop() {
            for (to, step) in next.get(&n).into_iter().flatten() {
                if seen.insert((*to, far || *step)) {
                    todo.push((*to, far || *step));
                }
            }
        }
        seen.into_iter()
            .filter(|(_, far)| *far)
            .map(|(n, _)| n)
            .collect()
    };
    let mut chains: BTreeMap<u32, BTreeSet<u32>> = BTreeMap::new();
    for (i, s) in flow.same.iter().enumerate() {
        let mut apart = is_const(s.a) || is_const(s.b);
        for (from, to) in [(s.a, s.b), (s.b, s.a)] {
            if into.get(&to).is_some_and(|f| f.contains(&from)) {
                apart |= !chains
                    .entry(to)
                    .or_insert_with(|| goes_on(to))
                    .contains(&from);
            }
        }
        if apart {
            out.insert(i);
        }
    }
    out
}

/// The concrete type that each node of a function holds: an index into
/// the type table (0 = not known) and the class of the value that holds
/// it (`TypeOpaque` = not known). Its own type and class when the frontend
/// knows them and the type is not an interface, else the type of every
/// copy into it when all of them agree. The class travels with the type
/// under its own agreement: the type table keeps one name for a value and
/// a pointer (`T` and `*T` share it, the loader drops the star), and the
/// method set of the value — the thing that reads a name like
/// `(*T).method` — depends on which of the two it is. Copies that agree on
/// the type but not on the class give the type without a class.
pub(crate) fn concrete_types_of(flow: &crate::proto::FlowFunction) -> Vec<(u32, TypeClass)> {
    let mut concrete = vec![(0u32, TypeClass::TypeOpaque); flow.nodes.len()];
    for (i, n) in flow.nodes.iter().enumerate() {
        if n.type_class() != TypeClass::TypeInterface && n.r#type != 0 {
            concrete[i] = (n.r#type, n.type_class());
        }
    }
    loop {
        let mut changed = false;
        let mut seen: BTreeMap<u32, (Option<u32>, Option<TypeClass>)> = BTreeMap::new();
        for st in &flow.steps {
            if st.op() != Op::Copy {
                continue;
            }
            let to = st.to;
            if flow.nodes[to as usize].type_class() != TypeClass::TypeInterface {
                continue;
            }
            let t = concrete[st.from as usize];
            let e = seen.entry(to).or_insert((Some(t.0), Some(t.1)));
            if e.0 != Some(t.0) {
                e.0 = None;
            }
            if e.1 != Some(t.1) {
                e.1 = None;
            }
        }
        for (to, (ty, class)) in seen {
            if let Some(ty) = ty {
                if ty != 0 && concrete[to as usize].0 == 0 {
                    concrete[to as usize] = (ty, class.unwrap_or(TypeClass::TypeOpaque));
                    changed = true;
                }
            }
        }
        if !changed {
            break;
        }
    }
    concrete
}

/// The writes that the wider typed default assumes for a call without a body
/// and without a catalog row: pairs `(argument position, target position)`.
/// An argument of a typed data class (not a context, an error or a function
/// value) is written into the receiver when the receiver is a pointer or
/// reference class, and into another argument that is a pointer to data.
/// Positions are those of the site; the receiver is position 0 when there is one.
pub fn leaf_out_pairs(has_receiver: bool, classes: &[TypeClass]) -> Vec<(u32, u32)> {
    let source =
        |c: TypeClass| is_data(c) && !matches!(c, TypeClass::TypeOpaque | TypeClass::TypeFunction);
    let receiver_target = |c: TypeClass| {
        matches!(
            c,
            TypeClass::TypePointer
                | TypeClass::TypeStructPointer
                | TypeClass::TypeCollection
                | TypeClass::TypeMap
                | TypeClass::TypeInterface
        )
    };
    let pointer_target =
        |c: TypeClass| matches!(c, TypeClass::TypePointer | TypeClass::TypeStructPointer);
    let mut out = Vec::new();
    for (a, ac) in classes.iter().enumerate() {
        if !source(*ac) {
            continue;
        }
        for (t, tc) in classes.iter().enumerate() {
            if t == a {
                continue;
            }
            let ok = if has_receiver && t == 0 {
                receiver_target(*tc)
            } else {
                pointer_target(*tc)
            };
            if ok {
                out.push((a as u32, t as u32));
            }
        }
    }
    out
}

impl<'a, W: Weight> Local<'a, W> {
    /// The fact census of this solve at a crossing of the facts bound: a
    /// read-only walk over the facts the solve held when it stopped, into
    /// the stats (`bound_census`). Diagnostic only; it changes no result.
    fn bound_census(&mut self, crossing: u32) {
        let fps = self.limits.facts_per_static.max(1);
        let static_size = self.bound / fps;
        // (node, path) -> facts, over the facts whose output port is a node
        // (the node the taint has reached, at that path); and the paths of
        // every fact (input and output side)
        let mut per_pair: std::collections::BTreeMap<(u32, Path), u64> =
            std::collections::BTreeMap::new();
        let mut nodes_facts: std::collections::BTreeMap<u32, u64> =
            std::collections::BTreeMap::new();
        let mut nodes_paths: std::collections::BTreeMap<u32, BTreeSet<Path>> =
            std::collections::BTreeMap::new();
        let mut path_len: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();
        let mut path_content: std::collections::BTreeMap<String, u64> =
            std::collections::BTreeMap::new();
        let mut roots: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
        let mut facts_on_ports = 0u64;
        let mut sets_hist: std::collections::BTreeMap<u64, u64> = std::collections::BTreeMap::new();
        let mut atoms: std::collections::BTreeMap<String, u64> = std::collections::BTreeMap::new();
        for row in self.facts.in_order() {
            let key = &row.key();
            if let Port::Node(n) = key.out_port {
                *per_pair.entry((n, key.out_path)).or_insert(0) += 1;
                *nodes_facts.entry(n).or_insert(0) += 1;
                nodes_paths.entry(n).or_default().insert(key.out_path);
            } else {
                facts_on_ports += 1;
            }
            for p in [key.in_path, key.out_path] {
                let len = if p.rest() {
                    "widened".to_string()
                } else {
                    p.len().to_string()
                };
                *path_len.entry(len).or_insert(0) += 1;
                for c in p.items() {
                    *path_content.entry(content_kind_name(c.kind())).or_insert(0) += 1;
                }
            }
            *roots.entry(self.port_root(&key.in_port)).or_insert(0) += 1;
            // the guess sets of the fact: the largest group weight decides
            let mut max_sets = 0usize;
            for g in &row.groups {
                max_sets = max_sets.max(g.w.sets_count());
                for set in g.w.all_sets() {
                    for a in set {
                        *atoms.entry(self.guess_atom(&a)).or_insert(0) += 1;
                    }
                }
            }
            *sets_hist.entry(log2_bucket(max_sets as u64)).or_insert(0) += 1;
        }
        let mut facts_per_node_path = vec![0u64; 8];
        let last_bucket = facts_per_node_path.len() - 1;
        for facts in per_pair.values() {
            let b = (log2_bucket(*facts) as usize).min(last_bucket);
            facts_per_node_path[b] += 1;
        }
        let mut top_nodes: Vec<BoundCensusNode> = nodes_facts
            .iter()
            .map(|(&n, &facts)| {
                let nd = self.func.flow.nodes.get(n as usize);
                BoundCensusNode {
                    node: n,
                    kind: nd
                        .map(|nd| format!("{:?}", nd.kind()))
                        .unwrap_or_else(|| "made".to_string()),
                    type_class: nd
                        .map(|nd| {
                            let t = self
                                .prog
                                .types
                                .get(nd.r#type as usize)
                                .cloned()
                                .unwrap_or_default();
                            format!("{:?}:{}", nd.type_class(), t)
                        })
                        .unwrap_or_default(),
                    line: nd.map(|nd| nd.line).unwrap_or(0),
                    col: nd.map(|nd| nd.col).unwrap_or(0),
                    facts,
                    paths: nodes_paths.get(&n).map_or(0, |s| s.len()) as u64,
                }
            })
            .collect();
        top_nodes.sort_by(|a, b| b.facts.cmp(&a.facts).then(a.node.cmp(&b.node)));
        top_nodes.truncate(20);
        let mut top_roots: Vec<(String, u64)> = roots.into_iter().collect();
        top_roots.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        top_roots.truncate(20);
        let mut top_guess_atoms: Vec<(String, u64)> = atoms.into_iter().collect();
        top_guess_atoms.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        top_guess_atoms.truncate(20);
        let distinct_guess_atoms = top_guess_atoms.len() as u64;
        let entry = BoundCensus {
            function: self.func.name.clone(),
            file: self.func.file.clone(),
            line: self.func.line,
            crossing,
            static_size,
            facts: self.facts.len() as u64,
            distinct_node_paths: per_pair.len() as u64,
            distinct_nodes: nodes_facts.len() as u64,
            facts_per_node_path,
            facts_on_ports,
            top_nodes,
            path_length: path_len,
            path_content,
            top_roots,
            guess_sets_per_fact: hist_to_vec(sets_hist),
            top_guess_atoms,
            distinct_guess_atoms,
            widened_pairs: self.pair_widened.len() as u64,
            node_collapses: self.stats.paths_per_node - self.stats0.3,
            row_caps: self.stats.rows_per_function - self.stats0.4,
        };
        say!(
            "flow: bound census of {} (crossing {}): {} facts, {} distinct (node,path) pairs, top root {}",
            entry.function,
            entry.crossing,
            entry.facts,
            entry.distinct_node_paths,
            entry
                .top_roots
                .first()
                .map_or("none".to_string(), |r| format!("{} ({})", r.0, r.1)),
        );
        self.stats.bound_census.push(entry);
    }

    /// The census name of the origin of an input port: which kind of thing
    /// the fact came from.
    fn port_root(&self, p: &Port) -> String {
        match p {
            Port::Param(i) if *i >= self.func.ndecl => {
                format!("capture {}", i - self.func.ndecl)
            }
            Port::Param(i) => format!("param {i}"),
            Port::Receiver => "receiver".to_string(),
            Port::Src(..) => "source".to_string(),
            Port::Global(g) => format!("global {g}"),
            Port::FuncRef(g) => {
                format!(
                    "function value {}",
                    self.prog.callee_name(self.prog.callee_from_id(*g))
                )
            }
            Port::Fn(..) => "opening".to_string(),
            Port::Node(n) => match self.func.flow.nodes.get(*n as usize) {
                Some(nd) if nd.kind() == NodeKind::NodeResult => {
                    format!("site {} result", nd.site)
                }
                Some(nd) if nd.kind() == NodeKind::NodeParam && nd.index < self.func.ndecl => {
                    format!("param {}", nd.index)
                }
                Some(nd) => format!("node {n} {:?}", nd.kind()),
                None => format!("made node {n}"),
            },
            other => format!("{other:?}"),
        }
    }

    /// The compact census name of one guess atom.
    fn guess_atom(&self, g: &Guess) -> String {
        match g {
            Guess::Leaf { callee, i, j } => {
                format!("assumed:{}:{i}->{j}", cname(self.prog, *callee))
            }
            Guess::LeafOut {
                callee,
                arg,
                target,
            } => format!("leaf_out:{}:{arg}->{}", cname(self.prog, *callee), target),
            Guess::Disp { site, target } => {
                format!("dispatch:{site}:{}", cname(self.prog, *target))
            }
            Guess::Type { ty, .. } => format!("dispatch:{}", self.prog.types[*ty as usize]),
            Guess::Types => "dispatch:many types".to_string(),
            Guess::RemoteResult { callee, i, j } => {
                format!("remote:{}:{i}->{j}", cname(self.prog, *callee))
            }
            Guess::CallbackResult { callee } => {
                format!("callback:{}", cname(self.prog, *callee))
            }
            Guess::Object { func, step } => {
                format!("object:{}:{step}", self.prog.funcs[*func as usize].name)
            }
            Guess::ObjectOfCall { site } => format!("object-of-call:{site}"),
            Guess::OneOf { func } => format!("one-of:{}", self.prog.funcs[*func as usize].name),
            Guess::SameCallback { func } => {
                format!("same-callback:{}", self.prog.funcs[*func as usize].name)
            }
            Guess::Widened => "widened".to_string(),
            Guess::Untyped(c) => format!("untyped:{}", cname(self.prog, *c)),
            Guess::Calls { callee, arg } => {
                format!("calls:{}:{arg}", cname(self.prog, *callee))
            }
            Guess::SolveBound(c) => format!("solve-bound:{c}"),
            Guess::Many(bits) => format!("many:{}", super::many_names(*bits).join(",")),
        }
    }

    fn new(
        prog: &'a Program,
        cat: &'a Catalog,
        limits: &'a Limits,
        callees: Callees<'a, W>,
        arena: &'a mut Arena,
        long_arena: &'a Arena,
        stats: &'a mut Stats,
        progress: &'a mut Option<Progress>,
        trace: &'a mut Option<crate::trace::Trace>,
        fid: u32,
    ) -> Local<'a, W> {
        let func = &prog.funcs[fid as usize];
        let n = func.flow.nodes.len();
        let has_recv = func
            .flow
            .nodes
            .iter()
            .any(|nd| nd.kind() == NodeKind::NodeReceiver);
        let stats0 = (
            stats.local_facts,
            stats.local_applies,
            stats.path_cuts,
            stats.paths_per_node,
            stats.rows_per_function,
        );
        Local {
            prog,
            cat,
            limits,
            callees,
            arena,
            long_arena,
            stats,
            progress,
            trace,
            fid,
            func,
            has_recv,
            callee_proof_maps: BTreeMap::new(),
            all: cat.all_kinds(),
            rep: (0..n as u32).collect(),
            nodes: n as u32,
            facts: Facts(Default::default()),
            written: Default::default(),
            waits: Default::default(),
            waits_written: Default::default(),
            cur_write: Write::default(),
            overwrites: Overwrites::default(),
            checked: Checked::default(),
            called: HashMap::default(),
            data: Since::ANY,
            since: Default::default(),
            since_changes: 0,
            left_out: Default::default(),
            now: Since::ANY,
            objects: Objects::default(),
            frames: BTreeMap::new(),
            at: vec![Vec::new(); n],
            cons_at: vec![Vec::new(); n],
            cons: Vec::new(),
            insts: Vec::new(),
            heap: BinaryHeap::new(),
            seq: 0,
            heap_pushes: 0,
            stats0,
            callee_rows: 0,
            callee_rows_read: 0,
            max_callee_rows: 0,
            max_callee: 0,
            setup_nodes_ns: 0,
            setup_steps_ns: 0,
            setup_sites_ns: 0,
            setup_catalog_ns: 0,
            setup_callee_rows_ns: 0,
            export_rows_ns: 0,
            export_guards_ns: 0,
            export_frames_ns: 0,
            export_total_ns: 0,
            export_copies: 0,
            derivs0: crate::probe::count_of(crate::probe::Event::DerivAlloc),
            pattern0: (
                crate::catalog::pattern_tests(),
                crate::catalog::pattern_hits(),
            ),
            generic0: crate::catalog::generic_hits(),
            once: BTreeSet::new(),
            carried: BTreeMap::new(),
            openings: BTreeSet::new(),
            opened: BTreeMap::new(),
            opened_for: BTreeSet::new(),
            nodes_made: 0,
            nodes_made0: 0,
            open_stopped: false,
            open_ports: BTreeSet::new(),
            open_port_info: BTreeMap::new(),
            open_calls: BTreeMap::new(),
            open_node_budget: {
                // The static size of the function: its nodes, its call
                // sites and the function values that occur in it (its
                // FuncRef nodes and the callees of its sites). Each opening
                // copies at most the static parts of the opened function
                // (its captures, its open ports, its results), so the made
                // nodes stay inside a constant multiple of the static
                // size. The last guard fires far above it.
                let values = func
                    .flow
                    .nodes
                    .iter()
                    .filter(|x| x.kind() == NodeKind::NodeFuncRef)
                    .count()
                    + func.sites.iter().map(|s| s.candidates.len()).sum::<usize>();
                64 * (n + func.flow.sites.len() + values) as u64 + 4096
            },
            pair_widened: Default::default(),
            pair_exact: BTreeMap::new(),
            exact_counts: BTreeSet::new(),
            pair_base: BTreeMap::new(),
            base_counts: BTreeSet::new(),
            pair_depth: BTreeMap::new(),
            pair_wide: BTreeMap::new(),
            sink_rows: Default::default(),
            pair_overflowed: BTreeSet::new(),
            evicted: Default::default(),
            node_paths: BTreeMap::new(),
            node_functions: BTreeMap::new(),
            node_collapsed: BTreeSet::new(),
            node_depth: BTreeMap::new(),
            node_wide: BTreeMap::new(),
            arg_reps: None,
            roles: BTreeMap::new(),
            place_seeds: &[],
            all_seeds: &[],
            runs_in: BTreeMap::new(),
            of_a_big_table: BTreeSet::new(),
            asked: &NOTHING_ASKED,
            callers_know: &NO_PLACES,
            function_puts: BTreeMap::new(),
            function_objects: BTreeMap::new(),
            inline: &[],
            structs: &NO_STRUCTS,
            reported_classes: &NO_CLASSES,
            signatures: None,
            function_types: None,
            open_signatures: OpenSignatures::new(),
            open_pairs: HashSet::default(),
            widened_guess: W::guess(Guess::Widened),
            held: None,
            captured: BTreeMap::new(),
            object_of: Vec::new(),
            shared: None,
            renewed: &[],
            concrete: vec![0; n],
            can_be_text: Default::default(),
            copy_origins: None,
            value_classes: None,
            stamps: Vec::new(),
            last_call: Default::default(),
            fn_openings: 0,
            fn_openings_reused: 0,
            fn_instances: 0,
            fn_defaulted: 0,
            fn_drops: 0,
            fn_static_nodes: 0,
            bound: facts_bound(limits, static_size(func), 0),
            bound_hit: false,
            work: 0,
            work_bound: u64::MAX,
            memory_hit: false,
            openings_off: false,
        }
    }

    // ---- nodes ----

    fn find(&mut self, x: u32) -> u32 {
        let mut r = x;
        while self.rep[r as usize] != r {
            r = self.rep[r as usize];
        }
        let mut c = x;
        while self.rep[c as usize] != r {
            let next = self.rep[c as usize];
            self.rep[c as usize] = r;
            c = next;
        }
        r
    }

    fn new_node(&mut self) -> u32 {
        let id = self.nodes;
        self.nodes += 1;
        self.nodes_made += 1;
        self.rep.push(id);
        self.at.push(Vec::new());
        self.cons_at.push(Vec::new());
        self.concrete.push(0);
        id
    }

    fn class_of(&self, node: u32) -> TypeClass {
        match self.func.flow.nodes.get(node as usize) {
            Some(n) => n.type_class(),
            None => TypeClass::TypeOpaque,
        }
    }

    /// The barrier stamp of the node `n`: the barrier labels of the values
    /// the node holds, when any of them is in a sink class's barrier list.
    /// Beside it, the text-free mark: a value whose node's declared type
    /// can hold no text carries `text_free` and its type name from here on,
    /// whatever the class lists say — it is a mark on the finding (a
    /// profile picks it), and the classes that list `text_free` cut it.
    /// Does the access path `path` go only through parts that a declared
    /// type describes: real fields, elements, map keys and values (and the
    /// deref that reaches the pointee of a pointer type)? A path that ends
    /// in something unknown, or passes a named keyed content (the
    /// frontend's map value at a constant key `MapValueAt`, or the
    /// catalog's named part `Part`), is not described: the type says what
    /// the whole value holds, not what one key of it or a named part of it
    /// holds, so a type stamp on such a fact would claim a part the type
    /// knows nothing about.
    fn path_in_type(&self, path: &crate::algebra::Path) -> bool {
        // the whole value (the empty path, deep or exact) is the value
        // itself: the declared type describes it
        if path.len() == 0 {
            return true;
        }
        !path.rest()
            && path.items().iter().all(|c| {
                matches!(
                    c.kind(),
                    ContentKind::Field
                        | ContentKind::Element
                        | ContentKind::MapValue
                        | ContentKind::MapKey
                        | ContentKind::Deref
                )
            })
    }

    fn node_barrier_stamp(&mut self, node: u32, path: &Path) -> Option<Labels> {
        let type_idx = match self.func.flow.nodes.get(node as usize) {
            Some(n) if n.r#type != 0 => n.r#type,
            _ => self.concrete.get(node as usize).copied().unwrap_or(0),
        };
        let path_ok = self.path_in_type(path);
        let at = 2 * node as usize + path_ok as usize;
        if let Some(Some((of, known))) = self.stamps.get(at) {
            if *of == type_idx {
                return *known;
            }
        }
        let classes = self.value_classes_of(node).to_vec();
        let stamp = self.typed_value_stamp(&classes, type_idx, path_ok);
        let stamp = (!stamp.is_none()).then_some(stamp);
        if self.stamps.len() <= at {
            self.stamps.resize(at + 1, None);
        }
        self.stamps[at] = Some((type_idx, stamp));
        stamp
    }

    /// Safe when the prefix text contains `?` or `#` (the part lands in the
    /// query or the fragment, whatever the exactness), or when the prefix is
    /// exact and is an origin plus a path: scheme `://`, the host, then a
    /// slash. Not safe: the empty prefix, a bare path (`/`, `//`, `/\`), an
    /// origin without a path slash (`https://host` — the part that follows
    /// changes the host), and an origin plus a path that is not exact (a
    /// non-constant part stands before it, so the text before the value is
    /// not known).
    fn safe_prefix(prefix: &str, exact: bool) -> bool {
        if prefix.contains('?') || prefix.contains('#') {
            return true;
        }
        if !exact {
            return false;
        }
        let Some(i) = prefix.find("://") else {
            return false;
        };
        let rest = &prefix[i + 3..];
        match rest.find(['/', '?', '#']) {
            Some(j) => rest.as_bytes()[j] == b'/',
            None => false,
        }
    }

    /// The classes of the values that the node can hold. A node that only
    /// copy steps write is the value that was copied into it (an implicit
    /// conversion to an interface is such a copy), so it takes the classes
    /// of its copy origins instead of its own. A node that a load, a store
    /// or a derivation writes keeps its own class: the node is the value
    /// there. The table is built once per function solve; a copy cycle
    /// keeps the classes it had, so the walk ends.
    fn value_classes_of(&mut self, node: u32) -> &[TypeClass] {
        if self.value_classes.is_none() {
            let n = self.func.flow.nodes.len();
            let mut origins: Vec<Vec<u32>> = vec![Vec::new(); n];
            let mut written = vec![false; n];
            for st in &self.func.flow.steps {
                let to = st.to as usize;
                if to < n {
                    if st.op() == Op::Copy && st.content.is_none() {
                        origins[to].push(st.from);
                    } else {
                        written[to] = true;
                    }
                }
            }
            // a constant says nothing about the other values
            let is_constant =
                |x: &u32| self.func.flow.nodes[*x as usize].kind() == NodeKind::NodeConst;
            for from in &mut origins {
                if !from.iter().all(is_constant) {
                    from.retain(|x| !is_constant(x));
                }
            }
            // a copy-only node starts empty: it holds what was copied into
            // it, not its own (interface) class
            let mut classes: Vec<Vec<TypeClass>> = (0..n)
                .map(|i| {
                    if written[i] || origins[i].is_empty() {
                        vec![self.func.flow.nodes[i].type_class()]
                    } else {
                        Vec::new()
                    }
                })
                .collect();
            // the fixed point: each round moves the classes of the copy
            // origins into their targets; a round that changes nothing ends
            let mut round = 0;
            while round < n + 2 {
                round += 1;
                let mut changed = false;
                for (i, o) in origins.iter().enumerate() {
                    if written[i] || o.is_empty() {
                        continue;
                    }
                    for from in o {
                        let src = classes[*from as usize].clone();
                        for c in &src {
                            if !classes[i].contains(c) {
                                classes[i].push(*c);
                                changed = true;
                            }
                        }
                    }
                }
                if !changed {
                    break;
                }
            }
            self.value_classes = Some(classes);
        }
        self.value_classes
            .as_ref()
            .and_then(|v| v.get(node as usize))
            .map(|v| v.as_slice())
            .unwrap_or(&[])
    }

    // ---- derivations and facts ----

    fn stamp(&mut self, r: Row<W>, how: impl Fn(DerivId) -> How) -> Row<W> {
        let arena = &mut *self.arena;
        r.map_proofs(|proof, via| arena.alloc(how(via), proof))
    }

    fn cost(r: &Row<W>) -> usize {
        r.groups.iter().map(|g| g.w.set_cost()).min().unwrap_or(0)
    }

    fn push(&mut self, w: Work, cost: usize) {
        // A fact that waits already gets its turn with all that it holds then.
        // Without the object writes the order of the work stays as it was.
        let waits = match &w {
            _ if !self.limits.object_writes => None,
            Work::Fact(k) => Some((&mut self.waits, k)),
            Work::Written(k) => Some((&mut self.waits_written, k)),
            Work::Pair(..) => None,
        };
        if let Some((waits, k)) = waits {
            if waits.get(k).is_some_and(|c| *c <= cost) {
                return;
            }
            waits.insert(*k, cost);
        }
        self.heap_pushes += 1;
        self.seq += 1;
        let _t = crate::probe::Timer::begin(crate::probe::Event::HeapPush);
        self.heap.push(Reverse((cost, self.seq, w)));
    }

    /// Mark a row as cut at `port`: the weight gets `Widened`, the proof a
    /// `Cut` step that names the port and the limit that made the cut.
    fn widened(
        &mut self,
        r: Row<W>,
        port: Port,
        kind: CutKind,
        pair: Option<(Port, Port)>,
    ) -> Row<W> {
        let func = self.fid;
        self.stats.widened_functions.insert(func);
        self.stamp_cut(r.times_weight(&self.widened_guess), func, port, kind, pair)
    }

    /// The fair-share victim under the function cap: the pair Q with the
    /// most rows of the map (`pair_exact` for the exact branch,
    /// `pair_base` for the base branch), ties by the pair key order,
    /// when `count(Q) > count(P) + 1`. Q's worst-ranked key (by
    /// `rank_key`, as in the eviction trade) moves to Q's overflow, and
    /// the arrival takes the freed function slot. Each trade strictly
    /// lowers the sum of squares of the pair counts, so the trades
    /// terminate, and the end state is the max-min fair split of the cap
    /// over the pairs: it depends only on each pair's key set, not on
    /// the arrival order. The count index holds the pairs by size,
    /// largest first and ties by the pair key order, so the victim pair
    /// is its first element when that beats `count(P) + 1`, and the
    /// worst-ranked key of the pair is the last element of its ordered
    /// key set: both lookups are O(log n), no pair walk, no key scan.
    fn fair_share_victim(
        &self,
        p: (Port, Port),
        base: bool,
    ) -> (Option<((Port, Port), RowKey)>, u64, u64) {
        let (map, index) = if base {
            (&self.pair_base, &self.base_counts)
        } else {
            (&self.pair_exact, &self.exact_counts)
        };
        let cp = map.get(&p).map_or(0, |v| v.len());
        let Some((Reverse(c), q)) = index.iter().next() else {
            return (None, 1, 0);
        };
        if *c <= cp + 1 {
            return (None, 1, 0);
        }
        let wk = map[q].iter().next_back().map(|rk| rk.0);
        (wk.map(|wk| (*q, wk)), 1, 0)
    }

    /// Insert one exact key into `pair_exact` and keep the count index in
    /// step. Everything that grows `pair_exact` must go through here.
    fn pair_exact_insert(&mut self, pair: (Port, Port), k: RowKey) {
        let inserted = self
            .pair_exact
            .entry(pair)
            .or_default()
            .insert(RankedKey(k));
        if inserted {
            *self
                .stats
                .exact_rows_by_source_port
                .entry(crate::solve::port_kind(pair.0))
                .or_default() += 1;
            let c = self.pair_exact[&pair].len();
            self.exact_counts.insert((Reverse(c), pair));
            if c > 1 {
                self.exact_counts.remove(&(Reverse(c - 1), pair));
            }
        }
    }

    /// Remove one exact key from `pair_exact` and keep the count index in
    /// step.
    fn pair_exact_remove(&mut self, pair: (Port, Port), k: &RowKey) {
        let Some(set) = self.pair_exact.get_mut(&pair) else {
            return;
        };
        let removed = set.remove(&RankedKey(*k));
        let c = set.len();
        if removed {
            self.exact_counts.remove(&(Reverse(c + 1), pair));
            if c > 0 {
                self.exact_counts.insert((Reverse(c), pair));
            }
        }
    }

    /// Insert one base key into `pair_base` and keep the count index in
    /// step.
    fn pair_base_insert(&mut self, pair: (Port, Port), k: RowKey) {
        let inserted = self.pair_base.entry(pair).or_default().insert(RankedKey(k));
        if inserted {
            *self
                .stats
                .base_rows_by_source_port
                .entry(crate::solve::port_kind(pair.0))
                .or_default() += 1;
            let c = self.pair_base[&pair].len();
            self.base_counts.insert((Reverse(c), pair));
            if c > 0 {
                self.base_counts.remove(&(Reverse(c - 1), pair));
            }
        }
    }

    /// Remove one base key from `pair_base` and keep the count index in
    /// step.
    fn pair_base_remove(&mut self, pair: (Port, Port), k: &RowKey) {
        let Some(set) = self.pair_base.get_mut(&pair) else {
            return;
        };
        let removed = set.remove(&RankedKey(*k));
        let c = set.len();
        if removed {
            self.base_counts.remove(&(Reverse(c + 1), pair));
            if c > 0 {
                self.base_counts.insert((Reverse(c), pair));
            }
        }
    }

    fn stamp_cut(
        &mut self,
        r: Row<W>,
        func: u32,
        port: Port,
        kind: CutKind,
        pair: Option<(Port, Port)>,
    ) -> Row<W> {
        let arena = &mut *self.arena;
        r.map_proofs(|proof, _| {
            arena.alloc(
                How::Cut {
                    func,
                    port,
                    kind,
                    pair,
                },
                proof,
            )
        })
    }

    /// The widened form of an arrival that runs over the node's path
    /// budget: the base collapse keeps the arrival's full path and only
    /// opens below it; a shorter head form cuts one item per step, and
    /// when the widened paths at a depth run over the node budget, every
    /// wide path of the node is re-widened one item shorter (joined) and
    /// later arrivals use the smaller depth. Returns the widened row and
    /// whether it is the base collapse (`k >= plen`).
    fn node_widen(&mut self, n: u32, r: Row<W>) -> Option<(Row<W>, bool)> {
        let plen = r.out_path.len().max(1) as u32;
        // the ladder's floor is the one-item head: a deeper cut (a DEEP
        // output) would cover every sibling path at the node and multiply
        // the compositions below it, so the widening never goes past the
        // base collapse
        let mut k = self
            .node_depth
            .get(&n)
            .copied()
            .unwrap_or(u32::MAX)
            .min(plen)
            .max(1);
        loop {
            let out = if k >= plen {
                // The base collapse keeps the arrival's full path and only
                // opens below it (`with_rest`): the path the flow uses is
                // unchanged, so the fact carries no guess and no cut hop
                // and the widened form never maps one sibling field onto
                // another (a one-item head would cover `props.Y` where the
                // arrival named `props.X`).
                r.out_path.with_rest()
            } else {
                head_k(r.out_path, k as usize)
            };
            let mut cut = Row::new(
                r.in_port,
                r.in_path,
                r.out_port,
                out,
                false,
                r.groups.clone(),
            );
            cut.labels = r.labels;
            if self.drop_fn_value_at_widen(&cut) {
                // The widened form gives the fact an open output path,
                // which a function value cannot be called under; drop it
                // instead of spreading it.
                return None;
            }
            let fresh = !self
                .node_paths
                .get(&n)
                .is_some_and(|p| p.contains(&cut.out_path));
            if fresh
                && k > 1
                && self.node_wide.get(&n).map_or(0, |v| v.len() as u32)
                    >= self.limits.overflow_rows_per_pair as u32
            {
                // the widened paths at this depth do not fit: re-widen the
                // node's widened paths one item shorter, then use the
                // smaller depth from now on
                self.rewiden_node(n, k);
                k -= 1;
                self.node_depth.insert(n, k);
                continue;
            }
            return Some((cut, k >= plen));
        }
    }

    /// Re-widen every widened path of the node from depth `k` to `k-1`:
    /// the stored wide facts drop one leading item of their output path
    /// (joined under the new keys).
    fn rewiden_node(&mut self, n: u32, k: u32) {
        let now = std::mem::replace(&mut self.now, Since::ANY);
        self.data = Since::ANY;
        self.rewiden_node_rows(n, k);
        self.now = now;
    }

    fn rewiden_node_rows(&mut self, n: u32, k: u32) {
        let Some(keys) = self.node_wide.get(&n).cloned() else {
            return;
        };

        let mut new_keys: Vec<RowKey> = Vec::new();
        for key in keys {
            let Some(row) = self.drop_key(&key) else {
                continue;
            };
            let out = head_k(row.out_path, (k as usize - 1).max(1));
            if out == row.out_path {
                // the form does not change (the path already opens below
                // the head): keep the row as it was. Re-inserting it
                // stamped would add a cut hop that cut nothing — the base
                // collapse must stay unmarked. It stays wide for the pair
                // budget: no exact slot, and the pair's base bound keeps
                // counting it (`drop_key` released it).
                self.pair_base_insert((row.in_port, row.out_port), key);
                self.join_insert(row, false);
                if !new_keys.contains(&key) {
                    new_keys.push(key);
                }
                continue;
            }
            let mut cand = Row::new(
                row.in_port,
                row.in_path,
                row.out_port,
                out,
                false,
                row.groups.clone(),
            );
            cand.labels = row.labels;
            if self.drop_fn_value_at_widen(&cand) {
                continue;
            }
            let cand = self.widened(cand, Port::Node(n), CutKind::NodeLimit, None);
            let nk = cand.key();
            if !new_keys.contains(&nk) {
                new_keys.push(nk);
            }
            self.join_insert(cand, false);
        }
        self.node_wide.insert(n, new_keys);
    }

    /// Count one `row limit` stamp under `arm`, for the whole run and
    /// for the (function, pair) site. The first cut of a site records
    /// the sizes and the limits in force, every cut refreshes the last
    /// sizes, so the arm that a real cut came from is read off the
    /// stats, not guessed at.
    fn row_limit_cut(&mut self, arm: RowLimitArm, pair: (Port, Port)) {
        *self
            .stats
            .row_limit_cuts_by_arm
            .entry(arm.label())
            .or_default() += 1;
        let pe = self.pair_exact.get(&pair).map_or(0, |v| v.len() as u64);
        let pb = self.pair_base.get(&pair).map_or(0, |v| v.len() as u64);
        let fc = self.facts.len() as u64;
        let site = self
            .stats
            .row_limit_cut_sites
            .entry((self.fid, pair.0, pair.1))
            .or_default();
        if site.arms.is_empty() {
            site.pair_exact = pe;
            site.pair_base = pb;
            site.facts = fc;
            site.limit_paths_per_pair = self.limits.paths_per_pair as u64;
            site.limit_rows_per_function = self.limits.rows_per_function as u64;
            site.limit_overflow_rows_per_pair = self.limits.overflow_rows_per_pair as u64;
            site.limit_paths_per_node = self.limits.paths_per_node as u64;
        }
        site.last_pair_exact = pe;
        site.last_pair_base = pb;
        site.last_facts = fc;
        *site.arms.entry(arm.label()).or_default() += 1;
    }

    /// Stamp the groups of a frame member with the cut at `port`: the weight
    /// gets the `Widened` guess, each proof a `Cut` step that names the
    /// place. A member made for one input path is reachable with any path
    /// once a limit cut its row, so the finding must carry the guess and the
    /// route the cut hop.
    fn stamp_member_cut(
        &mut self,
        groups: &[Group<W>],
        port: Port,
        kind: CutKind,
    ) -> Arc<[Group<W>]> {
        let func = self.fid;
        self.stats.widened_functions.insert(func);
        let cut = |g: &Group<W>| Group {
            w: g.w.times(&self.widened_guess),
            proof: self.arena.alloc(
                How::Cut {
                    func,
                    port,
                    kind,
                    pair: None,
                },
                g.proof,
            ),
            via: DerivId::NONE,
            mask: g.mask,
        };
        groups.iter().map(cut).collect()
    }

    /// Whether `r` is a function-value fact that a widening would make
    /// dead. A function-value fact resolves a call only when its input and
    /// output paths are empty and it keeps the value (`apply_func_value`);
    /// the widened form can never resolve a call, in this function or in a
    /// caller after the export. The one exception is the cut form — open
    /// input and output paths — delivered at the argument of a call: it
    /// still binds the value to the node and closes a proven open port of
    /// the callee (see `apply_arg`), at the price of the `Widened` guess.
    /// Every other widened form carries nothing, and the widening drops it
    /// instead of spreading it over every node the object reaches. Taint
    /// facts widen as before.
    fn drop_fn_value_at_widen(&mut self, r: &Row<W>) -> bool {
        self.drop_fn_value_at_widen_parts(r.in_port, &r.in_path, r.out_port, &r.out_path)
    }

    /// A fact that says which function sits at an exact path.
    fn is_exact_function(&self, key: &RowKey) -> bool {
        self.limits.exact_callbacks
            && matches!(key.in_port, Port::FuncRef(_))
            && key.in_path.is_itself()
            && !key.out_path.rest()
    }

    /// The same test over the parts of a row that is not built yet: the
    /// widening callers test the shape before they clone the groups.
    fn drop_fn_value_at_widen_parts(
        &mut self,
        in_port: Port,
        in_path: &Path,
        out_port: Port,
        out_path: &Path,
    ) -> bool {
        if !matches!(in_port, Port::FuncRef(_)) {
            return false;
        }
        if in_path.rest() && out_path.rest() {
            if let Port::Node(n) = out_port {
                if self.cut_binds_a_call(n) {
                    return false;
                }
            }
        }
        self.stats.fn_value_facts_dropped_at_widen += 1;
        self.fn_drops += 1;
        true
    }

    /// Whether the cut form of a function value at the node `n` still binds
    /// the value to a call: the node carries the argument constraint of an
    /// instance (`apply_arg`), or it is an argument of a call site of this
    /// function, whose callee's instance will read it (the constraint is
    /// added when the instance is made, so a cut fact that arrived first
    /// must survive to be re-run by it).
    fn cut_binds_a_call(&mut self, n: u32) -> bool {
        if self.cons_at[n as usize]
            .iter()
            .any(|&id| matches!(self.cons[id], Cons::Arg { .. }))
        {
            return true;
        }
        // The representatives of the call arguments, computed once per
        // solve: the unions of the setup (`Same`) fix them, and the path
        // compression of `find` never changes a representative, so the set
        // stays valid for the whole solve. No clone of the parents per
        // check.
        let reps = self.arg_reps.get_or_insert_with(|| {
            self.func
                .flow
                .sites
                .iter()
                .flat_map(|s| s.args.iter().copied())
                .map(|a| {
                    let mut x = a;
                    while self.rep[x as usize] != x {
                        x = self.rep[x as usize];
                    }
                    x
                })
                .collect()
        });
        reps.contains(&n)
    }

    /// Does a stored fact hold all that the row brings? Most rows arrive again
    /// and again. Such an arrival needs no derivation.
    fn held_by(&mut self, r: &Row<W>) -> Option<Known> {
        let Port::Node(n) = r.out_port else {
            return None;
        };
        let (key, pair) = (r.key(), (r.in_port, r.out_port));
        // a second name of an object can be no name here (`note_arrival`)
        if matches!(r.in_port, Port::Return(_)) {
            return None;
        }
        let deep = self.pair_widened.contains(&pair);
        if !deep {
            if let Some(old) = self.facts.get(&key) {
                let labels = old.labels;
                let same = old.dominates_weights(&r.groups)
                    && !r.groups.iter().any(|g| g.w.is_truncated())
                    && {
                        let new = self.labels_at(n, r);
                        labels.join(&new) == labels
                    };
                return same.then_some(Known::By(key));
            }
        }
        // each arrival of a function value is noted, also the one that a limit drops
        if matches!(r.in_port, Port::FuncRef(_)) {
            return None;
        }
        if deep {
            let key = RowKey {
                in_path: Path::DEEP,
                out_path: Path::DEEP,
                keeps: false,
                ..key
            };
            let held = self.cut_holds(&key, r);
            self.stats.overflow_dominated += held as u64;
            return held.then_some(Known::ByCut(key));
        }
        if let Some(wide) = self.covered_by(r) {
            return Some(Known::By(wide));
        }
        // A key that lost its place arrives again: the overflow forms hold the
        // flows that it carries. The first of them that `overflow_arrival`
        // tests is the one at the current depth of the pair.
        let full =
            |p: &BTreeSet<Path>| p.len() >= self.limits.paths_per_node && !p.contains(&r.out_path);
        if !self.evicted.contains(&key) || self.node_paths.get(&n).is_some_and(full) {
            return None;
        }
        let kmax = r.in_path.len().max(r.out_path.len()).max(1) as u32;
        let k = self
            .pair_depth
            .get(&pair)
            .copied()
            .unwrap_or(u32::MAX)
            .min(kmax);
        let suffix_shaped = r.keeps
            && !r.in_path.rest()
            && !r.out_path.rest()
            && !r.in_path.is_itself()
            && r.in_path.items() == r.out_path.items();
        let (in_path, out_path, keeps) = self.wide_parts(r, k, suffix_shaped);
        let key = RowKey {
            in_path,
            out_path,
            keeps,
            ..key
        };
        let held = self.cut_holds(&key, r);
        self.stats.evicted_rearrival_derivs += held as u64;
        held.then_some(Known::ByCut(key))
    }

    /// Does the stored fact of the same key hold all that the row brings? Then
    /// `insert` changes only the moments and the writes of this fact. Not for a
    /// row that `insert` does not take, or notes in another way.
    fn held_itself(&mut self, r: &Row<W>) -> Option<Known> {
        let Port::Node(n) = r.out_port else {
            return None;
        };
        let nowhere =
            |s: &Self| s.limits.typed_paths && (s.no_such_part(r) || s.of_another_object(r));
        if matches!(r.in_port, Port::Return(_) | Port::FuncRef(_))
            || r.groups.iter().any(|g| g.w.is_truncated())
            || nowhere(self)
            || self.pair_widened.contains(&(r.in_port, r.out_port))
        {
            return None;
        }
        let key = r.key();
        let old = self.facts.get(&key)?;
        if !old.dominates_weights(&r.groups) {
            return None;
        }
        let labels = old.labels;
        let new = self.labels_at(n, r);
        (labels.join(&new) == labels).then_some(Known::By(key))
    }

    /// Where the ways of a function meet, a row can come with another set of
    /// places that its output path leaves out: `if a { x.p = "" }` before
    /// `if b { x.q = "" }`. A fact for each set would double with each `if`. So
    /// the row takes in what a fact says that is as good as the row: together
    /// they leave out what both leave out.
    fn join_left_out(&mut self, r: &mut Row<W>) {
        let Port::Node(n) = r.out_port else {
            return;
        };
        if !r.out_path.leaves_out_some() {
            return;
        }
        let key = |out_path: Path, r: &Row<W>| RowKey {
            out_path,
            ..r.key()
        };
        let labels = self.labels_at(n, r);
        let holds = |s: &Self, k: &RowKey| {
            s.facts.get(k).is_some_and(|old| {
                old.dominates_weights(&r.groups) && old.labels.join(&labels) == old.labels
            })
        };
        let whole = key(r.out_path.whole(), r);
        if holds(self, &whole) {
            r.out_path = whole.out_path;
            return;
        }
        if let Some(p) = self.left_out.get(&whole).copied() {
            if p != r.out_path && holds(self, &key(p, r)) {
                r.out_path = r.out_path.with_places_of(&p);
            }
        }
        self.left_out.insert(whole, r.out_path);
    }

    /// Does the wide fact of a limit hold the row, with the guess of the limit?
    fn cut_holds(&self, key: &RowKey, r: &Row<W>) -> bool {
        self.facts
            .get(key)
            .is_some_and(|old| old.dominates_stamped(r, &self.widened_guess))
    }

    /// The labels of the row at the node: with what the node says about the
    /// value.
    fn labels_at(&mut self, n: u32, r: &Row<W>) -> Labels {
        let mut labels = r.labels;
        if self.limits.typed_paths && r.keeps && r.out_path.is_itself() {
            labels.no_parts |= self.has_no_parts(n) && !has_cut(r);
        }
        // The label machine: a value that sits at a node whose class or
        // named type is in a sink class's barrier list carries the barrier
        // label from here on (it stops counting as `plain`). One stamping
        // point for every arrival, whatever the source of the fact; the
        // copy fixpoint of `value_classes_of` stands for the classes of
        // what the node holds, so an implicit conversion to an interface is
        // stamped like the value that was copied in.
        if let Some(stamp) = self.node_barrier_stamp(n, &r.out_path) {
            labels = labels.then(&stamp);
        }
        if self.limits.object_writes {
            labels.write_depth = 0;
            labels.copied |= r.out_path.is_itself() && self.is_copy(n, r);
        }
        labels
    }

    fn insert(&mut self, mut r: Row<W>) {
        let held = self.held.take();
        if self.limits.has_too_many_guesses(&r.groups) {
            self.stats.over_guesses += 1;
            return;
        }
        if held.is_none() {
            self.join_left_out(&mut r);
            if !self.note_arrival(&mut r) {
                return;
            }
        }
        match held.or_else(|| self.covered_by(&r).map(Known::By)) {
            Some(Known::By(key)) => {
                let wide = (key != r.key()).then(|| self.facts.get(&key)).flatten();
                let cost = Self::cost(wide.unwrap_or(&r));
                self.note_written(key, cost);
                self.note_since_of(&key, cost, true);
                return;
            }
            Some(Known::ByCut(key)) => return self.forget_since(&key),
            None => {}
        }
        // The state of the (input port, output port) pair decides. A pair
        // that a limit pushed to the deep form takes later arrivals into
        // its one deep row: the arrival is a weight test against that row,
        // with no event and no new derivation (the cut of the pair is one
        // derivation, and equal derivations share their id).
        let pair = (r.in_port, r.out_port);
        if self.limits.exact_sink_rows && matches!(r.out_port, Port::SinkClass(_)) {
            return self.insert_sink_row(pair, r);
        }

        if self.pair_widened.contains(&pair) {
            let labels = of_joined_row(&r.labels);
            r = Row::new(
                r.in_port,
                Path::DEEP,
                r.out_port,
                Path::DEEP,
                false,
                r.groups.clone(),
            );
            r.labels = labels;
            // A dominated deep arrival adds nothing: the stored row under
            // the same key holds every group of the arrival's stamped
            // form at an equal or cheaper weight, so the join would be
            // rejected. Skip the stamp, the cut record and the join — the
            // body of a hot function re-derives its deep row on every
            // apply, and each of those arrivals paid the full treatment
            // (a groups clone, a cut derivation, the cut record, a
            // rejected join) for nothing.
            if self
                .facts
                .get(&r.key())
                .is_some_and(|old| old.dominates_stamped(&r, &self.widened_guess))
            {
                self.stats.overflow_dominated += 1;
                self.forget_since(&r.key());
                return;
            }
            if self.drop_fn_value_at_widen(&r) {
                // The deep form of a function value is dead on arrival
                // unless it is the cut form at a call argument.
                return;
            }
            r = self.widened(r, pair.1, CutKind::RowLimit, Some(pair));
            self.row_limit_cut(RowLimitArm::Deep, pair);
            self.stats.widened_to_deep += 1;
            self.join_insert(r, false);
            return;
        }
        if let Port::Node(n) = r.out_port {
            let exists = self.facts.contains_key(&r.key());
            let over = !exists && self.node_is_full(n, &r);
            if over {
                let Some((w, base)) = self.node_widen(n, r) else {
                    return;
                };
                if self.node_collapsed.insert(n) {
                    self.stats.paths_per_node += 1;
                }
                self.node_wide.entry(n).or_default().push(w.key());
                if base {
                    // The base collapse: the widened form keeps every item
                    // of the arrival's path and only opens below it. The
                    // path this flow uses is unchanged, so the fact
                    // carries no guess and no cut hop: a cut that leaves
                    // the path unchanged marks nothing. The kinds it passes
                    // stay the kinds of the path: they come from the path
                    // form, not from the guess.
                    //
                    // It counts as WIDE for the pair budget (the mirror of
                    // the node budget's rule): it takes no exact slot, so
                    // an exact row that a budget held exact keeps its
                    // place. It still stays bounded: the base rows of
                    // a pair answer to the pair's own budget, and a base
                    // arrival that runs over goes through the pair's own
                    // overflow forms (prefix rows, the deep row), which
                    // join — without the bound the wide facts of a hot
                    // node grow with its arrivals and the solve stops
                    // being bounded.
                    r = w;
                    // The base rows answer to the pair's own budget (the
                    // bound the collapsed rows answered to: they shared
                    // the pair's `paths_per_pair` exact slots with the
                    // exact rows, so a pair never held more collapsed rows
                    // than that). A stricter bound would stamp `row limit cut`
                    // hops on rows that fit the budget of the pair.
                    let base_over = self.pair_base.entry(pair).or_default().len()
                        >= self.limits.paths_per_pair as usize
                        || self.function_is_full();
                    if base_over {
                        // The function cap wins the attribution: when it
                        // is over, the arrival runs over it whatever the
                        // pair holds.
                        let cap_over = self.function_is_full();
                        let pair_over = self.pair_base.get(&pair).map_or(0, |v| v.len())
                            >= self.limits.paths_per_pair as usize;
                        let arm = if cap_over {
                            RowLimitArm::FunctionCap
                        } else {
                            RowLimitArm::BaseBound
                        };
                        // Fair share: when the function cap is the only
                        // reason the arrival is over (its own pair is
                        // under the pair budget), the arrival takes a
                        // base slot from the pair with the most base
                        // rows instead of starving. An evicted key that
                        // re-arrives skips the swap, as in the exact
                        // branch: it goes to the overflow forms instead
                        // of bouncing another key out for itself.
                        if !self.facts.contains_key(&r.key()) && self.evicted.contains(&r.key()) {
                            self.stats.evicted_rearrivals += 1;
                        }
                        if cap_over && !pair_over && !self.evicted.contains(&r.key()) {
                            let _t = crate::probe::Timer::begin(crate::probe::Event::FairShare);
                            let (victim, pairs, rows) = self.fair_share_victim(pair, true);
                            self.stats.fair_share_calls += 1;
                            self.stats.fair_share_pairs += pairs;
                            self.stats.fair_share_rows += rows;
                            if let Some((q, wk)) = victim {
                                let ev = self.drop_key(&wk);
                                debug_assert!(ev.is_some(), "the victim key is stored");
                                *self
                                    .stats
                                    .evictions_by_site
                                    .entry("fair_share_base")
                                    .or_default() += 1;
                                if self.evicted.contains(&wk) {
                                    self.stats.evicted_reevictions += 1;
                                }
                                self.evicted.insert(wk);
                                if !self.facts.contains_key(&r.key())
                                    && self.evicted.contains(&r.key())
                                {
                                    self.stats.evicted_readmissions += 1;
                                }
                                self.pair_base_insert(pair, r.key());
                                self.join_insert(r, false);
                                if let Some(e) = ev {
                                    self.overflow_arrival(q, e, RowLimitArm::Eviction);
                                }
                                return;
                            }
                        }
                        if r.groups.iter().any(|g| g.w.is_truncated())
                            && !self
                                .facts
                                .get(&r.key())
                                .is_some_and(|o| o.groups.iter().any(|g| g.w.is_truncated()))
                        {
                            self.stats.weight_truncations += 1;
                        }
                        self.overflow_arrival(pair, r, arm);
                        return;
                    }
                    self.pair_base_insert(pair, r.key());
                    self.join_insert(r, false);
                    return;
                } else {
                    r = self.widened(w, Port::Node(n), CutKind::NodeLimit, None);
                }
            }
        }
        // The pair budget and the function cap act on the arrival only:
        // the exact facts that a budget already holds stay exact, with
        // their weights, their labels and their tier. An arrival that
        // runs over is widened by PREFIX — the head of each side plus
        // `.*` — and reaches the deep form only when even the one-item
        // head does not fit the overflow budget. The exact keys are
        // chosen by a canonical rank (shorter paths first, then the key
        // order): a better-ranked arrival takes the slot of the worst
        // stored key of its pair, and the evicted key is covered by its
        // prefix row, so the flows a function admits do not depend on the
        // order of arrival.
        let key = r.key();
        if !self.facts.contains_key(&key) {
            if self.evicted.contains(&key) {
                self.stats.evicted_rearrivals += 1;
            }
            let full = self.pair_exact.entry(pair).or_default().len()
                >= self.limits.paths_per_pair as usize
                || self.function_is_full();
            if full {
                // The function cap wins the attribution, as in the base
                // branch: when it is over, the arrival runs over it
                // whatever the pair holds.
                let cap_over = self.function_is_full();
                let pair_over = self.pair_exact.get(&pair).map_or(0, |v| v.len())
                    >= self.limits.paths_per_pair as usize;
                let arm = if cap_over {
                    RowLimitArm::FunctionCap
                } else {
                    RowLimitArm::PairBudget
                };
                // An evicted key that re-arrives had its chance at an
                // exact slot: it goes to the overflow forms, where its
                // stored prefix row normally dominates it. Re-admitting
                // it would only bounce another key out for it — and the
                // re-derived key pays the full swap price on every
                // re-derivation, so the bounce repeats for as long as
                // the source keys re-apply (the settling cascade).
                // The end state does not change: a swap is
                // count-neutral, so skipping it leaves the pair counts
                // and the function total as they were, and the evicted
                // key holds no row the solve would miss — its prefix
                // row covers the flows it carried.
                if !self.evicted.contains(&key) {
                    // Fair share: when the function cap is the only reason
                    // the arrival is over (its own pair is under the pair
                    // budget), the arrival takes an exact slot from the pair
                    // with the most exact rows instead of starving. The
                    // swap is count-neutral: the function total stays under
                    // the cap.
                    if cap_over && !pair_over {
                        let _t = crate::probe::Timer::begin(crate::probe::Event::FairShare);
                        let (victim, pairs, rows) = self.fair_share_victim(pair, false);
                        self.stats.fair_share_calls += 1;
                        self.stats.fair_share_pairs += pairs;
                        self.stats.fair_share_rows += rows;
                        if let Some((q, wk)) = victim {
                            let ev = self.drop_key(&wk);
                            debug_assert!(ev.is_some(), "the victim key is stored");
                            *self
                                .stats
                                .evictions_by_site
                                .entry("fair_share_exact")
                                .or_default() += 1;
                            if self.evicted.contains(&wk) {
                                self.stats.evicted_reevictions += 1;
                            }
                            self.evicted.insert(wk);
                            if self.evicted.contains(&key) {
                                self.stats.evicted_readmissions += 1;
                            }
                            self.join_insert(r, true);
                            self.stats.pair_rows_kept_exact += 1;
                            if let Some(e) = ev {
                                self.overflow_arrival(q, e, RowLimitArm::Eviction);
                            }
                            return;
                        }
                    }
                    // Order-freeness: when the pair is full and the arrival
                    // ranks better than the worst stored exact key of the
                    // pair, the worst key moves to the overflow and the
                    // arrival takes its exact slot. The swap is count-neutral.
                    // The worst-ranked exact key of the pair is the last
                    // element of its rank-ordered set: one O(log n) lookup,
                    // no scan of the pair's keys.
                    let worst = self
                        .pair_exact
                        .get(&pair)
                        .and_then(|ks| ks.iter().next_back())
                        .map(|rk| rk.0);
                    if worst.is_some_and(|w| rank_key(&key) < rank_key(&w)) {
                        let wk = worst.unwrap();
                        let ev = self.drop_key(&wk).expect("the worst exact key is stored");
                        *self
                            .stats
                            .evictions_by_site
                            .entry("rank_trade")
                            .or_default() += 1;
                        if self.evicted.contains(&wk) {
                            self.stats.evicted_reevictions += 1;
                        }
                        self.evicted.insert(wk);
                        if self.evicted.contains(&key) {
                            self.stats.evicted_readmissions += 1;
                        }
                        self.join_insert(r, true);
                        self.stats.pair_rows_kept_exact += 1;
                        self.overflow_arrival(pair, ev, RowLimitArm::Eviction);
                        return;
                    }
                }
                self.overflow_arrival(pair, r, arm);
                return;
            }
        }
        if r.groups.iter().any(|g| g.w.is_truncated())
            && !self
                .facts
                .get(&key)
                .is_some_and(|o| o.groups.iter().any(|g| g.w.is_truncated()))
        {
            self.stats.weight_truncations += 1;
        }
        // The base collapse takes an exact slot of its pair like any
        // node-overflow form (stamped or not): the pair budget is the
        // bound on the wide facts a hot node pours into its consumers —
        // without it the solve stops being bounded.
        // Unmarked only means no guess and no cut hop.
        self.join_insert(r, true);
    }

    /// Store or join `r` by its key. The limit state of the pair is set
    /// before this runs; here an arrival is only the weight test against
    /// the row under the same key. `exact` says whether the row takes an
    /// exact slot of its pair: the widened forms (prefix rows and the deep
    /// row) hold no exact slot, so the pair budget stays a bound on the
    /// exact keys.
    fn join_insert(&mut self, mut r: Row<W>, exact: bool) {
        match r.out_port {
            Port::Node(n) => r.labels = self.labels_at(n, &r),
            _ if self.limits.object_writes => r.labels.write_depth = 0,
            _ => {}
        }
        // The one insertion point for facts, so the rule holds for every
        // source: a local step, an applied summary row, an opening, a
        // bridge, the export of another function. Past a limit, a function
        // value is unresolved: its widened form (a cut or deep path on
        // either side) can never resolve a call — `apply_func_value` needs
        // empty paths and `keeps`, in this function and in a caller after
        // the export. A call bound by such a fact takes the bodyless
        // default with its guess (`bridge_at`), never "all closures that
        // passed the limit". The widened fact itself is kept: it still
        // carries flow, and the cut forms that arrive composed from other
        // functions are the ones that bind the calls and carry the
        // findings — a drop at this point loses them silently (the
        // widening drops stay in `overflow_arrival`, `insert` and the node
        // collapse, where the narrow facts they replace are known).
        let key = r.key();
        let cost = Self::cost(&r);
        self.note_written(key, cost);
        self.note_since(&key, cost);
        match self.facts.get_mut(&key) {
            Some(old) => {
                let joined = old.join_in(&r);
                if joined {
                    let _t = crate::probe::Timer::begin(crate::probe::Event::InsertJoined);
                    self.push(Work::Fact(key), cost);
                } else {
                    let _t = crate::probe::Timer::begin(crate::probe::Event::InsertRejected);
                }
            }
            None => {
                let _t = crate::probe::Timer::begin(crate::probe::Event::InsertNewKey);
                if let Port::Node(n) = key.out_port {
                    self.at[n as usize].push(key);
                    // An exact slot is a concrete path: a row whose output
                    // path opens below itself (rest) holds no slot, marked
                    // or not — the unmarked base collapse of the node
                    // limit is one, and it must not erode the node budget
                    // it ran over.
                    if !row_is_wide(&r) && !r.out_path.rest() {
                        let paths = if self.is_exact_function(&key) {
                            &mut self.node_functions
                        } else {
                            &mut self.node_paths
                        };
                        paths.entry(n).or_default().insert(key.out_path);
                    }
                }
                self.stats.local_facts += 1;
                self.sink_rows.note(self.limits, &key, 1);
                if exact {
                    self.pair_exact_insert((key.in_port, key.out_port), key);
                }
                if key.out_path.rest() {
                    self.open_pairs.insert((key.in_port, key.out_port));
                }
                self.facts.insert(key, r);
                self.push(Work::Fact(key), cost);
                self.take_in_covered(&key);
                // The facts bound: over `facts_per_static * S` the solve
                // stops. The facts only grow, so the crossing is an
                // order-free decision: if the complete solve would pass
                // the bound, every order of the work crosses it at some
                // point. The crossing is a state of the function, reached
                // once: the caller stops this solve, drops its facts and
                // solves the function again from the start with the
                // openings off (see `solve_function`).
                if !self.bound_hit && self.facts_that_go_on() as u64 > self.bound {
                    self.bound_hit = true;
                    let in_ports: std::collections::BTreeSet<&Port> =
                        self.facts.keys().map(|k| &k.in_port).collect();
                    say!(
                        "flow: the facts of function {} crossed the bound {}; the solve stops \
                         fn_facts={} fn_openings={} fn_openings_reused={} fn_instances={} fn_defaulted={} fn_nodes_made={} fn_pairs_widened={} fn_fn_drops={} fn_in_ports={} fn_static_nodes={} openings_off={}",
                        self.func.name,
                        self.bound,
                        self.facts.len(),
                        self.fn_openings,
                        self.fn_openings_reused,
                        self.fn_instances,
                        self.fn_defaulted,
                        self.nodes_made.saturating_sub(self.nodes_made0),
                        self.pair_widened.len(),
                        self.fn_drops,
                        in_ports.len(),
                        self.fn_static_nodes,
                        self.openings_off,
                    );
                }
            }
        }
    }

    /// Remove a stored fact and its bookkeeping. Returns the row, so the
    /// caller can give it the overflow treatment.
    fn drop_key(&mut self, k: &RowKey) -> Option<Row<W>> {
        let f = self.facts.remove(k)?;
        if let Port::Node(n) = k.out_port {
            let still = self.at[n as usize]
                .iter()
                .any(|o| o != k && o.out_path == k.out_path && self.facts.contains_key(o));
            if !still {
                for paths in [&mut self.node_paths, &mut self.node_functions] {
                    if let Some(p) = paths.get_mut(&n) {
                        p.remove(&k.out_path);
                    }
                }
            }
        }
        self.sink_rows.note(self.limits, k, -1);
        self.pair_exact_remove((k.in_port, k.out_port), k);
        self.pair_base_remove((k.in_port, k.out_port), k);
        Some(f)
    }

    /// The arrival that runs over a budget is widened by PREFIX, not to
    /// DEEP: each side keeps its head of `k` items and opens below it —
    /// `(in_path, out_path) -> (head_k(in_path)+.*, head_k(out_path)+.*)`
    /// — with `k` the largest value for which the pair stays within
    /// `overflow_rows_per_pair` prefix rows. An arrival under
    /// `Param(1).Ctx.*` can never map `Param(1).Properties.Domain.*`: the
    /// heads differ at the first item. Only when even `k = 1` does not
    /// fit does the pair go deep, and the arrival joins its `DEEP -> DEEP`
    /// row — the top state the prefix widening converges to, so a shape
    /// whose keys grow without bound settles. Every widened arrival
    /// carries the `Widened` guess and a cut hop; an exact route keeps
    /// its tier. A function value keeps only the cut form at a call
    /// argument (see `drop_fn_value_at_widen`).
    /// The wide parts of an arrival at overflow depth `k`, without side
    /// effects. `overflow_arrival` adds the deep-form side effects itself
    /// when it stores the depth-0 non-suffix form, so the check that reads
    /// only the key (the dominance test, here and in `apply`) stays pure.
    fn wide_parts(&self, r: &Row<W>, k: u32, suffix_shaped: bool) -> (Path, Path, bool) {
        if k == 0 {
            if suffix_shaped {
                // the pair held only pass-through arrivals: the whole
                // value passes through unchanged
                (Path::EMPTY, Path::EMPTY, true)
            } else {
                (Path::DEEP, Path::DEEP, false)
            }
        } else if suffix_shaped {
            let (ip, _) = Path::from_items(&r.in_path.items()[..k as usize], false);
            let (op, _) = Path::from_items(&r.out_path.items()[..k as usize], false);
            (ip, op, true)
        } else {
            (
                head_k(r.in_path, k as usize),
                head_k(r.out_path, k as usize),
                false,
            )
        }
    }

    fn overflow_arrival(&mut self, pair: (Port, Port), r: Row<W>, arm: RowLimitArm) {
        // the widened forms take in other facts
        self.now = Since::ANY;
        if self.pair_overflowed.insert(pair) {
            self.stats.rows_per_function += 1;
        }
        // suffix-shaped: a pass-through value, the paths equal after the
        // ports. Its widened rows keep the suffix mapping below-to-below.
        let suffix_shaped = r.keeps
            && !r.in_path.rest()
            && !r.out_path.rest()
            && !r.in_path.is_itself()
            && r.in_path.items() == r.out_path.items();
        let kmax = r.in_path.len().max(r.out_path.len()).max(1) as u32;
        // the order-free depth of the pair: starts at max, only goes down
        let mut k = self
            .pair_depth
            .get(&pair)
            .copied()
            .unwrap_or(u32::MAX)
            .min(kmax);
        loop {
            // The wide form at depth k, as its parts first: the
            // dominance test below reads only the key, the groups and
            // the labels, so the row (and its groups clone) is built
            // only for an arrival that survives the test. Depth 0 is
            // the top state: the identity row for a pass-through
            // arrival, DEEP otherwise.
            let (ip, op, keeps) = self.wide_parts(&r, k, suffix_shaped);
            if k == 0 && !suffix_shaped {
                // The pair goes to the deep form. The side effects
                // run before the dominance test: a dominated deep arrival
                // still widens the pair, and the later arrivals of
                // the pair take the deep branch of `insert`.
                self.pair_widened.insert(pair);
                self.stats.widened_to_deep += 1;
            }
            let key = RowKey {
                in_port: r.in_port,
                in_path: ip,
                out_port: r.out_port,
                out_path: op,
                keeps,
            };
            // A dominated arrival adds nothing: the stored row under the
            // same key holds every group at an equal or cheaper weight
            // (the arrival counts at its stamped form — the stamp does
            // not change the key), so `join_insert` would reject the
            // join. Skip the stamp, the cut record and the join — the
            // deep pairs of the hot functions re-derive their deep row on
            // every apply of the body, and each of those arrivals paid
            // the full overflow treatment (a groups clone, a cut
            // derivation, the cut record, a rejected join) for nothing.
            let dom = self.facts.get(&key).is_some_and(|old| {
                old.dominates_stamped_parts(&r.groups, &r.labels, &self.widened_guess)
            });
            if dom {
                self.stats.overflow_dominated += 1;
                self.forget_since(&key);
                return;
            }
            let fresh = !self.facts.contains_key(&key);
            if fresh
                && k > 0
                && self.pair_wide.get(&pair).map_or(0, |v| v.len() as u32)
                    >= self.limits.overflow_rows_per_pair as u32
            {
                // the wide rows at depth k ran over: re-widen every wide
                // row of the pair to k-1 (joined), then use k-1 from now
                // on — the depth only goes down, so the final rows do not
                // depend on the arrival order
                self.rewiden_pair(pair, k);
                k -= 1;
                self.pair_depth.insert(pair, k);
                continue;
            }
            if self.drop_fn_value_at_widen_parts(r.in_port, &ip, r.out_port, &op) {
                return;
            }
            let mut cand = Row::new(r.in_port, ip, r.out_port, op, keeps, r.groups.clone());
            cand.labels = of_joined_row(&r.labels);
            let cand = self.widened(cand, pair.1, CutKind::RowLimit, Some(pair));
            // The non-suffix arrival at depth 0 went deep: its stamp is
            // the deep arm, not the arm that pushed it into the overflow.
            let stamp_arm = if k == 0 && !suffix_shaped {
                RowLimitArm::Deep
            } else {
                arm
            };
            self.row_limit_cut(stamp_arm, pair);
            self.stats.widened_by_prefix += 1;
            if fresh {
                self.pair_wide.entry(pair).or_default().push(cand.key());
            }
            self.join_insert(cand, false);
            return;
        }
    }

    /// Re-widen every wide row of the pair from depth `k` to `k-1`: the
    /// stored rows drop one leading item per side (a pass-through row
    /// keeps mapping below-to-below; an open row goes one head shorter),
    /// and the freed budget takes the new arrival.
    fn rewiden_pair(&mut self, pair: (Port, Port), k: u32) {
        let Some(keys) = self.pair_wide.get(&pair).cloned() else {
            return;
        };
        let mut new_keys: Vec<RowKey> = Vec::new();
        for key in keys {
            let Some(row) = self.drop_key(&key) else {
                continue;
            };
            if k == 1 {
                // depth 0: the top state of the row's own shape
                let cand = if row.keeps && !row.in_path.rest() {
                    Row::new(
                        row.in_port,
                        Path::EMPTY,
                        row.out_port,
                        Path::EMPTY,
                        true,
                        row.groups.clone(),
                    )
                } else {
                    self.pair_widened.insert(pair);
                    self.stats.widened_to_deep += 1;
                    Row::new(
                        row.in_port,
                        Path::DEEP,
                        row.out_port,
                        Path::DEEP,
                        false,
                        row.groups.clone(),
                    )
                };
                let mut cand = cand;
                cand.labels = of_joined_row(&row.labels);
                let cand = self.widened(cand, pair.1, CutKind::RowLimit, Some(pair));
                self.row_limit_cut(RowLimitArm::Rewiden, pair);
                let nk = cand.key();
                if !new_keys.contains(&nk) {
                    new_keys.push(nk);
                }
                self.join_insert(cand, false);
            } else {
                let i = k as usize - 1;
                let (ip, _) =
                    Path::from_items(&row.in_path.items()[..i.min(row.in_path.len())], !row.keeps);
                let (op, _) = Path::from_items(
                    &row.out_path.items()[..i.min(row.out_path.len())],
                    !row.keeps,
                );
                let mut cand = Row::new(
                    row.in_port,
                    ip,
                    row.out_port,
                    op,
                    row.keeps,
                    row.groups.clone(),
                );
                cand.labels = of_joined_row(&row.labels);
                if self.drop_fn_value_at_widen(&cand) {
                    continue;
                }
                let cand = self.widened(cand, pair.1, CutKind::RowLimit, Some(pair));
                self.row_limit_cut(RowLimitArm::Rewiden, pair);
                let nk = cand.key();
                if !new_keys.contains(&nk) {
                    new_keys.push(nk);
                }
                self.join_insert(cand, false);
            }
        }
        self.pair_wide.insert(pair, new_keys);
    }

    /// Does the row put a value under a field, a pointer or a capture of a
    /// text, a number or a bool?
    fn no_such_part(&self, r: &Row<W>) -> bool {
        let Port::Node(n) = r.out_port else {
            return false;
        };
        self.has_no_parts(n)
            && r.out_path
                .items()
                .first()
                .is_some_and(|c| c.is_part_of_object())
    }

    /// A list or a table holds many objects: a part of one of them does not
    /// come to another one.
    fn of_another_object(&self, r: &Row<W>) -> bool {
        let Port::Node(n) = r.out_port else {
            return false;
        };
        match self.object_of.get(n as usize) {
            Some(Object::Struct { own: true, .. }) => self.is_foreign(r),
            _ => self
                .captured
                .get(&n)
                .is_some_and(|object| self.structs.is_other(self.prog, *object, &r.out_path)),
        }
    }

    /// Does the node of the row hold a struct that has no such part?
    fn is_foreign(&self, r: &Row<W>) -> bool {
        let Port::Node(n) = r.out_port else {
            return false;
        };
        let Some(Object::Struct { object, .. }) = self.object_of.get(n as usize) else {
            return false;
        };
        self.structs.is_other(self.prog, *object, &r.out_path)
    }

    /// The struct of each node. Several nodes can be names of one object. When
    /// one of them can hold an object of another type, the types say nothing:
    /// after the failed test `a, ok := x.(*A)` the object of `x` is no `A`.
    fn note_structs(&mut self) {
        let inside = self.structs.inside(&self.func.flow);
        self.object_of = vec![Object::Unknown; inside.len()];
        for (i, inside) in inside.into_iter().enumerate() {
            let at = self.find(i as u32) as usize;
            self.object_of[at] = match (inside, self.object_of[at]) {
                (Inside::Nothing | Inside::NoObject, old) => old,
                (Inside::Struct(object), Object::Unknown) => Object::Struct {
                    object,
                    own: self.structs.is_own(object),
                },
                (Inside::Struct(object), Object::Struct { object: old, .. }) if old == object => {
                    continue
                }
                _ => Object::Several,
            };
        }
    }

    fn has_no_parts(&self, node: u32) -> bool {
        matches!(
            self.class_of(node),
            TypeClass::TypeString | TypeClass::TypeNumber | TypeClass::TypeBool
        )
    }

    /// What a row that comes to a node says about a function value and about
    /// the type of the node. `false`: no value can be there.
    fn note_arrival(&mut self, r: &mut Row<W>) -> bool {
        // "This part of the function f" says nothing: the name of a function
        // has no parts. What a function value captured is at the node that
        // holds the value. In a table with many functions the captures of
        // each one would get a fact from each other one. And what is computed
        // from a function (a text, a result) is no function: only the cut form
        // of a value still stands for the function itself.
        let of_function = self.limits.exact_callbacks && matches!(r.in_port, Port::FuncRef(_));
        if of_function && (r.in_path.len() > 0 || (!r.keeps && !r.out_path.rest())) {
            return false;
        }
        if let (Port::FuncRef(g), true) = (r.in_port, self.limits.function_places) {
            self.note_function_value(g, r);
        }
        if self.limits.typed_paths {
            if self.no_such_part(r) || self.of_another_object(r) {
                return false;
            }
            if let (Port::Node(n), true, true) = (r.out_port, r.keeps, r.out_path.is_itself()) {
                r.labels.no_parts |= self.has_no_parts(n) && !has_cut(r);
            }
        }
        !matches!(r.in_port, Port::Return(_)) || self.is_name_of_result(r)
    }

    /// Does the node hold as many paths as it can, without this one?
    fn node_is_full(&mut self, n: u32, r: &Row<W>) -> bool {
        let (paths, limit) = if self.is_exact_function(&r.key()) {
            (self.node_functions.entry(n).or_default(), TABLE_FUNCTIONS)
        } else {
            (
                self.node_paths.entry(n).or_default(),
                self.limits.paths_per_node,
            )
        };
        paths.len() >= limit && !paths.contains(&r.out_path)
    }

    fn add_cons(&mut self, node: u32, c: Cons<W>) -> usize {
        let id = self.cons.len();
        self.cons.push(c);
        self.cons_at[node as usize].push(id);
        let keys = self.at[node as usize].clone();
        for k in keys {
            // a widened pair removed the fact under this key; its deep
            // replacement row re-runs the constraint under its own key
            let Some(f) = self.facts.get(&k) else {
                continue;
            };
            let cost = Self::cost(f);
            self.push(Work::Pair(k, id), cost);
        }
        id
    }

    fn seed(&mut self, port: Port, node: u32, kinds: KindSet) {
        let proof = self.arena.alloc(How::Seed(port), DerivId::NONE);
        let g = Group {
            mask: kinds,
            w: W::one(),
            proof,
            via: DerivId::NONE,
        };
        let row = Row::new(
            port,
            Path::EMPTY,
            Port::Node(node),
            Path::EMPTY,
            true,
            vec![g],
        );
        let given = matches!(port, Port::Param(_) | Port::Receiver);
        if given {
            self.brings_data();
        }
        self.insert_at(row, Write::default(), given.then_some(Moment::Start), None);
    }

    /// Put the function values of the shared places at their nodes.
    fn seed_places(&mut self) {
        for s in self.place_seeds {
            let nodes: Vec<u32> = match s.at {
                Port::Node(n) => vec![self.find(n)],
                at => self
                    .roles
                    .iter()
                    .filter(|(_, roles)| {
                        roles.iter().any(|r| match (at, r) {
                            (Port::Global(a), Role::Global(b)) => a == *b,
                            (Port::Param(a), Role::Param(b, _)) => a == *b,
                            (Port::Receiver, Role::Receiver(_)) => true,
                            _ => false,
                        })
                    })
                    .map(|(n, _)| *n)
                    .collect(),
            };
            for n in nodes {
                let port = Port::FuncRef(s.func);
                let proof = self.arena.alloc(How::Seed(port), DerivId::NONE);
                let w = if s.sure {
                    W::one()
                } else {
                    W::guess(Guess::OneOf { func: s.func })
                };
                let g = Group {
                    mask: self.all,
                    w,
                    proof,
                    via: DerivId::NONE,
                };
                self.insert(Row::new(
                    port,
                    Path::EMPTY,
                    Port::Node(n),
                    s.path,
                    true,
                    vec![g],
                ));
            }
        }
    }

    /// A function value arrived at `r.out_port`: a package variable or a
    /// field that gets it is a place of the program. The arrival is noted
    /// before the limits, which can drop the fact of a large table.
    fn note_function_value(&mut self, g: u32, r: &Row<W>) {
        if !r.keeps || !r.in_path.is_itself() || r.out_path.rest() {
            return;
        }
        let sure = r.groups.iter().any(|g| g.w == W::one());
        for place in self.places_at(r.out_port, r.out_path) {
            Found::put(&mut self.function_puts, place, Held::Func(g), sure);
            self.note_object(place, r, Held::Func(g));
        }
    }

    /// The object that has the place holds the value.
    fn note_object(&mut self, place: Place, r: &Row<W>, held: Held) {
        let object = Path::of(&r.out_path.items()[..r.out_path.len() - place.path().len()]);
        self.function_objects
            .entry(place)
            .or_default()
            .entry((r.out_port, object))
            .or_default()
            .insert(held);
    }

    /// The shared places that a value at `path` below `port` sits in: the
    /// variables that the node stands for, and each object on the path.
    fn places_at(&self, port: Port, path: Path) -> Vec<Place> {
        let mut out: Vec<Place> = Vec::new();
        match port {
            Port::Global(s) => out.push(Place::Global(s, path)),
            Port::Node(n) => {
                out.extend(
                    self.roles
                        .get(&n)
                        .into_iter()
                        .flatten()
                        .filter_map(|r| match r {
                            Role::Global(s) => Some(Place::Global(*s, path)),
                            _ => None,
                        }),
                )
            }
            _ => {}
        }
        if let Some(p) = Place::object(path) {
            out.extend(p.objects());
        }
        out
    }

    /// What this function puts into shared places, and what its calls of
    /// function values read (see `places`). `summary` is its own summary.
    fn find_places(&mut self, summary: &Summary<W>) -> Option<Box<Found>> {
        self.limits
            .function_places
            .then(|| Box::new(self.collect_places(summary)))
    }

    fn collect_places(&mut self, summary: &Summary<W>) -> Found {
        let funcs = self.prog.funcs.len() as u32;
        let body = self.func.flow.nodes.len() as u32;
        let mut found = Found {
            puts: std::mem::take(&mut self.function_puts),
            callees: self
                .insts
                .iter()
                .map(|i| i.callee)
                .filter(|g| *g < funcs && *g != self.fid)
                .collect(),
            open: open_values(summary),
            ..Found::default()
        };
        // the nodes and the paths where a call needs a function value
        let mut needs: BTreeMap<u32, BTreeMap<Path, Need>> = BTreeMap::new();
        for (si, s) in self.func.flow.sites.iter().enumerate() {
            if s.dispatch() == Dispatch::FuncValue {
                let n = self.find(s.func_value);
                let need = needs.entry(n).or_default().entry(Path::EMPTY).or_default();
                need.calls.push(found.calls.len());
                need.note(self.call_signature(si as u32));
                found.calls.push(ValueCall {
                    site: si as u32,
                    ..Default::default()
                });
            }
        }
        let mut open: BTreeMap<u32, BTreeSet<(Base, Path)>> = BTreeMap::new();
        for i in self.insts.iter().filter(|i| i.callee < funcs) {
            let of = |g| self.callees.summary(g).map(open_values).unwrap_or_default();
            for (b, path) in open.entry(i.callee).or_insert_with(|| of(i.callee)).iter() {
                if self.stays_here(path) {
                    continue; // the callee looks it up
                }
                let pos =
                    Self::base_pos(base_port(*b)) + (i.has_receiver && *b != Base::Receiver) as u32;
                if let Some(n) = i.args.get(pos as usize) {
                    let call = self.callees.open_call(i.callee, (*b, *path));
                    needs
                        .entry(*n)
                        .or_default()
                        .entry(*path)
                        .or_default()
                        .note(call);
                }
            }
        }
        // a rule says that the library calls a function in one of its arguments
        for i in self.insts.iter().filter(|i| i.kind == InstKind::Model) {
            for (b, path) in i.rows.iter().flat_map(open_ends) {
                let pos =
                    Self::base_pos(base_port(b)) + (i.has_receiver && b != Base::Receiver) as u32;
                if let Some(n) = i.args.get(pos as usize) {
                    let need = needs.entry(*n).or_default().entry(path).or_default();
                    need.of_rule = true;
                    need.note(None);
                }
            }
        }
        // the fields where a caller sees what a parameter gives to them
        let visible: BTreeSet<(Port, Path, Content)> = summary
            .rows
            .iter()
            .filter(|r| {
                matches!(
                    r.out_port,
                    Port::Return(_)
                        | Port::ReceiverOut
                        | Port::ArgOut(_)
                        | Port::Global(_)
                        | Port::Fn(..)
                )
            })
            .filter_map(|r| Some((r.in_port, r.in_path, last_field(&r.out_path)?)))
            .collect();
        // the values from variables: where the function has them
        let mut at_variable: BTreeMap<u32, BTreeSet<(u32, Path, Path)>> = BTreeMap::new();
        let facts: Vec<Row<W>> = self
            .facts
            .in_order()
            .filter(|r| r.keeps && !r.in_path.rest() && !r.out_path.rest())
            .cloned()
            .collect();
        for r in &facts {
            let Port::Node(n) = r.out_port else { continue };
            for (path, need) in needs.get_mut(&n).into_iter().flatten() {
                if leads_to(r.out_path, *path).is_none() {
                    continue;
                }
                let below = path.suffix(r.out_path.len());
                match r.in_port {
                    Port::FuncRef(g) if r.in_path.is_itself() && below.is_itself() => {
                        need.funcs += self.can_run(g, need.call.as_ref().unwrap_or(&None)) as usize;
                    }
                    Port::Param(_) | Port::Receiver | Port::Fn(..) => need.open = true,
                    Port::Global(s) => need.from.extend(Place::Global(s, r.in_path).below(below)),
                    _ => {}
                }
            }
            // what a parameter gives to an object that no caller sees
            let hidden = self.looks_up_fields()
                && matches!(r.in_port, Port::Param(_) | Port::Receiver)
                && last_field(&r.out_path)
                    .is_some_and(|x| !visible.contains(&(r.in_port, r.in_path, x)));
            if hidden && last_field(&r.in_path).is_none() {
                found.kept.extend(last_field(&r.out_path));
            }
            let source = match r.in_port {
                Port::Global(s) => {
                    let own = self
                        .roles
                        .get(&n)
                        .is_some_and(|x| x.iter().any(|r| matches!(r, Role::Global(t) if *t == s)));
                    if n < body
                        && (own || self.func.flow.nodes[n as usize].kind() == NodeKind::NodeResult)
                    {
                        at_variable
                            .entry(s)
                            .or_default()
                            .insert((n, r.in_path, r.out_path));
                    }
                    Some(Place::Global(s, r.in_path))
                }
                Port::Param(_) | Port::Receiver => Place::object(r.in_path),
                _ => None,
            };
            if let Some(source) = source {
                let sure = r.groups.iter().any(|g| g.w == W::one());
                let known = hidden || matches!(r.in_port, Port::Global(_));
                for place in self.places_at(r.out_port, r.out_path) {
                    let puts = if known {
                        &mut found.puts
                    } else {
                        &mut found.given
                    };
                    Found::put(puts, place, Held::Of(source), sure);
                    if known && place != source {
                        self.note_object(place, r, Held::Of(source));
                    }
                }
            }
        }
        for (place, objects) in std::mem::take(&mut self.function_objects) {
            let all = found.contents.entry(place).or_default();
            objects
                .values()
                .for_each(|c| super::places::add_content(all, c));
        }
        let mut objects = None;
        for (n, paths) in needs {
            for (path, mut need) in paths {
                let asked = self.asked.contains(&(n, path));
                if n < body
                    && !need.of_rule
                    && (asked || (need.funcs == 0 && !need.open && need.from.is_empty()))
                {
                    let objects = objects.get_or_insert_with(|| self.unknown_objects());
                    let places = self.places_of_unknown(n, path, objects);
                    need.unknown = !places.is_empty();
                    need.from.extend(places);
                }
                for c in need.calls {
                    let c = &mut found.calls[c];
                    (c.funcs, c.open, c.unknown) = (need.funcs, need.open, need.unknown);
                    c.global = need.from.iter().any(|p| matches!(p, Place::Global(..)));
                }
                let call = need.call.flatten();
                if n < body && !need.from.is_empty() {
                    found.wants.push(Want {
                        at: Port::Node(n),
                        path,
                        from: need.from,
                        call,
                        of_rule: need.of_rule,
                    });
                    continue;
                }
                // The node is made by this solve and has no lasting name:
                // the answer goes to the place where the function has the
                // variable.
                for from in need.from {
                    let Place::Global(s, way) = from else {
                        continue;
                    };
                    for (m, read, held) in at_variable.get(&s).into_iter().flatten() {
                        let below =
                            leads_to(*read, way).map(|_| held.concat(way.suffix(read.len())));
                        if let Some((path, false)) = below {
                            let from = BTreeSet::from([from]);
                            found.wants.push(Want {
                                at: Port::Node(*m),
                                path,
                                from,
                                call: call.clone(),
                                of_rule: need.of_rule,
                            });
                        }
                    }
                }
            }
        }
        let outside = |st: &&crate::proto::Step| {
            let from = &self.func.flow.nodes[st.from as usize];
            matches!(st.op(), Op::Store | Op::Copy)
                && from.kind() == NodeKind::NodeFuncRef
                && self.prog.func_by_iid(&from.func).is_none()
        };
        let stores: Vec<(u32, Option<Content>)> = self
            .func
            .flow
            .steps
            .iter()
            .filter(outside)
            .map(|st| (st.to, st.content.as_ref().map(content_of)))
            .collect();
        for (to, content) in stores {
            let n = self.find(to);
            let path = content.map_or(Path::EMPTY, |c| Path::of(&[c]));
            found.outside.extend(self.places_at(Port::Node(n), path));
        }
        found
    }

    /// The nodes that hold an object that a call without a body gave, and
    /// for each node the copies and the loads that lead to it.
    fn unknown_objects(&mut self) -> UnknownObjects {
        let mut out = UnknownObjects::default();
        for si in 0..self.func.flow.sites.len() {
            let known = self.func.sites[si]
                .candidates
                .iter()
                .any(|c| matches!(c.callee, Callee::Func(_)));
            if !known {
                for j in 0..self.func.flow.sites[si].results.len() {
                    out.results
                        .insert(self.find(self.func.flow.sites[si].results[j]));
                }
            }
        }
        for i in 0..self.func.flow.steps.len() {
            let st = &self.func.flow.steps[i];
            if let Op::Copy | Op::Load = st.op() {
                let (from, to) = (st.from, st.to);
                let content = st.content.as_ref().map(content_of);
                let way = (self.find(from), content);
                out.ways.entry(self.find(to)).or_default().push(way);
            }
        }
        out
    }

    /// The places at `path` below `start`, when the value is a part of an
    /// unknown object.
    fn places_of_unknown(
        &self,
        start: u32,
        path: Path,
        objects: &UnknownObjects,
    ) -> BTreeSet<Place> {
        let mut out = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut work = vec![(start, path)];
        while let Some((n, path)) = work.pop() {
            if !seen.insert(n) {
                continue;
            }
            if objects.results.contains(&n) {
                out.extend(Place::object(path));
            }
            for (from, content) in objects.ways.get(&n).into_iter().flatten() {
                let head = content.map_or(Path::EMPTY, |c| Path::of(&[c]));
                if let (path, false) = head.concat(path) {
                    work.push((*from, path));
                }
            }
        }
        out
    }

    // ---- setup ----

    fn setup(&mut self) {
        // one clock for the whole setup; the parts are boundaries on it, so
        // the clock reads stay inside the parts that follow them
        let t0 = std::time::Instant::now();
        self.setup_nodes();
        let b_nodes = t0.elapsed().as_nanos() as u64;
        self.setup_steps();
        let b_steps = t0.elapsed().as_nanos() as u64;
        for si in 0..self.func.flow.sites.len() {
            self.setup_site(si as u32);
        }
        let b_sites = t0.elapsed().as_nanos() as u64;
        self.setup_nodes_ns = b_nodes;
        self.setup_steps_ns = b_steps - b_nodes;
        self.setup_sites_ns = b_sites - b_steps;
    }

    fn setup_nodes(&mut self) {
        let func = self.func;
        // Same: one object.
        let apart = if self.limits.object_writes {
            objects_apart(func)
        } else {
            BTreeSet::new()
        };
        for (i, s) in func.flow.same.iter().enumerate() {
            if apart.contains(&i) {
                continue;
            }
            let (a, b) = (self.find(s.a), self.find(s.b));
            if a != b {
                let (lo, hi) = (a.min(b), a.max(b));
                self.rep[hi as usize] = lo;
            }
        }
        if self.limits.typed_paths && self.limits.struct_paths {
            self.note_structs();
        }
        let concrete = self.func.concrete_types();
        self.concrete[..concrete.len()].copy_from_slice(&concrete);

        for (i, n) in func.flow.nodes.iter().enumerate() {
            let r = self.find(i as u32);
            match n.kind() {
                NodeKind::NodeParam => {
                    self.seed(Port::Param(n.index), r, self.all);
                    for (ri, rule) in self.cat.sources.iter().enumerate() {
                        let Some(kind) = &rule.endpoint else { continue };
                        let entered = func
                            .endpoints
                            .iter()
                            .find(|e| e.kind == *kind && e.params.contains(&n.index));
                        let Some(entry) = entered else { continue };
                        let port = Port::Endpoint(ri as u32, self.fid, n.index);
                        // A closed part of this parameter: a source row
                        // that reads one (the rule's path starts with it)
                        // carries the closed-set mark — the part can only
                        // hold one of a set of constants or the zero value.
                        // A whole-parameter rule reads a larger part and
                        // gets no stamp here; its flows below a closed part
                        // are marked at the finding seed, by their input
                        // path. The stamp rides the labels to the sink.
                        let closed = func
                            .endpoints
                            .iter()
                            .filter(|e| e.kind == *kind)
                            .flat_map(|e| e.closed.iter())
                            .any(|cp| {
                                cp.param == n.index && path_starts_closed(&rule.out.path, &cp.path)
                            });
                        // A whole-parameter rule (no path) keeps the path:
                        // the request is at the node or in a part of it, and
                        // a read below it composes to the input path at the
                        // endpoint parameter — `input.Label` reads as the
                        // path `.Label`. The precise path is what the
                        // closed parts of the parameter decide on (the seed
                        // of a finding checks its input path against them).
                        // A rule on a part keeps the old shape: it reads
                        // everything below the parameter and re-bases it to
                        // the rule's path, so the flows below the part keep
                        // their reach.
                        let whole = rule.out.path.items().is_empty() && !rule.out.path.rest();
                        let starts = entry.starts(n.index, &rule.out.path);
                        for (part, start) in starts.into_iter().enumerate() {
                            let proof = self.arena.alloc(
                                How::Endpoint {
                                    rule: ri as u32,
                                    func: self.fid,
                                    param: n.index,
                                    part: part as u32,
                                },
                                DerivId::NONE,
                            );
                            let g = Group {
                                mask: rule.kinds,
                                w: W::one(),
                                proof,
                                via: DerivId::NONE,
                            };
                            let to = Port::Node(r);
                            let mut row = Row::new(port, start.input, to, start.at, whole, vec![g]);
                            if rule.position != 0 {
                                row.labels = Labels::position(rule.position);
                            }
                            if closed {
                                row.labels = row.labels.then(&closed_set_label());
                            }
                            self.brings_data();
                            self.insert_at(row, Write::default(), Some(Moment::Start), None);
                        }
                    }
                    let c = Writes::of(n.type_class(), self.limits.object_writes);
                    self.roles
                        .entry(r)
                        .or_default()
                        .push(Role::Param(n.index, c));
                }
                NodeKind::NodeReceiver => {
                    self.seed(Port::Receiver, r, self.all);
                    let c = Writes::of(n.type_class(), self.limits.object_writes);
                    self.roles.entry(r).or_default().push(Role::Receiver(c));
                }
                NodeKind::NodeReturn => {
                    self.roles.entry(r).or_default().push(Role::Return(n.index))
                }
                NodeKind::NodeGlobal => {
                    if let Some(sym) = self.prog.symbol_id(&n.symbol) {
                        self.seed(Port::Global(sym), r, self.all);
                        self.roles.entry(r).or_default().push(Role::Global(sym));
                    }
                }
                NodeKind::NodeFuncRef => {
                    if let Some(g) = self.prog.func_by_iid(&n.func) {
                        self.seed(Port::FuncRef(g), r, self.all);
                    }
                }
                _ => {}
            }
        }
        self.seed_places();
        if self.limits.object_writes {
            self.find_objects();
        }
        if self.limits.shared_results {
            self.seed_results();
        }
        if self.limits.shared_variables {
            self.seed_variables();
        }
    }

    /// The per-step rows of the setup (copies, loads, stores, derivations,
    /// guards). Out of line: see `setup`.
    #[inline(never)]
    fn setup_steps(&mut self) {
        let func = self.func;
        for (si, st) in func.flow.steps.iter().enumerate() {
            let answered = crate::refuted::step(&func.iid, si as u32);
            if answered == Some(crate::refuted::Effect::Cut) {
                continue;
            }
            let (from, to) = (self.find(st.from), self.find(st.to));
            let (pf, pt) = (Port::Node(from), Port::Node(to));
            let to_class = self.class_of(st.to);
            let how = How::Step {
                func: self.fid,
                step: si as u32,
            };
            let all = self.all;
            let mut clear = None;
            let mut row = match st.op() {
                Op::Copy => {
                    let mut kinds = all;
                    let mut origin_fix = false;
                    let mut closed_mark = false;
                    let mut checked = Labels::none();
                    if let Some(g) = st.guard.as_ref() {
                        if g.test != 0 {
                            // A guard by a constant test. An equality test
                            // that says the value holds one of the constants
                            // marks the value: the copy passes, and the
                            // value carries the closed-set mark from here
                            // on. An origin test (ORIGIN_IN, SAME_ORIGIN)
                            // under the passing outcome is a read of
                            // `subject` on which the start of the URL is
                            // fixed: the copy passes all kinds, and the
                            // value loses the `start` position — the
                            // open_redirect class ends, every other class
                            // and label stays.
                            let t = &self.func.flow.tests[(g.test - 1) as usize];
                            if crate::ir::const_test_one_of(t, g.outcome()) {
                                // EQUALS and MAP_KEYS mark alike: both say
                                // the value holds a shape that carries no
                                // request text under the passing outcome —
                                // one of a set of constants, or one of the
                                // keys the map can hold.
                                if t.kind == ConstTestKind::ConstTestEquals as i32
                                    || t.kind == ConstTestKind::ConstTestMapKeys as i32
                                {
                                    self.stats.const_test_marks += 1;
                                    self.record_const_test_mark_site(g.test, t, g.outcome());
                                    closed_mark = true;
                                } else {
                                    self.stats.origin_test_fixes += 1;
                                    self.record_origin_test_fix_site(g.test, t, g.outcome());
                                    origin_fix = true;
                                }
                            }
                        } else {
                            // A guard by a call: each candidate that the
                            // catalog or the callee summary guards for this
                            // outcome and argument must clear the kinds, or
                            // give the value a label.
                            kinds &= !self.guard_cleared(g.site, g.outcome(), g.arg);
                            checked = self.passed_check(g);
                        }
                    }
                    if let Some(c) = &st.clear {
                        clear = Some(content_of(c));
                    }
                    if kinds == 0 {
                        continue;
                    }
                    let mut row = copy_row::<W>(pf, pt, kinds);
                    if closed_mark {
                        // The mark rides the labels like a summary label
                        // (`content_free`): the classes list `closed_set` as
                        // a barrier, so the finding through the value is cut
                        // from the default profile and the `all` profile
                        // keeps it with the mark.
                        row.labels.ty_clear = true;
                        row.labels.ty_add.insert("closed_set".to_string());
                    }
                    row.labels = row.labels.then(&checked);
                    if origin_fix {
                        // the URL start is fixed: the value cannot be the
                        // start of the URL any more, like a part that sits
                        // after a safe prefix. The mark rides the labels: a
                        // finding whose route passed here reports
                        // `origin_fixed`.
                        row.labels.pos_replace = POS_AFTER;
                        row.labels.origin_fixed = true;
                    }
                    row
                }
                Op::Load => {
                    let mut c = content_of(st.content.as_ref().unwrap());
                    // A load with unknown content from a map reads the map
                    // values: `m[k]` carries the content of the map, not
                    // the key. An unknown content would also match the
                    // `{key}` path, and a tainted key stored into the map
                    // would flow into the loaded value.
                    if c.kind() == crate::algebra::ContentKind::Unknown
                        && self.class_of(st.from) == TypeClass::TypeMap
                    {
                        c = Content::map_value();
                    }
                    load_row::<W>(pf, c, pt, all)
                }
                Op::Store => store_row::<W>(pf, content_of(st.content.as_ref().unwrap()), pt, all),
                Op::Derive => {
                    // The result type cuts nothing: a conversion keeps the
                    // value whatever it becomes (the type barrier of the
                    // sink classes is the catalog's decision now). Only a
                    // computation that makes a new value out of it stays
                    // cut: arithmetic, a comparison, a length.
                    match st.how() {
                        DeriveHow::DeriveArith
                        | DeriveHow::DeriveCompare
                        | DeriveHow::DeriveLen => continue,
                        DeriveHow::DeriveConvert => copy_row::<W>(pf, pt, all),
                        DeriveHow::DeriveSlice => {
                            // an extraction: the part cut out can begin with
                            // attacker text, whatever the source URL's shape
                            let mut row = copy_row::<W>(pf, pt, all);
                            row.labels.pos_add |= POS_START;
                            row
                        }
                        DeriveHow::DeriveConcat => {
                            // The position of this part in the built string:
                            // a part after a safe prefix cannot be the start
                            // of the URL (the open_redirect cut). A part with
                            // no position fact keeps the labels it had.
                            let mut row = derive_row::<W>(pf, pt, all);
                            if st.part > 0 {
                                let prefix = self
                                    .prog
                                    .consts
                                    .get(st.prefix as usize)
                                    .map(|s| s.as_str())
                                    .unwrap_or("");
                                if Self::safe_prefix(prefix, st.prefix_exact) {
                                    row.labels.pos_replace = POS_AFTER;
                                }
                            }
                            row
                        }
                        DeriveHow::DeriveOther => {
                            let mut row = derive_row::<W>(pf, pt, all);
                            row.labels.pos_add |= POS_START;
                            row
                        }
                        DeriveHow::DeriveLocalPath => {
                            let mut row = derive_row::<W>(pf, pt, all);
                            row.labels.ty_clear = true;
                            row.labels.ty_add.insert("local_path".to_string());
                            row
                        }
                        DeriveHow::DeriveTypeName | DeriveHow::DeriveAddress => {
                            // A printf-like element whose verb is %T or %p:
                            // the output holds none of the value's content
                            // (the type name, the address digits). The fact
                            // passes like a DERIVE_OTHER, and the mark rides
                            // the labels like a summary label (`content_free`,
                            // not plain): the classes list it as a barrier, so
                            // the finding through the element is cut from the
                            // default profile and the `all` profile keeps it
                            // with the mark.
                            let mut row = derive_row::<W>(pf, pt, all);
                            row.labels.pos_add |= POS_START;
                            row.labels.ty_clear = true;
                            row.labels.ty_add.insert("content_free".to_string());
                            row
                        }
                    }
                }
            };
            // A map, a slice or a pointer that is loaded from a content is the
            // object that the content holds: a write into it is a write into
            // that content. A message from a stream is a new object each time.
            if st.op() == Op::Load
                && !overwrites::of_stated_call(self.func, st.to)
                && matches!(
                    to_class,
                    TypeClass::TypeMap
                        | TypeClass::TypeCollection
                        | TypeClass::TypePointer
                        | TypeClass::TypeStructPointer
                )
            {
                let c = content_of(st.content.as_ref().unwrap());
                let back = store_row::<W>(pt, c, pf, all);
                self.add_cons(
                    to,
                    Cons::Step {
                        row: back,
                        how: How::WriteBack {
                            func: self.fid,
                            step: si as u32,
                        },
                        clear: None,
                    },
                );
            }
            if self.limits.object_writes {
                self.object_steps(si as u32, from, to);
            }
            // A label-only field row: at a matching LOAD the loaded value
            // gets the label effect — a position name replaces the
            // position set, a type label adds a simple label. No kind is
            // added: the row is not a source. The labels ride on the load
            // row, so every fact that composes through the load gets them
            // (the same match as a field source: empty decl_types never
            // matches).
            if st.op() == Op::Load && !st.decl_types.is_empty() {
                let c = content_of(st.content.as_ref().unwrap());
                if c.kind() == crate::algebra::ContentKind::Field {
                    let prop = self.prog.fields[c.payload() as usize].name.clone();
                    if let Some(rules) = self.cat.field_labels_index.get(&prop) {
                        for i in rules {
                            let fl = &self.cat.field_labels[*i as usize];
                            if !st.decl_types.contains(&fl.target.type_id) {
                                continue;
                            }
                            row.labels = row.labels.then(&fl.labels);
                            self.stats
                                .field_labels_applied
                                .entry(fl.target.spec.clone())
                                .and_modify(|n| *n += 1)
                                .or_insert(1);
                        }
                    }
                }
            }
            if answered == Some(crate::refuted::Effect::Converted) {
                row.labels.ty_clear = true;
                row.labels.ty_add.insert("converted".to_string());
            }
            self.add_cons(from, Cons::Step { row, how, clear });
            // A field (property) row: a LOAD/STORE step of a declared
            // property whose `decl_types` hold the row's type is a catalog
            // source or sink. One lookup per step with a field content, by
            // the property name; empty `decl_types` matches nothing. The
            // diagnostic counters may recount when a function is solved
            // twice (the facts-bound retry).
            if matches!(st.op(), Op::Load | Op::Store) && !st.decl_types.is_empty() {
                let c = content_of(st.content.as_ref().unwrap());
                if c.kind() == crate::algebra::ContentKind::Field {
                    let prop = self.prog.fields[c.payload() as usize].name.clone();
                    let index = match st.op() {
                        Op::Load => &self.cat.field_sources,
                        _ => &self.cat.field_sinks,
                    };
                    if let Some(rules) = index.get(&prop) {
                        for i in rules {
                            let (spec, ok) = match st.op() {
                                Op::Load => {
                                    let s = &self.cat.sources[*i as usize];
                                    match &s.field {
                                        Some(f) => {
                                            (f.spec.clone(), st.decl_types.contains(&f.type_id))
                                        }
                                        None => continue,
                                    }
                                }
                                _ => {
                                    let s = &self.cat.sinks[*i as usize];
                                    match &s.field {
                                        Some(_) if s.family.is_empty() => continue,
                                        Some(f) => {
                                            (f.spec.clone(), st.decl_types.contains(&f.type_id))
                                        }
                                        None => continue,
                                    }
                                }
                            };
                            if !ok || st.op() == Op::Load && self.reads_own_value(si as u32) {
                                continue;
                            }
                            self.stats
                                .field_rows_matched
                                .entry(format!(
                                    "{} {spec}",
                                    if st.op() == Op::Load {
                                        "source"
                                    } else {
                                        "sink"
                                    }
                                ))
                                .and_modify(|n| *n += 1)
                                .or_insert(1);
                            if st.op() == Op::Load {
                                let s = &self.cat.sources[*i as usize];
                                let proof = self.arena.alloc(
                                    How::Field {
                                        rule: Rule::Source(*i),
                                        func: self.fid,
                                        step: si as u32,
                                    },
                                    DerivId::NONE,
                                );
                                let g = Group {
                                    mask: s.kinds,
                                    w: W::one(),
                                    proof,
                                    via: DerivId::NONE,
                                };
                                let port = Port::Src(*i, self.prog.step_gid(self.fid, si as u32));
                                let gone = self.renewed_below(si as u32, port);
                                let mut row = Row::new(
                                    port,
                                    Path::EMPTY,
                                    Port::Node(to),
                                    s.out.path.leave_out(gone),
                                    false,
                                    vec![g],
                                );
                                // a source that names a part of a URL
                                // starts where the catalog says
                                if s.position != 0 {
                                    row.labels = Labels::position(s.position);
                                }
                                self.stats.field_sources_made += 1;
                                let at = self.step_moment(si as u32);
                                self.insert_at(row, Write::default(), at, None);
                            } else {
                                // a field sink is a constraint on the stored
                                // value's node, like a call sink's row is on
                                // the argument's node: the composition with
                                // the arriving fact stamps the field hop
                                let how = How::Field {
                                    rule: Rule::Sink(*i),
                                    func: self.fid,
                                    step: si as u32,
                                };
                                let proof = self.arena.alloc(how.clone(), DerivId::NONE);
                                let g = Group {
                                    mask: all,
                                    w: W::one(),
                                    proof,
                                    via: DerivId::NONE,
                                };
                                let row = Row::new(
                                    Port::Node(from),
                                    Path::EMPTY,
                                    Port::Sink(*i, self.prog.step_gid(self.fid, si as u32), 0),
                                    Path::EMPTY,
                                    false,
                                    vec![g],
                                );
                                self.add_cons(
                                    from,
                                    Cons::Step {
                                        row,
                                        how,
                                        clear: None,
                                    },
                                );
                            }
                        }
                    }
                }
            }
        }
    }

    fn site_candidates(&self, si: u32) -> Vec<Candidate> {
        self.func.candidates_for(si, &self.concrete)
    }

    /// The guess that an interface call reaches this one of its targets.
    fn dispatch_guess(&self, site: u32, to: &Candidate) -> Guess {
        let of_name = || {
            self.prog
                .receiver_type(self.prog.callee_name(to.callee))
                .unwrap_or(0)
        };
        match if to.recv_type == 0 {
            of_name()
        } else {
            to.recv_type
        } {
            ty if ty != 0 && self.limits.object_types => Guess::Type {
                ty,
                counted: self.limits.count_notes,
            },
            _ => Guess::Disp {
                site,
                target: self.prog.callee_id(to.callee),
            },
        }
    }

    /// Does the call of `cand` at the site `gsite` carry knowledge of its
    /// own: a body, or a catalog row of any kind under one of the names the
    /// row matcher gives the call? The bodyless default is the answer only
    /// when no candidate of the site carries knowledge (see `setup_site`).
    fn candidate_modeled(&self, gsite: u32, cand: crate::ir::Callee) -> bool {
        if let crate::ir::Callee::Func(g) = cand {
            if self.prog.funcs[g as usize].has_body() {
                return true;
            }
        }
        let name = self.prog.callee_name(cand);
        let names = super::row_names(self.prog, self.cat, gsite, name);
        names.iter().any(|n| self.cat.names_callee(n))
    }

    /// The input path of a sink row at one call site: the row's path when
    /// the row has no `path_types`, or when the static type of the argument
    /// node names one of the listed types; else the whole read. The type of
    /// an argument node that an interface conversion wrote (the boxing of a
    /// builder value into an `any` parameter) is the parameter's type, so
    /// the concrete type the copy fixpoint gives wins; the node's own type
    /// is the fallback. An argument node without a type fact gives the
    /// whole read too: the gate never filters on unknown — a split nobody
    /// can prove applies is a wide read.
    /// The result node that a sink row with `via` reads at a site of this
    /// function: the rendering of the row's argument by the row's method,
    /// when the loader added one (`add_render_sites`). `None`: the row has
    /// no `via`, or the argument's type was not known or has no such method
    /// with a body, and the argument is read itself.
    #[inline(never)]
    fn rendered_arg(&self, gsite: u32, s: &crate::catalog::Sink) -> Option<u32> {
        let m = s.via.as_deref()?;
        let (fi, si) = self.prog.site_of_gid(gsite);
        if fi != self.fid {
            return None;
        }
        self.prog.funcs[fi as usize].sites[si as usize]
            .renders
            .iter()
            .find(|r| r.arg == s.arg && r.method == m && r.result == s.via_result)
            .map(|r| r.node)
    }

    #[inline(never)]
    fn sink_in_path(&self, s: &crate::catalog::Sink, a: u32) -> crate::algebra::Path {
        if s.path_types.is_empty() {
            return s.path;
        }
        let t = match self.concrete.get(a as usize).copied().unwrap_or(0) {
            0 => match self.func.flow.nodes.get(a as usize) {
                Some(n) if n.r#type != 0 => n.r#type,
                _ => 0,
            },
            t => t,
        };
        if t != 0 {
            if let Some(name) = self.prog.types.get(t as usize) {
                if s.path_types.iter().any(|p| p == name) {
                    return s.path;
                }
            }
        }
        crate::algebra::Path::EMPTY
    }

    fn setup_site(&mut self, si: u32) {
        // the per-site work before the instances (the site copy, the node
        // lookup, the candidates that the concrete type keeps) is part of
        // the catalog match of the site
        let t_pre = std::time::Instant::now();
        let site = self.func.flow.sites[si as usize].clone();
        let gsite = self.prog.site_gid(self.fid, si);
        let args: Vec<u32> = site.args.iter().map(|a| self.find(*a)).collect();
        let results: Vec<u32> = site.results.iter().map(|a| self.find(*a)).collect();
        if site.dispatch() == Dispatch::FuncValue {
            let n = self.find(site.func_value);
            self.add_cons(n, Cons::FuncValue { site: si });
            // The open call of a value that sits under a parameter or the
            // receiver: the row keeps the call open at the location where
            // the value sits. A caller that knows which function value is
            // under that location closes the port; a caller that does not
            // know it leaves it open, and a port that is still open at the
            // top is no finding.
            for (b, loc) in self.value_locations(site.func_value) {
                if self.limits.exact_callbacks {
                    self.open_call(si, b, loc, W::one());
                    continue;
                }
                if !self
                    .once
                    .insert((gsite, Port::Fn(b, loc, [None; MAX_CONT_DEPTH]), 2))
                {
                    continue;
                }
                let has_recv = self.has_recv;
                for (a, &arg) in args.iter().enumerate() {
                    let p = Port::fn_at(b, loc, &[Cont::Parameter(a as u32)]);
                    let row = copy_row::<W>(Port::Node(arg), p, self.all);
                    let how = self.mk_dyn(self.fid, si, Some(p), None);
                    self.add_cons(
                        arg,
                        Cons::Step {
                            row,
                            how,
                            clear: None,
                        },
                    );
                }
                // The result of the call flows to the results of the site.
                // With no result the row only marks that the body calls the
                // value at this location: the port stays where it is, so no
                // value is said to come back to the function's return. The
                // open-port bound applies here too: the guess names this
                // function as the callee — it is the one that calls the
                // value at the value's position.
                let p = Port::fn_at(b, loc, &[Cont::ReturnValue]);
                let pos = match b {
                    Base::Receiver => 0,
                    Base::Param(i) => i + has_recv as u32,
                };
                if results.is_empty() {
                    let proof = self
                        .arena
                        .alloc(self.mk_dyn(self.fid, si, Some(p), None), DerivId::NONE);
                    let g = Group {
                        mask: self.all,
                        w: W::one(),
                        proof,
                        via: DerivId::NONE,
                    };
                    let row = Row::new(p, Path::EMPTY, p, Path::EMPTY, true, vec![g]);
                    let row = self.open_port_bound(row, self.fid, pos);
                    self.insert(row);
                }
                for (j, _) in results.iter().enumerate() {
                    let proof = self
                        .arena
                        .alloc(self.mk_dyn(self.fid, si, Some(p), None), DerivId::NONE);
                    let g = Group {
                        mask: self.all,
                        w: W::one(),
                        proof,
                        via: DerivId::NONE,
                    };
                    let row = Row::new(
                        p,
                        Path::EMPTY,
                        Port::Return(j as u32),
                        Path::EMPTY,
                        true,
                        vec![g],
                    );
                    let row = self.open_port_bound(row, self.fid, pos);
                    self.insert(row);
                }
            }
            self.setup_catalog_ns += t_pre.elapsed().as_nanos() as u64;
            return;
        }
        let cands = self.site_candidates(si);
        self.setup_catalog_ns += t_pre.elapsed().as_nanos() as u64;
        let many = cands.len() > 1;
        // An interface call dispatches to the implementations the frontend
        // lists (their bodies or catalog rows). When any candidate carries
        // that knowledge, the bodyless default of an UNMODELED candidate
        // says nothing true about the call — it moves the whole value into
        // the result beside the modeled knowledge of the others (the shape
        // that turned one `sqlizer.ToSql()` call into hundreds of false
        // sql records) — so it is skipped. The default stays when NO
        // candidate has a row or a body: then it is all the call says.
        let iface_default_off = site.dispatch() == Dispatch::Interface
            && cands
                .iter()
                .any(|c| self.candidate_modeled(gsite, c.callee));
        for c in cands {
            if iface_default_off && !self.candidate_modeled(gsite, c.callee) {
                self.stats.iface_default_skipped += 1;
                continue;
            }
            let extra = if many {
                W::guess(self.dispatch_guess(gsite, &c))
            } else {
                W::one()
            };
            self.make_instance(
                gsite,
                c.callee,
                args.clone(),
                results.clone(),
                site.has_receiver,
                extra,
                None,
            );
        }
    }

    // ---- guards ----

    /// Records one marked constant-test copy for the diagnostic list (the
    /// first 200 only): where the guard sat, what the test compared, and
    /// how it read. The list explains the marks; it changes no verdict.
    fn record_const_test_mark_site(
        &mut self,
        test: u32,
        t: &crate::proto::ConstTest,
        outcome: crate::proto::Outcome,
    ) {
        if self.stats.const_test_mark_sites.len() >= MOST_TEST_SITES {
            return;
        }
        let consts = t
            .consts
            .iter()
            .filter_map(|&c| {
                let n = self.func.flow.nodes.get(c as usize)?;
                (n.kind == crate::proto::NodeKind::NodeConst as i32)
                    .then(|| self.prog.consts[n.const_text as usize].clone())
            })
            .collect();
        self.stats.const_test_mark_sites.push(ConstTestMarkSite {
            function: self.func.name.clone(),
            site: format!("{}:{}", self.func.file, self.func.line),
            test,
            outcome: if outcome == crate::proto::Outcome::True {
                "true".to_string()
            } else {
                "false".to_string()
            },
            negated: t.negated,
            consts,
        });
    }

    /// One origin-fixed copy (first 200 only): where the guard sat, what
    /// the test compared, and how it read. The list explains the fixes; it
    /// changes no verdict.
    fn record_origin_test_fix_site(
        &mut self,
        test: u32,
        t: &crate::proto::ConstTest,
        outcome: crate::proto::Outcome,
    ) {
        if self.stats.origin_test_fix_sites.len() >= MOST_TEST_SITES {
            return;
        }
        let kind = match ConstTestKind::try_from(t.kind) {
            Ok(ConstTestKind::ConstTestSameOrigin) => "same_origin",
            _ => "origin_in",
        };
        let consts = t
            .consts
            .iter()
            .filter_map(|&c| {
                let n = self.func.flow.nodes.get(c as usize)?;
                (n.kind == crate::proto::NodeKind::NodeConst as i32)
                    .then(|| self.prog.consts[n.const_text as usize].clone())
            })
            .collect();
        self.stats.origin_test_fix_sites.push(OriginTestFixSite {
            function: self.func.name.clone(),
            site: format!("{}:{}", self.func.file, self.func.line),
            test,
            kind: kind.to_string(),
            outcome: if outcome == crate::proto::Outcome::True {
                "true".to_string()
            } else {
                "false".to_string()
            },
            negated: t.negated,
            consts,
        });
    }

    /// The kinds that a guard record clears. Each candidate must clear them.
    fn guard_cleared(&self, site: u32, outcome: crate::proto::Outcome, arg: u32) -> KindSet {
        let cands = &self.func.sites[site as usize].candidates;
        let mut result: Option<KindSet> = None;
        for c in cands {
            let name = self.prog.callee_name(c.callee);
            let mut m = 0;
            for gi in self.cat.rule_named(crate::catalog::RuleKind::Guard, name) {
                let g = &self.cat.guards[gi as usize];
                if g.outcome == outcome && g.arg == arg {
                    m |= g.clears;
                }
            }
            if let Callee::Func(g) = c.callee {
                if let Some(s) = self.callees.summary(g) {
                    for gr in &s.guards {
                        if gr.outcome == outcome && gr.arg == arg {
                            m |= gr.kinds;
                        }
                    }
                }
            }
            result = Some(result.map_or(m, |r| r & m));
        }
        result.unwrap_or(0)
    }

    // ---- instances ----

    fn pos_port(has_receiver: bool, a: u32) -> Port {
        Port::at_position(has_receiver, a)
    }

    fn arg_out_port(has_receiver: bool, a: u32) -> Port {
        Port::out_at_position(has_receiver, a)
    }

    /// A dynamic proof: the marker of a call of a function value that this
    /// solve saw. The site is a local site of the function: the route names
    /// the call by this function's own sites.
    fn mk_dyn(&self, func: u32, site: u32, port: Option<Port>, cap: Option<Path>) -> How {
        let _ = self;
        How::Dynamic {
            func,
            site,
            port,
            cap,
        }
    }

    /// Where the function value at `start` sits, as the summary can name it:
    /// a walk backwards over copies and loads to a parameter or the receiver,
    /// with the contents read on the way. A value that is computed (a store,
    /// a derive, a call result) has no location the summary can bind.
    fn value_locations(&mut self, start: u32) -> Vec<(Base, Path)> {
        let mut out = std::collections::BTreeMap::new();
        let mut seen = std::collections::BTreeSet::new();
        // the path grows from the value towards its base: a load prepends
        // the content it read
        let mut work = vec![(start, Vec::new())];
        while let Some((n, path)) = work.pop() {
            if !seen.insert(n) || path.len() > K {
                continue;
            }
            match self.func.flow.nodes[n as usize].kind() {
                NodeKind::NodeParam => {
                    let (p, _) = Path::from_items(&path, false);
                    out.insert((Base::Param(self.func.flow.nodes[n as usize].index), p), ());
                }
                NodeKind::NodeReceiver => {
                    let (p, _) = Path::from_items(&path, false);
                    out.insert((Base::Receiver, p), ());
                }
                _ => {
                    for st in &self.func.flow.steps {
                        if self.find(st.to) != n {
                            continue;
                        }
                        match st.op() {
                            Op::Copy => work.push((self.find(st.from), path.clone())),
                            Op::Load => {
                                let c = content_of(st.content.as_ref().unwrap());
                                let mut np = vec![c];
                                np.extend_from_slice(&path);
                                work.push((self.find(st.from), np));
                            }
                            _ => {}
                        }
                    }
                }
            }
        }
        out.into_keys().collect()
    }

    /// The path of a catalog place at the call site `gsite`, with the keys that
    /// the arguments of the call give.
    fn keyed_path(&mut self, gsite: u32, path: Path, keyed: &[crate::catalog::Keyed]) -> Path {
        if keyed.is_empty() {
            return path;
        }
        let flow = &self.func.flow;
        let origins = (self.copy_origins).get_or_insert_with(|| argument_keys::origins(flow));
        let args = &flow.sites[self.prog.site_of_gid(gsite).1 as usize].args;
        let key =
            |arg: u32| argument_keys::key_of(self.prog, flow, origins, *args.get(arg as usize)?);
        argument_keys::at_call(self.cat, path, keyed, key)
    }

    /// The rows that a callee without a body gives: catalog summary rows if
    /// there are rows for it, else the typed default.
    /// The stamp of a typed value: what the declared type and the class of
    /// the node put on the label set. One builder for every stamp that a
    /// type gives — the barrier stamp of a node and the typed default of a
    /// result — so a type fact only ADDS knowledge: the set with the fact
    /// is a superset of the set without it, and a class cut decided
    /// without the fact stands with it too. The set holds the coarse class
    /// names that are barrier names (the class labels the value carries
    /// without the fact), the type name when a class lists it as a barrier
    /// type, and — when the type can hold no text and the path goes
    /// through parts the type describes — `text_free` and the type stamp
    /// `simple:<type>`. A type that adds nothing stamps nothing: the value
    /// then carries the labels it had, unchanged (a `ty_clear` on a type
    /// that proves no cut would wash the barrier labels off the value — a
    /// bodyless `uuid.UUID.String()` would clear the UUID barrier the
    /// receiver carries, and the log class would lose its cut).
    fn typed_value_stamp(&self, classes: &[TypeClass], type_idx: u32, path_ok: bool) -> Labels {
        let mut names: std::collections::BTreeSet<String> = Default::default();
        if !self.cat.barrier_names.is_empty() {
            // one of several values can be of another class
            for c in classes.iter().filter(|_| classes.len() == 1) {
                let name = crate::catalog::type_class_name(*c);
                if self.cat.barrier_names.contains(name) {
                    names.insert(name.to_string());
                }
            }
            if type_idx != 0 {
                if let Some(t) = self.prog.types.get(type_idx as usize) {
                    if self.cat.barrier_names.contains(t) {
                        names.insert(t.clone());
                    }
                }
            }
        }
        // The text-free mark and the type stamp name the value AT the
        // path: they apply only when the path goes through parts the
        // declared type describes. A fact that rides a content key or an
        // unknown part carries no type stamp (the plain barrier names
        // above stamp whatever the path is).
        if self.prog.has_text_free_types
            && type_idx != 0
            && path_ok
            && self.prog.text_free_types.contains(&type_idx)
        {
            names.insert("text_free".to_string());
            if let Some(t) = self.prog.types.get(type_idx as usize) {
                names.insert(format!("simple:{t}"));
            }
        }
        if names.is_empty() {
            Labels::none()
        } else {
            Labels {
                ty_clear: true,
                ty_add: names.into(),
                ..Labels::default()
            }
        }
    }

    /// The classes of the result node `rnode` of function `fnode`: the
    /// copy fixpoint of the current function when the node lives there,
    /// else the node's own class (a result node a call writes keeps its
    /// own class).
    fn result_classes_of(&mut self, fnode: u32, rnode: u32) -> Vec<TypeClass> {
        if fnode == self.fid {
            return self.value_classes_of(rnode).to_vec();
        }
        self.prog
            .funcs
            .get(fnode as usize)
            .and_then(|f| f.flow.nodes.get(rnode as usize))
            .map(|n| vec![n.type_class()])
            .unwrap_or_default()
    }

    /// `default_result_stamp` for the result node `rnode` of function
    /// `fnode`: the same lookup, for the function that holds the call.
    fn default_result_stamp_at(&mut self, fnode: u32, rnode: u32) -> Labels {
        let t = match self
            .prog
            .funcs
            .get(fnode as usize)
            .and_then(|f| f.flow.nodes.get(rnode as usize))
        {
            Some(n) if n.r#type != 0 => n.r#type,
            // the concrete map is a solve state of the current function
            // only: a foreign result node gets no fallback
            _ if fnode == self.fid => self.concrete.get(rnode as usize).copied().unwrap_or(0),
            _ => 0,
        };
        let classes = self.result_classes_of(fnode, rnode);
        self.typed_value_stamp(&classes, t, true)
    }

    fn default_result_stamp(&mut self, rnode: u32) -> Labels {
        self.default_result_stamp_at(self.fid, rnode)
    }

    /// The rule of the catalog for a call that prints its arguments.
    fn printer_of(&self, gsite: u32, names: &[String], class: Option<&str>) -> Option<u8> {
        if self.cat.prints.is_empty() {
            return None;
        }
        let (f, si) = self.prog.site_of_gid(gsite);
        let func = &self.prog.funcs[f as usize];
        crate::prints::rule_of(
            self.prog,
            self.cat,
            func,
            &func.flow.sites[si as usize].args,
            names,
            class,
            false,
        )
    }

    fn model_rows(
        &mut self,
        gsite: u32,
        cid: u32,
        names: &[String],
        args: &[u32],
        results: &[u32],
        has_recv: bool,
        printer: Option<u8>,
    ) -> (Vec<Row<W>>, bool) {
        use crate::catalog::RuleKind;
        let mut rows = Vec::new();
        let mut modeled = false;
        let mut called: BTreeSet<Port> = BTreeSet::new();
        for i in self.cat.rules_named(RuleKind::Summary, names) {
            let s = &self.cat.summaries[i as usize];
            modeled = true;
            let mut place_port = |p: &crate::catalog::Place| {
                use crate::catalog::Slot;
                match p.slot {
                    Slot::Arg(n) => Self::pos_port(has_recv, n),
                    Slot::ArgOut(n) => Self::arg_out_port(has_recv, n),
                    Slot::Return(j) => Port::Return(j),
                    Slot::CallParam(n, k) => {
                        let func = self.keyed_path(gsite, p.func, &p.func_keyed);
                        Port::call_at_position(has_recv, n, func, Cont::Parameter(k))
                    }
                    Slot::CallReturn(n, j) => {
                        let func = self.keyed_path(gsite, p.func, &p.func_keyed);
                        Port::call_at_position(has_recv, n, func, Cont::result(j))
                    }
                }
            };
            let (pi, po) = (place_port(&s.from), place_port(&s.to));
            let proof = self.arena.alloc(
                How::Model {
                    rule: Rule::Summary(i),
                    site: gsite,
                },
                DerivId::NONE,
            );
            let w = {
                use crate::catalog::Slot;
                match (s.guessed, s.from.slot, s.to.slot) {
                    (true, Slot::Arg(i), Slot::Return(j)) => {
                        W::guess(Guess::RemoteResult { callee: cid, i, j })
                    }
                    (true, Slot::Arg(arg), Slot::ArgOut(target)) => W::guess(Guess::LeafOut {
                        callee: cid,
                        arg,
                        target,
                    }),
                    (true, _, Slot::CallParam(arg, _)) | (true, Slot::CallReturn(arg, _), _) => {
                        W::guess(Guess::Calls { callee: cid, arg })
                    }
                    _ => W::one(),
                }
            };
            let g = Group {
                mask: self.all,
                w,
                proof,
                via: DerivId::NONE,
            };
            let mut from_path = self.keyed_path(gsite, s.from.path, &s.from.keyed);
            if let Some(p) =
                printer.filter(|_| !s.keeps_value && crate::prints::is_text(&s.from, &s.to))
            {
                from_path = from_path.printed_by(p);
            }
            let to_path = self.keyed_path(gsite, s.to.path, &s.to.keyed);
            let mut row = Row::new(pi, from_path, po, to_path, s.keeps_value, vec![g]);
            // the label the row puts on the value it moves (a URL position
            // or a barrier label like `digest`)
            row.labels = s.labels;
            // The row does not say if the result is a copy of the argument (a
            // clone of a map). A value that the call puts into an object, or
            // takes out of one, is no copy.
            row.labels.copied = self.limits.object_writes
                && s.keeps_value
                && !s.same
                && from_path.is_itself() == to_path.is_itself();
            // The callee calls a function value that this function can have
            // from its own caller. The caller learns it from the result of
            // the call, and a row about a parameter alone has none.
            if let (true, Port::Fn(b, loc, [Some(Cont::Parameter(_)), ..])) =
                (self.limits.exact_callbacks, po)
            {
                let call = Port::fn_at(b, loc, &[Cont::ReturnValue]);
                if called.insert(call) {
                    rows.push(Row::new(
                        call,
                        Path::EMPTY,
                        call,
                        Path::EMPTY,
                        true,
                        row.groups.clone(),
                    ));
                }
            }
            rows.push(row);
        }
        // A callee with only source or sink rows (no row that moves a
        // value) still gets the typed default below: the sink or source
        // says what the call is, not what it does to the values. Only a
        // summary (a propagation row) or a neutral row replaces the
        // default: a neutral row says the callee moves nothing. One rule
        // for the solver and the checker (`Catalog::default_parts`): on a
        // source or sink row the default keeps only its result part — the
        // row says what the call consumes or makes, not that it changes
        // its arguments, so no write into the receiver or a pointer
        // argument.
        let parts = self.cat.default_parts(names);
        if parts == crate::catalog::DefaultParts::None {
            modeled = true;
        }
        if modeled {
            return (rows, true);
        }
        // At a remote site (a generated client stub: the callee lives in
        // another service) the typed default leaf is a guess about what
        // the other service does with the argument, so it carries the
        // `RemoteResult` guess and the `remote_result` mark instead of
        // the plain default. An explicit catalog row on the callee still
        // wins: the row says what the call does, no guess.
        let (site_f, site_i) = self.prog.site_of_gid(gsite);
        let remote = self.prog.funcs[site_f as usize].sites[site_i as usize].remote;
        let service = remote
            || names
                .first()
                .is_some_and(|n| crate::ir::is_service_method(n));
        if service && self.limits.silent_services {
            return (rows, true);
        }
        let remote_site = parts == crate::catalog::DefaultParts::Full && remote;
        if remote_site {
            self.stats.remote_leaf_sites.insert(gsite);
        }
        // typed default
        for (a, an) in args.iter().enumerate() {
            let ac = self.class_of(*an);
            for (j, rn) in results.iter().enumerate() {
                let rc = self.class_of(*rn);
                let typed = ac != TypeClass::TypeOpaque && rc != TypeClass::TypeOpaque;
                if !default_passes(ac, rc, self.limits.wrapped_errors) {
                    continue;
                }
                let leaf = |callee: u32, i: u32, j: u32| {
                    if remote_site {
                        W::guess(Guess::RemoteResult { callee, i, j })
                    } else {
                        W::guess(Guess::Leaf { callee, i, j })
                    }
                };
                let mut w = leaf(cid, a as u32, j as u32);
                if !typed {
                    w = w.times(&W::guess(Guess::Untyped(cid)));
                }
                let how = if remote_site {
                    How::Remote {
                        site: site_i,
                        callee: cid,
                        i: a as u32,
                        j: j as u32,
                    }
                } else {
                    How::Default {
                        callee: cid,
                        i: a as u32,
                        j: j as u32,
                    }
                };
                let proof = self.arena.alloc(how, DerivId::NONE);
                let g = Group {
                    mask: self.all,
                    w,
                    proof,
                    via: DerivId::NONE,
                };
                let mut row = Row::new(
                    Self::pos_port(has_recv, a as u32),
                    Path::DEEP,
                    Port::Return(j as u32),
                    Path::EMPTY,
                    false,
                    vec![g],
                );
                // the typed default names the result's declared type
                let stamp = self.default_result_stamp(*rn);
                if !stamp.is_none() {
                    row.labels = stamp;
                }
                rows.push(row);
            }
        }
        // the wider typed default: writes into the receiver or a pointer
        // argument; only for a callee with no row at all — a source or
        // sink row takes this part away (see `default_parts` above)
        let classes: Vec<TypeClass> = args.iter().map(|n| self.class_of(*n)).collect();
        if parts != crate::catalog::DefaultParts::Full {
            return (rows, false);
        }
        for (a, t) in leaf_out_pairs(has_recv, &classes) {
            let w = W::guess(Guess::LeafOut {
                callee: cid,
                arg: a,
                target: t,
            });
            let proof = self.arena.alloc(
                How::DefaultOut {
                    callee: cid,
                    arg: a,
                    target: t,
                },
                DerivId::NONE,
            );
            let g = Group {
                mask: self.all,
                w,
                proof,
                via: DerivId::NONE,
            };
            self.stats.leaf_out_sites.insert(gsite);
            rows.push(Row::new(
                Port::at_position(has_recv, a),
                Path::DEEP,
                Port::out_at_position(has_recv, t),
                Path::EMPTY,
                false,
                vec![g],
            ));
        }
        (rows, false)
    }

    fn make_instance(
        &mut self,
        gsite: u32,
        cand: Callee,
        args: Vec<u32>,
        results: Vec<u32>,
        has_recv: bool,
        extra: W,
        open_root: Option<(u32, u32)>,
    ) -> usize {
        let cid = self.prog.callee_id(cand);
        let name = self.prog.callee_name(cand).to_string();
        // one clock for the whole instance; the boundaries split it into the
        // catalog match and the reads of the callee rows, and the clock reads
        // stay inside the parts that follow them
        let t0 = std::time::Instant::now();
        // A function value that the call gets is no method of the interface
        // that the call names: a row on the interface method says nothing
        // about it.
        let names = if open_root.is_some() && self.limits.exact_callbacks {
            vec![name.clone()]
        } else {
            super::row_names(self.prog, self.cat, gsite, &name)
        };
        // A closed site with no targets cannot run: every row it applies
        // carries the `unreachable_call` mark (a mark on the finding, no
        // class cut).
        let unreachable_site = {
            let (fi, si) = self.prog.site_of_gid(gsite);
            self.prog.funcs[fi as usize].sites[si as usize].unreachable
        };
        let un_label = unreachable_site.then(super::unreachable_call_label);
        let printer = self.printer_of(gsite, &names, None);
        let b_pre = t0.elapsed().as_nanos() as u64;
        let mut kind = InstKind::Body;
        let mut rows: Vec<Row<W>> = match cand {
            Callee::Func(g) if self.prog.funcs[g as usize].has_body() => {
                // Row wins where a SUMMARY row exists, body otherwise: a
                // callee that a summary row models uses its rows even when
                // it has a body in scope — the rows are the curated
                // knowledge (a label, a sanitizer, a shape the body's own
                // summary does not carry), and the body summary must not
                // replace them. A NEUTRAL row only says "no data flow",
                // which a real body already says for itself, and only the
                // body carries the call edges of its own call sites (a
                // router registration calls the handler; no catalog row
                // form says that a callee calls a function-value
                // argument) — so a neutral-only row lets the body stand
                // and keeps guarding the bodyless default.
                if names
                    .iter()
                    .any(|n| self.cat.any_named(crate::catalog::RuleKind::Summary, n))
                {
                    self.stats.rows_over_body += 1;
                    let (rows, modeled) =
                        self.model_rows(gsite, cid, &names, &args, &results, has_recv, printer);
                    kind = if modeled {
                        InstKind::Model
                    } else {
                        InstKind::Default
                    };
                    rows
                } else {
                    match self.callees.summary(g) {
                        Some(s) => {
                            self.callee_rows_read += s.rows.len() as u64;
                            if s.rows.len() as u64 > self.max_callee_rows {
                                self.max_callee_rows = s.rows.len() as u64;
                                self.max_callee = cid;
                            }
                            let mut rows = s.rows.clone();
                            // the proofs of the summary rows live in the
                            // long-lived arena of the run; copy them into the
                            // arena of this solve, so every id that the facts
                            // and derivations of this solve carry is one of
                            // this solve
                            self.translate_rows(g, &mut rows);
                            rows
                        }
                        None => Vec::new(),
                    }
                }
            }
            _ => {
                let (rows, modeled) =
                    self.model_rows(gsite, cid, &names, &args, &results, has_recv, printer);
                kind = if modeled {
                    InstKind::Model
                } else {
                    InstKind::Default
                };
                rows
            }
        };
        let (cut_fn, cut_site) = self.prog.site_of_gid(gsite);
        let cut_iid = self.prog.funcs[cut_fn as usize].iid.clone();
        let cut = crate::refuted::moves(&cut_iid, cut_site, &name);
        if !cut.is_empty() {
            use crate::refuted::Effect;
            let mut conv = Labels::none();
            conv.ty_clear = true;
            conv.ty_add.insert("converted".to_string());
            rows.retain_mut(|r| {
                let i = super::port_token(self.prog, &r.in_port);
                let o = super::port_token(self.prog, &r.out_port);
                let e = cut
                    .iter()
                    .filter(|(ci, co, _)| *ci == i && *co == o)
                    .map(|x| x.2)
                    .max();
                if e == Some(Effect::Converted) {
                    r.labels = r.labels.then(&conv);
                }
                e != Some(Effect::Cut)
            });
        }
        if let Some(l) = &un_label {
            for r in rows.iter_mut() {
                r.labels = r.labels.then(l);
            }
        }
        // A handler from a big table changes the object that it belongs to.
        // Nobody reads this object here, and each handler has another one:
        // the facts of these writes would be most of the facts.
        if let Callee::Func(g) = cand {
            if open_root.is_some() && self.of_a_big_table.contains(&g) {
                let ndecl = self.prog.funcs[g as usize].ndecl;
                rows.retain(|r| !matches!(r.out_port, Port::ArgOut(k) if k >= ndecl));
            }
        }
        let sinks = self.sinks_at(gsite, &names, &args);
        self.drop_rows_of_reported_sinks(&sinks, &mut rows);
        let b_rows = t0.elapsed().as_nanos() as u64;
        // the names and the match against the catalog are a catalog match
        self.setup_catalog_ns += b_pre;
        match kind {
            // the clone of the summary rows is a read of the callee rows
            InstKind::Body => self.setup_callee_rows_ns += b_rows - b_pre,
            // the catalog rows that a model gives are a catalog match
            _ => self.setup_catalog_ns += b_rows - b_pre,
        }
        // the catalog match covers everything up to the sources and sinks
        // below, apart from the reads of the callee rows, which carry their
        // own timer
        self.callee_rows += rows.len() as u64;
        // The extra arguments of a call beyond the declared parameters of a
        // callee with a body (JavaScript drops them; an opening binds the
        // captures on purpose and is not counted here).
        if open_root.is_none() && kind == InstKind::Body {
            if let Callee::Func(g) = cand {
                let declared = self.prog.funcs[g as usize].ndecl as usize + has_recv as usize;
                self.stats.call_args_dropped += args.len().saturating_sub(declared) as u64;
            }
        }
        let barriers: Vec<(Port, KindSet)> = self
            .cat
            .rules_named(crate::catalog::RuleKind::Barrier, &names)
            .into_iter()
            .map(|i| {
                use crate::catalog::Slot;
                let b = &self.cat.barriers[i as usize];
                let p = match b.out.slot {
                    Slot::Return(j) => Port::Return(j),
                    Slot::ArgOut(n)
                    | Slot::Arg(n)
                    | Slot::CallParam(n, _)
                    | Slot::CallReturn(n, _) => Self::arg_out_port(has_recv, n),
                };
                (p, b.clears)
            })
            .collect();
        let inst = self.insts.len();
        self.stats.instances_made += 1;
        self.fn_instances += 1;
        self.insts.push(Inst {
            site: gsite,
            callee: cid,
            kind,
            args: args.clone(),
            results: results.clone(),
            has_receiver: has_recv,
            extra,
            rows: Rc::new(CalleeRows::new(
                rows,
                self.cat.call_slots && kind == InstKind::Model,
            )),
            hidden: BTreeMap::new(),
            barriers,
            open_root,
            opened_as: None,
        });
        // catalog sources and sinks that name this callee
        for i in self
            .cat
            .rules_named(crate::catalog::RuleKind::Source, &names)
        {
            if crate::refuted::source(&cut_iid, cut_site) {
                continue;
            }
            let s = &self.cat.sources[i as usize];
            if s.kinds == 0 || s.getter && self.is_own_object(gsite, args.first()) {
                continue;
            }
            use crate::catalog::Slot;
            let target = match s.out.slot {
                Slot::Return(j) => results.get(j as usize).copied(),
                Slot::ArgOut(n) | Slot::Arg(n) => args.get(n as usize).copied(),
                Slot::CallParam(..) | Slot::CallReturn(..) => None,
            };
            let Some(t) = target else { continue };
            let proof = self.arena.alloc(
                How::Model {
                    rule: Rule::Source(i),
                    site: gsite,
                },
                DerivId::NONE,
            );
            let g = Group {
                mask: s.kinds,
                w: W::one(),
                proof,
                via: DerivId::NONE,
            };
            let port = Port::Src(i, gsite);
            // In the by-field mode a whole-result rule keeps the path of a read below the result, as the
            // whole-parameter rule of an endpoint does.
            let whole = crate::ports::on() && s.out.path.items().is_empty() && !s.out.path.rest();
            let mut row = Row::new(port, Path::EMPTY, Port::Node(t), s.out.path, whole, vec![g]);
            // a source that names a part of a URL starts where the catalog
            // says (the whole page URL: query and fragment, no start)
            if s.position != 0 {
                row.labels = Labels::position(s.position);
            }
            if let Some(l) = &un_label {
                row.labels = row.labels.then(l);
            }
            let depth = match s.out.slot {
                Slot::ArgOut(_) | Slot::Arg(_) => s.out.path.len().max(1) as u8,
                _ => 0,
            };
            let at = self.call_moment(gsite);
            let arrives = self.arrives_at(gsite, row.out_port);
            self.data_of_call(gsite, row.out_port, None);
            self.insert_at(row, Write::new(depth, at), arrives, None);
        }
        for i in sinks {
            let s = &self.cat.sinks[i as usize];
            let a = args[s.arg as usize];
            // a row whose argument a method of its own type renders reads
            // the result of the call of that method that the loader added
            // (`add_render_sites`), whole; every other row reads the
            // argument as the row says
            let (a, in_path) = match self.rendered_arg(gsite, s) {
                Some(n) => (self.find(n), Path::EMPTY),
                None => {
                    let printer = self.printer_of(gsite, &names, Some(&s.class));
                    let path = self.sink_in_path(s, a);
                    (a, printer.map_or(path, |p| path.printed_by(p)))
                }
            };
            let proof = self.arena.alloc(
                How::Model {
                    rule: Rule::Sink(i),
                    site: gsite,
                },
                DerivId::NONE,
            );
            let g = Group {
                mask: self.all,
                w: W::one(),
                proof,
                via: DerivId::NONE,
            };
            let mut row = Row::new(
                Port::Node(a),
                in_path,
                Port::Sink(i, gsite, s.arg),
                Path::EMPTY,
                false,
                vec![g],
            );
            if let Some(l) = &un_label {
                row.labels = row.labels.then(l);
            }
            row.labels.itself_only = s.text_only && !self.is_text(a);
            let how = How::Model {
                rule: Rule::Sink(i),
                site: gsite,
            };
            self.add_cons(
                a,
                Cons::Step {
                    row,
                    how,
                    clear: None,
                },
            );
        }
        self.setup_catalog_ns += t0.elapsed().as_nanos() as u64 - b_rows;
        let b_cat = t0.elapsed().as_nanos() as u64;
        // the consumers of the callee rows: the argument nodes get a
        // constraint per row input port; the wiring reads the instance rows,
        // so it is part of the callee-rows sub-part
        // callee rows: consumers at the argument nodes, and rows with no input
        let mut in_ports: BTreeSet<Port> = BTreeSet::new();
        for r in self.insts[inst].rows.iter() {
            in_ports.insert(r.in_port);
            // a function value that the rows open must be seen at the argument
            for p in [r.in_port, r.out_port] {
                if let Port::Fn(b, _, _) = p {
                    in_ports.insert(base_port(b));
                }
            }
        }
        let rows = Rc::clone(&self.insts[inst].rows);
        for r in rows.iter() {
            if let Port::Fn(..) = r.out_port {
                let _ = self.hidden_node(inst, r.out_port);
            }
        }
        if kind != InstKind::Body {
            // a callee without a body: whether it calls the function value
            // at an argument is a guess. The fact at the argument must be
            // seen even when no row of the instance reads the argument —
            // but only an argument that can carry a function value: a data
            // argument registers no constraint and costs nothing.
            for (pos, &n) in args.iter().enumerate() {
                let p = Self::pos_port(has_recv, pos as u32);
                if !in_ports.contains(&p) && self.class_of(n) == TypeClass::TypeFunction {
                    self.add_cons(n, Cons::Arg { inst, port: p });
                }
            }
        }
        for p in in_ports {
            match p {
                Port::Param(i) => {
                    // A call binds its arguments only to the declared
                    // parameters of the callee (JavaScript drops the extra
                    // arguments). The parameters after the declared ones of
                    // a closure are its captures: an opening binds them on
                    // purpose (open_root is set), a plain call must not.
                    let declared = match cand {
                        Callee::Func(g) => self.prog.funcs[g as usize].ndecl + has_recv as u32,
                        _ => u32::MAX,
                    };
                    if open_root.is_none() && i >= declared {
                        continue;
                    }
                    let pos = if has_recv { i + 1 } else { i };
                    if let Some(&n) = args.get(pos as usize) {
                        self.add_cons(n, Cons::Arg { inst, port: p });
                    }
                }
                Port::Receiver => {
                    if has_recv {
                        if let Some(&n) = args.first() {
                            self.add_cons(n, Cons::Arg { inst, port: p });
                        }
                    }
                }
                Port::Fn(..) => {
                    let h = self.hidden_node(inst, p);
                    self.add_cons(h, Cons::Arg { inst, port: p });
                }
                Port::Global(s) => {
                    let h = self.global_node(s);
                    self.add_cons(h, Cons::Arg { inst, port: p });
                }
                Port::Src(..) | Port::Endpoint(..) | Port::FuncRef(_) => {
                    for r in rows.iter().filter(|r| r.in_port == p) {
                        self.apply_free(inst, r);
                    }
                }
                _ => {}
            }
        }
        if self.limits.object_writes && matches!(kind, InstKind::Body | InstKind::Model) {
            self.kept_arguments(inst);
        }
        self.setup_callee_rows_ns += t0.elapsed().as_nanos() as u64 - b_cat;
        inst
    }

    fn global_node(&mut self, sym: u32) -> u32 {
        let name = &self.prog.symbols[sym as usize];
        for (i, n) in self.func.flow.nodes.iter().enumerate() {
            if n.kind() == NodeKind::NodeGlobal && n.symbol == *name {
                return self.find(i as u32);
            }
        }
        if let Some(h) = self
            .insts
            .iter()
            .find_map(|i| i.hidden.get(&Port::Global(sym)).copied())
        {
            return h;
        }
        let h = self.new_node();
        self.seed(Port::Global(sym), h, self.all);
        // the hidden node is shared through the first instance that asks
        let last = self.insts.len() - 1;
        self.insts[last].hidden.insert(Port::Global(sym), h);
        h
    }

    /// Copy the proofs of the summary rows of callee `g` into the arena of
    /// this solve. The copy of a callee is made once per solve: the map
    /// keeps the ids of the proofs that are here already.
    fn translate_rows(&mut self, g: u32, rows: &mut [Row<W>]) {
        let Self {
            arena,
            callee_proof_maps,
            long_arena,
            ..
        } = self;
        let map = callee_proof_maps.entry(g).or_default();
        for r in rows.iter_mut() {
            for grp in &mut r.groups {
                grp.proof = arena.copy_chain(long_arena, grp.proof, map);
                if grp.via != DerivId::NONE {
                    grp.via = arena.copy_chain(long_arena, grp.via, map);
                }
            }
        }
    }

    fn hidden_node(&mut self, inst: usize, p: Port) -> u32 {
        if let Some(h) = self.insts[inst].hidden.get(&p) {
            return *h;
        }
        let h = self.new_node();
        self.insts[inst].hidden.insert(p, h);
        h
    }

    /// Record one member of a sink-class row. Members with the same member
    /// (the same place and callee row) are one: the weights join, the
    /// cheapest way per kind stays, the labels join. Proofs do not separate
    /// members: they are new in every round while the meaning is equal.
    /// The route marks come from the guess weights: a marked chain joined
    /// with a clean one keeps the clean set, so the joined member is marked
    /// only when every retained guess set holds the mark.
    fn add_member(
        &mut self,
        key: SinkFrameKey,
        member: SinkMember,
        groups: Arc<[Group<W>]>,
        labels: Labels,
    ) {
        if self.limits.has_too_many_guesses(&groups) {
            return;
        }
        let member = member.shared();
        let frame = self.frames.entry(key).or_default();
        match frame
            .iter_mut()
            .find(|e| e.member.address() == member.address())
        {
            Some(e) => e.join(&groups, &labels),
            None => frame.push(SinkMemberEntry {
                member,
                groups,
                labels,
            }),
        }
    }

    fn map_out(&mut self, inst: usize, p: Port) -> Option<Port> {
        let i = &self.insts[inst];
        // `f(nil)`: there is no object that the call can write into
        let nodes = &self.func.flow.nodes;
        let object = |n: &&u32| {
            let node = nodes.get(**n as usize);
            node.is_none_or(|n| n.kind() != NodeKind::NodeConst)
        };
        match p {
            Port::Return(j) => i.results.get(j as usize).map(|n| Port::Node(*n)),
            Port::ArgOut(k) => {
                let pos = if i.has_receiver { k + 1 } else { k };
                let arg = i.args.get(pos as usize).filter(object);
                arg.map(|n| Port::Node(*n))
            }
            Port::ReceiverOut => {
                let arg = i.args.first().filter(|_| i.has_receiver).filter(object);
                arg.map(|n| Port::Node(*n))
            }
            Port::Global(_) | Port::Sink(..) | Port::Src(..) | Port::Endpoint(..) => Some(p),
            Port::Fn(..) => Some(Port::Node(self.hidden_node(inst, p))),
            _ => None,
        }
    }

    /// Does a callee row that starts at a source, a function or a global,
    /// and ends at `out`, stay in the summary of the callee?
    fn is_complete(&self, out: Port) -> bool {
        self.limits.complete_rows_once && matches!(out, Port::Global(_) | Port::SinkClass(_))
    }

    /// Does the call of this instance stand for the caller outside? The framework
    /// makes it, or code that got the entry as a function value and does not know
    /// which entry it is: `wrap(handler)` calls the handler for the framework. The
    /// call can stand in another function: a library that runs the handlers of a list.
    fn is_for_outside(&self, inst: usize) -> bool {
        let (f, site) = self.prog.site_of_gid(self.insts[inst].site);
        let site = &self.prog.funcs[f as usize].flow.sites[site as usize];
        site.by_framework || site.dispatch() == Dispatch::FuncValue
    }

    /// Apply a callee row that has no input port that this function supplies:
    /// a source inside the callee, or a function value that the callee returns.
    fn apply_free(&mut self, inst: usize, r: &Row<W>) {
        if self.is_complete(r.out_port) {
            return;
        }
        // The caller of an entry is outside: the findings of the request are complete in the entry itself, and its data does
        // not come back to a caller inside. A global is shared by all, so it stays.
        if crate::ports::outside()
            && !self.is_for_outside(inst)
            && matches!(r.in_port, Port::Endpoint(..))
            && !matches!(r.out_port, Port::Global(_))
        {
            return;
        }
        if let Port::SinkClass(c) = r.out_port {
            // A class row that starts inside the callee (a source below the
            // call): a member with no input port. The caller adds only the
            // call extra; the proof is built from the call hop itself.
            let extra = self.insts[inst].extra.clone();
            let groups = r
                .groups
                .iter()
                .map(|y| Group {
                    mask: y.mask,
                    w: extra.clone(),
                    proof: DerivId::NONE,
                    via: DerivId::NONE,
                })
                .collect();
            // The member sits at the key of the row: `insert` normalized
            // the row already (a deep pair takes the deep key, an overflow
            // arrival its prefix head), and the row's groups carry the
            // `Widened` guess and the cut hop of that state.
            let key_path = r.in_path;
            self.add_member(
                (r.in_port, key_path, c),
                SinkMember::Call {
                    site: self.insts[inst].site,
                    callee: self.insts[inst].callee,
                    input: None,
                    key: (r.in_port, r.in_path, c),
                },
                groups,
                r.labels,
            );
        }
        let Some(op) = self.map_out(inst, r.out_port) else {
            return;
        };
        let mut row = r.clone();
        row.out_port = op;
        let row = self.finish_call(inst, row, None, r.out_port, r.in_path);
        if let Some(row) = row {
            let depth = self.row_write_depth(inst, r.in_port, r, None);
            let at = self.moment_of(inst);
            let arrives = self.arrives_at(self.insts[inst].site, row.out_port);
            self.data_of_call(self.insts[inst].site, row.out_port, None);
            self.insert_at(row, Write::new(depth, at), arrives, None);
        }
    }

    fn finish_call(
        &mut self,
        inst: usize,
        row: Row<W>,
        callee_in: Option<Port>,
        callee_out: Port,
        callee_path: Path,
    ) -> Option<Row<W>> {
        let row = self.weigh_call(inst, row, callee_out)?;
        Some(self.stamp_call(inst, row, callee_in, callee_out, callee_path))
    }

    /// The row with what the call itself adds: its guess, and the kinds that
    /// it takes away.
    fn weigh_call(&self, inst: usize, mut row: Row<W>, callee_out: Port) -> Option<Row<W>> {
        for (p, clears) in &self.insts[inst].barriers {
            if *p == callee_out {
                row = row.restrict(!clears)?;
            }
        }
        if self.insts[inst].extra != W::one() {
            row = row.times_weight(&self.insts[inst].extra);
        }
        if self.insts[inst].kind != InstKind::Body && self.of_another_object(&row) {
            // The library puts the value into an object of the program, and
            // nobody says into which field.
            row.out_path = Path::EMPTY.with_rest();
        }
        Some(row)
    }

    fn stamp_call(
        &mut self,
        inst: usize,
        row: Row<W>,
        callee_in: Option<Port>,
        callee_out: Port,
        callee_path: Path,
    ) -> Row<W> {
        let (site, callee) = (self.insts[inst].site, self.insts[inst].callee);
        self.stamp(row, |via| How::Call {
            site,
            callee,
            input: callee_in,
            output: callee_out,
            path: callee_path,
            via,
        })
    }

    // ---- applying consumers ----

    /// The order of composition is fixed: facts leave the queue by the
    /// number of guesses of their cheapest set (fewest first), then by the
    /// order in which they were made. Each new fact is composed with every
    /// consumer at its node, in the order the consumers were added. A product
    /// that a cut touches therefore always comes from the same bracketing,
    /// and the output is the same on each run.
    fn run(&mut self) {
        loop {
            // the facts bound: the solve stops, its facts are dropped and
            // the function is solved again without the openings. The memory
            // limit breaks the same loop; its function is defaulted.
            self.bound_hit |= self.work > self.work_bound;
            if self.bound_hit || self.memory_hit || self.callees.is_missing() {
                break;
            }
            let t = crate::probe::Timer::begin(crate::probe::Event::HeapPop);
            let popped = self.heap.pop();
            t.end();
            let Some(Reverse((_, _, w))) = popped else {
                break;
            };
            match w {
                Work::Fact(k) => {
                    let Port::Node(n) = k.out_port else { continue };
                    if self.limits.object_writes && self.waits.remove(&k).is_none() {
                        continue;
                    }
                    for cid in self.cons_at[n as usize].clone() {
                        self.apply(cid, &k);
                    }
                }
                Work::Written(k) => {
                    let Port::Node(n) = k.out_port else { continue };
                    if self.limits.object_writes && self.waits_written.remove(&k).is_none() {
                        continue;
                    }
                    for cid in self.cons_at[n as usize].clone() {
                        if self.uses_writes(cid) {
                            self.apply(cid, &k);
                        }
                    }
                }
                Work::Pair(k, cid) => self.apply(cid, &k),
            }
        }
    }

    /// One progress line from inside a function solve: the shared counters,
    /// then the state of this function (facts, work queue, constraints) and
    /// how its openings grow (the per-function counters of this solve).
    fn report(&mut self) {
        let Some(p) = self.progress.as_mut() else {
            return;
        };
        if !p.due() {
            return;
        }
        let t0 = std::time::Instant::now();
        let in_ports: std::collections::BTreeSet<&Port> =
            self.facts.keys().map(|k| &k.in_port).collect();
        let line = format!(
            "{} in_fn={} fn_nodes={} fn_sites={} fn_facts={} fn_queue={} fn_constraints={} \
             fn_openings={} fn_openings_reused={} fn_instances={} fn_defaulted={} \
             fn_nodes_made={} fn_open_budget={} fn_pairs_widened={} fn_fn_drops={} fn_in_ports={} fn_static_nodes={}",
            p.head(self.stats, self.arena),
            self.func.name,
            self.nodes,
            self.func.sites.len(),
            self.facts.len(),
            self.heap.len(),
            self.cons.len(),
            self.fn_openings,
            self.fn_openings_reused,
            self.fn_instances,
            self.fn_defaulted,
            self.nodes_made.saturating_sub(self.nodes_made0),
            self.open_node_budget,
            self.pair_widened.len(),
            self.fn_drops,
            in_ports.len(),
            self.fn_static_nodes,
        );
        p.emit(line);
        p.spent_ns += t0.elapsed().as_nanos() as u64;
    }

    /// Stop the solve of this function when the process is over the memory
    /// limit: the work queue is dropped and the run loop breaks like at the
    /// facts bound. The flag is per function — it does not latch for the
    /// rest of the run; the solve of the function takes the default path
    /// and the next function solves from its own state.
    fn check_memory(&mut self) {
        if self.memory_hit || !self.limits.over_memory() {
            return;
        }
        self.memory_hit = true;
        say!(
            "flow: memory limit reached in function {}: fn_facts={} fn_queue={} local_facts={} local_applies={} derivs={}",
            self.func.name,
            self.facts.len(),
            self.heap.len(),
            self.stats.local_facts,
            self.stats.local_applies,
            self.arena.len(),
        );
        self.heap.clear();
    }

    fn apply(&mut self, cid: usize, key: &RowKey) {
        let Some(mut f) = self.facts.get(key).cloned() else {
            return;
        };
        let _t = match &self.cons[cid] {
            Cons::Step { .. } | Cons::Capture { .. } | Cons::Object { .. } => {
                crate::probe::Timer::begin(crate::probe::Event::ApplyStep)
            }
            Cons::Arg { inst, .. } => match self.insts[*inst].kind {
                InstKind::Body => crate::probe::Timer::begin(crate::probe::Event::ApplyCallBody),
                InstKind::Model => crate::probe::Timer::begin(crate::probe::Event::ApplyCallModel),
                InstKind::Default => {
                    crate::probe::Timer::begin(crate::probe::Event::ApplyCallDefault)
                }
            },
            Cons::FuncValue { .. } => {
                crate::probe::Timer::begin(crate::probe::Event::ApplyFuncValue)
            }
        };
        self.stats.local_applies += 1;
        self.work += 1;
        if self.stats.local_applies.is_multiple_of(MEMORY_CHECK) {
            self.report();
            self.check_memory();
            self.callees.pause();
        }
        let cons = match self.cons[cid].clone() {
            Cons::Capture { row, of, .. } if !self.can_be(of, &f, row.in_path) => return,
            Cons::Capture { row, how, .. } => Cons::Step {
                row,
                how,
                clear: None,
            },
            cons => cons,
        };
        match cons {
            Cons::Capture { .. } => unreachable!("a capture is a step here"),
            Cons::Step { row, how, clear } => {
                // A field source does not write back into its owner: the
                // source fact is a property of the read value, not a store
                // into the object. The write-back row of the very load that
                // made the source would carry it into the owner, and every
                // other read of the object would carry the source of that
                // one read (its own read already is a source by the row).
                if let How::WriteBack { func, step } = &how {
                    if let Port::Src(_, g) = f.in_port {
                        if g == self.prog.step_gid(*func, *step) {
                            return;
                        }
                    }
                    if *func == self.fid && self.came_with(key, *step) {
                        return;
                    }
                }
                if let Some((at, late)) = self.reads_at(&how, f.out_port) {
                    let takes = self.taken_at(&how, &row);
                    if !late && self.is_too_late(key, &row, (at, false), takes) {
                        return;
                    }
                    let copies = self.copied_at(&how, &row);
                    match self.left_of(key, &row.in_path, &[at], (copies, late)) {
                        Some(left) => (f.in_path, f.out_path) = left,
                        None => return,
                    }
                }
                let checked = match (&how, row.out_port) {
                    (_, Port::Sink(_, site, _)) => {
                        checked::label_of(&self.checked_at(site, key), &f.out_path, &row.in_path)
                    }
                    (How::Step { func, step }, _) if *func == self.fid => {
                        self.read_label(*step, key)
                    }
                    _ => None,
                };
                if let Some(l) = checked {
                    f.labels = f.labels.then(&l);
                }
                self.work += 1;
                let t = crate::probe::Timer::begin(crate::probe::Event::Compose);
                let composed = compose_traced(&f, &row);
                t.end();
                let Some((mut r, cut)) = composed else {
                    return;
                };
                if let Some(c) = clear {
                    if r.out_path.first_matches(c) {
                        return;
                    }
                    if self.limits.overwrites && r.out_path.items().is_empty() {
                        let place = [Path::of(&[c])];
                        if r.keeps && !r.out_path.rest() {
                            r.in_path = r.in_path.leave_out(place);
                        } else {
                            r.out_path = r.out_path.leave_out(place);
                        }
                    }
                }
                if let Port::Sink(rule, site, arg) = r.out_port {
                    // The trace: a fact that composed to the traced sink.
                    if let Some(t) = self.trace.as_mut() {
                        if t.sink_gsite == Some(site) {
                            let mut kinds: KindSet = 0;
                            for g in &r.groups {
                                kinds |= g.mask;
                            }
                            t.record_sink_hit(crate::trace::FactT {
                                caller: self.fid,
                                site,
                                in_port: format!("{:?}", r.in_port),
                                in_path: format!("{:?}", r.in_path),
                                out_path: format!("{:?}", r.out_path),
                                kinds,
                                keeps: r.keeps,
                            });
                        }
                    }
                    // A concrete sink: one class row per (input, path, class),
                    // the member keeps the composed groups: the chain to the
                    // sink argument, with the guesses of the composition (a
                    // path cut on the way adds `Widened` and a cut hop). The
                    // member carries the label effect of the chain; the
                    // class's cut (the position and type barriers) decides
                    // on the whole route at the finding, where the source is
                    // known — a label can be replaced or added further down
                    // the route, so the local chain alone must not decide.
                    let ci = self.cat.class_index(&self.cat.sinks[rule as usize].class);
                    let member_groups = match cut {
                        Some(port) => self.stamp_member_cut(&r.groups, port, CutKind::PathLength),
                        None => r.groups.as_slice().into(),
                    };
                    // The member sits at the key of the row: `insert`
                    // normalized the row already (a deep pair takes the deep
                    // key, an overflow arrival its prefix head).
                    let key_path = r.in_path;
                    self.add_member(
                        (r.in_port, key_path, ci),
                        SinkMember::Local { rule, site, arg },
                        member_groups,
                        r.labels,
                    );
                    // a field (property) sink fired
                    if self.prog.step_of_gid(site).is_some() {
                        self.stats.field_sink_hits += 1;
                    }
                    r.out_port = Port::SinkClass(ci);
                }
                self.join_left_out(&mut r);
                self.held = if cut.is_none() {
                    self.held_by(&r)
                } else {
                    None
                };
                let mut r = if self.held.is_some() {
                    r
                } else {
                    self.stamp(r, |_| how.clone())
                };
                if let Some(port) = cut {
                    self.stats.path_cuts += 1;
                    self.stats.widened_functions.insert(self.fid);
                    r = self.stamp_cut(r, self.fid, port, CutKind::PathLength, None);
                }
                self.insert_step(r, &how, key);
                // the step can say that there is no such fact
                self.held = None;
            }
            Cons::Arg { inst, port } => self.apply_arg(inst, port, &f),
            Cons::FuncValue { site } => self.apply_func_value(site, &f),
            c @ Cons::Object { .. } => self.apply_object(c, key, &f),
        }
    }

    fn apply_arg(&mut self, inst: usize, port: Port, f: &Row<W>) {
        // The trace: a fact delivered into a callee. Output only.
        if let Some(t) = self.trace.as_mut() {
            let callee = self
                .prog
                .callee_name(self.prog.callee_from_id(self.insts[inst].callee))
                .to_string();
            let site = self.insts[inst].site;
            let mut kinds: KindSet = 0;
            for g in &f.groups {
                kinds |= g.mask;
            }
            let port_s = format!("{port:?}");
            let name_ok = t
                .funcs
                .iter()
                .any(|&fid| self.prog.funcs[fid as usize].name == callee)
                || t.sink_callees.contains(&callee);
            if name_ok {
                let ft = crate::trace::FactT {
                    caller: self.fid,
                    site,
                    in_port: format!("{:?}", f.in_port),
                    in_path: format!("{:?}", f.in_path),
                    out_path: format!("{:?}", f.out_path),
                    kinds,
                    keeps: f.keeps,
                };
                t.record_delivery(&callee, &port_s, ft);
            }
        }
        let rows = Rc::clone(&self.insts[inst].rows);
        let (key, at) = (f.key(), self.moment_of(inst));
        let late = self.reads_later(self.insts[inst].site, key.out_port);
        let since = self.since_from(&key);
        let checked = self.checked_at(self.insts[inst].site, &key);
        self.carry_open_calls(inst, port, f);
        if self.limits.function_tables || self.limits.exact_callbacks {
            self.carry_open_arguments(inst, port, f);
        }
        let mut last = Arc::from([]);
        let mut asked = Asked::default();
        for &(i, number) in rows.from(port, f.out_path).iter() {
            let rr = &rows.rows[i as usize];
            let callee_out = rr.out_port;
            let callee_in = rr.in_port;
            if f.in_port == port && matches!(port, Port::Global(_)) && self.is_complete(callee_out)
            {
                continue;
            }
            self.ask_again(&mut asked, number, &key, at);
            if asked.can_be_late && self.comes_too_late(&key, inst, rr, at) {
                continue;
            }
            if self.is_not_for(rr, f.out_port) {
                continue;
            }
            let less;
            let copies = self.copied_by(inst, rr);
            let how = (copies, late);
            let left = match self.left_for(&mut asked, &key, &rr.in_path, at, how) {
                Some(p) if p == (f.in_path, f.out_path) => {
                    self.left_by_callee(inst, port, &key, rr, at)
                }
                left => left,
            };
            let f = match left {
                None => continue,
                Some(p) if p == (f.in_path, f.out_path) => f,
                Some((in_path, out_path)) => {
                    less = Row {
                        in_path,
                        out_path,
                        ..f.clone()
                    };
                    &less
                }
            };
            let marked;
            // what the path leaves out does not count here, so `f` and `less`
            // have the same label
            let label = match checked.is_empty() {
                true => None,
                false => *(asked.label)
                    .get_or_insert_with(|| checked::label_of(&checked, &f.out_path, &rr.in_path)),
            };
            let f = match label {
                None => f,
                Some(l) => {
                    marked = Row {
                        labels: f.labels.then(&l),
                        ..f.clone()
                    };
                    &marked
                }
            };
            self.work += 1;
            let t = crate::probe::Timer::begin(crate::probe::Event::Compose);
            let composed = compose_joined(f, rr);
            t.end();
            let Some((mut r, cut)) = composed else {
                continue;
            };
            if let Port::SinkClass(c) = callee_out {
                // The callee class row behind this argument: one call member
                // of the class row of this function. The weights of the callee
                // row are already summed in the members of its own frame; the
                // caller adds its own chain weight and the call extra. A path
                // cut in this composition belongs to the member: its guess
                // and its cut hop must reach the finding.
                let mut groups =
                    member_groups(&mut last, &f.groups, &rr.groups, &self.insts[inst].extra);
                if let Some(port) = cut {
                    groups = self.stamp_member_cut(&groups, port, CutKind::PathLength);
                }
                // The member sits at the key of the row: `insert`
                // normalized the row already (a deep pair takes the deep
                // key, an overflow arrival its prefix head).
                let key_path = r.in_path;
                self.add_member(
                    (r.in_port, key_path, c),
                    SinkMember::Call {
                        site: self.insts[inst].site,
                        callee: self.insts[inst].callee,
                        input: Some(callee_in),
                        key: (callee_in, rr.in_path, c),
                    },
                    groups,
                    r.labels,
                );
                r.out_port = callee_out;
                if let Some(mut r) =
                    self.finish_call(inst, r, Some(callee_in), callee_out, rr.in_path)
                {
                    if let Some(port) = cut {
                        self.stats.path_cuts += 1;
                        self.stats.widened_functions.insert(self.fid);
                        r = self.stamp_cut(r, self.fid, port, CutKind::PathLength, None);
                    }
                    self.insert(r);
                }
                continue;
            }
            let Some(op) = self.map_out(inst, callee_out) else {
                continue;
            };
            r.out_port = op;
            let depth = self.row_write_depth(inst, callee_in, rr, Some(&f.key()));
            let Some(mut r) = self.weigh_call(inst, r, callee_out) else {
                continue;
            };
            self.join_left_out(&mut r);
            let held = if cut.is_none() {
                self.held_by(&r)
            } else {
                None
            };
            if held.is_none() {
                r = self.stamp_call(inst, r, Some(callee_in), callee_out, rr.in_path);
            }
            if let Some(port) = cut {
                self.stats.path_cuts += 1;
                self.stats.widened_functions.insert(self.fid);
                r = self.stamp_cut(r, self.fid, port, CutKind::PathLength, None);
            }
            let arrives = self.arrives_at(self.insts[inst].site, r.out_port);
            self.held = held;
            self.data_of_call(self.insts[inst].site, r.out_port, Some((&key, Some(rr))));
            let now = match asked.now {
                Some((to, now)) if to == arrives => now,
                _ => self.moments_at(arrives, since),
            };
            asked.now = Some((arrives, now));
            self.insert_since(r, Write::new(depth, at), now);
        }
        // function values handed to the callee. The call of the value must
        // be proven: by the open rows of a callee with a body (the body
        // says it calls the value at this port and location), or by the
        // escape guess of a callee without a body. A value that only flows
        // through the callee as data opens nothing. A fact that a cut pair
        // narrowed to the deep form still binds the value to the node, so
        // it can close a proven open port; the guess of the cut pays for
        // the path the cut dropped. The call of such a value runs as the
        // bodyless default with its guess (see `bridge_at`): past a limit
        // the value is unresolved, and the call never runs "all closures
        // that passed the limit".
        let cut = f.in_path.rest() && f.out_path.rest();
        if (f.keeps && f.in_path.is_itself()) || cut {
            if let Port::Node(n) = f.out_port {
                match f.in_port {
                    Port::FuncRef(g) => {
                        let held = self.binding_weight(f);
                        let kind = self.insts[inst].kind;
                        let known = kind == InstKind::Body
                            || (kind == InstKind::Model && self.cat.call_slots);
                        let open = if known {
                            self.open_rows(inst, port, &f.out_path)
                        } else {
                            Vec::new()
                        };
                        // A catalog row that says that the callee calls the
                        // value: no guess. A row that a guessed opening has
                        // added to a bodyless callee says nothing.
                        if kind == InstKind::Body || !open.is_empty() {
                            for (rloc, w, inner) in open {
                                if kind == InstKind::Body && self.runs_there(inst, port, rloc, g) {
                                    continue;
                                }
                                let w = w.times(&held);
                                // A cut fact binds a value that passed a
                                // limit: the value no longer resolves calls
                                // (limit as a state) — the call takes the
                                // bodyless default with its guess, never
                                // "all closures that passed the limit". A
                                // narrow fact still opens the real body.
                                self.bridge_at(
                                    inst,
                                    port,
                                    rloc,
                                    &f.out_path,
                                    g,
                                    n,
                                    w,
                                    cut,
                                    inner,
                                    false,
                                );
                            }
                        } else {
                            // the callee has no body: that it calls the
                            // function value is a guess that names the
                            // callee and the argument position
                            let cid = self.insts[inst].callee;
                            let has_recv = self.insts[inst].has_receiver;
                            let pos = Self::base_pos(port) + has_recv as u32;
                            let w = W::guess(Guess::Calls {
                                callee: cid,
                                arg: pos,
                            })
                            .times(&held);
                            self.bridge_at(
                                inst,
                                port,
                                f.out_path,
                                &f.out_path,
                                g,
                                n,
                                w,
                                false,
                                None,
                                true,
                            );
                        }
                    }
                    // the exact mode carries the open calls of a parameter up
                    // with their location (`carry_open_calls`)
                    Port::Param(_) if self.limits.exact_callbacks => {}
                    Port::Param(_) | Port::Fn(..)
                        if f.out_path.is_itself() && matches!(port, Port::Param(_)) =>
                    {
                        let Port::Param(i) = port else { unreachable!() };
                        self.alias(inst, i, f.in_port);
                    }
                    _ => {}
                }
            }
        }
    }

    /// Does the row location `lp` name the value at `loc`? An exact path
    /// matches itself; a rest path (the head of a cut pair) matches every
    /// location that extends it; a cut location (the value sits below the
    /// node at a path the cut dropped) may sit at any location the rows
    /// name, and the guess of the cut pays for the lost path.
    /// `exact`: the location must extend the items that the cut kept.
    fn loc_matches(lp: &Path, loc: &Path, exact: bool) -> bool {
        if lp == loc || (loc.rest() && !exact) {
            return true;
        }
        if loc.rest() {
            let n = lp.len().min(loc.len());
            return (lp.rest() || lp.len() >= loc.len())
                && (0..n).all(|t| lp.item(t).matches(loc.item(t)));
        }
        lp.rest() && lp.len() <= loc.len() && lp.items() == &loc.items()[..lp.len()]
    }

    /// The open locations of the callee that can hold the value at
    /// `(port, loc)`. Without `Limits::function_tables` this is the one
    /// location of `open_row`. With it, and in a catalog row, the keys match
    /// as they match for data: a step that the callee takes out of a table
    /// under an unknown key can be each step of the table.
    fn open_rows(&self, inst: usize, port: Port, loc: &Path) -> Vec<(Path, W, Option<u32>)> {
        let by_key = self.limits.function_tables || self.insts[inst].kind == InstKind::Model;
        if !by_key || loc.rest() {
            return self.open_row(inst, port, loc).into_iter().collect();
        }
        let exact = self.limits.exact_callbacks;
        let Some(open) = self.insts[inst].rows.open.get(&port) else {
            return Vec::new();
        };
        let same = |lp: &Path| {
            Self::loc_matches(lp, loc, exact)
                || (!lp.rest()
                    && lp.len() == loc.len()
                    && (0..lp.len()).all(|t| lp.item(t).matches(loc.item(t))))
        };
        open.named
            .iter()
            .filter(|lp| same(lp))
            .filter_map(|lp| self.open_row(inst, port, lp))
            .collect()
    }

    /// The location and the weight of the open rows that prove the call of
    /// the value at `(port, loc)`: the location the rows name (the row's
    /// own, when it reads below a cut), the guesses they carry, and the
    /// place the call happens. The proof of an open row names the function
    /// and the local site of the call of the value inside the callee
    /// (`How::Dynamic`); its site gid is what the route needs as the call's
    /// own hop: the caller's site is where the value was bound, not where
    /// the callee calls it. `None` when the proof names no site of the
    /// program.
    fn open_row(&self, inst: usize, port: Port, loc: &Path) -> Option<(Path, W, Option<u32>)> {
        // A row proves the call of the value only when the port continues
        // into the result of the call. The ports that continue into a
        // parameter carry the flow into the call; they are no proof, and their
        // weight (no guess) must not join away the guess of the proof. In a
        // catalog row the parameter is enough: the row says that the callee
        // gives data to the function value.
        let proven = &self.insts[inst].rows.open.get(&port)?.proven;
        let mut last: Option<(u32, Path)> = None;
        let mut w: Option<W> = None;
        let mut inner: Option<(u32, u32)> = None;
        for (lp, p) in proven
            .iter()
            .filter(|(lp, _)| Self::loc_matches(lp, loc, self.limits.exact_callbacks))
        {
            last = last.max(Some((p.last, *lp)));
            w = match (w, &p.w) {
                (Some(a), Some(b)) => Some(a.join(b)),
                (a, b) => a.or_else(|| b.clone()),
            };
            let site = p
                .proofs
                .iter()
                .find_map(|(at, d)| Some((*at, self.site_of_open_call(*d)?)));
            inner = [inner, site].into_iter().flatten().min();
        }
        Some((
            last?.1,
            w.unwrap_or_else(W::one),
            inner.map(|(_, site)| site),
        ))
    }

    /// The place where the function value of an open row is called: in the
    /// callee, or in a function below it.
    fn site_of_open_call(&self, mut proof: DerivId) -> Option<u32> {
        loop {
            match self.arena.get(proof).how {
                How::Dynamic { func, site, .. } => {
                    let sites = self.prog.funcs[func as usize].flow.sites.len();
                    return ((site as usize) < sites).then(|| self.prog.site_gid(func, site));
                }
                How::Call { via, .. } if self.limits.exact_callbacks && via != DerivId::NONE => {
                    proof = via
                }
                _ => return None,
            }
        }
    }

    /// The call position of the port that binds an open call (the receiver
    /// is position 0).
    fn base_pos(port: Port) -> u32 {
        match port {
            Port::Param(i) => i,
            _ => 0,
        }
    }

    /// Register the open call port of the row `r` for the bound. The bound
    /// is a state of the summary, not of the rows or their arrival: the
    /// port is registered here, and `pre_export` stamps the `calls` guess
    /// on every open port when the distinct set of the function is over
    /// the bound — all ports or none, so the result does not depend on the
    /// order in which the rows arrived.
    fn open_port_bound(&mut self, r: Row<W>, callee: u32, arg: u32) -> Row<W> {
        let port = r.in_port;
        if !self.open_ports.contains(&port) {
            self.open_ports.insert(port);
            self.open_port_info
                .entry(port)
                .and_modify(|e| *e = (*e).min((callee, arg)))
                .or_insert((callee, arg));
        }
        r
    }

    /// The open call at the call site `si`: the called value is the one that
    /// the caller has under `(b, loc)`. The arguments go into the call. The
    /// result `j` of the call is the result `j` of the site, and what the
    /// value writes through a reference argument is in the argument after
    /// the call. The marker row says that the body calls the value: a body
    /// can drop each result, and the caller must know of the call to open
    /// the body of the value.
    fn open_call(&mut self, si: u32, b: Base, loc: Path, w: W) {
        let gsite = self.prog.site_gid(self.fid, si);
        if !self
            .once
            .insert((gsite, Port::Fn(b, loc, [None; MAX_CONT_DEPTH]), 2))
        {
            return;
        }
        let site = &self.func.flow.sites[si as usize];
        let (args, results) = (site.args.clone(), site.results.clone());
        let pos = match b {
            Base::Receiver => 0,
            Base::Param(i) => i + self.has_recv as u32,
        };
        let mut from_call: Vec<(Cont, Path, Option<u32>)> =
            vec![(Cont::ReturnValue, Path::EMPTY, None)];
        for (j, n) in results.iter().enumerate() {
            from_call.push((Cont::result(j as u32), Path::EMPTY, Some(self.find(*n))));
        }
        self.note_open_call(b, loc, (true, si), args.len());
        if self.signatures.is_some() {
            let call = self.call_signature(si);
            signatures::note(&mut self.open_signatures, (b, loc), call);
        }
        for (a, n) in args.iter().enumerate() {
            let arg = self.find(*n);
            let c = Cont::Parameter(a as u32);
            let p = Port::fn_at(b, loc, &[c]);
            let mut row = copy_row::<W>(Port::Node(arg), p, self.all);
            for g in &mut row.groups {
                g.w = g.w.times(&w);
            }
            let how = self.mk_dyn(self.fid, si, Some(p), None);
            self.add_cons(
                arg,
                Cons::Step {
                    row,
                    how,
                    clear: None,
                },
            );
            match Writes::of(self.class_of(*n), self.limits.object_writes) {
                Writes::Reference => from_call.push((c, Path::EMPTY, Some(arg))),
                Writes::Context if self.limits.object_writes => {
                    from_call.push((c, Path::EMPTY, Some(arg)))
                }
                _ => {}
            }
            if self.limits.object_writes && self.class_of(*n) == TypeClass::TypeFunction {
                // the called value can run this function, and the function
                // writes into the variables that it captured here
                let func = self.func;
                for st in func.flow.steps.iter().filter(|st| st.op() == Op::Store) {
                    let captured = st
                        .content
                        .as_ref()
                        .map(content_of)
                        .filter(|c| c.kind() == ContentKind::Capture);
                    if let (Some(k), true) = (captured, self.find(st.to) == arg) {
                        from_call.push((c, Path::of(&[k]), Some(self.find(st.from))));
                    }
                }
            }
        }
        for (c, path, to) in from_call {
            let p = Port::fn_at(b, loc, &[c]);
            let proof = self
                .arena
                .alloc(self.mk_dyn(self.fid, si, Some(p), None), DerivId::NONE);
            let g = Group {
                mask: self.all,
                w: w.clone(),
                proof,
                via: DerivId::NONE,
            };
            let to = to.map_or(p, Port::Node);
            let row = Row::new(p, path, to, Path::EMPTY, true, vec![g]);
            let row = self.open_port_bound(row, self.fid, pos);
            let at = self.call_moment(gsite);
            let arrives = self.arrives_at(gsite, row.out_port);
            self.data_of_call(gsite, row.out_port, None);
            self.insert_at(
                row,
                Write::new(matches!(c, Cont::Parameter(_)) as u8, at),
                arrives,
                None,
            );
        }
    }

    /// The open-port bound at the end of the solve: when the distinct open
    /// ports of the function are over `Limits::open_ports_per_function`,
    /// every row of an open port carries the guess that the port's callee
    /// calls the function value (the step the cut port does not track), so
    /// a finding through it is tier 2 and names the callee. A bound on the
    /// set does not depend on the order: two arrival orders of the same ports give
    /// equal summaries.
    fn stamp_open_port_bound(&mut self) {
        if self.open_ports.len() <= self.limits.open_ports_per_function {
            return;
        }
        let keys: Vec<RowKey> = self
            .facts
            .keys()
            .filter(|k| matches!(k.in_port, Port::Fn(..)))
            .cloned()
            .collect();
        for k in keys {
            let Some(&(callee, arg)) = self.open_port_info.get(&k.in_port) else {
                continue;
            };
            let Some(row) = self.facts.get_mut(&k) else {
                continue;
            };
            let guess = W::guess(Guess::Calls { callee, arg });
            for g in row.groups.iter_mut() {
                g.w = g.w.times(&guess);
            }
            self.stats.open_ports_cut += 1;
        }
    }

    fn note_open_call(&mut self, b: Base, path: Path, at: (bool, u32), args: usize) {
        if args > 0 {
            let e = self.open_calls.entry((b, path)).or_default();
            e.0.insert(at);
            e.1 = e.1.max(args);
        }
    }

    /// An open port does not say which call it belongs to. When this
    /// function calls one value at several places with data, a result can
    /// hold what another call got: the rows of the results get a guess. The
    /// same is true for what the value writes into one of its arguments.
    fn stamp_joined_calls(&mut self) {
        let guess = W::guess(Guess::SameCallback { func: self.fid });
        let joined = |k: &RowKey| match k.in_port {
            Port::Fn(b, path, conts) => {
                self.open_calls.get(&(b, path)).is_some_and(|(at, args)| {
                    at.len() > 1 && (*args > 1 || conts.iter().flatten().any(|c| c.is_result()))
                })
            }
            _ => false,
        };
        let keys: Vec<RowKey> = self.facts.keys().filter(|k| joined(k)).cloned().collect();
        for k in keys {
            for g in self
                .facts
                .get_mut(&k)
                .into_iter()
                .flat_map(|r| &mut r.groups)
            {
                g.w = g.w.times(&guess);
            }
        }
    }

    /// The fact `f` that binds the value of an open call, as the start of the
    /// data at the open port.
    fn open_bound(&mut self, inst: usize, f: &Row<W>, open: Port) -> Row<W> {
        let mut b = f.clone();
        (b.in_path, b.out_path, b.keeps) = (Path::EMPTY, Path::EMPTY, true);
        b.labels = Labels::none();
        if self.limits.exact_callbacks {
            // The derivation of `f` is the way of the function value. The data
            // starts at the open port: the route names the port, and no step
            // of the value.
            let (_, si) = self.prog.site_of_gid(self.insts[inst].site);
            let how = self.mk_dyn(self.fid, si, Some(open), None);
            let proof = self.arena.alloc(how, DerivId::NONE);
            for g in &mut b.groups {
                (g.proof, g.via) = (proof, DerivId::NONE);
            }
        }
        b
    }

    /// The callee gives the result of an open call to a sink of the class `c`:
    /// one call member of the class row of this function. `bound` is the data
    /// at the open port, `rr` the row of the callee, `r` their product.
    fn add_open_sink(&mut self, inst: usize, bound: &Row<W>, rr: &Row<W>, r: &Row<W>, c: u32) {
        let i = &self.insts[inst];
        let groups = member_groups(&mut Arc::from([]), &bound.groups, &rr.groups, &i.extra);
        let member = SinkMember::Call {
            site: i.site,
            callee: i.callee,
            input: Some(rr.in_port),
            key: (rr.in_port, rr.in_path, c),
        };
        self.add_member((r.in_port, r.in_path, c), member, groups, r.labels);
    }

    /// The signature of the call site `si` of this function.
    fn call_signature(&self, si: u32) -> signatures::Call {
        self.signatures?
            .of_call(self.func, &self.func.flow.sites[si as usize], self.structs)
    }

    /// Can a call with this signature run the function `g`?
    fn can_run(&self, g: u32, call: &signatures::Call) -> bool {
        self.signatures.is_none_or(|s| s.fits(g, call))
    }

    /// A function value in a field of an object is found by the field (see
    /// `places`).
    fn looks_up_fields(&self) -> bool {
        self.limits.exact_callbacks && self.limits.function_places
    }

    /// The open call of a function value goes up as far as the callers pass
    /// the value on. The call of a value that the field tells goes to the
    /// direct callers only: one of them can have the object.
    fn stays_here(&self, path: &Path) -> bool {
        self.looks_up_fields()
            && Place::object(*path).is_some_and(|p| !self.callers_know.contains(&p))
    }

    /// Did the callee itself find the function `g` in the shared place at
    /// `path` below `port`, without a guess? Then its rows hold the call.
    fn runs_there(&mut self, inst: usize, port: Port, path: Path, g: u32) -> bool {
        let callee = self.insts[inst].callee;
        let seeds = self.all_seeds;
        let sure = self.runs_in.entry(callee).or_insert_with(|| {
            let of = seeds.get(callee as usize).map_or(&[][..], |s| s.as_slice());
            of.iter()
                .filter(|s| s.sure)
                .map(|s| (s.at, s.path, s.func))
                .collect()
        });
        sure.contains(&(port, path, g))
    }

    /// The instance holds open calls whose value hangs at `port`: the fact
    /// `f` binds the base, and the open call is carried up in this
    /// function's own row, with the location as this function's ports name
    /// it. A caller that knows the value under that location closes the
    /// port; one that does not know it carries it further up.
    fn carry_open_calls(&mut self, inst: usize, port: Port, f: &Row<W>) {
        if !matches!(f.in_port, Port::Param(_) | Port::Receiver) {
            return;
        }
        let rows = Rc::clone(&self.insts[inst].rows);
        let Some(open) = rows.open.get(&port) else {
            return;
        };
        // Most facts bind no open call: the locations are fewer than the rows.
        let (tables, exact) = (self.limits.function_tables, self.limits.exact_callbacks);
        let mut bound_rows: Vec<(u32, Base, Path)> = Vec::new();
        let mut calls: Vec<((Base, Path), signatures::Call)> = Vec::new();
        let base = if let Port::Param(i) = port {
            Base::Param(i)
        } else {
            Base::Receiver
        };
        for (loc, at) in open.starts.iter().filter(|(loc, _)| !self.stays_here(loc)) {
            let place = Self::rebase_open(f, *loc, tables, exact);
            if let Some((b, rloc)) = place.filter(|p| self.can_hold_function(p)) {
                calls.extend(self.signatures.map(|_| {
                    (
                        (b, rloc),
                        self.callees
                            .open_call(self.insts[inst].callee, (base, *loc)),
                    )
                }));
                bound_rows.extend(at.iter().map(|i| (*i, b, rloc)));
            }
        }
        for (at, call) in calls {
            signatures::note(&mut self.open_signatures, at, call);
        }
        bound_rows.sort_unstable();
        for (i, b, rloc) in bound_rows {
            let rr = &rows.rows[i as usize];
            let callee_in = rr.in_port;
            let Port::Fn(_, loc, conts) = callee_in else {
                continue;
            };
            if let (Some(args), true) = (open.with_data.get(&loc), exact) {
                self.note_open_call(b, rloc, (false, inst as u32), args.len());
            }
            let at = b;
            // The paths of `f` say where the function value sits. The row
            // moves what the function gives back, and this value starts at
            // the open port itself.
            let exact = self.limits.exact_callbacks;
            let bound = (self.limits.function_tables || exact)
                .then(|| self.open_bound(inst, f, Port::Fn(at, rloc, conts)));
            self.work += 1;
            let t = crate::probe::Timer::begin(crate::probe::Event::Compose);
            let composed = compose_joined(bound.as_ref().unwrap_or(f), rr);
            t.end();
            let Some((mut r, cut)) = composed else {
                continue;
            };
            r.in_port = Port::Fn(b, rloc, conts);
            // The open call ports of one summary have a bound: each helper
            // level carries the open ports of its callees up, and a wiring
            // function with many function-value parameters would grow the
            // summary of every caller. Over the bound the port is cut once
            // for this solve: the row still goes up, but with the guess
            // that the callee calls the value at the port's position (the
            // step the cut port cannot prove), so a finding through it is
            // tier 2 and names the callee.
            let cid = self.insts[inst].callee;
            let pos = Self::base_pos(port) + self.insts[inst].has_receiver as u32;
            r = self.open_port_bound(r, cid, pos);
            if let Some(p) = cut {
                self.stats.path_cuts += 1;
                self.stats.widened_functions.insert(self.fid);
                r = self.stamp_cut(r, self.fid, p, CutKind::PathLength, None);
            }
            if let (true, Port::SinkClass(c)) = (exact, rr.out_port) {
                // The callee gives the result of the open call to a sink: one
                // call member of the class row of this function, as for an
                // argument (see `apply_arg`).
                self.add_open_sink(inst, bound.as_ref().unwrap_or(f), rr, &r, c);
                if let Some(r) = self.finish_call(inst, r, Some(callee_in), rr.out_port, rr.in_path)
                {
                    self.insert(r);
                }
                continue;
            }
            // The open call hangs at a location that a caller binds, so the
            // input port stays unmapped. When the call site has a real node
            // for the result, the value lands there and the flow of this
            // function carries it on (into the return, a store, another
            // call). A site with no such node keeps the port: the row only
            // marks that the body calls the value here. A port that is
            // itself an open call stays a row of this function.
            let callee_out = rr.out_port;
            let body_nodes = self.func.flow.nodes.len();
            let out = match callee_out {
                // The marker of the call moves with its port. Each other
                // row ends where the callee row ends, as at every call.
                _ if exact && callee_out == callee_in => r.in_port,
                _ if exact => match self.map_out(inst, callee_out) {
                    Some(p) => p,
                    None => continue,
                },
                Port::Return(_) | Port::ArgOut(_) | Port::ReceiverOut => {
                    match self.map_out(inst, callee_out) {
                        Some(Port::Node(n)) if (n as usize) < body_nodes => Port::Node(n),
                        _ => callee_out,
                    }
                }
                _ => callee_out,
            };
            r.out_port = out;
            // The open call is a name of a place that a caller knows, so
            // what it writes is strictly below the output path.
            let depth = self.row_write_depth(inst, rr.in_port, rr, None);
            let r = self.finish_call(inst, r, Some(callee_in), callee_out, rr.in_path);
            if let Some(r) = r {
                let at = self.moment_of(inst);
                let arrives = self.arrives_at(self.insts[inst].site, r.out_port);
                self.data_of_call(self.insts[inst].site, r.out_port, Some((&f.key(), None)));
                self.insert_at(r, Write::new(depth, at), arrives, self.since_from(&f.key()));
            }
        }
    }

    /// The way INTO an open call. The callee gives a value to a function
    /// value under `port`, and the fact `f` binds this port to a location
    /// inside of a parameter of this function: a table of functions, for
    /// example. The value waits in the hidden node of the open port; from
    /// there it continues into the same open call, named by the location in
    /// this function. A caller that knows the function takes it from there.
    /// (`alias` does this for a function value that IS a parameter, and
    /// `carry_open_calls` does it for the result of the call.)
    fn carry_open_arguments(&mut self, inst: usize, port: Port, f: &Row<W>) {
        if !matches!(f.in_port, Port::Param(_) | Port::Receiver) {
            return;
        }
        let rows = Rc::clone(&self.insts[inst].rows);
        let Some(open) = rows
            .open
            .get(&port)
            .map(|o| &o.give)
            .filter(|o| !o.is_empty())
        else {
            return;
        };
        let Some(w) = f
            .groups
            .iter()
            .map(|g| g.w.clone())
            .reduce(|a, b| a.join(&b))
        else {
            return;
        };
        for &q in open {
            let Port::Fn(_, loc, conts) = q else { continue };
            if self.stays_here(&loc) {
                continue;
            }
            let place = Self::rebase_open(
                f,
                loc,
                self.limits.function_tables,
                self.limits.exact_callbacks,
            );
            let Some((b, rloc)) = place.filter(|p| self.can_hold_function(p)) else {
                continue;
            };
            let t = Port::Fn(b, rloc, conts);
            let key = (inst as u32, q, t);
            let best = match self.carried.get(&key) {
                Some(old) if old.join(&w) == *old => continue,
                Some(old) => old.join(&w),
                None => w.clone(),
            };
            self.carried.insert(key, best.clone());
            let h = self.hidden_node(inst, q);
            let mut row = copy_row::<W>(Port::Node(h), t, self.all);
            for g in &mut row.groups {
                g.w = g.w.times(&best);
            }
            let (sf, si) = self.prog.site_of_gid(self.insts[inst].site);
            let how = self.mk_dyn(sf, si, Some(t), None);
            self.add_cons(
                h,
                Cons::Step {
                    row,
                    how,
                    clear: None,
                },
            );
        }
    }

    /// Can a caller have the called function at the place? Below a cut path only
    /// the type of the place can tell it.
    fn can_hold_function(&self, (base, path): &(Base, Path)) -> bool {
        let Some(types) = self.function_types.filter(|_| path.rest()) else {
            return true;
        };
        let is_base = |n: &&crate::proto::Node| match base {
            Base::Receiver => n.kind() == NodeKind::NodeReceiver,
            Base::Param(i) => n.kind() == NodeKind::NodeParam && n.index == *i,
        };
        types.below(path, || {
            self.func
                .flow
                .nodes
                .iter()
                .find(is_base)
                .map_or(0, |n| n.r#type)
        })
    }

    /// The location of the open value that the fact `f` binds, as this
    /// function's summary names it. The fact says: the value under
    /// `(f.in_port, f.in_path)` sits at the bound node below `f.out_path`;
    /// the open call hangs at `loc` below the bound node. `None` when the
    /// fact does not bind the location (a different path, or a fact that is
    /// not an identity of a bindable port).
    ///
    /// `cell`: the caller binds a captured variable to its cell, so the deref
    /// that reads the cell stays in the location. Without it the base is
    /// bound to the value that the cell holds.
    fn rebase_open(f: &Row<W>, loc: Path, keys_match: bool, cell: bool) -> Option<(Base, Path)> {
        let base = match f.in_port {
            Port::Param(i) => Base::Param(i),
            Port::Receiver => Base::Receiver,
            _ => return None,
        };
        if f.labels.no_parts {
            // a text is no function, and no function is in it
            return None;
        }
        // A cut pair binds the value below the node at a path the cut
        // dropped: the open call hangs below it, at a location no path
        // names, and the guess of the cut pays for it.
        if f.in_path.rest() && f.out_path.rest() {
            if !cell {
                return Some((base, Path::DEEP));
            }
            // The start of the two paths is known: a value below another
            // place of the node is not the called one.
            let below = |at: &[Content], to: &[Content]| {
                (at.len() >= to.len() || loc.rest())
                    && at.iter().zip(to).all(|(a, b)| a.matches(*b))
            };
            let at = loc.items();
            let shifted = at.first().is_some_and(|c| c.kind() == ContentKind::Deref);
            let out = f.out_path.items();
            let there = below(at, out) || (shifted && below(&at[1..], out));
            return there.then(|| (base, Path::from_items(f.in_path.items(), true).0));
        }
        if !f.keeps {
            return None;
        }
        let out = f.out_path;
        let rest: &[Content] = if out.is_itself() {
            loc.items()
        } else {
            if out.rest() || loc.len() < out.len() {
                return None;
            }
            let same = |a: Content, b: Content| a == b || (keys_match && a.matches(b));
            let direct = (0..out.len()).all(|t| same(loc.item(t), out.item(t)));
            // The loads of the owner pointer name the position below the
            // pointee of the bound node; the store side names it below the
            // node itself. The deref that the loads of the owner add is not
            // part of the location the caller binds.
            let shifted = loc.len() > 0
                && loc.item(0).kind() == ContentKind::Deref
                && loc.len() > out.len()
                && (1..1 + out.len()).all(|t| same(loc.item(t), out.item(t - 1)));
            match (direct, shifted) {
                (true, _) => &loc.items()[out.len()..],
                (false, true) => &loc.items()[1 + out.len()..],
                (false, false) => return None,
            }
        };
        // the base is bound to the value the capture holds, so the deref
        // that read it out of the capture cell is not part of the location
        let items0: &[Content] = match f.in_path.items() {
            [c, rest_items @ ..] if !cell && c.kind() == ContentKind::Deref => rest_items,
            items => items,
        };
        let mut items: Vec<Content> = items0.to_vec();
        items.extend_from_slice(rest);
        let rest_flag = f.in_path.rest() || (out.is_itself() && loc.rest());
        let (p, _) = Path::from_items(&items, rest_flag);
        Some((base, p))
    }

    /// The caller knows the function value `g` under the location
    /// `(base, loc)` of the callee's open call: the open rows of the callee
    /// run through `g`. `extra` is the weight the closure instance carries
    /// (the guess, when the callee has no body and calling the value is not
    /// decided by a row). `calls_bridge` says the callee has no body and
    /// calls the value only by the `calls` guess: the row that gives what
    /// the value returns to the callee's result then carries the
    /// `CallbackResult` guess that names the callee (see the tail).
    ///
    /// The law of the openings: an opening is keyed by the place that calls
    /// (the site, or the place the chain of openings that this binding came
    /// through started at), the open port, and the function value. It is
    /// made once per key; a second arrival of the same key adds a weight at
    /// most — the composition of the fact with the rows of the one instance
    /// already ran in `apply_arg`. A value that is reached again inside its
    /// own opening (directly or through other openings) keys by the place
    /// where its chain started, so the recursion through a function value
    /// does not copy the body once per level: the chain meets its own key
    /// and stops. A chain deeper than the limit is not opened as a proven
    /// call; the finding through it carries the `calls` guess, because the
    /// unproven step is the call of the value itself, not a path cut.
    fn bridge_at(
        &mut self,
        inst: usize,
        base: Port,
        loc: Path,
        held: &Path,
        g: u32,
        arg_node: u32,
        extra: W,
        limit: bool,
        inner: Option<u32>,
        calls_bridge: bool,
    ) {
        let b = match base {
            Port::Param(i) => Base::Param(i),
            Port::Receiver => Base::Receiver,
            _ => return,
        };
        if let Some(s) = self.signatures {
            if !s.fits(
                g,
                &self.callees.open_call(self.insts[inst].callee, (b, loc)),
            ) {
                self.stats.values_of_other_signature += 1;
                return;
            }
        }
        let (root, parent_depth) = match self.insts[inst].open_root {
            Some((r, d)) => (r, d),
            None => (self.insts[inst].site, 0),
        };
        let depth = parent_depth + 1;
        self.stats.opening_depth_max = self.stats.opening_depth_max.max(depth as u64);
        let mut extra = extra;
        let over_depth = depth > self.limits.opening_depth as u32;
        // The opening key is the same past and below the bound: (the place
        // the chain of openings started at, the value port with its
        // location, the function). A known key composes with what it
        // already holds — the rows of the instance below the bound, the
        // rows of the default past it — and adds nothing else. The key
        // holds the location, so two arrivals at two locations each get
        // their own default: a limit leaves a guess at every location, it
        // never drops one silently. The state stays bounded: past the
        // bound no instance is made (the stall came from make_instance —
        // each new instance opens more values), so the arrivals come from
        // the instances made before the bound, and a port location is a
        // path cut at K items; each key adds a fixed number of rows and
        // nodes.
        let exact = self.limits.exact_callbacks;
        let open = Port::Fn(b, loc, [None; MAX_CONT_DEPTH]);
        let sure = extra == W::one();
        let context = (root, self.insts[inst].opened_as, open, g);
        let known = if exact {
            let binding = |sure| (inst, open, g, arg_node, *held, sure);
            let new =
                !self.opened_for.contains(&binding(true)) && self.opened_for.insert(binding(sure));
            match self.opened.get(&context) {
                // The same call of the same value in another opening: the
                // two join in the one instance.
                Some(&(there, was_sure)) if new && (was_sure || !sure) => {
                    self.join_opening(inst, there, b, loc, *held, g, arg_node, &extra);
                    true
                }
                _ => !new,
            }
        } else {
            !self.openings.insert((root, open, g))
        };
        if known {
            self.stats.openings_reused += 1;
            self.fn_openings_reused += 1;
            return;
        }
        self.stats.openings += 1;
        self.fn_openings += 1;
        // `limit`: the binding fact is the cut form — the value passed a
        // limit (limit as a state). The call of such a value takes the
        // bodyless default with its guess, never "all closures that passed
        // the limit"; the guess pays for the through-flow of the call (a
        // finding after the call is never dropped silently). The real body
        // still opens when the depth and node bound allow it, because a
        // finding inside the body (a sink the body itself calls) cannot be
        // carried by the default. The once-key bounds this opening.
        let refused = over_depth || self.openings_off || self.nodes_made > self.open_node_budget;
        if refused {
            if !self.open_stopped && !self.openings_off && self.nodes_made > self.open_node_budget {
                // The last guard: this solve made more nodes than its
                // static size allows for. It stops opening: every further
                // call of a function value runs as a guess, once per key.
                self.open_stopped = true;
                self.stats.open_node_guard += 1;
                let in_ports: std::collections::BTreeSet<&Port> =
                    self.facts.keys().map(|k| &k.in_port).collect();
                say!(
                    "flow: the openings of function {} made more nodes than the bound {}; the further calls of function values run as guesses \
                     fn_nodes={} fn_openings={} fn_openings_reused={} fn_instances={} fn_defaulted={} fn_nodes_made={} fn_open_budget={} fn_pairs_widened={} fn_fn_drops={} fn_in_ports={} fn_static_nodes={}",
                    self.prog.funcs[self.fid as usize].name,
                    self.open_node_budget,
                    self.nodes,
                    self.fn_openings,
                    self.fn_openings_reused,
                    self.fn_instances,
                    self.fn_defaulted,
                    self.nodes_made.saturating_sub(self.nodes_made0),
                    self.open_node_budget,
                    self.pair_widened.len(),
                    self.fn_drops,
                    in_ports.len(),
                    self.fn_static_nodes,
                );
            }
            if extra == W::one() {
                // The unproven step is the call of the value by the
                // function that opens it: the `calls` guess, not a path cut.
                self.stats.openings_cut += 1;
                extra = W::guess(Guess::Calls {
                    callee: g,
                    arg: Self::base_pos(base),
                });
            }
            // The call of the value runs as its bodyless default at THIS
            // key — this instance, location and argument node — once per
            // key. Past the bound (or past the node guard) this is all the
            // opening makes.
            let n0 = self.nodes_made;
            self.stats.openings_defaulted += 1;
            self.fn_defaulted += 1;
            self.apply_call_default(inst, base, loc, g, arg_node, &extra);
            self.stats.nodes_made_by_defaults += self.nodes_made - n0;
            return;
        }
        // `limit` with the bound not reached: the value passed a limit, so
        // the call is not proven the narrow way. The real body below still
        // opens (a finding inside it cannot be carried by the default, and
        // the once-key bounds it). The bodyless default runs beside it only
        // when the body's summary carries no flow into a return port: such
        // a summary row already carries the through-flow of the call
        // through the real instance, and an extra default would only paint
        // every finding of the shape with the same guessed route.
        if limit {
            let carries_flow = self
                .callees
                .summary(g)
                .is_some_and(|s| s.rows.iter().any(|r| matches!(r.out_port, Port::Return(_))));
            if !carries_flow {
                // The guess weight belongs to the default only: the real
                // instance below keeps the weight the cut fact carries.
                let dflt = if extra == W::one() {
                    W::guess(Guess::Calls {
                        callee: g,
                        arg: Self::base_pos(base),
                    })
                } else {
                    extra.clone()
                };
                let n0 = self.nodes_made;
                self.stats.openings_defaulted += 1;
                self.fn_defaulted += 1;
                self.apply_call_default(inst, base, loc, g, arg_node, &dflt);
                self.stats.nodes_made_by_defaults += self.nodes_made - n0;
            }
        }
        let target = &self.prog.funcs[g as usize];
        let (ndecl, ncap) = (target.ndecl, target.ncap);
        let nret = target
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeReturn)
            .map(|n| n.index + 1)
            .max()
            .unwrap_or(0);
        let mut args = Vec::new();
        for k in 0..ndecl {
            let p = Port::fn_at(b, loc, &[Cont::Parameter(k)]);
            args.push(self.hidden_node(inst, p));
        }
        for k in 0..ncap {
            // the call of `g` is inside the callee, not here: no call site
            // The closure sits where the caller put it. The open location
            // can stand for more places (a table under an unknown key), and
            // the captures of the other closures there are not its own.
            let at = if self.limits.function_tables && !held.rest() {
                *held
            } else {
                loc
            };
            args.push(self.capture_node_at(arg_node, g, k, 0, at));
        }
        let mut results = Vec::new();
        for j in 0..nret.max(1) {
            if j == 0 || self.limits.exact_callbacks || self.insts[inst].kind == InstKind::Model {
                let p = Port::fn_at(b, loc, &[Cont::result(j)]);
                results.push(self.hidden_node(inst, p));
            } else {
                results.push(self.new_node());
            }
        }
        // The instance of the value sits at the place the callee calls it
        // (the proof of the open row names it): the route of a finding
        // inside the body names that call as its own hop, at the site with
        // the argument the row takes — not at the caller's site, where the
        // value was only bound and which may hold no argument at all. The
        // opening key and the guess hop stay at the caller: the key is the
        // place the chain of openings started at, and the guess names the
        // call that carries it.
        let parent_site = self.insts[inst].site;
        let site = inner.unwrap_or(parent_site);

        // a body says itself what it does with the result of the call
        let guessed = extra != W::one() && (calls_bridge || !exact);
        let made = self.make_instance(
            site,
            Callee::Func(g),
            args,
            results,
            false,
            extra,
            Some((root, depth)),
        );
        self.insts[made].opened_as = Some((open, g));
        if exact {
            self.opened.insert(context, (made, sure));
        }
        if guessed {
            // the route names the call of the value by the local site of
            // the call that carries the guess
            let (_, lsite) = self.prog.site_of_gid(parent_site);
            // A callee without a body: the guess that it calls the value
            // also gives the result of the call to the return of the
            // callee. The row is part of the guessed instance, so every
            // finding that uses it carries the guess. At the bridge of a
            // bodyless callee (the callee calls the value only by the
            // `calls` guess) the row is the callback-result assumption:
            // what the function value returns reaches the callee's result
            // only because the callee is trusted to call it, so the row
            // carries the `CallbackResult` guess that names the callee.
            // The rows of the closure into its other ports (writes to
            // captures, arguments, globals) carry no such guess.
            let w_row = if calls_bridge {
                W::guess(Guess::CallbackResult {
                    callee: self.insts[inst].callee,
                })
            } else {
                W::one()
            };
            let p = Port::fn_at(b, loc, &[Cont::ReturnValue]);
            let proof = self
                .arena
                .alloc(self.mk_dyn(self.fid, lsite, Some(p), None), DerivId::NONE);
            let g_row = Group {
                mask: self.all,
                w: w_row,
                proof,
                via: DerivId::NONE,
            };
            Rc::make_mut(&mut self.insts[inst].rows).push(Row::new(
                p,
                Path::EMPTY,
                Port::Return(0),
                Path::EMPTY,
                true,
                vec![g_row],
            ));
            let h = self.hidden_node(inst, p);
            self.add_cons(h, Cons::Arg { inst, port: p });
        }
    }

    /// The call of `g` at the open port `(b, loc)` of the instance `inst` runs
    /// in the instance `there`, which another call opened. What the calls
    /// give to the function and get from it joins, so each way through the
    /// join is a guess.
    #[allow(clippy::too_many_arguments)]
    fn join_opening(
        &mut self,
        inst: usize,
        there: usize,
        b: Base,
        loc: Path,
        held: Path,
        g: u32,
        arg_node: u32,
        extra: &W,
    ) {
        let w = extra.times(&self.widened_guess);
        let ndecl = self.prog.funcs[g as usize].ndecl;
        let (_, si) = self.prog.site_of_gid(self.insts[inst].site);
        let (args, results) = (
            self.insts[there].args.clone(),
            self.insts[there].results.clone(),
        );
        for (k, to) in args.into_iter().enumerate() {
            let k = k as u32;
            let port = Port::fn_at(b, loc, &[Cont::Parameter(k)]);
            let from = if k < ndecl {
                self.hidden_node(inst, port)
            } else {
                self.capture_node_at(arg_node, g, k - ndecl, 0, held)
            };
            if from == to {
                continue;
            }
            let how = self.mk_dyn(self.fid, si, Some(port), None);
            let row = weigh(
                copy_row::<W>(Port::Node(from), Port::Node(to), self.all),
                &w,
            );
            self.add_cons(
                from,
                Cons::Step {
                    row,
                    how: how.clone(),
                    clear: None,
                },
            );
            if self.limits.object_writes {
                let row = weigh(
                    copy_row::<W>(Port::Node(to), Port::Node(from), self.all),
                    &w,
                );
                self.add_object(to, row, how, (1, None), 0, [None; 2]);
            }
        }
        for (j, from) in results.into_iter().enumerate() {
            let port = Port::fn_at(b, loc, &[Cont::result(j as u32)]);
            let to = self.hidden_node(inst, port);
            if from == to {
                continue;
            }
            let how = self.mk_dyn(self.fid, si, Some(port), None);
            let row = weigh(
                copy_row::<W>(Port::Node(from), Port::Node(to), self.all),
                &w,
            );
            self.add_cons(
                from,
                Cons::Step {
                    row,
                    how,
                    clear: None,
                },
            );
        }
    }

    /// The bodyless default of the call of the function value `g`, applied
    /// past a bound instead of a copy of the body, once per opening key
    /// (this instance `inst`, this location `loc`, this argument node):
    /// the arguments and the captures of the call reach its result, with
    /// the weight `w` that the cut gives (the `calls` guess). The rows
    /// live on the instance that opens the value, so no instance, no node
    /// and no constraint of a new callee is made. An arrival at the same
    /// key with another location gets its OWN default (the key holds the
    /// location), so every location keeps its guess. What the default
    /// loses is the proof of the body: no row of `g` runs, so a finding
    /// cannot follow the call into it — what it keeps is the reach through
    /// the call, at the tier of the guess.
    fn apply_call_default(
        &mut self,
        inst: usize,
        base: Port,
        loc: Path,
        g: u32,
        arg_node: u32,
        w: &W,
    ) {
        let b = match base {
            Port::Param(i) => Base::Param(i),
            Port::Receiver => Base::Receiver,
            _ => return,
        };
        // The callback assumption: an argument or a capture of the closure
        // reaches the caller's result only because the call runs as the
        // bodyless default. Every row this default makes carries the
        // `CallbackResult` guess on top of the guess that pays for the
        // call, so a route through it holds the `callback_result` mark. A
        // flow proven by the closure's real body (a modelled or bodied
        // path) makes no such row and stays unmarked.
        let w = w.times(&W::guess(Guess::CallbackResult { callee: g }));
        self.stats.callback_defaults += 1;
        let p_ret = Port::fn_at(b, loc, &[Cont::ReturnValue]);
        let rnode = self.hidden_node(inst, p_ret);
        let site = self.insts[inst].site;
        let (fnode, lsite) = self.prog.site_of_gid(site);
        let target = &self.prog.funcs[g as usize];
        let (ndecl, ncap) = (target.ndecl, target.ncap);
        // The typed default: the result of a call with no body and no row
        // is a value of the declared result type. The stamp is only the
        // fact of the type (see `default_result_stamp`). The site belongs
        // to the function that holds the call — the current one, or the
        // callee when an opening bridges into it — so the result node is
        // looked up there.
        let res0 = self
            .prog
            .funcs
            .get(fnode as usize)
            .and_then(|f| f.flow.sites.get(lsite as usize))
            .and_then(|s| s.results.first())
            .copied()
            .unwrap_or(0);
        let stamp = self.default_result_stamp_at(fnode, res0);
        // an argument of the call reaches its result: the bodyless default
        // of the callee, at the tier of the guess that pays for the call
        for k in 0..ndecl {
            let p_arg = Port::fn_at(b, loc, &[Cont::Parameter(k)]);
            let anode = self.hidden_node(inst, p_arg);
            let proof = self.arena.alloc(
                self.mk_dyn(self.fid, lsite, Some(p_arg), None),
                DerivId::NONE,
            );
            let grp = Group {
                mask: self.all,
                w: w.clone(),
                proof,
                via: DerivId::NONE,
            };
            let mut row = Row::new(p_arg, Path::EMPTY, p_ret, Path::EMPTY, false, vec![grp]);
            if !stamp.is_none() {
                row.labels = stamp;
            }
            Rc::make_mut(&mut self.insts[inst].rows).push(row);
            self.add_cons(anode, Cons::Arg { inst, port: p_arg });
        }
        // a capture of the closure reaches the result of the call
        for k in 0..ncap {
            let cnode = self.capture_node_at(arg_node, g, k, 0, loc);
            let proof = self
                .arena
                .alloc(self.mk_dyn(self.fid, lsite, None, None), DerivId::NONE);
            let grp = Group {
                mask: self.all,
                w: w.clone(),
                proof,
                via: DerivId::NONE,
            };
            let mut row = Row::new(
                Port::Node(cnode),
                Path::EMPTY,
                Port::Node(rnode),
                Path::EMPTY,
                true,
                vec![grp],
            );
            if !stamp.is_none() {
                row.labels = stamp;
            }
            let how = self.mk_dyn(self.fid, lsite, None, None);
            self.add_cons(
                cnode,
                Cons::Step {
                    row,
                    how,
                    clear: None,
                },
            );
        }
        // the result of the call reaches the return of the callee (the row
        // that the guessed instance carries below the bound)
        let proof = self.arena.alloc(
            self.mk_dyn(self.fid, lsite, Some(p_ret), None),
            DerivId::NONE,
        );
        let g_row = Group {
            mask: self.all,
            w: W::one(),
            proof,
            via: DerivId::NONE,
        };
        Rc::make_mut(&mut self.insts[inst].rows).push(Row::new(
            p_ret,
            Path::EMPTY,
            Port::Return(0),
            Path::EMPTY,
            true,
            vec![g_row],
        ));
        self.add_cons(rnode, Cons::Arg { inst, port: p_ret });
    }

    /// The node that a call of the function value `from` passes as captured
    /// variable `k`. When this function made the closure, the variable is
    /// the one node that the closure stored (a write through it in the
    /// callee reaches the variable); else it is a load of the capture, with
    /// `site` the call site of the function value when the call is in this
    /// function.
    fn capture_node(&mut self, from: u32, g: u32, k: u32, site: u32) -> u32 {
        self.capture_node_at(from, g, k, site, Path::EMPTY)
    }

    /// The node that a call of the function value under `(from, loc)` passes
    /// as captured variable `k`. When this function made the closure (an
    /// empty location), the variable is the one node that the closure
    /// stored; else it is a load of the capture below the location, with
    /// `site` the call site of the function value when the call is in this
    /// function.
    fn capture_node_at(&mut self, from: u32, g: u32, k: u32, site: u32, loc: Path) -> u32 {
        if loc.is_itself() {
            let made_here: Vec<u32> = self
                .func
                .flow
                .steps
                .iter()
                .filter(|st| {
                    st.op() == Op::Store
                        && st
                            .content
                            .as_ref()
                            .is_some_and(|c| content_of(c) == self.prog.captures.place(g, k))
                })
                .map(|st| (st.from, st.to))
                .collect::<Vec<_>>()
                .into_iter()
                .filter(|&(_, to)| self.find(to) == from)
                .map(|(src, _)| src)
                .collect();
            if let [only] = made_here.as_slice() {
                let src = self.find(*only);
                if self.limits.exact_callbacks {
                    // The capture parameter of the body has the type of the
                    // stored node. When that node is the cell of the
                    // variable, the body reads and writes through the cell:
                    // its rows start with the deref.
                    return src;
                }
                return self.value_point(src);
            }
        }
        let cap = self.new_node();
        if self.limits.typed_paths {
            let body = &self.prog.funcs[g as usize];
            let variable = |n: &&crate::proto::Node| {
                n.kind() == NodeKind::NodeParam && n.index == body.ndecl + k
            };
            let object = body
                .flow
                .nodes
                .iter()
                .find(variable)
                .and_then(|n| self.structs.behind(n));
            self.captured.extend(object.map(|o| (cap, o)));
        }
        let mut items = loc.items().to_vec();
        items.push(self.prog.captures.place(g, k));
        let (in_path, cut) = Path::from_items(&items, loc.rest());
        let mut w = W::one();
        if cut {
            w = W::guess(Guess::Widened);
            self.stats.path_cuts += 1;
            self.stats.widened_functions.insert(self.fid);
        }
        let row = Row::new(
            Port::Node(from),
            in_path,
            Port::Node(cap),
            Path::EMPTY,
            true,
            vec![Group::new(self.all, w)],
        );
        let how = self.mk_dyn(self.fid, site, None, Some(in_path));
        if self.limits.object_writes && !cut {
            // what the body writes through the captured variable is in the
            // variable of the function value that sits here
            let mut back = copy_row::<W>(Port::Node(cap), Port::Node(from), self.all);
            back.out_path = in_path;
            let shift = in_path.len() as i8;
            let back_how = How::Captured {
                func: self.fid,
                site,
                path: in_path,
            };
            self.add_object(cap, back, back_how, (1, None), shift, [None; 2]);
        }
        if self.limits.exact_callbacks
            && !cut
            && !loc.is_itself()
            && loc.item(0).kind() == ContentKind::Deref
        {
            // The value that was read out of the cell holds the same content
            // one item higher, so a path that is too long below the cell can
            // still be exact there.
            let value = self.value_point(from);
            if value != from {
                let (path, _) = Path::from_items(&in_path.items()[1..], in_path.rest());
                let mut near = row.clone();
                (near.in_port, near.in_path) = (Port::Node(value), path);
                let how = self.mk_dyn(self.fid, site, None, Some(path));
                self.add_cons(
                    value,
                    Cons::Capture {
                        row: near,
                        how,
                        of: g,
                    },
                );
            }
        }
        self.add_cons(from, Cons::Capture { row, how, of: g });
        cap
    }

    /// Can the value that the fact `f` stands for be the closure `g`, when a
    /// variable of the closure is read at `variable` below the node? A
    /// closure that this function or a callee made brings its variables with
    /// it: the fact names them. An object that the caller gave is the
    /// closure only when a shared place says so. For each other object the
    /// caller opens its own closures, and the read would ask it for the
    /// variables of a closure that never is there.
    fn can_be(&self, g: u32, f: &Row<W>, variable: Path) -> bool {
        let (above, closure) = (f.out_path.len(), variable.len().saturating_sub(1));
        if !self.limits.function_places || above > closure || !f.keeps {
            return true;
        }
        match f.in_port {
            Port::Param(_) | Port::Receiver | Port::Global(_) => {
                let (at, cut) = f
                    .in_path
                    .concat(Path::of(&variable.items()[above..closure]));
                let fits = |place: Path| {
                    let same = place
                        .items()
                        .iter()
                        .zip(at.items())
                        .all(|(p, a)| p.matches(*a));
                    same && (cut || at.rest() || place.len() == at.len())
                };
                let mut held = self.place_seeds.iter().filter(|s| s.func == g);
                held.any(|s| matches!(s.at, Port::Node(_)) || s.at == f.in_port && fits(s.path))
            }
            Port::Fn(..) => false,
            _ => true,
        }
    }

    /// The node that stands for the value stored into a capture. The
    /// stored node can be the cell of the variable, and the facts about the
    /// value sit at the node a deref load reaches. The deepest node of the
    /// copy chain that a deref load ends at is the value; with no deref
    /// load the stored node itself is.
    fn value_point(&mut self, src: u32) -> u32 {
        let mut point = src;
        let mut work = vec![src];
        let mut seen: BTreeSet<u32> = BTreeSet::new();
        seen.insert(src);
        while let Some(n) = work.pop() {
            for st in &self.func.flow.steps {
                if self.find(st.from) != n {
                    continue;
                }
                let same_value = match st.op() {
                    Op::Copy => true,
                    Op::Load => st
                        .content
                        .as_ref()
                        .is_some_and(|c| content_of(c).kind() == ContentKind::Deref),
                    _ => false,
                };
                if !same_value {
                    continue;
                }
                let to = self.find(st.to);
                if seen.insert(to) {
                    work.push(to);
                    if st.op() == Op::Load {
                        // a deref load reads the value out of the cell
                        point = to;
                    }
                }
            }
        }
        point
    }

    /// Parameter `i` of the callee is a function value that is itself an open
    /// parameter of this function: the open rows of the callee continue as
    /// open rows of this function.
    fn alias(&mut self, inst: usize, i: u32, base: Port) {
        if !self.once.insert((inst as u32, base, i)) {
            return;
        }
        let mut open: BTreeSet<Port> = BTreeSet::new();
        for r in self.insts[inst].rows.calls(Port::Param(i)) {
            for p in [r.in_port, r.out_port] {
                if let Port::Fn(Base::Param(k), loc, _) = p {
                    // a value below the parameter is not the parameter
                    if k == i && (loc.is_itself() || !self.limits.exact_callbacks) {
                        open.insert(p);
                    }
                }
            }
        }
        for q in open {
            let Port::Fn(_, _, conts) = q else { continue };
            let mut target = Some(base);
            for c in conts.iter().flatten() {
                target = match target {
                    Some(Port::Param(k)) => Some(Port::fn_param(k, &[*c])),
                    Some(t) => t.fn_extend(*c),
                    None => None,
                };
            }
            let Some(t) = target else {
                self.stats.function_value_depth += 1;
                continue;
            };
            let h = self.hidden_node(inst, q);
            let row = copy_row::<W>(Port::Node(h), t, self.all);
            let how = self.mk_dyn(self.fid, 0, Some(t), None);
            self.add_cons(
                h,
                Cons::Step {
                    row,
                    how,
                    clear: None,
                },
            );
            self.seed(t, h, self.all);
        }
    }

    /// The guesses on the way of a function value to the place that calls it.
    fn binding_weight(&self, f: &Row<W>) -> W {
        if !self.limits.exact_callbacks {
            return W::one();
        }
        f.groups
            .iter()
            .map(|g| g.w.clone())
            .reduce(|a, b| a.join(&b))
            .unwrap_or_else(W::one)
    }

    fn apply_func_value(&mut self, si: u32, f: &Row<W>) {
        if self.limits.exact_callbacks && f.keeps && f.out_path.is_itself() && !f.in_path.rest() {
            // the called value is a part of what the caller gave
            let b = match f.in_port {
                Port::Param(i) => Some(Base::Param(i)),
                Port::Receiver => Some(Base::Receiver),
                _ => None,
            };
            if let Some(b) = b {
                let w = f
                    .groups
                    .iter()
                    .map(|g| g.w.clone())
                    .reduce(|a, b| a.join(&b));
                self.open_call(si, b, f.in_path, w.unwrap_or_else(W::one));
                return;
            }
        }
        if !(f.in_path.is_itself() && f.out_path.is_itself() && f.keeps) {
            return;
        }
        let Port::Node(fv) = f.out_port else { return };
        let site = self.func.flow.sites[si as usize].clone();
        let args_len = site.args.len();
        let args: Vec<u32> = site.args.iter().map(|a| self.find(*a)).collect();
        let results: Vec<u32> = site.results.iter().map(|a| self.find(*a)).collect();
        let gsite = self.prog.site_gid(self.fid, si);
        if let Port::FuncRef(g) = f.in_port {
            if !self.can_run(g, &self.call_signature(si)) {
                self.stats.values_of_other_signature += 1;
                return;
            }
            // The opening of the value at this call site is keyed by
            // the site and the function, and is made once; a second
            // arrival of the value at the site composes with the rows
            // of the one instance (the capture facts flow through the
            // capture rows of the opening).
            let w = self.binding_weight(f);
            let known = if w != W::one() {
                self.once.contains(&(gsite, f.in_port, 0))
                    || !self.once.insert((gsite, f.in_port, 3))
            } else {
                !self.once.insert((gsite, f.in_port, 0))
            };
            if known {
                return;
            }
            self.stats.openings += 1;
            self.fn_openings += 1;
            let target = &self.prog.funcs[g as usize];
            let (ndecl, ncap) = (target.ndecl, target.ncap);
            // A call passes only the declared parameters of the value;
            // the captures follow (JavaScript drops the extra arguments
            // of a call — they bind to nothing).
            let mut a: Vec<u32> = args.into_iter().take(ndecl as usize).collect();
            self.stats.call_args_dropped += (args_len.saturating_sub(ndecl as usize)) as u64;
            // A call can also give fewer arguments than the function declares.
            // These parameters hold nothing.
            while a.len() < ndecl as usize {
                a.push(self.new_node());
            }
            for k in 0..ncap {
                a.push(self.capture_node(fv, g, k, si));
            }
            self.make_instance(
                gsite,
                Callee::Func(g),
                a,
                results,
                false,
                w,
                Some((gsite, 1)),
            );
        }
    }

    // ---- export ----

    /// The per-function record of the work of this solve, before the export.
    fn pre_export(&mut self) -> super::FnTime {
        // the bound on the open call ports, as a state of the final set
        self.stamp_open_port_bound();
        self.stamp_joined_calls();
        // the made nodes of this solve into the top of the largest made
        // functions: a made count far above the static size names the
        // function to look at
        let made = (self.nodes_made - self.nodes_made0) as usize;
        if made > 0 {
            let name = self.prog.funcs[self.fid as usize].name.clone();
            self.stats
                .largest_made_functions
                .push((name, self.func.flow.nodes.len(), made));
            self.stats.keep_largest_made();
            self.stats.nodes_made_by_openings += made as u64;
        }
        let s0 = self.stats0;
        // the run stat: the generic-fallback matches of this function's solve
        self.stats.catalog_matched_generic += crate::catalog::generic_hits() - self.generic0;
        let static_values = self
            .func
            .flow
            .nodes
            .iter()
            .filter(|x| x.kind() == NodeKind::NodeFuncRef)
            .count()
            + self
                .func
                .sites
                .iter()
                .map(|s| s.candidates.len())
                .sum::<usize>();
        super::FnTime {
            over_work: false,
            fn_static_size: self.func.flow.nodes.len() + self.func.sites.len() + static_values,
            fn_nodes_made: made,
            fn_pairs_widened: self.pair_overflowed.len(),
            fn_fn_value_drops: self.fn_drops,
            fn_openings: self.fn_openings,
            fn_openings_defaulted: self.fn_defaulted,
            func: self.fid,
            nodes: self.nodes as usize,
            steps: self.func.flow.steps.len(),
            sites: self.func.sites.len(),
            constraints: self.cons.len(),
            facts: self.facts.len(),
            applies: self.stats.local_applies - s0.1,
            local_facts: self.stats.local_facts - s0.0,
            callee_rows: self.callee_rows,
            callee_rows_read: self.callee_rows_read,
            callee_rows_inst: self.callee_rows,
            max_callee_rows: self.max_callee_rows,
            max_callee: self.max_callee,
            setup_nodes_ns: self.setup_nodes_ns,
            setup_steps_ns: self.setup_steps_ns,
            setup_sites_ns: self.setup_sites_ns,
            setup_catalog_ns: self.setup_catalog_ns,
            setup_callee_rows_ns: self.setup_callee_rows_ns,
            export_rows_ns: self.export_rows_ns,
            export_guards_ns: self.export_guards_ns,
            export_frames_ns: self.export_frames_ns,
            export_copies: self.export_copies,
            catalog_rows_tested: crate::catalog::pattern_tests() - self.pattern0.0,
            catalog_rows_matched: crate::catalog::pattern_hits() - self.pattern0.1,
            generic_matches: crate::catalog::generic_hits() - self.generic0,
            derivs_alloc: crate::probe::count_of(crate::probe::Event::DerivAlloc) - self.derivs0,
            heap_pushes: self.heap_pushes,
            path_cuts: self.stats.path_cuts - s0.2,
            node_limit: self.stats.paths_per_node - s0.3,
            row_limit: self.stats.rows_per_function - s0.4,
            ..super::FnTime::default()
        }
    }

    fn guard_rows(&self) -> Vec<GuardRow> {
        let func = self.func;
        let flow = &func.flow;
        let has_recv = flow
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::NodeReceiver);
        // forward closure over unguarded copies
        let reach = |start: u32| -> BTreeSet<u32> {
            let mut seen = BTreeSet::new();
            let mut stack = vec![start];
            while let Some(x) = stack.pop() {
                if !seen.insert(x) {
                    continue;
                }
                for st in &flow.steps {
                    if st.op() == Op::Copy && st.from == x && st.guard.is_none() {
                        stack.push(st.to);
                    }
                }
            }
            seen
        };
        let mut out = Vec::new();
        for (si, site) in flow.sites.iter().enumerate() {
            let cands = &func.sites[si].candidates;
            // (outcome, arg position, kinds) that the callee gives
            let mut gs: Vec<(crate::proto::Outcome, u32, KindSet)> = Vec::new();
            for c in cands {
                let name = self.prog.callee_name(c.callee);
                for gi in self.cat.rule_named(crate::catalog::RuleKind::Guard, name) {
                    let g = &self.cat.guards[gi as usize];
                    gs.extend(Some((g.outcome, g.arg, g.clears)).filter(|_| g.marks.is_none()));
                }
                if let Callee::Func(f) = c.callee {
                    if let Some(s) = self.callees.summary(f) {
                        for g in &s.guards {
                            gs.extend(
                                Some((g.outcome, g.arg, g.kinds)).filter(|_| g.label.is_none()),
                            );
                        }
                    }
                }
            }
            if gs.is_empty() {
                continue;
            }
            for (outcome, apos, kinds) in gs {
                let Some(&arg_node) = site.args.get(apos as usize) else {
                    continue;
                };
                // which parameter of this function is that argument?
                let mut param_pos = None;
                for (i, n) in flow.nodes.iter().enumerate() {
                    let pos = match n.kind() {
                        NodeKind::NodeReceiver => Some(0),
                        NodeKind::NodeParam => Some(if has_recv { n.index + 1 } else { n.index }),
                        _ => None,
                    };
                    if let Some(pos) = pos {
                        if reach(i as u32).contains(&arg_node) {
                            param_pos = Some(pos);
                        }
                    }
                }
                let Some(pos) = param_pos else { continue };
                for r in &site.results {
                    let rr = reach(*r);
                    for (j, n) in flow.nodes.iter().enumerate() {
                        if n.kind() == NodeKind::NodeReturn && rr.contains(&(j as u32)) {
                            out.push(GuardRow {
                                result: n.index,
                                outcome,
                                arg: pos,
                                kinds,
                                path: Path::EMPTY,
                                label: Labels::none(),
                                written: Labels::none(),
                                value: false,
                            });
                        }
                    }
                }
            }
        }
        out.sort_by_key(|g| (g.result, g.outcome as i32, g.arg, g.kinds));
        out.dedup();
        out
    }

    fn export(&mut self) -> Summary<W> {
        // the sub-parts share one clock start; each boundary is one clock
        // read, so the timers cost less than the parts they measure
        let t0 = std::time::Instant::now();
        // the shape of the rows: how many exact keys one (input, output)
        // pair held
        for ks in self.pair_exact.values() {
            let b = ks.len().min(super::PAIR_PATH_BUCKETS - 1);
            self.stats.pair_paths_hist[b] += 1;
        }
        // A function that a shared place gave to a parameter was in the
        // object before: it is no write, and the callers ask the place.
        let given: BTreeSet<(Port, Path, u32)> = self
            .place_seeds
            .iter()
            .map(|s| (s.at, s.path, s.func))
            .collect();
        let was_there = |row: &Row<W>, at: Port, depth: u8| {
            depth == 0
                && row.in_path.is_itself()
                && matches!(row.in_port, Port::FuncRef(g) if given.contains(&(at, row.out_path, g)))
        };
        let mut copies = 0u64;
        let mut rows: BTreeMap<RowKey, Row<W>> = BTreeMap::new();
        let mut put = |r: Row<W>| {
            copies += 1;
            let k = r.key();
            match rows.get_mut(&k) {
                Some(old) => {
                    old.join_in(&r);
                }
                None => {
                    rows.insert(k, r);
                }
            }
        };
        let left = self.left_at_end();
        let put_back = self.put_back();
        for row in self.facts.in_order() {
            if let Some(s) = objects::variable_of(row.in_port) {
                self.names_in_variables(s, row)
                    .into_iter()
                    .for_each(&mut put);
                continue;
            }
            match row.out_port {
                Port::Node(n) => {
                    let Some(roles) = self.roles.get(&n) else {
                        continue;
                    };
                    let depth = self.write_of(&row.key()).depth();
                    let back = put_back.contains(&row.key());
                    for role in roles {
                        let mut r = row.clone();
                        match *role {
                            Role::Return(j) => r.out_port = Port::Return(j),
                            Role::Param(i, w) if self.exports(w, &row.out_path, depth) => {
                                let itself = row.in_port == Port::Param(i)
                                    && row.in_path.is_itself()
                                    && row.out_path.is_itself()
                                    && row.keeps;
                                if !back && (itself || was_there(row, Port::Param(i), depth)) {
                                    continue;
                                }
                                if self.limits.object_writes {
                                    if !back
                                        && depth == 0
                                        && row.in_port == Port::Param(i)
                                        && same_path(row)
                                    {
                                        continue;
                                    }
                                    // an entry point says that outside code gives it this
                                    // data. A caller in the program gives its own.
                                    let request = matches!(row.in_port, Port::Endpoint(_, f, k) if f == self.fid && k == i);
                                    if !back && depth == 0 && request {
                                        continue;
                                    }
                                    r.labels.write_depth = depth;
                                }
                                r.out_port = Port::ArgOut(i)
                            }
                            Role::Receiver(w) if self.exports(w, &row.out_path, depth) => {
                                let itself = row.in_port == Port::Receiver
                                    && row.in_path.is_itself()
                                    && row.out_path.is_itself()
                                    && row.keeps;
                                if !back && (itself || was_there(row, Port::Receiver, depth)) {
                                    continue;
                                }
                                if self.limits.object_writes {
                                    if !back
                                        && depth == 0
                                        && row.in_port == Port::Receiver
                                        && same_path(row)
                                    {
                                        continue;
                                    }
                                    r.labels.write_depth = depth;
                                }
                                r.out_port = Port::ReceiverOut
                            }
                            Role::Global(s) => {
                                if row.in_port == Port::Global(s)
                                    && row.in_path.is_itself()
                                    && row.out_path.is_itself()
                                    && row.keeps
                                {
                                    continue;
                                }
                                r.out_port = Port::Global(s)
                            }
                            _ => continue,
                        }
                        match left.get(&(row.key(), r.out_port)) {
                            Some(None) => continue,
                            Some(Some(left)) => (r.in_path, r.out_path) = *left,
                            None => {}
                        }
                        put(r);
                    }
                }
                _ => put(row.clone()),
            }
        }
        // the rows of the summary: the map becomes the row vector of the
        // summary; the collect is part of the rows sub-part
        if self.limits.skip_covered {
            covered::drop_covered(&mut rows, self.limits.checked_places);
        }
        let once =
            |r: &Row<W>| !matches!(r.in_port, Port::Return(_)) || !Self::is_known_name(r, &rows);
        let rows: Vec<Row<W>> = rows.values().filter(|r| once(r)).cloned().collect();
        self.move_sinks(&rows);
        let b_rows = t0.elapsed().as_nanos() as u64;
        let mut guards = self.guard_rows();
        guards.append(&mut self.checks_for_callers());
        let b_guards = t0.elapsed().as_nanos() as u64;
        let mut lists = Lists::default();
        let frames = std::mem::take(&mut self.frames).into_iter();
        let frames = frames
            .map(|(key, entries)| (key, SinkFrame::new(&entries, &mut lists)))
            .collect();
        let b_frames = t0.elapsed().as_nanos() as u64;
        self.export_rows_ns = b_rows;
        self.export_guards_ns = b_guards - b_rows;
        self.export_frames_ns = b_frames - b_guards;
        self.export_total_ns = b_frames;
        self.export_copies = copies;
        Summary {
            rows,
            guards,
            never: std::mem::take(&mut self.checked.never),
            reads: std::mem::take(&mut self.checked.reads),
            frames,
        }
    }
}

/// The census name of a guess callee id.
fn cname(prog: &Program, c: u32) -> String {
    prog.callee_name(prog.callee_from_id(c)).to_string()
}

/// The census name of a path content kind.
fn content_kind_name(k: ContentKind) -> String {
    format!("{k:?}").to_lowercase()
}

/// The log2 bucket of a count: 0 stays 0, a count above 0 lands in the
/// bucket of its floor log2.
fn log2_bucket(count: u64) -> u64 {
    if count == 0 {
        0
    } else {
        63 - count.leading_zeros() as u64
    }
}

/// A histogram keyed by bucket number, as a vector up to its last bucket.
fn hist_to_vec(hist: std::collections::BTreeMap<u64, u64>) -> Vec<u64> {
    match hist.keys().last() {
        Some(&last) => {
            let mut v = vec![0u64; (last + 1) as usize];
            for (k, v0) in hist {
                v[k as usize] = v0;
            }
            v
        }
        None => Vec::new(),
    }
}
