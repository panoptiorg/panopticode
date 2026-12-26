//! The struct that a pointer leads to: the parts below a pointer are fields
//! of this struct and of no other one.

use crate::algebra::{ContentKind, Path};
use crate::ir::Program;
use crate::proto::{FlowFunction, Node, NodeKind, Op, Step, TypeClass};
use std::collections::{BTreeSet, HashMap};

#[derive(Default)]
pub(crate) struct Structs {
    /// For each type the one that stands for it: without its type arguments,
    /// and the same for two structs with a conversion between their pointers,
    /// because `(*B)(a)` is the object of `a`.
    plain: Vec<u32>,
    /// The types that have fields.
    with_fields: BTreeSet<u32>,
    /// The types of the packages that have code in the program.
    own: BTreeSet<u32>,
    /// The types on both sides of an unsafe pointer: an object of such a type
    /// can have the parts of each other one, so its type says nothing.
    open: BTreeSet<u32>,
}

impl Structs {
    pub(crate) fn new(prog: &Program) -> Self {
        let mut ids: HashMap<&str, u32> = HashMap::new();
        let plain: Vec<u32> = prog
            .types
            .iter()
            .zip(0..)
            .map(|(t, i)| *ids.entry(without_arguments(t)).or_insert(i))
            .collect();
        let owners = prog
            .fields
            .iter()
            .filter(|f| f.owner != 0)
            .map(|f| plain[f.owner as usize]);
        let packages: BTreeSet<&str> = prog
            .funcs
            .iter()
            .filter(|f| f.has_body())
            .filter_map(|f| package_of(&f.name))
            .collect();
        let is_own =
            |t: &&u32| package_of(&prog.types[**t as usize]).is_some_and(|p| packages.contains(p));
        let own = plain.iter().filter(is_own).copied().collect();
        let mut out = Structs {
            with_fields: owners.collect(),
            own,
            open: BTreeSet::new(),
            plain,
        };
        out.join_converted(prog);
        out
    }

