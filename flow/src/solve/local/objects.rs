//! Writes into objects (`Limits::object_writes`).
//!
//! An object has more than one name in a function: the field that holds the
//! pointer, the variable that the code read it into, the argument that a
//! constructor keeps. A write through one name is seen through each other
//! name.
//!
//! A field can hold one object now and another one later. So a fact that a
//! write made knows the moments of these writes, and the way from one name to
//! another is open only when the field keeps its object from the moment that
//! made the second name up to the write.

use super::super::order::{Change, Moment, Order};
use super::*;
use crate::proto::SiteKind;

/// The names of objects in package variables start here (see
/// `seed_variables`). A function has fewer results than this.
const VARIABLES: u32 = 1 << 24;

/// The start of the facts that say where the object of a variable is, too.
fn name_in_variable(s: u32) -> Port {
    Port::Return(VARIABLES + s)
}

pub(super) fn variable_of(start: Port) -> Option<u32> {
    match start {
        Port::Return(j) => j.checked_sub(VARIABLES),
        _ => None,
    }
}

/// How many moments one fact knows.
const MOMENTS: usize = 4;

/// The writes that a fact tells of (see `Local::written`): the moment and the
/// depth of each. The depth of the written place is the number of path items
/// from the node down to the place that got a new value. A place strictly below
/// the path counts as one item more.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub(super) struct Write {
    known: [Option<(Moment, u8)>; MOMENTS],
    /// The depth of the writes at a moment that is not known: a deferred call,
    /// a goroutine, or too many moments. 0: there is none.
    other: u8,
    /// The writes had more moments than a fact knows. No moment is known then,
    /// and none gets known again: a fact that joins one more write has a last
    /// state.
    many: bool,
}

impl Write {
    /// A write of the depth `depth`; 0: no write.
    pub(super) fn new(depth: u8, at: Option<Moment>) -> Write {
        let mut out = Write::default();
        match at {
            _ if depth == 0 => {}
            Some(m) => out.known[0] = Some((m, depth)),
            None => out.other = depth,
        }
        out
    }

    pub(super) fn depth(&self) -> u8 {
        self.each().map(|(_, d)| d).max().unwrap_or(0)
    }

    fn each(self) -> impl Iterator<Item = (Option<Moment>, u8)> {
        let other = (self.other > 0).then_some((None, self.other));
        self.known
            .into_iter()
            .flatten()
            .map(|(m, d)| (Some(m), d))
            .chain(other)
    }

    fn join(self, more: Write) -> Write {
        let mut all: BTreeMap<Moment, u8> = BTreeMap::new();
        for (m, d) in self.known.into_iter().chain(more.known).flatten() {
            let old = all.entry(m).or_default();
            *old = d.max(*old);
        }
        let many = self.many || more.many || all.len() > MOMENTS;
        let mut out = Write {
            other: self.other.max(more.other),
            many,
            ..Write::default()
        };
        if many {
            out.other = all.into_values().fold(out.other, u8::max);
            return out;
        }
        for (slot, w) in out.known.iter_mut().zip(all) {
            *slot = Some(w);
        }
        out
    }

    /// The writes that `keep` lets pass, each with its new depth.
    fn pass(self, mut keep: impl FnMut(Option<Moment>, u8) -> Option<u8>) -> Write {
        let mut out = self
            .each()
            .fold(Write::default(), |out, (m, d)| match keep(m, d) {
                Some(d) => out.join(Write::new(d, m)),
                None => out,
            });
        out.many = self.many && out.other > 0;
        out
    }
}

/// A place that must keep its object from the moment `from` up to the write.
#[derive(Copy, Clone, Debug)]
pub(super) struct Hold {
    node: u32,
    /// `None`: the place that the path of the write goes through first.
    content: Option<Content>,
    /// `None`: a moment that is not known.
    from: Option<Moment>,
    /// The guess of a route when the place can hold another object.
    guess: Guess,
    /// The callee, when a call put the object there.
    by: Option<u32>,
}

/// A store that puts an object into a field or behind a pointer.
#[derive(Copy, Clone)]
struct Put {
    step: u32,
    value: u32,
    /// The value; for a value that was read back from the place, the value
    /// that the place held.
    object: u32,
}

/// A copy of a struct into another one: they share the objects in the fields.
#[derive(Copy, Clone)]
struct StructCopy {
    step: u32,
    from: u32,
    /// This field gets another value.
    but: Option<Content>,
}

type At = (u32, Content);

/// What the solve of a function knows of its objects.
#[derive(Default)]
pub(super) struct Objects {
    /// `None`: the frontend did not state when the steps run.
    order: Option<Order>,
    puts: BTreeMap<At, Vec<Put>>,
    copies: BTreeMap<u32, Vec<StructCopy>>,
    /// The variables that another function can write, with the number of
    /// these writes.
    open_cells: BTreeMap<u32, usize>,
    /// The functions that get the object of a node: the calls that take it
    /// (with the call site), and the closures that capture it. A call of a
    /// function value has no function here.
    given_to: BTreeMap<u32, BTreeSet<(Option<u32>, Option<u32>)>>,
    changes: BTreeMap<At, Rc<Vec<Change>>>,
    kept: BTreeMap<(At, Moment, Moment), Option<bool>>,
    /// The work of the questions to `order`.
    work: usize,
}

/// The work that one function can spend on the order of its writes. After it
/// the answers are those of a function without a stated order.
const ORDER_WORK: usize = 100_000_000;

/// Which writes below a value of class `c` reach the other name of its
/// object, when `at` path items lead to the value: the least depth of the
/// written place, and the first item that can hold the reference between the
/// two names (see `Cons::Object`). A struct value and a context are copies.
/// With `copied` the reference leads to a copy too. `None`: the value holds no object.
fn shared_below(c: TypeClass, at: u8, copied: bool) -> Option<(u8, Option<u8>)> {
    let value = matches!(c, TypeClass::TypeStruct | TypeClass::TypeContext);
    let list = c == TypeClass::TypeBytes || reference_like(c);
    (value || c == TypeClass::TypeFunction || list)
        .then_some((at + 1, (value || copied).then_some(at)))
}

