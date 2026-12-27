//! Ports: the places a row starts and ends.

use super::content::Path;
use std::fmt;

/// One step into a function value that a callee receives.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub enum Cont {
    /// The callee passes data as parameter `k` to the function value.
    Parameter(u32),
    /// The first result of calling the function value.
    ReturnValue,
    /// Result `j` of calling the function value, for `j` over 0.
    ResultAt(u32),
}

impl Cont {
    /// Result `j` of the call.
    pub fn result(j: u32) -> Cont {
        match j {
            0 => Cont::ReturnValue,
            j => Cont::ResultAt(j),
        }
    }

    pub fn is_result(self) -> bool {
        matches!(self, Cont::ReturnValue | Cont::ResultAt(_))
    }
}

/// The deepest chain of continuations: `Param(i).Parameter(k).ReturnValue`.
pub const MAX_CONT_DEPTH: usize = 2;

/// Where a called function value sits: a parameter or the receiver of the
/// function whose row holds the open call.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub enum Base {
    Param(u32),
    Receiver,
}

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub enum Port {
    Param(u32),
    Receiver,
    Return(u32),
    /// The object behind parameter `i` after the call.
    ArgOut(u32),
    /// The receiver object after the call.
    ReceiverOut,
    Global(u32),
    /// A catalog source: rule and (global) site.
    Src(u32, u32),
    /// A parameter that the frontend declares as untrusted input of an
    /// endpoint: function and parameter index.
    Endpoint(u32, u32, u32),
    /// A catalog sink: rule, (global) site and argument position.
    Sink(u32, u32, u32),
    /// One row per sink class: the class (index into the catalog class
    /// names). A summary exports one row per (input port, input path, class)
    /// instead of one row per sink site; the members live in the frame.
    SinkClass(u32),
    /// An open call: the function value at `base` under `path`, followed by
    /// up to `MAX_CONT_DEPTH` continuations of the call of that value. The
    /// empty path is the value that the base port holds directly.
    Fn(Base, Path, [Option<Cont>; MAX_CONT_DEPTH]),
    /// "This value is function `g`."
    FuncRef(u32),
    /// A node of the function that is being solved. Never in a summary.
    Node(u32),
}

impl Port {
    /// The input port of a callee for the value at call position `a`
    /// (the receiver, when there is one, is position 0).
    pub fn at_position(has_receiver: bool, a: u32) -> Port {
        match (has_receiver, a) {
            (true, 0) => Port::Receiver,
            (true, _) => Port::Param(a - 1),
            (false, _) => Port::Param(a),
        }
    }

    /// The port of the object behind the value at call position `a` after
    /// the call.
    pub fn out_at_position(has_receiver: bool, a: u32) -> Port {
        match (has_receiver, a) {
            (true, 0) => Port::ReceiverOut,
            (true, _) => Port::ArgOut(a - 1),
            (false, _) => Port::ArgOut(a),
        }
    }

    pub fn fn_param(i: u32, c: &[Cont]) -> Port {
        assert!(c.len() <= MAX_CONT_DEPTH);
        let mut a = [None; MAX_CONT_DEPTH];
        for (k, x) in c.iter().enumerate() {
            a[k] = Some(*x);
        }
        Port::Fn(Base::Param(i), Path::EMPTY, a)
    }

    /// A parameter or the result of the function value under `path` at call
    /// position `n`.
    pub fn call_at_position(has_receiver: bool, n: u32, path: Path, c: Cont) -> Port {
        let base = match (has_receiver, n) {
            (true, 0) => Base::Receiver,
            (true, n) => Base::Param(n - 1),
            (false, n) => Base::Param(n),
        };
        Port::fn_at(base, path, &[c])
    }

    /// The open-call port of the value at `base` under `path`.
    pub fn fn_at(base: Base, path: Path, c: &[Cont]) -> Port {
        assert!(c.len() <= MAX_CONT_DEPTH);
        let mut a = [None; MAX_CONT_DEPTH];
        for (k, x) in c.iter().enumerate() {
            a[k] = Some(*x);
        }
        Port::Fn(base, path, a)
    }

    /// The port one continuation deeper, or `None` at the depth limit.
    pub fn fn_extend(&self, c: Cont) -> Option<Port> {
        match self {
            Port::Param(i) => Some(Port::fn_param(*i, &[c])),
            Port::Fn(b, p, a) => {
                let n = a.iter().filter(|x| x.is_some()).count();
                if n >= MAX_CONT_DEPTH {
                    return None;
                }
                let mut v: Vec<Cont> = a.iter().flatten().copied().collect();
                v.push(c);
                Some(Port::fn_at(*b, *p, &v))
            }
            _ => None,
        }
    }
}

impl fmt::Debug for Port {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Port::Param(i) => write!(f, "Param({i})"),
            Port::Receiver => write!(f, "Receiver"),
            Port::Return(j) => write!(f, "Return({j})"),
            Port::ArgOut(i) => write!(f, "ArgOut({i})"),
            Port::ReceiverOut => write!(f, "ReceiverOut"),
            Port::Global(s) => write!(f, "Global({s})"),
            Port::Src(r, s) => write!(f, "Src({r}@{s})"),
            Port::Endpoint(r, g, p) => write!(f, "Endpoint({r}.{g}.{p})"),
            Port::Sink(r, s, a) => write!(f, "Sink({r}@{s}#{a})"),
            Port::SinkClass(c) => write!(f, "SinkClass({c})"),
            Port::Fn(b, p, a) => {
                match b {
                    Base::Param(i) => write!(f, "Param({i})")?,
                    Base::Receiver => write!(f, "Receiver")?,
                }
                if !p.is_itself() {
                    write!(f, ".")?;
                    p.fmt(f)?;
                }
                if !p.is_itself() {
                    write!(f, ".Call")?;
                }
                for c in a.iter().flatten() {
                    match c {
                        Cont::Parameter(k) => write!(f, ".Parameter({k})")?,
                        Cont::ReturnValue => write!(f, ".ReturnValue")?,
                        Cont::ResultAt(j) => write!(f, ".ReturnValue[{j}]")?,
                    }
                }
                Ok(())
            }
            Port::FuncRef(g) => write!(f, "FuncRef({g})"),
            Port::Node(n) => write!(f, "n{n}"),
        }
    }
}
