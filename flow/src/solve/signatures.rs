//! Which functions can a call of a function value run? In a language with
//! exact function types it runs only a function that takes the arguments of
//! the call and gives its results. A value that passed a path limit, and a
//! field that holds the functions of many objects, give functions of other
//! types too: the signature takes them away.
//!
//! An open call (the function value comes from a caller) goes up with its
//! signature, and the caller that knows the value tests it there.
//!
//! A type can have more names than one, and a type parameter fits each type. So
//! the test compares the class of a value, and for a pointer to a struct the
//! last part of its name, which an alias in another package mostly keeps. A
//! part that is not known fits each other part.
//!
//! In TypeScript a call can give more or fewer arguments than the function
//! declares, and two types with different names can have the same parts. There
//! the test compares only the group of each value ([`Kind::loose`]) at the
//! places that both have.

use super::local::Structs;
use crate::algebra::{Base, Path};
use crate::ir::{Func, Language, Program};
use crate::proto::{Node, NodeKind, Site, TypeClass};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// The class of a value, and the name of the struct that a pointer leads to.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Debug)]
struct Kind {
    class: i32,
    of: Option<u32>,
}

const ANY: Kind = Kind {
    class: TypeClass::TypeOpaque as i32,
    of: None,
};

impl Kind {
    /// The value in a language that compares types by their parts: a text and
    /// a number are one group (`string | number`), an object has no name, and
    /// a caught error can be each object.
    fn loose(self) -> Kind {
        let class = match TypeClass::try_from(self.class) {
            Ok(TypeClass::TypeNumber | TypeClass::TypeBool) => TypeClass::TypeString,
            Ok(TypeClass::TypeError | TypeClass::TypeStructPointer) => TypeClass::TypeOpaque,
            Ok(other) => other,
            Err(_) => TypeClass::TypeOpaque,
        };
        Kind {
            class: class as i32,
            of: None,
        }
    }

    /// An interface can stand for a type parameter, so it says nothing.
    fn open(self) -> bool {
        self.class == ANY.class || self.class == TypeClass::TypeInterface as i32
    }

    fn fits(self, other: Kind) -> bool {
        let same_struct = self.of.is_none() || other.of.is_none() || self.of == other.of;
        self.open() || other.open() || (self.class == other.class && same_struct)
    }

    fn join(self, other: Kind) -> Kind {
        match self.class == other.class {
            true => Kind {
                of: self.of.filter(|_| self.of == other.of),
                ..self
            },
            false => ANY,
        }
    }
}

/// What a function takes and gives. No results are stated when the function
/// never returns. One more result than the type says is the value of a panic.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Debug)]
pub(super) struct Signature {
    takes: Vec<Kind>,
    gives: Vec<Kind>,
}

impl Signature {
    /// Do the arguments and the first result that both have fit? `by_shape`:
    /// the language compares types by their parts.
    fn fits_what_both_have(&self, call: &Signature, by_shape: bool) -> bool {
        let fits = |(a, b): (&Kind, &Kind)| match by_shape {
            true => a.loose().fits(b.loose()),
            false => a.fits(*b),
        };
        self.takes.iter().zip(&call.takes).all(fits)
            && self.gives.iter().zip(&call.gives).take(1).all(fits)
    }

    fn fits(&self, call: &Signature) -> bool {
        let both = |a: &[Kind], b: &[Kind]| a.iter().zip(b).all(|(a, b)| a.fits(*b));
        let rest = |a: &[Kind], b: &[Kind]| a.iter().skip(b.len()).all(|k| k.open());
        let gives = |a: &[Kind], b: &[Kind]| both(a, b) && rest(a, b) && rest(b, a);
        self.takes.len() == call.takes.len()
            && both(&self.takes, &call.takes)
            && (self.gives.is_empty() || gives(&self.gives, &call.gives))
    }

