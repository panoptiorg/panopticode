//! A place of its own for each captured variable.
//!
//! A closure holds its captured variables at the places cap0, cap1, and so
//! on. A list or a field can hold the closures of several functions:
//!
//! ```go
//! newClient(withName(name), withLevel("info"))
//! ```
//!
//! The call of the second closure then reads cap0 of the list, and at cap0
//! there is also the name, from the first closure. [`number`] counts the
//! captured variables of the whole program, so that the call of a closure
//! reads only what the closures of the same function hold.

use std::collections::HashMap;

use crate::algebra::Content;
use crate::ir::{Func, Program};
use crate::proto::content::C;
use crate::proto::{NodeKind, Op};

/// The numbers of the captured variables of a program.
#[derive(Clone, Debug, Default)]
pub struct Captures {
    /// The number of the first captured variable of each function, and then
    /// the number of all captured variables. Empty: the variables of each
    /// function count from 0.
    first: Vec<u32>,
    /// For each function: how many functions before it have the same name.
    twins: Vec<u32>,
}

impl Captures {
    pub fn on(&self) -> bool {
        !self.first.is_empty()
    }

    /// The place of the captured variable `k` in a closure of the function `g`.
    pub fn place(&self, g: u32, k: u32) -> Content {
        Content::capture(self.first.get(g as usize).map_or(k, |n| n + k))
    }

    /// The function that captures the variable at the place `c`, and the index
    /// of the variable there. No function: the variables count from 0, or the
    /// function has no body here.
    pub fn variable(&self, c: Content) -> (Option<u32>, u32) {
        let n = c.payload();
        let Some(all) = self.first.last() else {
            return (None, n);
        };
        if n >= *all {
            return (None, n - all);
        }
        let g = self.first.partition_point(|x| *x <= n) - 1;
        (Some(g as u32), n - self.first[g])
    }

    /// The place `c` in the text of a route: `cap0`, or `cap0@name` with the
    /// name of the function. A later function with the same name (a copy)
    /// states which one it is: `cap0~1@name`.
    pub fn token(&self, prog: &Program, c: Content, name: impl Fn(&str) -> String) -> String {
        match self.variable(c) {
            (None, k) => format!("cap{k}"),
            (Some(g), k) => {
                let name = name(&prog.funcs[g as usize].name);
                match self.twins[g as usize] {
                    0 => format!("cap{k}@{name}"),
                    n => format!("cap{k}~{n}@{name}"),
                }
            }
        }
    }

    /// The place that a [`token`](Self::token) without its `cap` states.
    pub fn parse(&self, prog: &Program, s: &str) -> Option<Content> {
        let Some((at, name)) = s.split_once('@') else {
            let k: u32 = s.parse().ok()?;
            return Some(Content::capture(
                self.first.last().copied().unwrap_or(0) + k,
            ));
        };
        let (k, n) = at.split_once('~').unwrap_or((at, "0"));
        let (k, n): (u32, u32) = (k.parse().ok()?, n.parse().ok()?);
        let g =
            (0..self.twins.len()).find(|g| self.twins[*g] == n && prog.funcs[*g].name == name)?;
        (k < prog.funcs[g].ncap).then(|| self.place(g as u32, k))
    }
}

/// Give each captured variable of the program its own place.
pub fn number(prog: &mut Program) {
    let (mut first, mut twins, mut next) = (Vec::new(), Vec::new(), 0);
    let mut names: HashMap<&str, u32> = HashMap::new();
    for f in &prog.funcs {
        first.push(next);
        next += f.ncap;
        let n = names.entry(&f.name).or_default();
        twins.push(*n);
        *n += 1;
    }
    first.push(next);
    let index: HashMap<String, usize> = prog
        .funcs
        .iter()
        .enumerate()
        .map(|(i, f)| (f.iid.clone(), i))
        .collect();
    let sizes: Vec<u32> = prog.funcs.iter().map(|f| f.ncap).collect();
    for f in &mut prog.funcs {
        let numbers: Vec<(usize, C)> = f
            .flow
            .steps
            .iter()
            .enumerate()
            .filter(|(_, st)| st.op() == Op::Store)
            .filter_map(|(i, st)| match st.content.as_ref()?.c.as_ref()? {
                C::Capture(k) => Some((i, st.to, *k)),
                _ => None,
            })
            .map(|(i, closure, k)| {
                let place = match function_at(f, closure) {
                    // two functions at one node: the place says nothing
                    Err(()) => C::Unknown(true),
                    Ok(name) => match name.and_then(|n| index.get(n)) {
                        Some(g) if k < sizes[*g] => C::Capture(first[*g] + k),
                        Some(_) => C::Unknown(true),
                        // no body, so no call reads it
                        None => C::Capture(next + k),
                    },
                };
                (i, place)
            })
            .collect();
        for (i, place) in numbers {
            f.flow.steps[i].content = Some(crate::proto::Content { c: Some(place) });
        }
    }
    prog.captures = Captures { first, twins };
}

/// The function that the closure at the node runs: the node names it, or a
/// node with the same value does. An error: such nodes name two functions.
pub(crate) fn function_at(f: &Func, node: u32) -> Result<Option<&str>, ()> {
    let named = |n: u32| {
        let n = &f.flow.nodes[n as usize];
        (n.kind() == NodeKind::NodeFuncRef).then_some(n.func.as_str())
    };
    if let Some(name) = named(node) {
        return Ok(Some(name));
    }
    let mut same = vec![node];
    let mut next = 0;
    while let Some(n) = same.get(next).copied() {
        next += 1;
        for s in &f.flow.same {
            for (a, b) in [(s.a, s.b), (s.b, s.a)] {
                if a == n && !same.contains(&b) {
                    same.push(b);
                }
            }
        }
    }
    let mut names = same.into_iter().filter_map(named);
    let one = names.next();
    if names.any(|n| Some(n) != one) {
        return Err(());
    }
    Ok(one)
}