/// How a field holds its value.
#[derive(Copy, Clone, Debug, Default, Eq, PartialEq)]
pub(in super::super) enum Inline {
    /// A reference to an object, or a value without parts.
    #[default]
    No,
    /// The value lies inside the object: a struct, or an array of references.
    Value,
    /// An array inside the object, and its elements lie there too.
    Array,
}

/// How each field holds its value. The code takes the address of a field that
/// lies inside the object (it reads the field and stores the same node back),
/// or it moves the struct value.
pub(in super::super) fn inline_fields(prog: &Program) -> Vec<Inline> {
    let mut out = vec![Inline::No; prog.fields.len()];
    for f in &prog.funcs {
        let field = |st: &crate::proto::Step| {
            let c = st.content.as_ref().map(content_of)?;
            (c.kind() == ContentKind::Field).then_some(c.payload() as usize)
        };
        let of = |n: u32| {
            let node = &f.flow.nodes[n as usize];
            match array_elements(prog.types.get(node.r#type as usize).map_or("", |t| t)) {
                Some(true) => Inline::Array,
                Some(false) => Inline::Value,
                None if node.type_class() == TypeClass::TypeStruct => Inline::Value,
                None => Inline::No,
            }
        };
        let mut read: BTreeSet<(u32, u32, usize)> = BTreeSet::new();
        for st in f.flow.steps.iter().filter(|st| st.op() == Op::Load) {
            if let Some(x) = field(st) {
                read.insert((st.to, st.from, x));
                out[x] = out[x].max_with(of(st.to));
            }
        }
        for st in f.flow.steps.iter().filter(|st| st.op() == Op::Store) {
            if let Some(x) = field(st) {
                out[x] = out[x].max_with(of(st.from));
                if read.contains(&(st.from, st.to, x)) {
                    out[x] = out[x].max_with(Inline::Value);
                }
            }
        }
    }
    out
}

/// Does an item of the path, from the item `from` on, hold a reference on the
/// way to the place at depth `depth`? `inline`: see `inline_fields`.
pub(super) fn behind_reference(inline: &[Inline], path: &Path, from: usize, depth: usize) -> bool {
    let mut in_array = false;
    for (i, c) in path
        .items()
        .iter()
        .take(depth.saturating_sub(1))
        .enumerate()
    {
        let how = match c.kind() {
            ContentKind::Field => inline
                .get(c.payload() as usize)
                .copied()
                .unwrap_or_default(),
            _ if in_array => Inline::Value,
            _ => Inline::No,
        };
        if i >= from && how == Inline::No {
            return true;
        }
        in_array = how == Inline::Array;
    }
    false
}

impl Inline {
    fn max_with(self, other: Inline) -> Inline {
        match (self, other) {
            (Inline::Array, _) | (_, Inline::Array) => Inline::Array,
            (Inline::Value, _) | (_, Inline::Value) => Inline::Value,
            _ => Inline::No,
        }
    }
}

/// For the text of an array type (`[4]T`): do the elements lie inside the
/// array? `None`: no array.
fn array_elements(t: &str) -> Option<bool> {
    let (size, element) = t.strip_prefix('[')?.split_once(']')?;
    let array = !size.is_empty() && size.bytes().all(|b| b.is_ascii_digit());
    let reference = ["*", "[]", "map[", "chan ", "<-chan ", "func(", "interface"];
    array.then(|| !reference.iter().any(|r| element.starts_with(r)))
}

impl<'a, W: Weight> Local<'a, W> {
    /// The writes `w` into the value that the load `step` read, as writes into
    /// the place that it read: only those before which the place kept this
    /// value. `None`: there is none.
    fn write_back(&mut self, step: u32, w: Write) -> Option<Write> {
        if w == Write::default() {
            return Some(w);
        }
        let hold = self.held_since(step);
        let out = w.pass(|m, d| self.open(&hold, Path::EMPTY, m).map(|_| d + 1));
        (out != Write::default()).then_some(out)
    }

    /// The place that the load `step` read.
    fn held_since(&mut self, step: u32) -> Hold {
        let func = self.func;
        let st = &func.flow.steps[step as usize];
        Hold {
            node: self.find(st.from),
            content: st.content.as_ref().map(content_of),
            from: Some(Moment::Step(step)),
            guess: Guess::Object {
                func: self.fid,
                step,
            },
            by: None,
        }
    }

    /// Insert the row of a step or of a write back, for the fact under `key`
    /// at its start.
    pub(super) fn insert_step(&mut self, r: Row<W>, how: &How, key: &RowKey) {
        if !self.limits.object_writes {
            return self.insert(r);
        }
        if let (Port::Return(_), How::Step { func, step }) = (r.in_port, how) {
            if *func != self.fid || !self.is_read_name(*step, key) {
                return;
            }
        }
        match how {
            How::Step { func, step } if *func == self.fid => self.takes_data(key, Some(*step)),
            How::WriteBack { func, .. } if *func == self.fid => self.takes_data(key, None),
            How::Model { site, .. } if self.prog.step_of_gid(*site).is_none() => {
                self.data_of_call(*site, r.out_port, Some((key, None)));
            }
            _ => {}
        }
        let write = match how {
            How::Step { func, step } if *func == self.fid => self.step_write(*step, key),
            How::WriteBack { step, .. } => match self.write_back(*step, self.write_of(key)) {
                Some(w) => w,
                None => return,
            },
            _ => Write::default(),
        };
        match how {
            How::Step { func, step } | How::WriteBack { func, step } if *func == self.fid => {
                if self.is_address(*step) {
                    self.insert_alias(r, write, key);
                } else {
                    // two names of one object: the step moves nothing
                    let moves = !self.overwrites.is_active() || r.key() != *key;
                    if moves {
                        let mut since = self.since_from(key);
                        if matches!(how, How::WriteBack { .. }) {
                            since = since.map(Since::by_name);
                        }
                        self.insert_at(r, write, self.step_moment(*step), since);
                    }
                }
            }
            _ => self.insert_written(r, write),
        }
    }

    /// Another place of the object gets what the write `f` put into it.
    pub(super) fn apply_object(&mut self, c: Cons<W>, key: &RowKey, f: &Row<W>) {
        let Cons::Object {
            row,
            how,
            min,
            refs,
            shift,
            holds,
            clear,
        } = c
        else {
            return;
        };
        // What a called function value wrote below its parameter: the caller
        // knows how deep. The path says the place when the caller puts its
        // fact in.
        let later = matches!(f.in_port, Port::Fn(..) | Port::Return(_)) && f.keeps;
        // a path that is cut does not say how deep the place below it is
        let open_end = later || f.out_path.rest();
        if (shift < 0 && f.out_path.is_itself() && !later)
            || clear.is_some_and(|c| f.out_path.first_matches(c))
        {
            return;
        }
        let (mut any_sure, mut guess) = (false, None);
        let write = self.write_of(key).pass(|m, d| {
            let unknown = open_end && d as usize > f.out_path.len();
            if !unknown
                && (d < min || refs.is_some_and(|k| !self.behind_reference(f.out_path, k, d)))
            {
                return None;
            }
            let mut unsure = None;
            for h in holds.iter().flatten() {
                if !self.open(h, f.out_path, m)? {
                    unsure = Some(h.guess);
                }
            }
            any_sure |= unsure.is_none();
            guess = unsure.or(guess);
            Some((d as i8 + shift).max(1) as u8)
        });
        if write == Write::default() {
            return;
        }
        let row = match guess.filter(|_| !any_sure) {
            Some(guess) => weigh(row, &W::guess(guess)),
            None => row,
        };
        let Some((r, cut)) = compose_traced(f, &row) else {
            return;
        };
        // `insert` can still join a row that leaves out places with another one
        self.held = match cut.is_none() && !r.out_path.leaves_out_some() {
            true => self.held_itself(&r),
            false => None,
        };
        let mut r = match self.held {
            Some(_) => r,
            None => self.stamp(r, |_| how.clone()),
        };
        if let Some(port) = cut {
            self.stats.path_cuts += 1;
            self.stats.widened_functions.insert(self.fid);
            r = self.stamp_cut(r, self.fid, port, CutKind::PathLength, None);
        }
        // a library can write into the object later: a buffer that it flushes
        let library = match &how {
            How::Kept { callee, .. } => matches!(
                self.prog.callee_from_id(*callee),
                crate::ir::Callee::Extern(_)
            ),
            _ => false,
        };
        match library {
            true => self.insert_written(r, write),
            // an element of a list, and the list holds also other objects
            false if self.is_foreign(&r) => self.held = None,
            false => {
                self.takes_data(key, None);
                self.insert_alias(r, write, key);
            }
        }
    }

    /// Does the row bring a copy of a struct, and not the struct itself?
    pub(super) fn is_copy(&self, n: u32, r: &Row<W>) -> bool {
        let array = |c: &Content| {
            c.kind() == ContentKind::Field
                && self.inline.get(c.payload() as usize) == Some(&Inline::Array)
        };
        self.class_of(n) == TypeClass::TypeStruct || r.in_path.items().last().is_some_and(array)
    }

    /// The write that goes on (`cur_write`) made the fact under `key`. A known
    /// fact gets a new round when it is new that it is a write.
    pub(super) fn note_written(&mut self, key: RowKey, cost: usize) {
        if self.cur_write == Write::default() || !matches!(key.out_port, Port::Node(_)) {
            return;
        }
        let max = key.out_path.len() as u8 + 1;
        let old = self.written.entry(key).or_default();
        let new = old.join(self.cur_write.pass(|_, d| Some(d.min(max))));
        if new != *old {
            *old = new;
            if self.facts.contains_key(&key) {
                self.push(Work::Written(key), cost);
            }
        }
    }

    /// Insert a row that a write made.
    pub(super) fn insert_written(&mut self, r: Row<W>, write: Write) {
        if self.limits.object_writes {
            self.cur_write = write;
        }
        self.insert(r);
        self.cur_write = Write::default();
        self.data = Since::ANY;
    }

    /// Does the constraint use the writes behind a fact (`write_of`)?
    pub(super) fn uses_writes(&self, cid: usize) -> bool {
        match &self.cons[cid] {
            Cons::Object { .. }
            | Cons::Step {
                how: How::WriteBack { .. },
                ..
            } => true,
            Cons::Step {
                how: How::Step { func, step },
                ..
            } if *func == self.fid => self.func.flow.steps[*step as usize].op() == Op::Load,
            // `row_write_depth` reads them for the parameters of a function value
            Cons::Arg { port, .. } => matches!(port, Port::Fn(..)),
            _ => false,
        }
    }

    pub(super) fn write_of(&self, key: &RowKey) -> Write {
        self.written.get(key).copied().unwrap_or_default()
    }

    /// The moment of the writes that a call makes. `None`: it is not known. A
    /// deferred call and a goroutine run later, and the site can be a call in
    /// another function.
    pub(super) fn call_moment(&self, site: u32) -> Option<Moment> {
        if let Some((_, known)) = self.last_call.get().filter(|(of, _)| *of == site) {
            return known;
        }
        let (f, si) = self.prog.site_of_gid(site);
        let call = f == self.fid && self.func.flow.sites[si as usize].kind() == SiteKind::SiteCall;
        let at = call.then_some(Moment::Call(si));
        self.last_call.set(Some((site, at)));
        at
    }

    /// The moment when the called code of the instance runs. A function value
    /// that a callee calls runs during the call of this callee.
    pub(super) fn moment_of(&self, inst: usize) -> Option<Moment> {
        let i = &self.insts[inst];
        self.call_moment(i.open_root.map_or(i.site, |(root, _)| root))
    }

    /// The write after one step, for the fact under `key`. A store writes one
    /// place. A struct value that goes into an object writes the fields of the
    /// object. The value that a load reads holds the place that was written
    /// below it, when it is the object that the write changed.
    fn step_write(&mut self, step: u32, key: &RowKey) -> Write {
        let st = &self.func.flow.steps[step as usize];
        let now = Some(Moment::Step(step));
        match st.op() {
            Op::Store => Write::new(1, now),
            Op::Copy
                if self.class_of(st.from) == TypeClass::TypeStruct
                    && self.class_of(st.to) == TypeClass::TypeStructPointer =>
            {
                Write::new(1, now)
            }
            Op::Load => {
                let hold = self.held_since(step);
                let below_cut = |d: u8| key.out_path.rest() && d as usize > key.out_path.len();
                self.write_of(key).pass(|m, d| {
                    let d = d + below_cut(d) as u8;
                    let same = d > 1
                        && (self.open(&hold, Path::EMPTY, m).is_some()
                            || self.open_before(&hold, m));
                    same.then_some(d - 1)
                })
            }
            _ => Write::default(),
        }
    }

    /// The depth of the write that the row `rr` of the instance `inst` makes
    /// on an argument, for the fact under `key` at the input of the row.
    /// `input` is the input port as the callee has it. 0: the row does not
    /// write.
    pub(super) fn row_write_depth(
        &self,
        inst: usize,
        input: Port,
        rr: &Row<W>,
        key: Option<&RowKey>,
    ) -> u8 {
        if !self.limits.object_writes || !matches!(rr.out_port, Port::ArgOut(_) | Port::ReceiverOut)
        {
            return 0;
        }
        let out = rr.out_path.len() as u8;
        let d = match (rr.labels.write_depth, self.insts[inst].kind) {
            (0, InstKind::Body) => return 0,
            // a model says what the call leaves in the argument, and it can
            // say that the argument keeps what it held
            (0, _) if same_place(rr) => return 0,
            // data that is mixed into a place is below it
            (0, _) if !rr.keeps => out + 1,
            (0, _) => out.max(1),
            (d, _) => d,
        };
        // The function value wrote below its parameter, and this parameter
        // is the object at the output path.
        if !matches!(input, Port::Fn(..)) || d <= out {
            return d;
        }
        let below = key
            .and_then(|k| self.written.get(k))
            .map_or(1, |w| w.depth());
        match below as usize > rr.in_path.len() {
            true => out + below - rr.in_path.len() as u8,
            false => d,
        }
    }

    fn behind_reference(&self, path: Path, from: u8, depth: u8) -> bool {
        behind_reference(self.inline, &path, from as usize, depth as usize)
    }

    /// Does the caller see the fact at `path` in a parameter? `depth` is the
    /// depth of the write that made it, 0: it is not known.
    pub(super) fn exports(&self, w: Writes, path: &Path, depth: u8) -> bool {
        match w {
            Writes::OwnFields | Writes::Context if self.limits.object_writes && depth > 0 => {
                path.rest() && depth as usize > path.len() || self.behind_reference(*path, 0, depth)
            }
            // what is written below a function value lies in its captures
            Writes::Captured if path.items().is_empty() => path.rest() || depth > 0,
            _ => w.exports(path),
        }
    }

    pub(super) fn add_object(
        &mut self,
        node: u32,
        row: Row<W>,
        how: How,
        (min, refs): (u8, Option<u8>),
        shift: i8,
        holds: [Option<Hold>; 2],
    ) {
        self.add_cons(
            node,
            Cons::Object {
                row,
                how,
                min,
                refs,
                shift,
                holds,
                clear: None,
            },
        );
    }

    /// A field and a pointer hold one object at a time. The other contents
    /// hold many values.
    fn holds_one(c: Content) -> bool {
        matches!(c.kind(), ContentKind::Field | ContentKind::Deref)
    }

    /// What the function puts into fields and behind pointers, and when.
    pub(super) fn find_objects(&mut self) {
        let mut out = Objects {
            order: Order::of(self.func),
            ..Objects::default()
        };
        let cells = self
            .shared
            .into_iter()
            .flat_map(|s| s.cells.range((self.fid, 0)..=(self.fid, u32::MAX)));
        let cells: Vec<(u32, usize)> = cells.map(|(c, writes)| (c.1, *writes)).collect();
        out.open_cells = cells
            .into_iter()
            .map(|(n, writes)| (self.find(n), writes))
            .collect();
        for (si, (s, info)) in self
            .func
            .flow
            .sites
            .iter()
            .zip(&self.func.sites)
            .enumerate()
        {
            let mut to: Vec<Option<u32>> = info
                .candidates
                .iter()
                .filter_map(|c| match c.callee {
                    Callee::Func(g) => Some(Some(g)),
                    _ => None,
                })
                .collect();
            if s.dispatch() == Dispatch::FuncValue {
                to.push(None);
            }
            for a in &s.args {
                let n = self.find(*a);
                out.given_to
                    .entry(n)
                    .or_default()
                    .extend(to.iter().map(|g| (*g, Some(si as u32))));
            }
        }
        let mut read: BTreeMap<u32, (u32, Content)> = BTreeMap::new();
        let mut version: BTreeSet<u32> = BTreeSet::new();
        let mut stores: Vec<(u32, u32, u32, Content)> = Vec::new();
        for (si, st) in self.func.flow.steps.iter().enumerate() {
            let (from, to) = (self.find(st.from), self.find(st.to));
            if st.op() == Op::Store
                && self.func.flow.nodes[st.to as usize].kind() == NodeKind::NodeFuncRef
            {
                if let Some(g) = self
                    .prog
                    .func_by_iid(&self.func.flow.nodes[st.to as usize].func)
                {
                    out.given_to
                        .entry(from)
                        .or_default()
                        .insert((Some(g), None));
                }
            }
            match (st.op(), st.content.as_ref().map(content_of)) {
                (Op::Load, Some(c)) if Self::holds_one(c) => {
                    read.insert(to, (from, c));
                }
                (Op::Store, Some(c))
                    if Self::holds_one(c)
                        && shared_below(self.class_of(st.from), 0, false).is_some() =>
                {
                    stores.push((si as u32, from, to, c));
                }
                (Op::Copy, _) if self.copies_struct(st) && from != to => {
                    let but = st.clear.as_ref().map(content_of);
                    if but.is_some() {
                        version.insert(to);
                    }
                    out.copies.entry(to).or_default().push(StructCopy {
                        step: si as u32,
                        from,
                        but,
                    });
                }
                _ => {}
            }
        }
        for &(step, value, node, c) in &stores {
            // the address of a field that lies inside the object: the code
            // reads the field and stores the same node back
            if read.get(&value) == Some(&(node, c)) {
                continue;
            }
            // a version of a cell holds what the store before it put there
            let held = match read.get(&value) {
                Some(&(v, vc)) if version.contains(&v) => {
                    stores.iter().find(|s| s.2 == v && s.3 == vc).map(|s| s.1)
                }
                _ => None,
            };
            out.puts.entry((node, c)).or_default().push(Put {
                step,
                value,
                object: held.unwrap_or(value),
            });
        }
        self.objects = out;
    }

    /// Does the step copy a struct: a value, or a cell into its next version?
    fn copies_struct(&self, st: &crate::proto::Step) -> bool {
        st.op() == Op::Copy
            && st.guard.is_none()
            && (st.clear.is_some() || self.class_of(st.from) == TypeClass::TypeStruct)
    }

    /// The steps and the calls that can give the place another object.
    fn changes(&mut self, at: At) -> Rc<Vec<Change>> {
        if let Some(c) = self.objects.changes.get(&at) {
            return c.clone();
        }
        let mut out: Vec<Change> = Vec::new();
        let step = |s: u32| Change {
            at: Moment::Step(s),
            always: true,
        };
        out.extend(
            self.objects
                .puts
                .get(&at)
                .into_iter()
                .flatten()
                .map(|p| step(p.step)),
        );
        let copies = self
            .objects
            .copies
            .get(&at.0)
            .into_iter()
            .flatten()
            .filter(|c| c.but != Some(at.1));
        // the steps where blocks meet have no stated place, and make a new cell
        out.extend(
            copies
                .map(|c| c.step)
                .filter(|s| self.objects.has_place(*s))
                .map(step),
        );
        if at.1.kind() == ContentKind::Field {
            for (f, site) in self.objects.given_to.get(&at.0).into_iter().flatten() {
                if let (Some(si), true) = (
                    site,
                    self.shared.is_some_and(|s| s.writes(*f, at.1.payload())),
                ) {
                    out.push(Change {
                        at: Moment::Call(*si),
                        always: false,
                    });
                }
            }
        }
        out.sort_by_key(|c| (c.at, !c.always));
        out.dedup_by_key(|c| c.at);
        let out = Rc::new(out);
        self.objects.changes.insert(at, out.clone());
        out
    }

    /// Can another function change the place at a time that is not known? `by`
    /// is the function that put the object there.
    fn changed_outside(&self, at: At, by: Option<u32>) -> bool {
        match at.1.kind() {
            ContentKind::Deref => self
                .objects
                .open_cells
                .get(&at.0)
                .is_some_and(|writes| *writes > by.is_some() as usize),
            ContentKind::Field => {
                let mut to = self.objects.given_to.get(&at.0).into_iter().flatten();
                to.any(|(f, site)| {
                    site.is_none()
                        && (by.is_none() || *f != by)
                        && self.shared.is_some_and(|s| s.writes(*f, at.1.payload()))
                })
            }
            _ => false,
        }
    }

    /// Does the place get another object too? The answer when the order is not
    /// known.
    fn changed_somewhere(&mut self, at: At, from: Option<Moment>) -> bool {
        let object = |p: &&Put| Some(Moment::Step(p.step)) == from;
        let puts = self.objects.puts.get(&at).map_or(&[][..], |p| p);
        let own = puts.iter().find(object).map(|p| p.object);
        puts.iter().any(|p| Some(p.object) != own)
            || self
                .changes(at)
                .iter()
                .any(|c| !c.always && Some(c.at) != from)
    }

    /// Can the function go from `from` to `to` while the place keeps its
    /// object (see `Order::keeps`)? `Err`: the order is not known.
    fn keeps(&mut self, at: At, from: Moment, to: Moment) -> Result<Option<bool>, ()> {
        let key = (at, from, to);
        if let Some(known) = self.objects.kept.get(&key) {
            return Ok(*known);
        }
        let changes = self.changes(at);
        let Some(order) = &self.objects.order else {
            return Err(());
        };
        if self.objects.work > ORDER_WORK {
            return Err(());
        }
        self.objects.work += order.blocks() + changes.len();
        if self.objects.work > ORDER_WORK {
            self.stats.order_limits += 1;
        }
        let out = order.keeps(&changes, from, to);
        self.objects.kept.insert(key, out);
        Ok(out)
    }

    /// Does the place of `hold` still have its object at the moment `at`, and
    /// is this sure? `path` is the path of the write.
    fn open(&mut self, hold: &Hold, path: Path, at: Option<Moment>) -> Option<bool> {
        let content = hold.content.or(path.items().first().copied());
        let Some(c) = content.filter(|c| Self::holds_one(*c)) else {
            return Some(true);
        };
        let place = (hold.node, c);
        let outside = self.changed_outside(place, hold.by);
        if let (Some(from), Some(at)) = (hold.from, at) {
            if let Ok(kept) = self.keeps(place, from, at) {
                return kept.map(|sure| sure && !outside);
            }
        }
        Some(!outside && !self.changed_somewhere(place, hold.from))
    }

    /// Does the place keep its object from the moment `at` up to `hold`?
    fn open_before(&mut self, hold: &Hold, at: Option<Moment>) -> bool {
        match (hold.content, at, hold.from) {
            (Some(c), Some(at), Some(to)) if Self::holds_one(c) => {
                matches!(self.keeps((hold.node, c), at, to), Ok(Some(_)))
            }
            _ => false,
        }
    }

    /// The ways of a write to the other names of an object, for one step.
    /// `z.c = a`: a write below `z.c` is a write into the object `a`.
    /// `b = a`: a write through `b` is a write through `a`; a copy that
    /// makes a new version is another cell or struct, with the same objects
    /// behind its references. `b = z.c`: a write into `b` is a write into the
    /// object that a store before the load put into `z.c`.
    pub(super) fn object_steps(&mut self, si: u32, from: u32, to: u32) {
        let st = &self.func.flow.steps[si as usize];
        let op = st.op();
        let content = st.content.as_ref().map(content_of);
        let (from_class, to_class) = (self.class_of(st.from), self.class_of(st.to));
        if op != Op::Load && self.func.flow.nodes[st.from as usize].kind() == NodeKind::NodeConst {
            return; // a nil holds no object
        }
        let how = How::WriteBack {
            func: self.fid,
            step: si,
        };
        let (pf, pt) = (Port::Node(from), Port::Node(to));
        let func = self.fid;
        let since = |node: u32, content: Option<Content>| {
            Some(Hold {
                node,
                content,
                from: Some(Moment::Step(si)),
                guess: Guess::Object { func, step: si },
                by: None,
            })
        };
        // a slice of an array and a named form of a reference are the same
        // memory
        let same_memory = op == Op::Copy
            || (op == Op::Derive
                && matches!(st.how(), DeriveHow::DeriveConvert | DeriveHow::DeriveSlice));
        match (op, content) {
            (Op::Store, Some(c)) => {
                if let Some(shared) = shared_below(from_class, 1, false) {
                    let row = load_row::<W>(pt, c, pf, self.all);
                    self.add_object(to, row, how, shared, -1, [since(to, Some(c)), None]);
                }
            }
            _ if same_memory && st.guard.is_none() && from != to => {
                // the result of an append is another slice of the elements
                let other = st.clear.is_some()
                    || (op == Op::Copy && from_class == TypeClass::TypeCollection);
                if let Some((min, refs)) = shared_below(from_class, 0, other) {
                    let row = copy_row::<W>(pt, pf, self.all);
                    let clear = st.clear.as_ref().map(content_of);
                    let holds = if self.copies_struct(st) {
                        [since(to, None), since(from, None)]
                    } else {
                        [None; 2]
                    };
                    self.add_cons(
                        to,
                        Cons::Object {
                            row,
                            how,
                            min,
                            refs,
                            shift: 0,
                            holds,
                            clear,
                        },
                    );
                }
            }
            (Op::Load, Some(c)) => {
                // the rows of the steps have this way for the other references
                let more = matches!(
                    to_class,
                    TypeClass::TypeInterface
                        | TypeClass::TypeStruct
                        | TypeClass::TypeFunction
                        | TypeClass::TypeOpaque
                        | TypeClass::TypeBytes
                );
                if let (true, Some(shared)) = (more, shared_below(to_class, 0, false)) {
                    let row = store_row::<W>(pt, c, pf, self.all);
                    self.add_object(to, row, how, shared, 1, [since(from, Some(c)), None]);
                }
                if Self::holds_one(c) {
                    self.held_objects(si, from, c, to);
                }
            }
            _ => {}
        }
    }

    /// The load `si` reads an object that a step before it put into the place:
    /// a write into the value read is a write into this object.
    fn held_objects(&mut self, si: u32, node: u32, c: Content, to: u32) {
        let (func, pt) = (self.fid, Port::Node(to));
        let puts = self
            .objects
            .puts
            .get(&(node, c))
            .cloned()
            .unwrap_or_default();
        for p in puts.iter().filter(|p| p.value != to) {
            let Some(shared) = shared_below(self.class_of(p.value), 0, false) else {
                continue;
            };
            let sure = match self.keeps((node, c), Moment::Step(p.step), Moment::Step(si)) {
                Ok(None) => continue,
                Ok(Some(sure)) => sure && !self.changed_outside((node, c), None),
                Err(()) if p.step > si => continue,
                Err(()) => {
                    let other = puts.iter().any(|q| q.object != p.object && q.step < si);
                    !other
                        && !self.changed_outside((node, c), None)
                        && !self.changes((node, c)).iter().any(|c| !c.always)
                }
            };
            let mut row = copy_row::<W>(pt, Port::Node(p.value), self.all);
            if !sure {
                row = weigh(row, &W::guess(Guess::Object { func, step: p.step }));
            }
            let how = How::Held {
                func,
                load: si,
                store: p.step,
            };
            self.add_object(to, row, how, shared, 0, [None; 2]);
        }
        // The value of a struct copy, when the field of the copy gets another
        // object later: then the way over the copy is closed for the write.
        if puts.is_empty() {
            return;
        }
        let Some(shared) = shared_below(self.class_of(to), 0, false) else {
            return;
        };
        let copies = self.objects.copies.get(&node).cloned().unwrap_or_default();
        for k in copies.iter().filter(|k| k.but != Some(c)) {
            let Ok(Some(sure)) = self.keeps((node, c), Moment::Step(k.step), Moment::Step(si))
            else {
                continue;
            };
            let mut row = store_row::<W>(pt, c, Port::Node(k.from), self.all);
            if !sure {
                row = weigh(row, &W::guess(Guess::Object { func, step: k.step }));
            }
            let from = Some(Moment::Step(k.step));
            let guess = Guess::Object { func, step: k.step };
            let hold = Hold {
                node: k.from,
                content: Some(c),
                from,
                guess,
                by: None,
            };
            let how = How::Held {
                func,
                load: si,
                store: k.step,
            };
            self.add_object(to, row, how, shared, 1, [Some(hold), None]);
        }
    }

    /// The caller can write into an object that this function returns. Each
    /// other place where the caller has this object shows the write. So each
    /// result starts a fact of its own. The fact goes to the names that the
    /// object has at the end of the function, and to nothing else. Where it
    /// comes to another result, to an argument or to a part of them, the
    /// caller connects the two places (see `kept_arguments`).
    pub(super) fn seed_results(&mut self) {
        let results: Vec<(u32, u32)> = self
            .roles
            .iter()
            .flat_map(|(n, roles)| roles.iter().map(|r| (*n, r)))
            .filter_map(|(n, r)| match r {
                Role::Return(j) => Some((n, *j)),
                _ => None,
            })
            .filter(|(n, _)| {
                let class = self.class_of(*n);
                reference_like(class)
                    || matches!(class, TypeClass::TypeFunction | TypeClass::TypeBytes)
            })
            .collect();
        let at_end = self.at_end();
        for (n, j) in results {
            self.seed_name(Port::Return(j), Port::Return(j), n, at_end.clone());
        }
    }

    /// The write that a caller makes after the function ended.
    fn at_end(&self) -> Write {
        let ends = self
            .objects
            .order
            .as_ref()
            .and_then(|o| o.ends())
            .unwrap_or_default();
        match ends.is_empty() {
            true => Write::new(1, None),
            false => ends
                .iter()
                .fold(Write::default(), |w, m| w.join(Write::new(1, Some(*m)))),
        }
    }

    /// `name` is a name of the object in the node. `of`: where it is.
    fn seed_name(&mut self, name: Port, of: Port, node: u32, at: Write) {
        let proof = self.arena.alloc(How::Seed(of), DerivId::NONE);
        let g = Group {
            mask: self.all,
            w: W::one(),
            proof,
            via: DerivId::NONE,
        };
        let row = Row::new(
            name,
            Path::EMPTY,
            Port::Node(node),
            Path::EMPTY,
            true,
            vec![g],
        );
        self.insert_written(row, at);
    }

    /// The same for the package variables that the function puts an object
    /// into: other functions change the object there, and it is still the
    /// object of each other place that has it.
    pub(super) fn seed_variables(&mut self) {
        let mut stored: BTreeSet<u32> = BTreeSet::new();
        for st in &self.func.flow.steps {
            let class = self.class_of(st.from);
            if st.op() == Op::Store
                && (reference_like(class) || matches!(class, TypeClass::TypeFunction))
            {
                stored.insert(self.find(st.to));
            }
        }
        let variables: Vec<(u32, u32)> = self
            .roles
            .iter()
            .filter(|(n, _)| stored.contains(n))
            .flat_map(|(n, roles)| roles.iter().map(|r| (*n, r)))
            .filter_map(|(n, r)| match r {
                Role::Global(s) => Some((n, *s)),
                _ => None,
            })
            .collect();
        let at_end = self.at_end();
        for (n, s) in variables {
            self.seed_name(name_in_variable(s), Port::Global(s), n, at_end.clone());
        }
    }

    /// The fact says that a place of the variable `s` is an object that
    /// another place has too. The rows for the other functions.
    pub(super) fn names_in_variables(&self, s: u32, r: &Row<W>) -> Vec<Row<W>> {
        let Port::Node(n) = r.out_port else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for role in self.roles.get(&n).into_iter().flatten() {
            let to = match role {
                Role::Global(t) if *t == s && r.in_path == r.out_path => continue,
                Role::Global(t) => Port::Global(*t),
                Role::Return(j) => Port::Return(*j),
                _ => continue,
            };
            let mut row = r.clone();
            (row.in_port, row.out_port) = (Port::Global(s), to);
            out.push(row);
        }
        out
    }

    /// Does the fact, which starts at a result, tell where the object of the
    /// result is? Data that is made of the object, a text and a number do not.
    pub(super) fn is_name_of_result(&self, r: &Row<W>) -> bool {
        r.keeps
            && !r.labels.no_parts
            && !r.in_path.rest()
            && !r.out_path.rest()
            && matches!(r.out_port, Port::Node(_))
    }

    /// The row says that a place of a result is an object that another place
    /// has too. Do the other rows of the summary say it already? The result is
    /// the place itself, or it comes from there, or the row the other way
    /// round is there.
    pub(super) fn is_known_name(r: &Row<W>, rows: &BTreeMap<RowKey, Row<W>>) -> bool {
        let start = match r.out_port {
            Port::ArgOut(i) => Port::Param(i),
            Port::ReceiverOut => Port::Receiver,
            p => p,
        };
        let back = RowKey {
            in_port: start,
            in_path: r.out_path,
            out_port: r.in_port,
            out_path: r.in_path,
            keeps: true,
        };
        let first =
            matches!(start, Port::Return(_)) && (r.in_port, r.in_path) <= (r.out_port, r.out_path);
        (r.in_port, r.in_path) == (r.out_port, r.out_path) || !first && rows.contains_key(&back)
    }

    /// The step `step` reads the fact, which starts at a result. The value
    /// that a load reads is the object at the end only when the place keeps it.
    fn is_read_name(&mut self, step: u32, key: &RowKey) -> bool {
        if self.func.flow.steps[step as usize].op() != Op::Load {
            return true;
        }
        let write = self.write_of(key);
        let hold = self.held_since(step);
        write == Write::default()
            || write.pass(|m, d| self.open(&hold, Path::EMPTY, m).map(|_| d)) != Write::default()
    }

    /// Does a rule say that the callee gives a new object with the same values?
    pub(super) fn is_copy_rule(&self, r: &Row<W>) -> bool {
        let of_rule = |g: &Group<W>| self.makes_copy(&self.arena.get(g.proof).how);
        !r.groups.is_empty() && r.groups.iter().all(of_rule)
    }

    /// Does the rule say that the call makes a new object with the same values?
    pub(super) fn makes_copy(&self, how: &How) -> bool {
        match how {
            How::Model {
                rule: Rule::Summary(i),
                ..
            } => self.cat.summaries[*i as usize].copy,
            _ => false,
        }
    }

    /// The objects of the arguments that the callee of an instance gives back
    /// or keeps: in its result (a constructor, a getter), in the receiver or in
    /// another argument (a setter). A write below the place that keeps the
    /// object is a write into the argument. The same is true for an object
    /// that the callee gives to a function value (an option of a constructor)
    /// or gets from it. And it is true for an argument that the callee gives to
    /// a function value: a callback that goes on into another callback writes
    /// into the variables that it captured here. For a reference the row of the
    /// open call says this already (see `open_call`).
    pub(super) fn kept_arguments(&mut self, inst: usize) {
        let i = &self.insts[inst];
        let (site, callee, recv) = (i.site, i.callee, i.has_receiver as u32);
        let mut kept: Vec<(Port, Path, Port, Path, W, bool)> = Vec::new();
        let to_function_value = |p: Port| match p {
            Port::Fn(_, _, conts) => {
                matches!(conts.iter().flatten().last(), Some(Cont::Parameter(_)))
            }
            _ => false,
        };
        for r in i.rows.iter() {
            let of_result = matches!(r.in_port, Port::Return(_));
            let same_place = r.in_port == r.out_port && (!of_result || r.in_path == r.out_path);
            if !of_result && !matches!(r.in_port, Port::Param(_) | Port::Receiver | Port::Fn(..))
                || same_place
            {
                continue;
            }
            if !r.keeps || r.labels.no_parts || r.in_path.rest() || r.out_path.rest() {
                continue;
            }
            if self.is_copy_rule(r) {
                continue;
            }
            if matches!(r.out_port, Port::Fn(..)) && !to_function_value(r.out_port) {
                continue;
            }
            if let (Port::Return(_) | Port::ArgOut(_) | Port::ReceiverOut | Port::Fn(..), Some(w)) = (
                r.out_port,
                r.groups
                    .iter()
                    .map(|g| g.w.clone())
                    .reduce(|a, b| a.join(&b)),
            ) {
                if of_result {
                    kept.push((
                        r.out_port,
                        r.out_path,
                        r.in_port,
                        r.in_path,
                        w.clone(),
                        r.labels.copied,
                    ));
                }
                kept.push((
                    r.in_port,
                    r.in_path,
                    r.out_port,
                    r.out_path,
                    w,
                    r.labels.copied,
                ));
            }
        }
        let since = self.call_moment(site);
        for (port, input, output, path, w, copied) in kept {
            let arg = match port {
                Port::Fn(..) => Some(self.hidden_node(inst, port)),
                Port::Param(k) => self.insts[inst].args.get((k + recv) as usize).copied(),
                Port::Receiver => self.insts[inst].args.first().copied(),
                _ => self.map_out(inst, port).and_then(|p| match p {
                    Port::Node(n) => Some(n),
                    _ => None,
                }),
            };
            let Some(arg) = arg else {
                continue;
            };
            let Some(Port::Node(from)) = self.map_out(inst, output) else {
                continue;
            };
            // the class of a part of an argument is that of the place that
            // gets it, when this place is a whole value
            let class = match (input.is_itself(), path.is_itself()) {
                (true, _) => self.class_of(arg),
                (_, true) => self.class_of(from),
                _ => TypeClass::TypeStructPointer,
            };
            let class = match class {
                // the place of a function value has no type: the value there
                // can be a copy
                TypeClass::TypeOpaque if to_function_value(output) => TypeClass::TypeStruct,
                c if to_function_value(output)
                    && input.is_itself()
                    && matches!(Writes::of(c, true), Writes::Reference | Writes::Context) =>
                {
                    continue
                }
                c => c,
            };
            let Some(shared) = shared_below(class, path.len() as u8, copied) else {
                continue;
            };
            if from == arg && input == path || self.lets_go(inst, port, &input) {
                continue;
            }
            let hold = |node: u32, path: Path, by: Option<u32>| {
                path.items().first().map(|c| Hold {
                    node,
                    content: Some(*c),
                    from: since,
                    guess: Guess::ObjectOfCall { site },
                    by,
                })
            };
            let holds = [hold(from, path, Some(callee)), hold(arg, input, None)];
            let row = Row::new(
                Port::Node(from),
                path,
                Port::Node(arg),
                input,
                true,
                vec![Group::new(self.all, w)],
            );
            let how = How::Kept {
                site,
                callee,
                from: port,
                input,
                output,
                path,
            };
            self.add_object(
                from,
                row,
                how,
                shared,
                input.len() as i8 - path.len() as i8,
                holds,
            );
        }
    }
}

impl Objects {
    fn has_place(&self, step: u32) -> bool {
        self.order
            .as_ref()
            .is_none_or(|o| o.has_place(Moment::Step(step)))
    }
}
