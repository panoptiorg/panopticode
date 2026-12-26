//! The hops of the routes of the findings.
//!
//! The routes of many findings have long parts in common. Each different hop
//! is there once, and the hops of a derivation are made once; a route is a
//! list of pointers to them. So two hops are the same if and only if their
//! pointers are the same.

use super::{Hop, Route};
use crate::algebra::{DerivId, Fast};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

/// With more hops than this in the lists of `parts`, they go and are made again when needed.
const HOPS_KEPT: usize = 8 << 20;

/// A derivation in a function, at a depth of the frame walk.
type Part = (u32, DerivId, u32);

/// A frame member (its address: each different member is stored once), the
/// function of the frame, and the depth of the frame walk.
type Member = (usize, u32, u32);

#[derive(Default)]
pub(super) struct HopPool {
    hops: HashSet<Rc<Hop>>,
    parts: HashMap<Part, Rc<Route>, Fast>,
    in_parts: usize,
    members: HashMap<Member, Rc<Hop>, Fast>,
}

impl HopPool {
    /// The one copy of a hop.
    pub(super) fn one(&mut self, hop: Hop) -> Rc<Hop> {
        if let Some(known) = self.hops.get(&hop) {
            return Rc::clone(known);
        }
        let new = Rc::new(hop);
        self.hops.insert(Rc::clone(&new));
        new
    }

    pub(super) fn all(&mut self, hops: Vec<Hop>) -> Route {
        // not `collect`: it can keep the memory of the longer list
        let mut out = Vec::with_capacity(hops.len());
        out.extend(hops.into_iter().map(|h| self.one(h)));
        out
    }

    pub(super) fn part(&self, part: &Part) -> Option<Rc<Route>> {
        self.parts.get(part).cloned()
    }

    pub(super) fn keep_part(&mut self, part: Part, hops: Vec<Hop>) -> Rc<Route> {
        if self.in_parts > HOPS_KEPT {
            self.parts.clear();
            self.in_parts = 0;
        }
        self.in_parts += hops.len();
        let new = Rc::new(self.all(hops));
        self.parts.insert(part, Rc::clone(&new));
        new
    }

    /// The hop of a frame member.
    pub(super) fn member(&mut self, member: Member, make: impl FnOnce() -> Hop) -> Rc<Hop> {
        if let Some(known) = self.members.get(&member) {
            return Rc::clone(known);
        }
        let new = self.one(make());
        self.members.insert(member, Rc::clone(&new));
        new
    }
}

/// Numbers for hops: one for each different value of `key`.
pub(super) struct HopNumbers<K, F: Fn(&Hop) -> K> {
    key: F,
    of_key: HashMap<K, u32>,
    of_hop: HashMap<*const Hop, u32, Fast>,
}

impl<K: Eq + std::hash::Hash, F: Fn(&Hop) -> K> HopNumbers<K, F> {
    pub(super) fn new(key: F) -> Self {
        HopNumbers {
            key,
            of_key: HashMap::new(),
            of_hop: HashMap::default(),
        }
    }

    pub(super) fn of(&mut self, hop: &Rc<Hop>) -> u32 {
        let HopNumbers {
            key,
            of_key,
            of_hop,
        } = self;
        *of_hop.entry(Rc::as_ptr(hop)).or_insert_with(|| {
            let next = of_key.len() as u32;
            *of_key.entry(key(hop)).or_insert(next)
        })
    }
}