    /// Joins the structs whose pointers a step converts into each other, and
    /// notes the types that an unsafe pointer brings together. The conversion
    /// of a value is a new object, and its fields are copied one by one.
    fn join_converted(&mut self, prog: &Program) {
        let mut first: Vec<u32> = (0..prog.types.len() as u32).collect();
        fn find(first: &[u32], mut t: u32) -> u32 {
            while first[t as usize] != t {
                t = first[t as usize];
            }
            t
        }
        let known: HashMap<&str, u32> = prog
            .types
            .iter()
            .zip(&self.plain)
            .map(|(t, i)| (without_arguments(t), *i))
            .collect();
        let unsafe_pointer = prog.types.iter().position(|t| t == "unsafe.Pointer");
        let is_unsafe = |n: &Node| Some(n.r#type as usize) == unsafe_pointer;
        let mut open: BTreeSet<u32> = BTreeSet::new();
        for flow in prog.funcs.iter().filter(|f| f.has_body()).map(|f| &f.flow) {
            for st in &flow.steps {
                let (from, to) = (&flow.nodes[st.from as usize], &flow.nodes[st.to as usize]);
                if st.op() == Op::Copy
                    && from.r#type != to.r#type
                    && is_pointer(from)
                    && is_pointer(to)
                {
                    let [a, b] = [from, to].map(|n| find(&first, self.plain[n.r#type as usize]));
                    first[a.max(b) as usize] = a.min(b);
                }
                if is_unsafe(from) != is_unsafe(to) {
                    let names = [from, to].map(|n| prog.types[n.r#type as usize].as_str());
                    let named = names
                        .into_iter()
                        .flat_map(|t| t.split(|c| "*[](){},; ".contains(c)));
                    open.extend(named.filter_map(|name| known.get(name)));
                }
            }
        }
        let one = |t: &u32| find(&first, *t);
        for t in &mut self.plain {
            *t = one(t);
        }
        for types in [&mut self.own, &mut self.with_fields] {
            *types = types.iter().map(one).collect();
        }
        self.open = open.iter().map(one).collect();
    }

    /// For each node of the function that can hold an object of any type: the
    /// struct of the object, when each copy into the node brings the same one.
    /// For each other node: its own struct.
    pub(crate) fn inside(&self, flow: &FlowFunction) -> Vec<Inside> {
        let of_any = |n: &Node| {
            use TypeClass::*;
            matches!(
                n.type_class(),
                TypeInterface | TypeError | TypeContext | TypeOpaque
            )
        };
        let mut inside: Vec<Inside> = flow
            .nodes
            .iter()
            .map(|n| match self.of(n) {
                Some(object) => Inside::Struct(object),
                None if of_any(n) => Inside::Nothing,
                None => Inside::NoObject,
            })
            .collect();
        let mut copies: Vec<(u32, u32)> = Vec::new();
        let mut copied = vec![false; inside.len()];
        // a store writes a part of an object that is there already
        let gives = |st: &&Step| st.op() != Op::Store && of_any(&flow.nodes[st.to as usize]);
        for st in flow.steps.iter().filter(gives) {
            copied[st.to as usize] = true;
            match st.op() {
                Op::Copy => copies.push((st.from, st.to)),
                _ => inside[st.to as usize] = Inside::Any,
            }
        }
        for (i, n) in flow.nodes.iter().enumerate() {
            if inside[i] == Inside::Nothing && !copied[i] && n.kind() != NodeKind::NodeConst {
                inside[i] = Inside::Any;
            }
        }
        loop {
            let mut changed = false;
            for &(from, to) in &copies {
                let new = inside[to as usize].join(inside[from as usize]);
                changed |= std::mem::replace(&mut inside[to as usize], new) != new;
            }
            if !changed {
                return inside;
            }
        }
    }

    /// The struct at the end of the pointers of the node. A value that is no
    /// pointer tells nothing: in a language without pointers an object also
    /// has the fields of the types that it extends.
    pub(crate) fn behind(&self, node: &Node) -> Option<u32> {
        let object = *self.plain.get(node.r#type as usize)?;
        let is_struct = self.with_fields.contains(&object) && !self.open.contains(&object);
        (is_pointer(node) && is_struct).then_some(object)
    }

    /// Has the program the code of the package of this type? Then a part of
    /// another struct is not in it. An object of a library can hold it in a
    /// place that the program does not know.
    pub(crate) fn is_own(&self, object: u32) -> bool {
        self.own.contains(&object)
    }

    /// The struct that the node holds or leads to, in a language where the type
    /// of a variable is the type of its object.
    pub(crate) fn of(&self, node: &Node) -> Option<u32> {
        let value = node.type_class() == TypeClass::TypeStruct && node.r#type != 0;
        let object = value
            .then(|| self.plain.get(node.r#type as usize).copied())
            .flatten();
        object
            .filter(|t| !self.open.contains(t))
            .or_else(|| self.behind(node))
    }

    /// Does the path go to a field of another struct, or to a variable that a
    /// function captured?
    pub(crate) fn is_other(&self, prog: &Program, object: u32, path: &Path) -> bool {
        let first = path.items().iter().find(|c| c.kind() != ContentKind::Deref);
        first.is_some_and(|c| match c.kind() {
            ContentKind::Field => {
                let owner = prog.fields[c.payload() as usize].owner;
                owner != 0 && self.plain[owner as usize] != object
            }
            ContentKind::Capture => true,
            _ => false,
        })
    }
}

/// What a node can hold.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub(crate) enum Inside {
    /// Nothing comes to the node (a nil).
    Nothing,
    /// A value that is no struct and no pointer to one.
    NoObject,
    Struct(u32),
    /// Objects of several types, or of a type that is not known.
    Any,
}

impl Inside {
    fn join(self, other: Inside) -> Inside {
        match (self, other) {
            (a, Inside::Nothing) => a,
            (Inside::Nothing, b) => b,
            (a, b) if a == b => a,
            _ => Inside::Any,
        }
    }
}

fn is_pointer(node: &Node) -> bool {
    matches!(
        node.type_class(),
        TypeClass::TypeStructPointer | TypeClass::TypePointer
    ) && node.r#type != 0
}

/// The package of a type or of a function: `a.b/c` of `a.b/c.T`, of
/// `(*a.b/c.T).M` and of `a.b/c.F[d/e.T]`.
pub(crate) fn package_of(name: &str) -> Option<&str> {
    let name = without_arguments(name.trim_start_matches(['(', '*']));
    let last = name.rfind('/').map_or(0, |i| i + 1);
    name[last..].find('.').map(|i| &name[..last + i])
}

fn without_arguments(name: &str) -> &str {
    name.split('[').next().unwrap_or(name)
}
