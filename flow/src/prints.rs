//! What a printing function shows of an object (`[[prints]]` of the catalog).
//!
//! `fmt.Sprint(err)` does not print the fields of `err`. It prints the text
//! that the own method `Error` of its type gives. So a type can hide what it
//! holds: `func (Secret) String() string { return "***" }`.
//!
//! A row of a printing function reads its argument and all that is below it.
//! This step tells the row which fields it does not show: a field that no own
//! print method of its type reads. All print methods of the type count, not
//! only the one that the printer asks for first: an object of a library that
//! holds the value can call another one (`errors.Join` always calls `Error`).
//! The step looks at the first field on the way down from the argument, behind
//! lists and maps, because a printer cannot call the method of a value in a
//! field that is not exported. A printer that never shows such a field (JSON)
//! is `deep`: it looks further down, until it meets a type with an own method.
//! What this method reads, it prints in its own way. A printer can also ask only
//! the values that it gets (`lists`): `slog.Info("m", "all", users)` prints the
//! fields of each user, also when a user has a method `LogValue`.
//!
//! The step takes a field away only when it knows the whole answer. A type
//! shows all of its fields when
//!   1. its method gives the whole object to code that is not known, to a
//!      goroutine, to a global variable or to another object, or its method
//!      reads a global variable that changes while the program runs;
//!   2. all its methods need a pointer, and the program prints a plain value of
//!      the type, or the value is in a field of another one: the printer can
//!      find no method there;
//!   3. the program converts it to another type, which has other methods;
//!   4. a part of it, which is not in the program, can bring one more method.
//! A field that the method of a list type reads is always shown.

use crate::algebra::{Content, ContentKind, Elements, Printer};
use crate::catalog::{Catalog, Place, Prints, RuleKind, Slot};
use crate::ir::{content_of, Callee, Func, NodeId, Program};
use crate::proto::{DeriveHow, NodeKind, Op, SiteKind, Step, TypeClass};
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::rc::Rc;

/// How many functions below a print method are looked at.
const CALLEES: usize = 300;

/// What a method can show of its receiver.
#[derive(Clone, Debug, Default, Eq, PartialEq)]
struct Reads {
    /// The fields of the type of the receiver that it reads. For a list or a
    /// map: the first fields of the elements.
    fields: BTreeSet<u32>,
    /// It can show all of the receiver.
    all: bool,
}

/// A print method of a type.
#[derive(Copy, Clone, Debug)]
struct Method {
    func: u32,
    /// The method needs a pointer.
    pointer: bool,
    /// Has the function a result at all?
    returns: bool,
}

/// The parameters and the results of a method: `Error() string`,
/// `Format(fmt.State, rune)`.
type Signature<'t> = (Vec<&'t str>, Vec<&'t str>);

/// A method as the catalog writes it. A name alone stands for each method of
/// this name.
fn wanted(text: &str) -> (&str, Option<Signature<'_>>) {
    let Some((name, rest)) = text.split_once('(') else {
        return (text, None);
    };
    let (params, results) = rest.split_once(')').unwrap_or((rest, ""));
    fn types(s: &str) -> Vec<&str> {
        let all = s.trim().trim_matches(['(', ')']);
        all.split(',')
            .map(str::trim)
            .filter(|t| !t.is_empty())
            .collect()
    }
    (name, Some((types(params), types(results))))
}

/// Is the type `t` of the program the type `w` of the catalog? An empty text:
/// the frontend does not know the type. The catalog can leave out the package.
fn is_type(t: &str, w: &str) -> bool {
    fn plain(t: &str) -> &str {
        match t {
            "uint8" => "byte",
            "int32" => "rune",
            "interface {}" | "interface{}" => "any",
            t => t,
        }
    }
    let list = |t: &str| t.strip_prefix("[]").map(|t| plain(t).to_string());
    let of_package = t.rsplit('/').next().unwrap_or(t);
    t.is_empty()
        || plain(t) == plain(w)
        || of_package == w
        || !w.contains('.') && of_package.split_once('.').is_some_and(|(_, n)| n == w)
        || list(t).is_some_and(|t| Some(t) == list(w))
}

/// The name of a type without its package, its pointer and its arguments.
fn base(t: &str) -> &str {
    let t = t.trim_start_matches('*').split('[').next().unwrap_or(t);
    t.rsplit(['.', '/']).next().unwrap_or(t)
}

/// The package of a type or of a function: `(*a.b/c.T).M` -> `a.b/c`.
fn package(name: &str) -> &str {
    let name = name
        .trim_start_matches(['(', '*'])
        .split('[')
        .next()
        .unwrap_or(name);
    let start = name.rfind('/').map_or(0, |i| i + 1);
    name[start..].find('.').map_or("", |i| &name[..start + i])
}

