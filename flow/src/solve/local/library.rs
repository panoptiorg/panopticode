//! What the functions of libraries can write.
//!
//! A library function knows the objects that it gets, and what hangs on them. A
//! function that gets a `*sql.DB` and a timeout changes no field of a request,
//! and a decoder writes the fields of the object that it fills. The types say
//! what can hang on a value: the fields of a struct, the elements of a list, and
//! all that the program puts into an interface.

use super::overwrites::{is_plain, new_objects, one_node, writes_of, Renewed, Writes};
use super::*;
use crate::ir::Func;
use crate::proto::{Dispatch, NodeKind, Op, Step, TypeClass};
use crate::variables::SharedWrites;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// A set of struct types, one bit for each. The bit `LOOSE` stands for a value
/// behind a pointer, and for an element of a list or of a map. A pointer to a
/// value that is no struct has also a bit for the type of the value, when some
/// field of this type has its address taken: it can lead to such a field.
pub(super) type Types = Vec<u64>;

const LOOSE: u32 = 0;

fn join(set: &mut Types, more: &Types) {
    if set.len() < more.len() {
        set.resize(more.len(), 0);
    }
    set.iter_mut().zip(more).for_each(|(a, b)| *a |= b);
}

fn has(set: &Types, bit: u32) -> bool {
    set.get(bit as usize / 64)
        .is_some_and(|w| w >> (bit % 64) & 1 == 1)
}

/// See the module.
#[derive(Default)]
pub(in super::super) struct LibraryWrites {
    /// The bit of each type that has fields.
    bits: HashMap<u32, u32>,
    /// For each type the bits of a pointer to a value of the type.
    pointers: Vec<Vec<u32>>,
    /// For each field of which some function takes the address: the bit of the
    /// pointers that can lead to it.
    to_field: HashMap<u32, u32>,
    /// For each type the number of a set: what code can write that gets a value
    /// of the type.
    of_type: Vec<u32>,
    /// For each function the number of a set: what the library functions can
    /// write that it calls, also in a function below it, in an object that the
    /// function did not make.
    of_function: Vec<u32>,
    /// The first one is empty.
    sets: Vec<Types>,
}

/// Gives equal sets one number.
struct Numbers {
    known: HashMap<Types, u32>,
    sets: Vec<Types>,
}

impl Numbers {
    fn of(&mut self, set: Types) -> u32 {
        if let Some(i) = self.known.get(&set) {
            return *i;
        }
        let i = self.sets.len() as u32;
        self.sets.push(set.clone());
        self.known.insert(set, i);
        i
    }
}

impl LibraryWrites {
    /// `comps`: the components of the call graph, callees first. `below`: the
    /// functions that a function calls or makes.
    pub(in super::super) fn of(
        prog: &Program,
        cat: &Catalog,
        (shared, renewed): (&SharedWrites, &[Renewed]),
        comps: &[Vec<u32>],
        below: impl Fn(u32) -> Vec<u32>,
    ) -> LibraryWrites {
        let mut out = LibraryWrites::default();
        for f in &prog.fields {
            let next = out.bits.len() as u32 + 1;
            out.bits.entry(f.owner).or_insert(next);
        }
        out.find_pointers(prog, shared);
        let mut numbers = Numbers {
            known: HashMap::from([(Types::new(), 0)]),
            sets: vec![Types::new()],
        };
        out.of_type = out.types(prog, &mut numbers);
        out.of_function = vec![0; comps.iter().map(|c| c.len()).sum()];
        for comp in comps {
            let mut set = Types::new();
            // a node behind the functions stands for the functions that it leads to
            let runs_library = |f: &&u32| renewed.get(**f as usize).is_none_or(|r| r.library);
            for f in comp.iter().filter(runs_library) {
                let callees: BTreeSet<u32> =
                    (below(*f).iter().map(|g| out.of_function[*g as usize])).collect();
                (callees.iter()).for_each(|i| join(&mut set, &numbers.sets[*i as usize]));
                let Some(func) = prog.funcs.get(*f as usize) else {
                    continue;
                };
                let literals = &renewed[*f as usize].literals;
                let mut objects = None;
                for (s, si) in func.flow.sites.iter().zip(0..) {
                    // a function value that is not known gets its arguments too
                    let direct = match writes_of(prog, cat, *f, si, renewed, literals) {
                        Writes::Library(_, direct) => direct,
                        Writes::Anything => true,
                        Writes::Nothing | Writes::Of(_) => false,
                    };
                    for a in s.args.iter().filter(|_| direct) {
                        let o = objects.get_or_insert_with(|| Objects::of(prog, cat, *f, renewed));
                        out.add(o, *a, false, &numbers.sets, &mut set);
                    }
                }
            }
            let i = numbers.of(set);
            comp.iter().for_each(|f| out.of_function[*f as usize] = i);
        }
        out.sets = numbers.sets;
        out
    }

