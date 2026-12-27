//! What the whole program tells about variables and fields.
//!
//! A closure captures a variable by reference. The facts give it the cell
//! of the variable: the function that owns the variable stores into the
//! cell, and each read goes through a deref. When the program writes the
//! cell one time, a read of the cell is a read of this value, in every
//! closure that sees the variable. `fold_single_writes` then makes the
//! cell, the value and the values that were read one node. The way to a
//! function that is captured in a captured function is half as long after
//! that.
//!
//! `shared_writes` finds the variables and the fields that get another
//! object after the first one, at a place that the function which holds the
//! object does not see.

use crate::algebra::ContentKind;
use crate::ir::{content_of, Program};
use crate::proto::{NodeKind, Op, Same, Step, TypeClass};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A cell where a function sees it: the function and the node.
type Cell = (u32, u32);

/// See the module.
#[derive(Clone, Debug, Default)]
pub struct SharedWrites {
    /// The cells that another function can write: the number of the stores
    /// of an object there. The largest number: it is not known.
    pub cells: BTreeMap<Cell, usize>,
    /// The fields that some function writes in an object that it did not
    /// make, each with its number in the sets.
    fields: BTreeMap<u32, u32>,
    /// For each function the set of these fields that the function or a
    /// function below it writes: an index into `sets`.
    set_of: Vec<u32>,
    sets: Vec<Vec<u64>>,
    /// The fields of which some function takes the address. A store through a
    /// pointer (`*p = v`) can write them.
    addressed: BTreeSet<u32>,
    /// For a type: the bits of these fields that have the type. A store into such
    /// a field changes what a pointer to the type leads to.
    pointed: BTreeMap<u32, Vec<u64>>,
    /// The types of the list elements of which some function takes the address.
    pointed_elements: BTreeSet<u32>,
    /// The type of the values in each field that a function reads or writes.
    field_types: BTreeMap<u32, u32>,
    /// For a pointer type the type that it leads to.
    behind: BTreeMap<u32, u32>,
    /// For a struct type the fields that hold such a struct, not a pointer, and
    /// of which some function takes the address: a new value of the field is
    /// also a new value of each field of the struct.
    inside: BTreeMap<u32, BTreeSet<u32>>,
    /// The bits of the sets that stand for no field.
    no_fields: Vec<u64>,
    /// The types whose values have fields or keys or a method `Value`, also in a
    /// list and behind a pointer.
    with_parts: BTreeSet<u32>,
}

/// Stands in the sets for the stores through a pointer to a plain value that
/// the function did not make: `*p = v`. No field has this number.
const BEHIND_POINTER: u32 = u32::MAX;

/// The same for a store of an element of a list or of a map. It is no field, and
/// it does not count in `SharedWrites::writes_some`.
const ELEMENT: u32 = u32::MAX - 1;

/// The same for a store that can reach each field of an object, in a language
/// where an object is like a map: `o[name] = v`, `Object.assign(o, p)`.
const ANY_FIELD: u32 = u32::MAX - 2;

/// The same for an element that is a struct: this number and the number of the
/// type.
const STRUCT_ELEMENT: u32 = 1 << 31;

/// The steps that can write each field of an object, with their numbers. In a
/// language with types of its own for objects, no step does this.
pub fn writes_of_any_field(func: &crate::ir::Func) -> impl Iterator<Item = (u32, &Step)> {
    let is_map = func.language.free_arguments;
    let nodes = &func.flow.nodes;
    let steps = (0..).zip(&func.flow.steps).filter(move |_| is_map);
    steps.filter(|(_, st)| match st.op() {
        Op::Store => kind_of(st) == Some(ContentKind::Unknown),
        // a new value has a node of its own: this one goes into the object
        Op::Copy => !matches!(
            nodes[st.to as usize].kind(),
            NodeKind::NodeLocal | NodeKind::NodeConst | NodeKind::NodeReturn
        ),
        _ => false,
    })
}

/// The object that a function gives to a method.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd)]
enum On {
    /// The function makes the object: what the method writes there is not in an
    /// object that somebody else has. `new Router()` runs a constructor so.
    New,
    /// The object of the function itself.
    Receiver,
    Other,
}