    /// The signature of two calls of one value. Calls with another number of
    /// arguments say nothing.
    fn join(&self, other: &Signature) -> Option<Signature> {
        let at = |of: &[Kind], i: usize| of.get(i).copied().unwrap_or(ANY);
        let all = |a: &[Kind], b: &[Kind]| {
            (0..a.len().max(b.len()))
                .map(|i| at(a, i).join(at(b, i)))
                .collect()
        };
        let same = self.takes.len() == other.takes.len();
        same.then(|| Signature {
            takes: all(&self.takes, &other.takes),
            gives: all(&self.gives, &other.gives),
        })
    }
}

/// The signature of a call, when it is known.
pub(super) type Call = Option<Arc<Signature>>;

/// One value is called with both signatures.
pub(super) fn join(a: Call, b: Call) -> Call {
    match (a, b) {
        (Some(a), Some(b)) if a == b => Some(a),
        (Some(a), Some(b)) => a.join(&b).map(Arc::new),
        _ => None,
    }
}

/// The open calls of a function, by the place of the called value.
pub(super) type OpenSignatures = BTreeMap<(Base, Path), Call>;

/// The signature of the open call at a place.
pub(super) fn open_call(all: &OpenSignatures, at: (Base, Path)) -> Call {
    all.get(&at)?.clone()
}

/// One more call of the value at a place.
pub(super) fn note(all: &mut OpenSignatures, at: (Base, Path), call: Call) {
    let new = match all.remove(&at) {
        Some(old) => join(old, call),
        None => call,
    };
    all.insert(at, new);
}

#[derive(Default)]
pub(super) struct Signatures {
    /// For each type, a number of the last part of its name.
    last: Vec<u32>,
    /// The signature of each function that has a body.
    own: Vec<Option<Signature>>,
    languages: Vec<Language>,
}

impl Signatures {
    pub(super) fn new(prog: &Program, structs: &Structs) -> Signatures {
        let mut ids: HashMap<&str, u32> = HashMap::new();
        let last = |t| -> &str { str::rsplit(t, ['.', '/']).next().unwrap_or(t) };
        let last = prog
            .types
            .iter()
            .zip(0..)
            .map(|(t, i)| *ids.entry(last(t.as_str())).or_insert(i))
            .collect();
        let mut out = Signatures {
            last,
            own: Vec::new(),
            languages: prog.funcs.iter().map(|f| f.language).collect(),
        };
        let own = |f: &Func| f.has_body().then(|| out.of_function(f, structs));
        out.own = prog.funcs.iter().map(own).collect();
        out
    }

    fn kind(&self, node: &Node, structs: &Structs) -> Kind {
        Kind {
            class: node.type_class,
            of: structs.behind(node).map(|t| self.last[t as usize]),
        }
    }

    fn of_function(&self, f: &Func, structs: &Structs) -> Signature {
        let mut out = Signature {
            takes: vec![ANY; f.ndecl as usize],
            gives: Vec::new(),
        };
        for n in &f.flow.nodes {
            let i = n.index as usize;
            match n.kind() {
                NodeKind::NodeParam if i < out.takes.len() => out.takes[i] = self.kind(n, structs),
                NodeKind::NodeReturn => {
                    out.gives.resize(out.gives.len().max(i + 1), ANY);
                    out.gives[i] = self.kind(n, structs);
                }
                _ => {}
            }
        }
        out
    }

    /// The signature of a call of the function `f`.
    pub(super) fn of_call(&self, f: &Func, site: &Site, structs: &Structs) -> Call {
        let kind = |n: &u32| {
            f.flow
                .nodes
                .get(*n as usize)
                .map_or(ANY, |n| self.kind(n, structs))
        };
        let kinds = |nodes: &[u32]| nodes.iter().map(kind).collect();
        Some(Arc::new(Signature {
            takes: kinds(&site.args),
            gives: kinds(&site.results),
        }))
    }

    /// Can the call run the function `g`?
    pub(super) fn fits(&self, g: u32, call: &Call) -> bool {
        match (self.own.get(g as usize), call) {
            (Some(Some(own)), Some(call)) => {
                let language = self.languages[g as usize];
                match language.free_arguments {
                    true => own.fits_what_both_have(call, language.types_by_shape),
                    false => own.fits(call),
                }
            }
            _ => true,
        }
    }
}