    fn find_pointers(&mut self, prog: &Program, shared: &SharedWrites) {
        // the empty name stands for a type that is not known
        let name = |t: u32| match prog.types[t as usize].trim_start_matches('*') {
            t if is_parameter(t) => "",
            t => t,
        };
        let mut type_of: BTreeMap<u32, &str> = BTreeMap::new();
        for func in &prog.funcs {
            for st in &func.flow.steps {
                let value = if st.op() == Op::Store { st.from } else { st.to };
                let field = st.content.as_ref().map(content_of);
                let field = field.filter(|c| c.kind() == ContentKind::Field);
                let Some(f) = field
                    .map(|c| c.payload())
                    .filter(|f| shared.has_address(*f))
                else {
                    continue;
                };
                let t = name(func.flow.nodes[value as usize].r#type);
                let known = type_of.entry(f).or_insert(t);
                if *known != t {
                    *known = "";
                }
            }
        }
        let mut bit_of: BTreeMap<&str, u32> = BTreeMap::new();
        for (f, t) in type_of {
            let next = (self.bits.len() + bit_of.len()) as u32 + 1;
            self.to_field.insert(f, *bit_of.entry(t).or_insert(next));
        }
        let bits = |t: u32| -> Vec<u32> {
            match bit_of.len() {
                0 => Vec::new(),
                _ if name(t).is_empty() => bit_of.values().copied().collect(),
                _ => ["", name(t)]
                    .iter()
                    .filter_map(|n| bit_of.get(n).copied())
                    .collect(),
            }
        };
        self.pointers = (0..prog.types.len() as u32).map(bits).collect();
    }

    /// What code can write that gets a value of the class, beside the fields.
    fn loose(&self, c: TypeClass, of: u32) -> impl Iterator<Item = u32> + '_ {
        let to = self.pointers[of as usize]
            .iter()
            .filter(move |_| c == TypeClass::TypePointer);
        is_loose_class(c)
            .then_some(LOOSE)
            .into_iter()
            .chain(to.copied())
    }