/// For each method that the function calls directly: on which object. `given`
/// are the nodes that can hold an object that the function did not make.
fn called_on(func: &crate::ir::Func, given: &BTreeSet<u32>) -> BTreeMap<u32, On> {
    let mut out = BTreeMap::new();
    for (s, info) in func.flow.sites.iter().zip(&func.sites) {
        let on = match s.args.first().filter(|_| s.has_receiver) {
            Some(n) if !given.contains(n) => On::New,
            Some(n) if func.flow.nodes[*n as usize].kind() == NodeKind::NodeReceiver => {
                On::Receiver
            }
            _ => On::Other,
        };
        for c in &info.candidates {
            if let crate::ir::Callee::Func(g) = c.callee {
                let known = out.entry(g).or_insert(on);
                *known = on.max(*known);
            }
        }
    }
    out
}

/// Sets of bits, each one once.
#[derive(Default)]
struct Interned {
    sets: Vec<Vec<u64>>,
    ids: HashMap<Vec<u64>, u32>,
}

impl Interned {
    fn id(&mut self, set: Vec<u64>) -> u32 {
        *self.ids.entry(set).or_insert_with_key(|set| {
            self.sets.push(set.clone());
            self.sets.len() as u32 - 1
        })
    }
}

impl SharedWrites {
    /// Does the function `f` write one of the fields at all?
    pub fn writes_some(&self, f: u32) -> bool {
        let set = self.sets[self.set_of[f as usize] as usize].iter();
        set.zip(&self.no_fields).any(|(w, no)| w & !no != 0)
    }

    /// Can the function `f` write a plain value behind a pointer that it gets?
    pub fn writes_behind_pointer(&self, f: u32) -> bool {
        self.has(Some(f), BEHIND_POINTER)
    }

    /// Can the function `f` write an element of a list or of a map that it gets?
    pub fn writes_elements(&self, f: u32) -> bool {
        self.has(Some(f), ELEMENT)
    }

    /// Can the function `f` write each field of an object that it gets?
    pub fn writes_any_field(&self, f: u32) -> bool {
        self.has(Some(f), ANY_FIELD)
    }

    /// Can the function `f` write an element that is a struct of the type?
    pub fn writes_struct_elements(&self, f: u32, of: u32) -> bool {
        self.has(Some(f), STRUCT_ELEMENT | of)
    }

    /// The fields that get a new value when the field gets one: the field, and
    /// each field that holds the struct with the field, and so on. Also the
    /// types of these structs.
    pub fn around(&self, prog: &Program, field: u32) -> (BTreeSet<u32>, BTreeSet<u32>) {
        let (mut fields, mut types) = (BTreeSet::from([field]), BTreeSet::new());
        let mut work = vec![field];
        while let Some(f) = work.pop() {
            let owner = prog.fields[f as usize].owner;
            if types.insert(owner) {
                let around = self.inside.get(&owner).into_iter().flatten();
                work.extend(around.filter(|x| fields.insert(**x)));
            }
        }
        (fields, types)
    }

    /// Can the function `f` put another object into the field of an object
    /// that it gets? `None`: is there such a function at all?
    pub fn writes(&self, f: Option<u32>, field: u32) -> bool {
        self.has(f, field) || self.has_address(field) && self.has(f, BEHIND_POINTER)
    }

    /// The type behind a pointer in the field, or behind a value of the pointer
    /// type.
    pub fn type_behind_field(&self, field: u32) -> Option<u32> {
        self.type_behind(*self.field_types.get(&field)?)
    }

    pub fn type_behind(&self, of: u32) -> Option<u32> {
        self.behind.get(&of).copied()
    }

    /// Does a store into the field change what a pointer to the type leads to?
    pub fn is_pointed(&self, field: u32, of: u32) -> bool {
        self.addressed.contains(&field) && self.field_types.get(&field) == Some(&of)
    }

    /// The same for a store of a list element.
    pub fn is_pointed_element(&self, of: u32) -> bool {
        self.pointed_elements.contains(&of)
    }

    /// Can the function `f` write such a field?
    pub fn writes_pointed(&self, f: u32, of: u32) -> bool {
        let set = &self.sets[self.set_of[f as usize] as usize];
        self.pointed
            .get(&of)
            .is_some_and(|bits| set.iter().zip(bits).any(|(w, b)| w & b != 0))
    }

    /// Has a value of the type fields or keys, or a method `Value`? True also for
    /// a list of such values, and for a pointer to one.
    pub fn has_parts(&self, of: u32) -> bool {
        self.with_parts.contains(&of)
    }

    /// Does some function take the address of the field, `&x.name`?
    pub fn has_address(&self, field: u32) -> bool {
        self.addressed.contains(&field)
    }

