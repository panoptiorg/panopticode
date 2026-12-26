//! Which types lead to a function?
//!
//! A limit cuts a path, and the cut form of a fact says "somewhere below this
//! place". When a callee calls a function that comes from there, the caller has
//! to give the function. A place that holds plain data has none.
//!
//! The program tells what it can read below a place. A step that reads or
//! writes a part says that a value of one type holds a value of another type. A
//! conversion says what an interface can hold. The parts of a type that a
//! library declares are not in the facts. Only the functions of the package of
//! the type read them, so there the results of these functions count.

use crate::algebra::{ContentKind, Path};
use crate::ir::{content_of, Callee, Program};
use crate::proto::{FlowFunction, Op, Site, TypeClass};
use crate::solve::package_of;
use std::collections::{HashMap, HashSet};

/// See the module.
#[derive(Debug)]
pub struct FunctionTypes {
    /// For each type: is a value of the type a function, or can one be
    /// somewhere below it?
    types: Vec<bool>,
    /// The same for the values of each field.
    fields: Vec<bool>,
}

impl FunctionTypes {
    /// Can a function be below the place `path` of a value of the type `of`?
    /// Without a type nothing is known.
    pub fn below(&self, path: &Path, of: impl FnOnce() -> u32) -> bool {
        for c in path.items().iter().rev() {
            match c.kind() {
                ContentKind::Field => return self.fields[c.payload() as usize],
                ContentKind::Element
                | ContentKind::MapValue
                | ContentKind::MapValueAt
                | ContentKind::MapKey
                | ContentKind::Deref => {}
                _ => return true,
            }
        }
        let t = of();
        t == 0 || self.types[t as usize]
    }

    pub fn new(prog: &Program) -> Self {
        let mut found = Holders::new(prog);
        found.by_name();
        for f in prog.funcs.iter().filter(|f| f.has_body()) {
            found.by_steps(&f.flow);
            for (s, of) in f.flow.sites.iter().zip(&f.sites) {
                let has_body =
                    |c: Callee| matches!(c, Callee::Func(g) if prog.funcs[g as usize].has_body());
                for c in of
                    .candidates
                    .iter()
                    .map(|c| c.callee)
                    .filter(|c| !has_body(*c))
                {
                    found.by_library_call(&f.flow, s, prog.callee_name(c));
                }
            }
        }
        let mut types = found.of_functions();
        // of a field that has no known value nothing is known
        let mut fields = vec![true; prog.fields.len()];
        found
            .of_fields
            .iter()
            .for_each(|(f, _)| fields[*f as usize] = false);
        found
            .of_fields
            .iter()
            .for_each(|(f, t)| fields[*f as usize] |= types[*t as usize]);
        types
            .iter_mut()
            .zip(&found.is_open)
            .for_each(|(leads, is_open)| *leads |= is_open);
        FunctionTypes { types, fields }
    }
}

fn names_in(t: &str) -> impl Iterator<Item = &str> {
    t.split(|c| "*[](){},; ".contains(c))
        .filter(|name| !name.is_empty())
}

/// The types that hold values of other types.
struct Holders<'p> {
    prog: &'p Program,
    ids: HashMap<&'p str, u32>,
    class: Vec<TypeClass>,
    /// Does only the library know what is in a value of the type?
    is_hidden: Vec<bool>,
    /// The first type holds the second one.
    holds: HashSet<(u32, u32)>,
    /// The fields with the types of their values.
    of_fields: HashSet<(u32, u32)>,
    /// Is the type a parameter of a generic function (`T`), or is one in its
    /// name? Such a type can be each type. The callers of the function have a
    /// type with another name, so this one says nothing about their values.
    is_open: Vec<bool>,
}