/// The types of the values in `t` behind lists and maps: `map[K][]*T` holds
/// `K` and `*T`. Any other type holds itself.
fn held(t: &str) -> Vec<&str> {
    let (mut out, mut rest) = (Vec::new(), t);
    loop {
        let list = rest
            .strip_prefix('*')
            .filter(|t| t.starts_with('['))
            .unwrap_or(rest);
        let Some(inner) = list.strip_prefix("map[").or_else(|| list.strip_prefix('[')) else {
            break;
        };
        let mut open = 1;
        let end = inner.find(|c: char| {
            open += (c == '[') as i32 - (c == ']') as i32;
            open == 0
        });
        let Some(end) = end else { break };
        if list.starts_with("map[") {
            out.push(&inner[..end]);
        }
        rest = &inner[end + 1..];
    }
    out.push(rest);
    out
}

/// A list or a map without a name of its own, `[]T`.
fn tells_elements(t: &str) -> bool {
    held(t) != [t]
}

/// The parameter of `g` that gets the argument `i` of a call.
fn param_of(g: &Func, has_receiver: bool, i: usize) -> Option<NodeId> {
    let (kind, index) = match (has_receiver, i) {
        (true, 0) => (NodeKind::NodeReceiver, 0),
        (true, i) => (NodeKind::NodeParam, i - 1),
        (false, i) => (NodeKind::NodeParam, i),
    };
    let found = g.flow.nodes.iter().position(|n| {
        n.kind() == kind && (kind == NodeKind::NodeReceiver || n.index as usize == index)
    });
    found.map(|n| n as NodeId)
}

fn field_of(st: &Step) -> Option<Content> {
    st.content
        .as_ref()
        .map(content_of)
        .filter(|c| c.kind() == ContentKind::Field)
}

/// The address of a part of an object: the frontend reads the part and stores
/// the same node back at once.
fn is_address(func: &Func, i: usize) -> bool {
    let (st, before) = (
        func.flow.steps.get(i),
        i.checked_sub(1).map(|i| &func.flow.steps[i]),
    );
    st.zip(before).is_some_and(|(st, b)| {
        (b.op(), st.op()) == (Op::Load, Op::Store)
            && b.to == st.from
            && b.from == st.to
            && b.content == st.content
    })
}

/// The global variables that a function changes: by an assignment, by a store
/// below it, or in a call that gets it.
fn changes(func: &Func) -> BTreeSet<&str> {
    let flow = &func.flow;
    let mut out = BTreeSet::new();
    let globals = flow
        .nodes
        .iter()
        .enumerate()
        .filter(|(_, n)| n.kind() == NodeKind::NodeGlobal);
    let globals: Vec<(usize, &str)> = globals.map(|(i, n)| (i, n.symbol.as_str())).collect();
    if globals.is_empty() {
        return out;
    }
    let mut next: HashMap<u32, Vec<u32>> = HashMap::new();
    for st in flow
        .steps
        .iter()
        .filter(|st| matches!(st.op(), Op::Load | Op::Copy))
    {
        next.entry(st.from).or_default().push(st.to);
    }
    for s in &flow.same {
        next.entry(s.a).or_default().push(s.b);
        next.entry(s.b).or_default().push(s.a);
    }
    for (g, symbol) in globals {
        let mut names = BTreeSet::from([g as u32]);
        let mut todo = vec![g as u32];
        while let Some(n) = todo.pop() {
            todo.extend(
                next.get(&n)
                    .into_iter()
                    .flatten()
                    .copied()
                    .filter(|m| names.insert(*m)),
            );
        }
        let stores = flow.steps.iter().enumerate().any(|(i, st)| match st.op() {
            Op::Store => names.contains(&st.to) && !is_address(func, i),
            _ => st.to == g as u32,
        });
        let plain = |n: u32| {
            use TypeClass::*;
            matches!(
                flow.nodes[n as usize].type_class(),
                TypeString | TypeBytes | TypeNumber | TypeBool
            )
        };
        if stores
            || flow
                .sites
                .iter()
                .flat_map(|s| &s.args)
                .any(|a| names.contains(a) && !plain(*a))
        {
            out.insert(symbol);
        }
    }
    out
}

/// What the printers need to know about the types of a program.
struct Types<'a> {
    prog: &'a Program,
    /// (type, method) -> the functions. A copy of a method for one caller has
    /// the same name.
    methods: HashMap<(&'a str, &'a str), Vec<Method>>,
    /// The types that have fields.
    structs: HashSet<&'a str>,
    /// The types of which a plain value goes into an interface value, itself
    /// or in a list.
    plain: BTreeSet<&'a str>,
    /// The types that the program converts to another type with fields.
    converted: BTreeSet<&'a str>,
    /// For a named list or map: the types that it is made of.
    made_of: BTreeMap<&'a str, BTreeSet<&'a str>>,
    /// For a field: the types of the values in it.
    of_field: HashMap<u32, BTreeSet<u32>>,
    /// The interface types of the values of the program.
    interfaces: HashSet<u32>,
    packages: HashSet<&'a str>,
    /// The functions that read a global variable that changes.
    unsteady: BTreeSet<u32>,
    /// See `reads`.
    known: RefCell<HashMap<(u32, bool), Rc<Reads>>>,
}