    /// For each type the number of the set of the types that hang on it. A
    /// pointer has the type that it leads to, and a class of its own.
    fn types(&self, prog: &Program, numbers: &mut Numbers) -> Vec<u32> {
        let names = prog.types.iter().zip(0..);
        let names: HashMap<&str, u32> = names.map(|(t, i)| (t.as_str(), i)).collect();
        let mut next: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); prog.types.len()];
        let mut own: Vec<BTreeSet<u32>> = vec![BTreeSet::new(); prog.types.len()];
        // a type parameter, and a value without a type, can be each type
        let mut any = vec![false; prog.types.len()];
        for (t, i) in prog.types.iter().zip(0..) {
            for part in parts(t) {
                match names.get(part) {
                    Some(j) => drop(next[i].insert(*j)),
                    None => any[i] |= is_parameter(part),
                }
            }
            any[i] |= is_parameter(t);
        }
        for func in &prog.funcs {
            let nodes = &func.flow.nodes;
            for n in nodes {
                let (t, class) = (n.r#type as usize, n.type_class());
                if class != TypeClass::TypePointer {
                    own[t].extend(self.loose(class, n.r#type));
                }
                any[t] |= class == TypeClass::TypeOpaque;
            }
            for st in &func.flow.steps {
                let (from, to) = (&nodes[st.from as usize], &nodes[st.to as usize]);
                let field = st.content.as_ref().map(content_of);
                let owner = field
                    .filter(|c| c.kind() == ContentKind::Field)
                    .map(|c| prog.fields[c.payload() as usize].owner);
                // the type that a value gets says itself what it holds, when the
                // value comes out of an interface
                let leaves = is_interface(from.type_class()) && !is_interface(to.type_class());
                let holds = match st.op() {
                    Op::Load => Some((owner.unwrap_or(from.r#type), to)),
                    Op::Store => Some((owner.unwrap_or(to.r#type), from)),
                    _ if is_plain(to.type_class()) || leaves => None,
                    _ => Some((to.r#type, from)),
                };
                if let Some((t, value)) = holds {
                    next[t as usize].insert(value.r#type);
                    if value.type_class() == TypeClass::TypePointer {
                        own[t as usize].extend(self.loose(value.type_class(), value.r#type));
                    }
                }
            }
        }
        let next: Vec<Vec<u32>> = next.into_iter().map(|t| t.into_iter().collect()).collect();
        let last = self.to_field.values().chain(self.bits.values()).max();
        let all = vec![!0; last.map_or(1, |b| *b as usize / 64 + 1)];
        let mut out = vec![0; prog.types.len()];
        for comp in components(&next) {
            let mut set = Types::new();
            for t in comp.iter().map(|t| *t as usize) {
                if any[t] {
                    set.clone_from(&all);
                }
                for bit in own[t].iter().chain(self.bits.get(&(t as u32))) {
                    join(&mut set, &one(*bit));
                }
                let hang: BTreeSet<u32> = next[t].iter().map(|x| out[*x as usize]).collect();
                hang.iter()
                    .for_each(|i| join(&mut set, &numbers.sets[*i as usize]));
            }
            let i = numbers.of(set);
            comp.iter().for_each(|t| out[*t as usize] = i);
        }
        out
    }

    /// Adds what code can write that gets the value of the node. An object that
    /// the function itself made counts with what the function put into it, and
    /// with `own` also itself.
    fn add(&self, o: &Objects, n: u32, own: bool, sets: &[Types], set: &mut Types) {
        let nodes = &o.func.flow.nodes;
        let class = |n: u32| nodes[n as usize].type_class();
        let (mut seen, mut work) = (BTreeSet::new(), vec![o.node[n as usize]]);
        while let Some(at) = work.pop() {
            let members = &o.members[&at];
            let is_const = |m: &u32| nodes[*m as usize].kind() == NodeKind::NodeConst;
            if members.iter().any(|m| is_plain(class(*m)))
                || members.iter().all(is_const)
                || !seen.insert(at)
            {
                continue;
            }
            let steps = o.into.get(&at).into_iter().flatten();
            let steps = steps.map(|i| &o.func.flow.steps[*i as usize]);
            // the object is the one of another node, with its own steps
            let is_name = |st: &Step| {
                let whole = class(st.from) == TypeClass::TypeStruct
                    && members.iter().any(|m| class(*m) != TypeClass::TypeStruct);
                matches!(st.op(), Op::Copy | Op::Derive) && !whole && o.node[st.from as usize] != at
            };
            let is_made = own && !steps.clone().any(is_name);
            let is_list = members.iter().all(|m| is_loose_class(class(*m)));
            let is_given = members.iter().any(|m| o.is_given(*m, own))
                || is_made && (!is_list || o.is_shared(at));
            // the names of one object: a struct type says more than an interface
            let is_known =
                |m: &&u32| !matches!(class(**m), TypeClass::TypeInterface | TypeClass::TypeOpaque);
            let some = members.iter().any(|m| is_known(&m));
            let names = members.iter().filter(|m| !some || is_known(m));
            for m in names.filter(|_| is_given || is_made) {
                let of = nodes[*m as usize].r#type;
                if is_given {
                    join(set, &sets[self.of_type[of as usize] as usize]);
                }
                self.loose(class(*m), of).for_each(|b| join(set, &one(b)));
            }
            let into = steps.filter(|st| st.op() != Op::Load);
            work.extend(into.map(|st| o.node[st.from as usize]));
            // the types say nothing of an object of a library: it can hold what
            // the call got that made it
            let of_type = |m: &u32| self.of_type[nodes[*m as usize].r#type as usize];
            if members.iter().all(|m| sets[of_type(m) as usize].is_empty()) {
                let made_by = o.made_by.get(&at).into_iter().flatten();
                let args = made_by.flat_map(|s| &o.func.flow.sites[*s as usize].args);
                work.extend(args.map(|a| o.node[*a as usize]));
            }
        }
    }

    /// What the library functions can write that the call runs, itself or in the
    /// functions `below`.
    pub(super) fn of_call(&self, o: &Objects, si: u32, below: &[u32], direct: bool) -> Types {
        let mut set = Types::new();
        for g in below {
            join(&mut set, &self.sets[self.of_function[*g as usize] as usize]);
        }
        let args = &o.func.flow.sites[si as usize].args;
        for a in args.iter().filter(|_| direct) {
            self.add(o, *a, true, &self.sets, &mut set);
        }
        set
    }

    /// Can a call with this set write a field of an object of the type?
    pub(super) fn has_type(&self, set: &Types, of: u32) -> bool {
        self.bits.get(&of).is_some_and(|b| has(set, *b))
    }

    /// Can it write the field `f` of the type? Also through the address of the
    /// field.
    pub(super) fn has_field(&self, set: &Types, owner: u32, f: u32) -> bool {
        self.has_type(set, owner) || self.to_field.get(&f).is_some_and(|b| has(set, *b))
    }
}

/// Can a call with this set write a value behind a pointer, or an element?
pub(super) fn is_loose(set: &Types) -> bool {
    has(set, LOOSE)
}

fn one(bit: u32) -> Types {
    let mut set = vec![0; bit as usize / 64 + 1];
    set[bit as usize / 64] = 1 << (bit % 64);
    set
}

/// The types in the name of a type: `map[string]*shop.Order` has `string` and
/// `shop.Order`. Also the type arguments, as in `atomic.Pointer[shop.Order]`.
fn parts(mut t: &str) -> Vec<&str> {
    let whole = t;
    loop {
        let rest = ["*", "chan<- ", "<-chan ", "chan "]
            .iter()
            .find_map(|p| t.strip_prefix(p));
        t = match rest {
            Some(rest) => rest,
            None if t.starts_with('[') => t.split_once(']').map_or("", |(_, t)| t),
            None => break,
        };
    }
    let mut out: Vec<&str> = (t != whole).then_some(t).into_iter().collect();
    let is_name = !["func(", "struct{", "struct {", "interface{", "interface {"]
        .iter()
        .any(|p| t.starts_with(p));
    let Some((_, inside)) = t.split_once('[').filter(|_| is_name) else {
        return out;
    };
    let (mut depth, mut from) = (1, 0);
    for (i, c) in inside.char_indices() {
        depth += match c {
            '[' | '(' | '{' => 1,
            ']' | ')' | '}' => -1,
            _ => 0,
        };
        if depth == 0 || depth == 1 && c == ',' {
            let of = inside[from..i].trim();
            out.push(of);
            out.extend(parts(of));
            from = i + 1;
        }
        if depth == 0 {
            let of = &inside[from..];
            if !of.is_empty() {
                out.push(of);
                out.extend(parts(of));
            }
            break;
        }
    }
    out
}

/// Functions with as many arguments, or more, count as one kind.
const MANY: usize = 15;

/// The functions that each function calls or makes, for the question what a
/// call can write. A function value that nothing states can be each function
/// that the program uses as a value and that takes as many arguments. Behind the
/// functions of the program stands one node for each number of arguments, and
/// leads to these functions.
pub(in super::super) fn with_function_values(
    prog: &Program,
    calls: impl Fn(u32) -> Vec<u32>,
) -> Vec<Vec<u32>> {
    let functions = prog.funcs.len();
    let mut out: Vec<Vec<u32>> = (0..functions as u32).map(calls).collect();
    let mut values = vec![BTreeSet::new(); MANY + 1];
    for (func, runs) in prog.funcs.iter().zip(&mut out) {
        let nodes = &func.flow.nodes;
        let literal = |n: &&crate::proto::Node| n.kind() == NodeKind::NodeFuncRef;
        for g in (nodes.iter().filter(literal)).filter_map(|n| prog.func_by_iid(&n.func)) {
            let takes = prog.funcs[g as usize].ndecl as usize;
            values[takes.min(MANY)].insert(g);
        }
        for (s, info) in func.flow.sites.iter().zip(&func.sites) {
            let unknown = s.dispatch() == Dispatch::FuncValue
                && !(info.closed || info.stated)
                && nodes[s.func_value as usize].kind() != NodeKind::NodeFuncRef;
            runs.extend(unknown.then_some((functions + s.args.len().min(MANY)) as u32));
        }
    }
    out.extend(values.into_iter().map(|v| v.into_iter().collect()));
    out
}

/// The types of the language that have a name.
const LANGUAGE: &[&str] = &[
    "any",
    "bool",
    "byte",
    "comparable",
    "complex128",
    "complex64",
    "error",
    "float32",
    "float64",
    "int",
    "int16",
    "int32",
    "int64",
    "int8",
    "rune",
    "string",
    "uint",
    "uint16",
    "uint32",
    "uint64",
    "uint8",
    "uintptr",
];

/// Is it the name of a type parameter? Each other type has a package. The empty
/// name stands for a type that is not known.
fn is_parameter(t: &str) -> bool {
    t.chars().all(|c| c.is_alphanumeric() || c == '_') && !LANGUAGE.contains(&t)
}

fn is_interface(c: TypeClass) -> bool {
    use TypeClass::*;
    matches!(c, TypeInterface | TypeError | TypeContext)
}

/// A pointer to a value that is no struct, a list or a map.
fn is_loose_class(c: TypeClass) -> bool {
    use TypeClass::*;
    matches!(c, TypePointer | TypeCollection | TypeMap)
}

/// The objects of one function: which ones it made, and what is in them.
pub(super) struct Objects<'p> {
    func: &'p Func,
    node: Vec<u32>,
    members: BTreeMap<u32, Vec<u32>>,
    /// The steps that give the object its value, or put something into it.
    into: BTreeMap<u32, Vec<u32>>,
    /// The calls that give the object.
    made_by: BTreeMap<u32, Vec<u32>>,
    /// The nodes that a call or a load gives a value.
    given: BTreeSet<u32>,
    /// The nodes with a new object from a call.
    new: BTreeSet<u32>,
    /// How many calls get the object.
    calls: BTreeMap<u32, u32>,
}

impl<'p> Objects<'p> {
    pub(super) fn of(prog: &'p Program, cat: &Catalog, fid: u32, renewed: &[Renewed]) -> Self {
        let func = &prog.funcs[fid as usize];
        let flow = &func.flow;
        let node = one_node(func);
        let mut members: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (n, i) in node.iter().zip(0..) {
            members.entry(*n).or_default().push(i);
        }
        let mut into: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (st, i) in flow.steps.iter().zip(0..) {
            into.entry(node[st.to as usize]).or_default().push(i);
        }
        let mut given = BTreeSet::new();
        let mut made_by: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
        for (s, si) in flow.sites.iter().zip(0..) {
            for r in &s.results {
                given.insert(*r);
                made_by.entry(node[*r as usize]).or_default().push(si);
            }
        }
        given.extend(
            flow.steps
                .iter()
                .filter(|st| st.op() == Op::Load)
                .map(|st| st.to),
        );
        let mut calls: BTreeMap<u32, u32> = BTreeMap::new();
        for s in &flow.sites {
            let of: BTreeSet<u32> = s.args.iter().map(|a| node[*a as usize]).collect();
            of.into_iter()
                .for_each(|n| *calls.entry(n).or_default() += 1);
        }
        let new = new_objects(prog, cat, fid, renewed).into_keys().collect();
        Objects {
            func,
            node,
            members,
            into,
            made_by,
            given,
            new,
            calls,
        }
    }

    /// Does the node get an object that the function did not make? With `own`
    /// also an object that a call made for it.
    fn is_given(&self, n: u32, own: bool) -> bool {
        match self.func.flow.nodes[n as usize].kind() {
            NodeKind::NodeParam | NodeKind::NodeReceiver | NodeKind::NodeGlobal => true,
            NodeKind::NodeConst | NodeKind::NodeFuncRef => false,
            _ => self.given.contains(&n) && (own || !self.new.contains(&n)),
        }
    }

    /// Does more than one call get the object? Then it can hold what another
    /// call put into it.
    fn is_shared(&self, at: u32) -> bool {
        self.calls.get(&at).is_some_and(|n| *n > 1)
    }
}

#[cfg(test)]
mod tests {
    use super::{is_parameter, parts};

    #[test]
    fn the_name_of_a_type_says_what_it_holds() {
        assert!(parts("shop.Order").is_empty());
        assert!(parts("func(shop.Order) error").is_empty());
        for t in [
            "[]*shop.Order",
            "[4]shop.Order",
            "<-chan shop.Order",
            "sync/atomic.Pointer[shop.Order]",
        ] {
            assert_eq!(parts(t), ["shop.Order"], "{t}");
        }
        assert_eq!(
            parts("map[string]*shop.Order"),
            ["string", "*shop.Order", "shop.Order"]
        );
        assert_eq!(
            parts("shop.Pair[string,map[int]shop.Order]"),
            ["string", "map[int]shop.Order", "int", "shop.Order"]
        );
    }

    #[test]
    fn a_type_parameter_has_no_package() {
        assert!(is_parameter("T") && is_parameter(""));
        assert!(!is_parameter("string") && !is_parameter("shop.Order"));
    }
}