    fn has(&self, f: Option<u32>, field: u32) -> bool {
        let Some(bit) = self.fields.get(&field) else {
            return false;
        };
        f.is_none_or(|f| {
            let set = &self.sets[self.set_of[f as usize] as usize];
            set.get(*bit as usize / 64)
                .is_some_and(|w| w >> (bit % 64) & 1 == 1)
        })
    }
}

/// What the functions do with a cell.
#[derive(Default)]
struct Uses {
    /// The values that are stored into the cell.
    stores: Vec<u32>,
    /// A use that is no plain read, write or capture.
    other: bool,
}

/// The type of the values in a list of lists, and so on: `Item` for `[][]*Item`
/// and for `[4]Item`.
fn element_type(mut t: &str) -> &str {
    loop {
        t = t.trim_start_matches('*');
        match t.strip_prefix('[').and_then(|t| t.split_once(']')) {
            Some((_, of)) => t = of,
            None => return t,
        }
    }
}

fn kind_of(st: &Step) -> Option<ContentKind> {
    st.content.as_ref().map(|c| content_of(c).kind())
}

/// Can a value of the class lead to an object? The other values are copies.
fn holds_object(prog: &Program, (f, n): Cell) -> bool {
    let class = prog.funcs[f as usize].flow.nodes[n as usize].type_class();
    !matches!(
        class,
        TypeClass::TypeString | TypeClass::TypeNumber | TypeClass::TypeBool
    )
}

/// The cells that closures capture, each with its uses, and the groups of
/// cells that are one variable.
struct Captured {
    uses: BTreeMap<Cell, Uses>,
    parent: BTreeMap<Cell, Cell>,
}

impl Captured {
    fn find(&self, mut c: Cell) -> Cell {
        while let Some(p) = self.parent.get(&c).filter(|p| **p != c) {
            c = *p;
        }
        c
    }

    /// The cells of each variable.
    fn variables(&self) -> BTreeMap<Cell, Vec<Cell>> {
        let mut out: BTreeMap<Cell, Vec<Cell>> = BTreeMap::new();
        for c in self.uses.keys() {
            out.entry(self.find(*c)).or_default().push(*c);
        }
        out
    }
}

fn captured(prog: &Program) -> Captured {
    let index: HashMap<&str, u32> = prog
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| (f.iid.as_str(), i as u32))
        .collect();
    let param = |g: u32, k: u32| {
        let f = &prog.funcs[g as usize];
        let at = |n: &crate::proto::Node| n.kind() == NodeKind::NodeParam && n.index == f.ndecl + k;
        f.flow.nodes.iter().position(at).map(|n| (g, n as u32))
    };
    let mut out = Captured {
        uses: BTreeMap::new(),
        parent: BTreeMap::new(),
    };
    // the captures: the cell in the function that makes the closure, and
    // the parameter that the closure sees it through
    for (f, func) in prog.funcs.iter().enumerate() {
        for st in func.flow.steps.iter().filter(|st| st.op() == Op::Store) {
            let Some(k) = st
                .content
                .as_ref()
                .map(content_of)
                .filter(|c| c.kind() == ContentKind::Capture)
            else {
                continue;
            };
            let cell = (f as u32, st.from);
            let closure = &func.flow.nodes[st.to as usize];
            let known = index
                .get(closure.func.as_str())
                .filter(|_| closure.kind() == NodeKind::NodeFuncRef);
            out.uses.entry(cell).or_default().other |= known.is_none();
            if let Some(inner) = known.and_then(|g| param(*g, k.payload())) {
                out.uses.entry(inner).or_default();
                let (a, b) = (out.find(cell), out.find(inner));
                out.parent.insert(a, b);
            }
        }
    }
    for (f, func) in prog.funcs.iter().enumerate() {
        let f = f as u32;
        let flow = &func.flow;
        for st in &flow.steps {
            let kind = kind_of(st);
            if let Some(u) = out.uses.get_mut(&(f, st.from)) {
                u.other |= !matches!(
                    (st.op(), kind),
                    (Op::Load, Some(ContentKind::Deref)) | (Op::Store, Some(ContentKind::Capture))
                );
            }
            if let Some(u) = out.uses.get_mut(&(f, st.to)) {
                match (st.op(), kind) {
                    (Op::Store, Some(ContentKind::Deref)) => u.stores.push(st.from),
                    _ => u.other = true,
                }
            }
        }
        let in_sites = flow
            .sites
            .iter()
            .flat_map(|s| s.args.iter().chain(&s.results).chain([&s.func_value]));
        for n in in_sites.chain(flow.same.iter().flat_map(|s| [&s.a, &s.b])) {
            if let Some(u) = out.uses.get_mut(&(f, *n)) {
                u.other = true;
            }
        }
    }
    out
}