impl<'a> Types<'a> {
    fn of(prog: &'a Program) -> Types<'a> {
        let mut out = Types {
            prog,
            methods: HashMap::new(),
            structs: prog
                .fields
                .iter()
                .map(|f| prog.types[f.owner as usize].as_str())
                .collect(),
            plain: BTreeSet::new(),
            converted: BTreeSet::new(),
            made_of: BTreeMap::new(),
            of_field: HashMap::new(),
            interfaces: HashSet::new(),
            packages: HashSet::new(),
            unsteady: BTreeSet::new(),
            known: RefCell::default(),
        };
        let mut changed: BTreeSet<&str> = BTreeSet::new();
        let mut lists: BTreeSet<&str> = BTreeSet::new();
        for (i, f) in prog.funcs.iter().enumerate().filter(|(_, f)| f.has_body()) {
            out.packages.insert(package(&f.name));
            let interfaces = f
                .flow
                .nodes
                .iter()
                .filter(|n| n.type_class() == TypeClass::TypeInterface);
            out.interfaces.extend(interfaces.map(|n| n.r#type));
            out.add_method(i as u32, f);
            let starts =
                f.name.ends_with(".init") || f.name.contains(".init#") || f.name.contains(".init$");
            if !starts {
                changed.extend(changes(f));
            }
            for i in 0..f.flow.steps.len() {
                out.add_step(f, i, &mut lists);
            }
        }
        for (i, f) in prog.funcs.iter().enumerate() {
            let reads = |n: &crate::proto::Node| {
                n.kind() == NodeKind::NodeGlobal && changed.contains(n.symbol.as_str())
            };
            if f.flow.nodes.iter().any(reads) {
                out.unsteady.insert(i as u32);
            }
        }
        // the name of a list does not tell its elements: each type that it can
        // hold, and what such a list holds itself
        let mut todo: Vec<&str> = lists.iter().copied().collect();
        while let Some(l) = todo.pop() {
            let all: Vec<&str> = match out.made_of.get(l) {
                Some(known) => known.iter().copied().collect(),
                None if lists.contains(l) => prog
                    .types
                    .iter()
                    .map(String::as_str)
                    .filter(|t| tells_elements(t))
                    .collect(),
                None => continue,
            };
            for t in all.into_iter().flat_map(held) {
                if out.plain.insert(t) && out.made_of.contains_key(t) {
                    todo.push(t);
                }
            }
        }
        out
    }

    fn add_method(&mut self, i: u32, f: &'a Func) {
        // "(*pkg.T).M", "(*pkg.List[string]).M[string]"
        let Some((t, m)) = f.name.strip_prefix('(').and_then(|n| n.rsplit_once(").")) else {
            return;
        };
        let m = m.split('[').next().unwrap_or(m);
        if m.contains(['$', '.']) {
            return;
        }
        let returns = f
            .flow
            .nodes
            .iter()
            .any(|n| n.kind() == NodeKind::NodeReturn);
        let (t, pointer) = t.strip_prefix('*').map_or((t, false), |t| (t, true));
        let new = Method {
            func: i,
            pointer,
            returns,
        };
        self.methods.entry((t, m)).or_default().push(new);
    }

    fn add_step(&mut self, f: &'a Func, i: usize, lists: &mut BTreeSet<&'a str>) {
        let (prog, st) = (self.prog, &f.flow.steps[i]);
        let class = |n: u32| f.flow.nodes[n as usize].type_class();
        let ty = |n: u32| f.flow.nodes[n as usize].r#type;
        let text = |n: u32| prog.types[ty(n) as usize].as_str();
        if let Some(c) = field_of(st) {
            let value = if st.op() == Op::Load { st.to } else { st.from };
            self.of_field
                .entry(c.payload())
                .or_default()
                .insert(ty(value));
            return;
        }
        if matches!(st.op(), Op::Store | Op::Load) && st.content.is_some() {
            let (list, value) = if st.op() == Op::Store {
                (st.to, st.from)
            } else {
                (st.from, st.to)
            };
            let (list, value) = (text(list).trim_start_matches('*'), text(value));
            if !list.is_empty() && !value.is_empty() && !tells_elements(list) {
                // the address of a part is a pointer, the part is none
                let address = is_address(f, i) || is_address(f, i + 1);
                let value = value.strip_prefix('*').filter(|_| address).unwrap_or(value);
                self.made_of.entry(list).or_default().insert(value);
            }
            return;
        }
        if !matches!(st.op(), Op::Copy | Op::Derive) || text(st.from).is_empty() {
            return;
        }
        use TypeClass::*;
        let (from, to) = (class(st.from), class(st.to));
        if st.op() == Op::Copy && matches!(to, TypeInterface | TypeError) {
            let t = text(st.from);
            if !matches!(from, TypeStructPointer | TypePointer) || tells_elements(t) {
                self.plain.extend(held(t));
            }
            if matches!(from, TypeCollection | TypeMap) && !tells_elements(t) {
                lists.insert(t);
            }
            return;
        }
        let same_memory = st.op() == Op::Copy
            || matches!(st.how(), DeriveHow::DeriveConvert | DeriveHow::DeriveSlice);
        let (a, b) = (
            text(st.from).trim_start_matches('*'),
            text(st.to).trim_start_matches('*'),
        );
        if !same_memory || a == b || b.is_empty() {
            return;
        }
        let fields = |c: TypeClass| matches!(c, TypeStruct | TypeStructPointer);
        if fields(from) && fields(to) {
            self.converted.insert(a);
        }
        for (named, of) in [(a, b), (b, a)] {
            if !tells_elements(named) && tells_elements(of) {
                self.made_of.entry(named).or_default().insert(of);
            }
        }
    }

    /// The methods that a printer can call for a value of the type `t`, and
    /// if a plain value of the type has one of them.
    fn printers(&self, t: &str, with: &[String]) -> (Vec<Method>, bool) {
        let (mut out, mut for_plain) = (Vec::new(), false);
        for (name, shape) in with.iter().map(|w| wanted(w)) {
            // a method that never returns has no results, and prints a panic
            let fits = |m: &&Method| shape.as_ref().is_none_or(|s| self.has_signature(m, s));
            let all: Vec<Method> = self
                .methods
                .get(&(t, name))
                .into_iter()
                .flatten()
                .filter(fits)
                .copied()
                .collect();
            // a method of the plain type has a wrapper for the pointer
            let plain = all.iter().any(|m| !m.pointer);
            for_plain |= plain;
            let has_results = shape.is_some_and(|(_, results)| !results.is_empty());
            out.extend(
                all.into_iter()
                    .filter(|m| !(plain && m.pointer))
                    .map(|m| Method {
                        returns: m.returns || !has_results,
                        ..m
                    }),
            );
        }
        (out, for_plain)
    }

    /// Has the method the parameters and the results of `s`? The results of a
    /// method that never returns are not known. The value of a panic comes
    /// after the results, as one more of the type `any`.
    fn has_signature(&self, m: &Method, s: &Signature) -> bool {
        let func = &self.prog.funcs[m.func as usize];
        let all = |kind: NodeKind, want: &[&str]| {
            let nodes = func.flow.nodes.iter().filter(|n| n.kind() == kind);
            let found: BTreeMap<u32, &crate::proto::Node> = nodes.map(|n| (n.index, n)).collect();
            let is =
                |(i, w): (usize, &&str)| found.get(&(i as u32)).is_none_or(|n| self.has_type(n, w));
            want.iter().enumerate().all(is)
        };
        let results = func
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeReturn);
        let more = |n: &&crate::proto::Node| n.index as usize >= s.1.len();
        let panic = |n: &crate::proto::Node| {
            n.index as usize == s.1.len()
                && n.type_class() == TypeClass::TypeInterface
                && self.has_type(n, "any")
        };
        let last = results.clone().map(|n| n.index as usize + 1).max();
        func.ndecl as usize == s.0.len()
            && last.is_none_or(|n| n >= s.1.len())
            && results.filter(more).all(panic)
            && all(NodeKind::NodeParam, &s.0)
            && all(NodeKind::NodeReturn, &s.1)
    }

    /// Has the value the type `w` of a catalog? The name of a type in the
    /// program has no pointer star: the class of the value tells it.
    fn has_type(&self, n: &crate::proto::Node, w: &str) -> bool {
        let name = self.prog.types[n.r#type as usize].as_str();
        let pointer = matches!(
            n.type_class(),
            TypeClass::TypePointer | TypeClass::TypeStructPointer
        );
        name.is_empty()
            || (pointer == w.starts_with('*') && is_type(name, w.trim_start_matches('*')))
    }

    /// Can a part of the type `t`, that is not in the program, bring one more
    /// method that a printer calls? `type Failure struct { error; op string }`
    fn has_unknown_part(&self, fields: &[u32], with: &[String]) -> bool {
        let names: Vec<&str> = with.iter().map(|w| wanted(w).0).collect();
        fields.iter().any(|f| {
            let name = self.prog.fields[*f as usize].name.as_str();
            let types = self
                .of_field
                .get(f)
                .into_iter()
                .flatten()
                .filter(|t| base(&self.prog.types[**t as usize]) == name);
            let brings = |t: &u32| match self.prog.iface_methods.get(t) {
                Some(methods) => names.iter().any(|m| methods.contains(*m)),
                None if self.interfaces.contains(t) => true,
                None => !self.packages.contains(package(
                    self.prog.types[*t as usize].trim_start_matches('*'),
                )),
            };
            name == "error" || types.into_iter().any(brings)
        })
    }

    /// What the method of the type `owner` can show.
    fn reads(&self, owner: &str, m: Method) -> Rc<Reads> {
        // one catalog row can name the method with its signature, and another
        // one without: only the first knows that the method never returns
        let key = (m.func, m.returns);
        if let Some(r) = self.known.borrow().get(&key) {
            return r.clone();
        }
        let out = Rc::new(self.follow(owner, m));
        self.known.borrow_mut().insert(key, out.clone());
        out
    }

    /// Follows the receiver of the method through the method and all
    /// functions that get it.
    fn follow(&self, owner: &str, m: Method) -> Reads {
        let prog = self.prog;
        let whole = Reads {
            all: true,
            ..Reads::default()
        };
        if !m.returns || self.reads_unsteady(m.func) {
            return whole;
        }
        let has_fields = self.structs.contains(owner);
        let mut out = Reads::default();
        let start = prog.funcs[m.func as usize]
            .flow
            .nodes
            .iter()
            .position(|n| n.kind() == NodeKind::NodeReceiver);
        let mut todo: Vec<(u32, NodeId)> =
            start.map(|n| (m.func, n as NodeId)).into_iter().collect();
        let mut seen: BTreeSet<(u32, NodeId)> = todo.iter().copied().collect();
        while let Some((f, n)) = todo.pop() {
            let func = &prog.funcs[f as usize];
            let flow = &func.flow;
            // a result, a global variable and a function value give the object to
            // code that this step does not follow
            if matches!(
                flow.nodes[n as usize].kind(),
                NodeKind::NodeReturn | NodeKind::NodeGlobal | NodeKind::NodeFuncRef
            ) {
                out.all = true;
            }
            let mut next: Vec<(u32, NodeId)> = Vec::new();
            for (i, st) in flow
                .steps
                .iter()
                .enumerate()
                .filter(|(i, st)| st.from == n && (st.to != n || !is_address(func, *i)))
            {
                let plain = matches!(
                    st.how(),
                    DeriveHow::DeriveCompare
                        | DeriveHow::DeriveLen
                        | DeriveHow::DeriveTypeName
                        | DeriveHow::DeriveAddress
                );
                let own = |c: &Content| {
                    !has_fields
                        || prog.types[prog.fields[c.payload() as usize].owner as usize] == owner
                };
                match (st.op(), field_of(st).filter(own)) {
                    (Op::Derive, _) if plain => {}
                    (Op::Load, Some(c)) => {
                        out.fields.insert(c.payload());
                    }
                    // in another object, or in a variable of a closure
                    (Op::Store, _) => out.all |= !is_address(func, i),
                    _ => next.push((f, st.to)),
                }
            }
            for s in &flow.same {
                next.extend(
                    [(s.a, s.b), (s.b, s.a)]
                        .iter()
                        .filter(|p| p.0 == n)
                        .map(|p| (f, p.1)),
                );
            }
            for (s, info) in flow.sites.iter().zip(&func.sites) {
                for i in (0..s.args.len()).filter(|i| s.args[*i] == n) {
                    out.all |= info.candidates.is_empty() || s.kind() == SiteKind::SiteGo;
                    for c in &info.candidates {
                        let Callee::Func(g) = c.callee else {
                            out.all = true;
                            continue;
                        };
                        let to = &prog.funcs[g as usize];
                        match param_of(to, s.has_receiver, i).filter(|_| to.has_body()) {
                            Some(p) => next.push((g, p)),
                            None => out.all = true,
                        }
                    }
                }
            }
            if out.all {
                return whole;
            }
            todo.extend(next.into_iter().filter(|x| seen.insert(*x)));
        }
        out
    }

    /// Does the function, or one that it calls, read a global variable that
    /// changes? What the object gave to this variable can come back.
    fn reads_unsteady(&self, m: u32) -> bool {
        let mut todo = vec![m];
        let mut seen = BTreeSet::from([m]);
        while let Some(f) = todo.pop() {
            if self.unsteady.contains(&f) || seen.len() > CALLEES {
                return true;
            }
            for c in self.prog.funcs[f as usize]
                .sites
                .iter()
                .flat_map(|s| &s.candidates)
            {
                if let Callee::Func(g) = c.callee {
                    if seen.insert(g) {
                        todo.push(g);
                    }
                }
            }
        }
        false
    }

    /// The fields that the print methods of the lists and maps read. When such
    /// a method shows all, these are the fields of the elements.
    fn shown_in_lists(&self, with: &[String]) -> BTreeSet<u32> {
        let mut out = BTreeSet::new();
        let owners: BTreeSet<&str> = self
            .methods
            .keys()
            .map(|(t, _)| *t)
            .filter(|t| !self.structs.contains(t))
            .collect();
        for t in owners {
            for m in self.printers(t, with).0 {
                let r = self.reads(t, m);
                out.extend(&r.fields);
                if r.all {
                    let of = self
                        .made_of
                        .get(t)
                        .into_iter()
                        .flatten()
                        .flat_map(|t| held(t));
                    let of: BTreeSet<&str> = of.map(|t| t.trim_start_matches('*')).collect();
                    let owner =
                        |f: &crate::ir::FieldInfo| self.prog.types[f.owner as usize].as_str();
                    let fields = self
                        .prog
                        .fields
                        .iter()
                        .enumerate()
                        .filter(|(_, f)| of.contains(owner(f)));
                    out.extend(fields.map(|(i, _)| i as u32));
                }
            }
        }
        out
    }
}

/// For each rule of the catalog what it knows about the fields of the program.
/// The rules for values in a field of another value follow after them. A rule
/// that is equal to an earlier one has no entry of its own (`rule_of`).
fn all_printers(types: &Types, cat: &Catalog) -> Vec<Printer> {
    let prog = types.prog;
    let mut fields: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    prog.fields
        .iter()
        .enumerate()
        .for_each(|(i, f)| fields.entry(f.owner).or_default().push(i as u32));
    let (mut out, mut nested) = (Vec::new(), Vec::new());
    for (k, p) in cat.prints.iter().enumerate() {
        if cat.first_equal_prints(k) != k {
            out.push(Printer::default());
            continue;
        }
        let in_lists = types.shown_in_lists(&p.with);
        let (mut first, mut later, mut flat) = (BTreeMap::new(), BTreeMap::new(), BTreeMap::new());
        for (owner, fields) in &fields {
            let owner = prog.types[*owner as usize].as_str();
            let (own, for_plain) = types.printers(owner, &p.with);
            if types.converted.contains(owner) {
                // the other type shows all fields, and an own method prints
                // what is below them in its own way
                if !own.is_empty() {
                    first.extend(fields.iter().map(|i| (*i, true)));
                    later.extend(fields.iter().map(|i| (*i, true)));
                }
                continue;
            }
            let unknown = !own.is_empty() && types.has_unknown_part(fields, &p.with);
            for i in fields {
                let f = &prog.fields[*i as usize];
                let as_field = f.many_wires || !p.skips.contains(&f.wire);
                if own.is_empty() && as_field {
                    continue;
                }
                let as_text = unknown
                    || in_lists.contains(i)
                    || own.iter().any(|m| {
                        let r = types.reads(owner, *m);
                        r.all || r.fields.contains(i)
                    });
                let shows = |finds_the_method: bool| as_text || (as_field && !finds_the_method);
                first.insert(*i, shows(for_plain || !types.plain.contains(owner)));
                later.insert(*i, shows(for_plain));
                if !shows(false) {
                    flat.insert(*i, false);
                }
            }
        }
        let below = (cat.prints.len() + nested.len()) as u8;
        if !p.deep {
            let with = |elements| Printer {
                fields: first.clone(),
                elements,
                ..Printer::default()
            };
            // one more printer for each list that the value can be in
            let of = |level: u8, last: u8| match level == last {
                true => Elements::Shown,
                false => Elements::By(below + level),
            };
            match p.lists {
                None => out.push(with(Elements::Same)),
                Some(last) => {
                    out.push(with(of(0, last)));
                    nested.extend((1..=last).map(|level| with(of(level, last))));
                }
            }
            continue;
        }
        let parts = types
            .embedded()
            .map(|f| (f, below + 1))
            .collect::<BTreeMap<u32, u8>>();
        let with = |fields| Printer {
            fields,
            below: Some(below),
            below_part: parts.clone(),
            ..Printer::default()
        };
        out.push(with(first));
        nested.extend([with(later), with(flat)]);
    }
    out.extend(nested);
    out
}

impl Types<'_> {
    /// The fields without a name in the text that have the name of their type.
    /// JSON prints the fields of such a part as fields of the object around it.
    fn embedded(&self) -> impl Iterator<Item = u32> + '_ {
        let fields = self
            .prog
            .fields
            .iter()
            .enumerate()
            .filter(|(_, f)| f.wire.is_empty());
        let of_type = |i: &u32| {
            let types = self.of_field.get(i).into_iter().flatten();
            types
                .into_iter()
                .any(|t| base(&self.prog.types[*t as usize]) == self.prog.fields[*i as usize].name)
        };
        fields.map(|(i, _)| i as u32).filter(of_type)
    }
}

/// See `all_printers`. The types must be those of the frontend: this runs
/// before a step that joins functions of different types.
pub fn printers(prog: &Program, cat: &Catalog) -> Vec<Printer> {
    if cat.prints.is_empty() {
        return Vec::new();
    }
    all_printers(&Types::of(prog), cat)
}

/// The parts of a format text that print an operand: the flags, and the verb.
/// `%#v` is `("#", 'v')`.
fn directives(text: &str) -> Vec<(&str, char)> {
    let (mut out, mut rest) = (Vec::new(), text);
    while let Some(at) = rest.find('%') {
        rest = &rest[at + 1..];
        let end = rest
            .find(|c| !"+-# 0123456789.*[]".contains(c))
            .unwrap_or(rest.len());
        let Some(verb) = rest[end..].chars().next() else {
            break;
        };
        if verb != '%' {
            out.push((&rest[..end], verb));
        }
        rest = &rest[end + verb.len_utf8()..];
    }
    out
}

/// `fmt.Errorf("...: %w", err)` keeps the error object in the new error: its
/// fields can come out again (`errors.As`). A logger does not know this verb and
/// prints the fields.
fn keeps_an_error(name: &str, text: &str) -> bool {
    name.ends_with("Errorf") && directives(text).iter().any(|d| d.1 == 'w')
}

/// Does the call show the fields of an object, and not only the text of its
/// print method? `%#v` does it for each value. `%d` does it for a value that is
/// no number: only `%v %s %x %X %q` call the method. `%w` keeps the whole object
/// or prints its fields. `texts`: the question is only about operands that are
/// texts, and one more operand that is kept changes nothing for them.
fn asks_for_fields(func: &Func, args: &[u32], text: &str, texts: bool) -> bool {
    let all = directives(text);
    let other = |verb: char| !"vsxXqTp".contains(verb) && !(texts && verb == 'w');
    if all.iter().any(|(flags, _)| flags.contains('#')) {
        return true;
    }
    if !all.iter().any(|d| other(d.1)) {
        return false;
    }
    let steps = &func.flow.steps;
    let into = |n: u32| steps.iter().filter(move |s| s.to == n);
    let list = args
        .last()
        .and_then(|a| into(*a).find(|s| s.op() == Op::Derive && s.how() == DeriveHow::DeriveSlice));
    let operands: Vec<u32> = list.map_or(Vec::new(), |l| {
        into(l.from)
            .filter(|s| s.op() == Op::Store)
            .map(|s| s.from)
            .collect()
    });
    let object = |n: u32| {
        // the value before it goes into the interface
        let n = into(n).find(|s| s.op() == Op::Copy).map_or(n, |s| s.from);
        !matches!(
            func.flow.nodes[n as usize].type_class(),
            TypeClass::TypeNumber | TypeClass::TypeBool
        )
    };
    // `%[2]d` and `%*d` pick their operands in another way
    let in_order =
        all.len() == operands.len() && all.iter().all(|(flags, _)| !flags.contains(['*', '[']));
    operands
        .iter()
        .enumerate()
        .any(|(i, n)| (!in_order || other(all[i].1)) && object(*n))
}

impl Prints {
    /// The two rules show the same of each object.
    fn shows_as(&self, other: &Prints) -> bool {
        self.with == other.with
            && self.skips == other.skips
            && self.deep == other.deep
            && self.lists == other.lists
    }
}

impl Catalog {
    /// The first rule that shows the same as the rule `i`. A path keeps the
    /// number of its rule, so equal rules have one number.
    fn first_equal_prints(&self, i: usize) -> usize {
        self.prints
            .iter()
            .position(|p| p.shows_as(&self.prints[i]))
            .unwrap_or(i)
    }
}

/// The first rule for a call that prints its arguments: by the names of the
/// callee, or by the class of the sink.
fn first_rule(cat: &Catalog, names: &[String], class: Option<&str>) -> Option<usize> {
    let by_name = cat.rules_named(RuleKind::Prints, names).first().copied();
    let by_class = || {
        cat.prints
            .iter()
            .position(|p| p.callee.is_none() && class.is_some() && p.class.as_deref() == class)
    };
    by_name.map(|i| i as usize).or_else(by_class)
}

/// The rule for a call that prints its arguments, as an index into
/// `Catalog::prints`. `texts`: see `asks_for_fields`.
pub fn rule_of(
    prog: &Program,
    cat: &Catalog,
    func: &Func,
    args: &[u32],
    names: &[String],
    class: Option<&str>,
    texts: bool,
) -> Option<u8> {
    let i = first_rule(cat, names, class)?;
    let text = |a: u32| constant(prog, func, a);
    let known = cat.prints[i]
        .format
        .is_none_or(|f| args.get(f as usize).is_some_and(|a| text(*a).is_some()));
    let kept = |t: &str| names.iter().any(|n| keeps_an_error(n, t));
    let raw = args
        .iter()
        .any(|a| text(*a).is_some_and(|t| asks_for_fields(func, args, t, texts && kept(t))));
    (known && !raw).then(|| cat.first_equal_prints(i) as u8)
}

/// The text of a constant argument.
fn constant<'p>(prog: &'p Program, func: &Func, a: u32) -> Option<&'p str> {
    let n = &func.flow.nodes[a as usize];
    (n.kind() == NodeKind::NodeConst).then(|| prog.consts[n.const_text as usize].as_str())
}