impl<'p> Holders<'p> {
    fn new(prog: &'p Program) -> Self {
        let ids: HashMap<&str, u32> = prog
            .types
            .iter()
            .zip(0..)
            .map(|(t, i)| (t.as_str(), i))
            .collect();
        let mut class = vec![TypeClass::TypeOpaque; prog.types.len()];
        for n in prog.funcs.iter().flat_map(|f| &f.flow.nodes) {
            class[n.r#type as usize] = n.type_class();
        }
        let with_fields: HashSet<&str> = prog
            .fields
            .iter()
            .map(|f| prog.types[f.owner as usize].as_str())
            .collect();
        let is_hidden = |(t, c): (&String, &TypeClass)| match c {
            TypeClass::TypeInterface | TypeClass::TypeContext => true,
            TypeClass::TypeStruct | TypeClass::TypeStructPointer => {
                !with_fields.contains(t.trim_start_matches('*'))
            }
            _ => false,
        };
        let is_hidden = prog.types.iter().zip(&class).map(is_hidden).collect();
        // A declared type has its package in the name. The names in a struct
        // or in a function are fields and arguments.
        let is_parameter =
            |t: &str| !t.contains('.') && t.starts_with(|c: char| c.is_ascii_uppercase());
        let has_names = |t: &str| {
            ["struct{", "interface{", "func("]
                .iter()
                .any(|x| t.contains(x))
        };
        let is_open = |t: &String| t.is_empty() || !has_names(t) && names_in(t).any(is_parameter);
        let is_open = prog.types.iter().map(is_open).collect();
        Holders {
            prog,
            ids,
            class,
            is_hidden,
            holds: HashSet::new(),
            of_fields: HashSet::new(),
            is_open,
        }
    }

    /// A text, a number or an error holds no function.
    fn is_data(&self, t: u32) -> bool {
        use TypeClass::*;
        matches!(
            self.class[t as usize],
            TypeString | TypeBytes | TypeNumber | TypeBool | TypeError
        )
    }

    fn is_interface(&self, t: u32) -> bool {
        matches!(
            self.class[t as usize],
            TypeClass::TypeInterface | TypeClass::TypeContext
        )
    }

    fn add(&mut self, outer: u32, inner: u32) {
        if outer != inner
            && !self.is_data(outer)
            && !self.is_data(inner)
            && !self.is_open[inner as usize]
        {
            self.holds.insert((outer, inner));
        }
    }

    /// A pointer, a list or a map holds the types in its name. A generic type
    /// can hold its arguments.
    fn by_name(&mut self) {
        for t in 0..self.prog.types.len() as u32 {
            self.add_names(t, t);
        }
    }

    /// The first type holds the types in the name of the second one.
    fn add_names(&mut self, outer: u32, of: u32) {
        let prog = self.prog;
        for name in names_in(&prog.types[of as usize]) {
            if let Some(t) = self.ids.get(name).copied() {
                self.add(outer, t);
            }
        }
    }

    fn by_steps(&mut self, flow: &FlowFunction) {
        for st in &flow.steps {
            let [from, to] = [st.from, st.to].map(|n| flow.nodes[n as usize].r#type);
            let (outer, inner) = if st.op() == Op::Store {
                (to, from)
            } else {
                (from, to)
            };
            match st.content.as_ref().map(content_of) {
                Some(c) if c.kind() == ContentKind::Field => {
                    if !self.is_open[inner as usize] {
                        self.of_fields.insert((c.payload(), inner));
                    }
                    self.add(self.prog.fields[c.payload() as usize].owner, inner);
                }
                Some(_) => self.add(outer, inner),
                // A conversion: the interface holds the value. Two other types
                // have the same parts.
                None if st.op() == Op::Copy => {
                    let [is_from, is_to] = [from, to].map(|t| self.is_interface(t));
                    if is_to || !is_from {
                        self.add(to, from);
                    }
                    if is_from || !is_to {
                        self.add(from, to);
                    }
                }
                None => {}
            }
        }
    }

    /// The function `callee` of a library reads the types of its package: for a
    /// result, and for the parameters of a callback.
    fn by_library_call(&mut self, flow: &FlowFunction, s: &Site, callee: &str) {
        let [args, results] =
            [&s.args, &s.results].map(|ns| ns.iter().map(|n| flow.nodes[*n as usize].r#type));
        let (args, results): (Vec<u32>, Vec<u32>) = (args.collect(), results.collect());
        let own = |a: &&u32| {
            let t = &self.prog.types[**a as usize];
            self.is_hidden[**a as usize]
                && package_of(t).is_some_and(|p| Some(p) == package_of(callee))
        };
        for a in args.iter().filter(own).copied().collect::<Vec<_>>() {
            results.iter().for_each(|r| self.add(a, *r));
            for b in &args {
                if self.class[*b as usize] == TypeClass::TypeFunction {
                    self.add_names(a, *b);
                }
            }
        }
    }

    /// The types that are a function, or that lead to one.
    fn of_functions(&self) -> Vec<bool> {
        let mut holders: HashMap<u32, Vec<u32>> = HashMap::new();
        for (outer, inner) in &self.holds {
            holders.entry(*inner).or_default().push(*outer);
        }
        let types = self.prog.types.iter().zip(&self.class);
        let mut out: Vec<bool> = types
            .map(|(t, c)| *c == TypeClass::TypeFunction || t.contains("func("))
            .collect();
        let mut work: Vec<u32> = (0..out.len() as u32).filter(|t| out[*t as usize]).collect();
        while let Some(t) = work.pop() {
            for outer in holders.get(&t).into_iter().flatten() {
                if !std::mem::replace(&mut out[*outer as usize], true) {
                    work.push(*outer);
                }
            }
        }
        out
    }
}