fn class_kind(prog: &Program, (f, n): Cell) -> NodeKind {
    prog.funcs[f as usize].flow.nodes[n as usize].kind()
}

/// Replace each captured variable that the program writes one time by its
/// value. Returns the number of variables.
pub fn fold_single_writes(prog: &mut Program) -> u64 {
    let captured = captured(prog);
    let mut folded = 0;
    for cells in captured.variables().into_values() {
        let class = |(f, n): Cell| prog.funcs[f as usize].flow.nodes[n as usize].type_class();
        let writes: Vec<Cell> = cells
            .iter()
            .flat_map(|c| captured.uses[c].stores.iter().map(|v| (c.0, *v)))
            .collect();
        let owned = |c: &Cell| {
            let func = &prog.funcs[c.0 as usize];
            let node = &func.flow.nodes[c.1 as usize];
            match node.kind() {
                // the parameter of a closure stands for a cell of its maker
                NodeKind::NodeParam => node.index >= func.ndecl,
                NodeKind::NodeLocal => true,
                _ => false,
            }
        };
        let plain = cells
            .iter()
            .all(|c| !captured.uses[c].other && class(*c) == TypeClass::TypePointer && owned(c));
        // a closure gets the value from the function that owns the variable:
        // a value that another closure stores does not go back up
        let ([value], true) = (writes.as_slice(), plain) else {
            continue;
        };
        if !cells
            .iter()
            .any(|c| c.0 == value.0 && class_kind(prog, *c) == NodeKind::NodeLocal)
        {
            continue;
        }
        let value = class(*value);
        for (f, n) in cells {
            prog.funcs[f as usize].variables.insert(n);
            let flow = &mut prog.funcs[f as usize].flow;
            flow.nodes[n as usize].set_type_class(value);
            for st in flow
                .steps
                .iter_mut()
                .filter(|st| st.from == n || st.to == n)
            {
                if kind_of(st) == Some(ContentKind::Deref) {
                    st.set_op(Op::Copy);
                    st.content = None;
                    flow.same.push(Same {
                        a: st.from,
                        b: st.to,
                    });
                }
            }
        }
        folded += 1;
    }
    folded
}