/// A row that puts a text into its result reads its argument like a printer.
pub fn is_text(from: &Place, to: &Place) -> bool {
    matches!(
        (from.slot, to.slot),
        (Slot::Arg(_), Slot::Return(_) | Slot::ArgOut(_))
    )
}

/// Finds out what the printers of the catalog show (`Program::printers`), and
/// takes the operands out whose own print method does not use the value at
/// all: `type Secret string` with `func (Secret) String() string { return
/// "***" }`. Such a value has no fields, so its path does not tell the type.
/// Returns how many.
pub fn drop_hidden(prog: &mut Program, cat: &Catalog) -> u64 {
    if cat.prints.is_empty() {
        return 0;
    }
    let mut edits: Vec<(usize, usize)> = Vec::new();
    let printers = {
        let prog = &*prog;
        let types = Types::of(prog);
        for (fi, func) in prog.funcs.iter().enumerate() {
            let calls: Vec<PrintCall> = func
                .flow
                .sites
                .iter()
                .zip(&func.sites)
                .filter_map(|(s, info)| {
                    let mut names: Vec<String> = info
                        .candidates
                        .iter()
                        .map(|c| prog.callee_name(c.callee).to_string())
                        .collect();
                    names.extend(info.interface_method.clone());
                    let class = cat
                        .sinks_named(&names)
                        .first()
                        .map(|i| cat.sinks[*i as usize].class.clone());
                    let class = class.as_deref();
                    let rule = rule_of(prog, cat, func, &s.args, &names, class, true)?;
                    // what stands before the format text is not printed: the
                    // writer, or an error that the new one keeps
                    let format = cat.prints[first_rule(cat, &names, class)?].format;
                    let args = s.args.get(format.unwrap_or(0) as usize..)?;
                    let text = format.and_then(|_| constant(prog, func, *args.first()?));
                    let keeps = |t: &str| names.iter().any(|n| keeps_an_error(n, t));
                    Some(PrintCall {
                        args,
                        rule,
                        keeps_errors: text.is_some_and(keeps),
                    })
                })
                .collect();
            if !calls.is_empty() {
                edits.extend(
                    hidden_operands(&types, cat, func, &calls)
                        .into_iter()
                        .map(|si| (fi, si)),
                );
            }
        }
        all_printers(&types, cat)
    };
    prog.printers = Some(printers);
    edits.sort_unstable();
    edits.dedup();
    for (fi, si) in &edits {
        let st = &mut prog.funcs[*fi].flow.steps[*si];
        st.from = st.to;
    }
    edits.len() as u64
}

/// A call that prints `args`.
struct PrintCall<'a> {
    args: &'a [u32],
    /// See `rule_of`
    rule: u8,
    /// See `keeps_an_error`
    keeps_errors: bool,
}

/// The steps that give a text to one of the print calls, when the type of the
/// text hides it.
fn hidden_operands(types: &Types, cat: &Catalog, func: &Func, calls: &[PrintCall]) -> Vec<usize> {
    let flow = &func.flow;
    let mut uses: HashMap<u32, u32> = HashMap::new();
    flow.steps
        .iter()
        .map(|s| s.from)
        .chain(flow.sites.iter().flat_map(|s| s.args.iter().copied()))
        .for_each(|n| *uses.entry(n).or_default() += 1);
    let mut into: HashMap<u32, Vec<usize>> = HashMap::new();
    flow.steps
        .iter()
        .enumerate()
        .for_each(|(i, s)| into.entry(s.to).or_default().push(i));
    let into = |n: u32| into.get(&n).map_or(&[][..], |v| v);
    let mut out = Vec::new();
    for call in calls {
        // the operands: the arguments, and the elements of a list that is made
        // for this call
        let mut operands: Vec<u32> = call.args.to_vec();
        for a in call.args {
            if let ([si], 1) = (into(*a), uses[a]) {
                let slice = &flow.steps[*si];
                if slice.op() == Op::Derive
                    && slice.how() == DeriveHow::DeriveSlice
                    && uses[&slice.from] == 1
                {
                    let stores = into(slice.from)
                        .iter()
                        .map(|i| &flow.steps[*i])
                        .filter(|x| x.op() == Op::Store);
                    operands.extend(stores.map(|x| x.from));
                }
            }
        }
        for a in operands {
            let ([si], 1) = (into(a), uses.get(&a).copied().unwrap_or(0)) else {
                continue;
            };
            let st = &flow.steps[*si];
            let x = &flow.nodes[st.from as usize];
            let t = types.prog.types[x.r#type as usize].as_str();
            let text = matches!(x.type_class(), TypeClass::TypeString | TypeClass::TypeBytes);
            if st.op() != Op::Copy || !text {
                continue;
            }
            let hides = |m: Method| *types.reads(t, m) == Reads::default();
            let methods = |with: &[String]| types.printers(t, with);
            let (own, for_plain) = methods(&cat.prints[call.rule as usize].with);
            let kept = call.keeps_errors && !methods(&["Error() string".into()]).0.is_empty();
            if !own.is_empty()
                && !kept
                && (for_plain || !types.plain.contains(t))
                && own.into_iter().all(hides)
            {
                out.push(*si);
            }
        }
    }
    out
}