/// See the module. `comps` are the components of the call graph, callees
/// first, and `below` gives the functions that a function calls or makes. The
/// graph can have more nodes than the program has functions. With
/// `all` the sets have the fields that hold no object too, and the fields of a
/// struct that a function replaces as a whole.
pub fn shared_writes(
    prog: &Program,
    comps: &[Vec<u32>],
    all: bool,
    below: impl Fn(u32) -> Vec<u32>,
) -> SharedWrites {
    let mut out = SharedWrites::default();
    let mut written: Vec<BTreeSet<u32>> = Vec::with_capacity(prog.funcs.len());
    // the same for the object of the method itself
    let mut own_written: Vec<BTreeSet<u32>> = Vec::with_capacity(prog.funcs.len());
    let mut calls: Vec<BTreeMap<u32, On>> = Vec::with_capacity(prog.funcs.len());
    let captured = captured(prog);
    for cells in captured.variables().into_values() {
        for c in &cells {
            let u = &captured.uses[c];
            let writes = |x: &Cell| {
                captured.uses[x]
                    .stores
                    .iter()
                    .filter(|v| holds_object(prog, (x.0, **v)))
                    .count()
            };
            let elsewhere = cells.iter().filter(|x| *x != c).map(writes).sum();
            if elsewhere > 0 || u.other {
                out.cells
                    .insert(*c, if u.other { usize::MAX } else { elsewhere });
            }
        }
    }
    let type_of: HashMap<&str, u32> = match all {
        true => prog
            .types
            .iter()
            .enumerate()
            .map(|(i, t)| (t.as_str(), i as u32))
            .collect(),
        false => HashMap::new(),
    };
    let mut fields_of: HashMap<&str, Vec<u32>> = HashMap::new();
    for (i, x) in prog.fields.iter().enumerate().filter(|_| all) {
        fields_of
            .entry(prog.types[x.owner as usize].as_str())
            .or_default()
            .push(i as u32);
    }
    // a validator reads such a value with its method
    let own_value = |f: &crate::ir::Func| {
        f.name
            .strip_suffix(").Value")
            .map(|t| t.trim_start_matches(['(', '*']).to_string())
    };
    let own_value: BTreeSet<String> = prog
        .funcs
        .iter()
        .filter(|_| all)
        .filter_map(own_value)
        .collect();
    let of_type =
        |t: &str| t.starts_with("map[") || fields_of.contains_key(t) || own_value.contains(t);
    let all_types = prog.types.iter().enumerate().filter(|_| all);
    out.with_parts = all_types
        .filter(|(_, t)| of_type(element_type(t)))
        .map(|(i, _)| i as u32)
        .collect();
    for (f, func) in prog.funcs.iter().enumerate() {
        let flow = &func.flow;
        let (mut fields, mut own_fields) = (BTreeSet::new(), BTreeSet::new());
        // the nodes that get their value from the caller, from a call or
        // from a step: what they hold can be an object that this function
        // did not make
        let mut given: BTreeSet<u32> = flow
            .nodes
            .iter()
            .enumerate()
            .filter(|(_, n)| !matches!(n.kind(), NodeKind::NodeLocal | NodeKind::NodeConst))
            .map(|(i, _)| i as u32)
            .collect();
        given.extend(flow.sites.iter().flat_map(|s| &s.results));
        // a struct value that goes into a variable of this function is a copy
        let class = |n: u32| flow.nodes[n as usize].type_class();
        let whole = |st: &Step| {
            st.op() == Op::Copy
                && class(st.from) == TypeClass::TypeStruct
                && class(st.to) == TypeClass::TypeStructPointer
        };
        given.extend(
            flow.steps
                .iter()
                .filter(|st| st.op() != Op::Store && !(all && whole(st)))
                .map(|st| st.to),
        );
        let field = |st: &Step| {
            st.content
                .as_ref()
                .map(content_of)
                .filter(|c| c.kind() == ContentKind::Field)
        };
        let loads = flow.steps.iter().filter(|st| st.op() == Op::Load);
        let read: BTreeSet<(u32, u32, u32)> = loads
            .filter_map(|st| Some((st.to, st.from, field(st)?.payload())))
            .collect();
        if all && writes_of_any_field(func).any(|(_, st)| given.contains(&st.to)) {
            fields.insert(ANY_FIELD);
        }
        for st in flow
            .steps
            .iter()
            .filter(|st| st.op() == Op::Store && given.contains(&st.to))
        {
            // the address of an inner struct: the code reads the field and
            // stores the same node back
            let Some(c) = field(st) else {
                match kind_of(st) {
                    Some(ContentKind::Deref) if all => {
                        fields.insert(BEHIND_POINTER);
                    }
                    Some(ContentKind::Capture) | None => {}
                    Some(_) if all => {
                        fields.insert(ELEMENT);
                        if class(st.from) == TypeClass::TypeStruct {
                            fields.insert(STRUCT_ELEMENT | flow.nodes[st.from as usize].r#type);
                        }
                    }
                    _ => {}
                }
                continue;
            };
            let counts = all || holds_object(prog, (f as u32, st.from));
            if counts && !read.contains(&(st.from, st.to, c.payload())) {
                match flow.nodes[st.to as usize].kind() {
                    NodeKind::NodeReceiver => own_fields.insert(c.payload()),
                    _ => fields.insert(c.payload()),
                };
            }
        }
        // `&x.name`: the value goes into a cell
        for w in flow.steps.windows(2).filter(|_| all) {
            let to_cell = (w[0].op(), w[1].op()) == (Op::Load, Op::Store)
                && w[0].to == w[1].from
                && kind_of(&w[1]) == Some(ContentKind::Deref);
            out.addressed
                .extend(field(&w[0]).filter(|_| to_cell).map(|c| c.payload()));
            let of_list = !matches!(
                kind_of(&w[0]),
                None | Some(ContentKind::Field | ContentKind::Deref | ContentKind::Capture)
            );
            if to_cell && of_list {
                out.pointed_elements
                    .insert(flow.nodes[w[0].to as usize].r#type);
            }
            let inner = (w[0].op(), w[1].op()) == (Op::Load, Op::Store)
                && (w[0].to, w[0].from) == (w[1].from, w[1].to)
                && w[0].content == w[1].content
                && class(w[0].to) == TypeClass::TypeStructPointer;
            let name =
                prog.types[flow.nodes[w[0].to as usize].r#type as usize].trim_start_matches('*');
            if let Some((c, t)) = field(&w[0]).zip(type_of.get(name)).filter(|_| inner) {
                out.inside.entry(*t).or_default().insert(c.payload());
            }
        }
        for st in flow.steps.iter().filter(|_| all) {
            let value = if st.op() == Op::Store { st.from } else { st.to };
            if let Some(c) = field(st) {
                out.field_types
                    .entry(c.payload())
                    .or_insert(flow.nodes[value as usize].r#type);
            }
        }
        for st in flow
            .steps
            .iter()
            .filter(|st| all && whole(st) && given.contains(&st.to))
        {
            let name =
                prog.types[flow.nodes[st.to as usize].r#type as usize].trim_start_matches('*');
            fields.extend(fields_of.get(name).into_iter().flatten());
        }
        written.push(fields);
        own_written.push(own_fields);
        calls.push(called_on(func, &given));
    }
    for x in written.iter().chain(&own_written).flatten() {
        let n = out.fields.len() as u32;
        out.fields.entry(*x).or_insert(n);
    }
    let words = out.fields.len().div_ceil(64);
    for (field, bit) in out.fields.iter().filter(|(f, _)| out.addressed.contains(f)) {
        let Some(of) = out.field_types.get(field) else {
            continue;
        };
        out.pointed.entry(*of).or_insert_with(|| vec![0; words])[*bit as usize / 64] |=
            1 << (bit % 64);
    }
    for (name, i) in &type_of {
        if let Some(to) = name.strip_prefix('*').and_then(|t| type_of.get(t)) {
            out.behind.insert(*i, *to);
        }
    }
    out.no_fields = vec![0; words];
    for (_, bit) in out
        .fields
        .iter()
        .filter(|(x, _)| **x != BEHIND_POINTER && **x >= STRUCT_ELEMENT)
    {
        out.no_fields[*bit as usize / 64] |= 1 << (bit % 64);
    }
    // for each function what it writes in its own object, in other objects, and
    // both
    let mut sets = Interned::default();
    let nothing = sets.id(vec![0; words]);
    let functions = comps.iter().map(|c| c.len()).sum();
    let (mut own_of, mut other_of) = (vec![nothing; functions], vec![nothing; functions]);
    out.set_of = vec![nothing; functions];
    let bits = |of: &[BTreeSet<u32>], comp: &[u32]| {
        let mut set = vec![0u64; words];
        for x in comp.iter().filter_map(|f| of.get(*f as usize)).flatten() {
            let bit = out.fields[x];
            set[bit as usize / 64] |= 1 << (bit % 64);
        }
        set
    };
    let join = |to: &mut Vec<u64>, from: &[u64]| {
        to.iter_mut().zip(from).for_each(|(w, x)| *w |= x);
    };
    let mut set_of = std::mem::take(&mut out.set_of);
    for comp in comps {
        let (mut own, mut other) = (bits(&own_written, comp), bits(&written, comp));
        // in a group of functions that call each other an object can go around
        let is_group = comp.len() > 1 || below(comp[0]).contains(&comp[0]);
        let mut callees: BTreeSet<(u32, u32, On)> = BTreeSet::new();
        for f in comp {
            let on = calls.get(*f as usize).filter(|_| !is_group);
            callees.extend(below(*f).into_iter().map(|g| {
                let on = on.and_then(|c| c.get(&g)).copied().unwrap_or(On::Other);
                (own_of[g as usize], other_of[g as usize], on)
            }));
        }
        for (of_object, of_others, on) in callees {
            join(&mut other, &sets.sets[of_others as usize]);
            match on {
                On::New => {}
                On::Receiver => join(&mut own, &sets.sets[of_object as usize]),
                On::Other => join(&mut other, &sets.sets[of_object as usize]),
            }
        }
        if is_group {
            join(&mut other, &own);
            own.fill(0);
        }
        let mut all = own.clone();
        join(&mut all, &other);
        let (own, other, all) = (sets.id(own), sets.id(other), sets.id(all));
        for f in comp.iter().map(|f| *f as usize) {
            (own_of[f], other_of[f], set_of[f]) = (own, other, all);
        }
    }
    out.set_of = set_of;
    out.sets = sets.sets;
    out
}
