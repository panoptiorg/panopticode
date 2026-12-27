//! The route checker. It reads the findings file and the Flow IR, and
//! confirms for each route that
//!
//! - each hop is a step of the Flow IR, a call of a candidate of its call
//!   site, a catalog row, or the typed default of a callee that has neither
//!   a body nor a catalog row;
//! - the hops connect: the value that one hop gives is the value that the
//!   next hop takes (`Same` nodes are one node), and a call hop is followed
//!   by the hops inside the callee, from its input port to its output port;
//! - the access paths compose: the path of the value, followed from the
//!   source along the hops, is accepted by each load, clear and sink on the
//!   way.
//!
//! The checker does not use the solver: it only follows what the route says
//! against the Flow IR and the catalog. Hops that join function values and
//! limits (`dynamic`, `cut`, `seed` of a function value) cannot be checked
//! for connection; they are counted as glue. A glue hop opens the check for
//! exactly one hop after it: that hop may take a value that no hop gave.
//! The hops after that must connect again.
//!
//! A summary or default hop is checked against the call hop that holds it:
//! the row must read the input port that the call hop gives it and write the
//! output port that the call hop takes. An output port that the call site has
//! no value for is a failure, not glue.

use crate::algebra::{Cont, Content, ContentKind, Labels, Path, Port};
use crate::argument_keys;
use crate::catalog::{type_class_name, Catalog, Place, Slot};
use crate::cli::{JFinding, JHop};
use crate::ir::{content_of, Callee, Program};
use crate::proto::{self, DeriveHow, NodeKind, Op, TypeClass};
use std::collections::{BTreeMap, BTreeSet};

pub struct Report {
    pub findings: usize,
    pub hops: usize,
    pub glue: usize,
    /// Hops that took a value that no hop gave: the one hop after each glue
    /// hop.
    pub loose: usize,
    pub failures: Vec<Failure>,
    /// One line per mark mismatch: the record claims, for the route that
    /// was checked, a mark that the route alone does not give. A mismatch
    /// is not a route failure: the failures count stays as it was.
    pub mark_mismatches: Vec<String>,
    /// How many records hold at least one mark mismatch.
    pub mark_mismatch_records: usize,
    /// The routes with a mark that no step gives, in a run that knows which
    /// places passed a check. The checker does not repeat this search.
    pub marks_of_checks: usize,
}

/// One failed finding: its index in the findings file, the tier of the
/// finding, and the reason. Dereferences to the formatted line.
pub struct Failure {
    /// The index of the finding in the findings file.
    pub index: usize,
    pub tier: u8,
    pub reason: String,
}

impl std::ops::Deref for Failure {
    type Target = String;
    fn deref(&self) -> &String {
        &self.reason
    }
}

impl std::fmt::Display for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.reason)
    }
}

impl std::fmt::Debug for Failure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.reason)
    }
}

/// Can a path go on with these items after `c`?
fn fits_below(c: Content, items: &[Content]) -> bool {
    crate::algebra::fitting(&[&[c], items].concat()) > items.len()
}

/// The path of the value that the route follows: contents from the outside
/// Content match as the checker sees it. A catalog named part and a map value
/// at the same constant key render by the same token (`{k…}`), so a hop path
/// parsed back from the render cannot tell a `Part` from a `MapValueAt`: the
/// checker re-derives walks over paths that carry `Part` (catalog row paths)
/// and compares them with hop paths parsed from that shared render. The
/// solver's strict relation still decides which findings exist; this only
/// keeps the re-derivation on the same named key.
fn ck_matches(a: Content, b: Content) -> bool {
    a.matches(b)
        || (a.payload() == b.payload()
            && matches!(
                (a.kind(), b.kind()),
                (ContentKind::Part, ContentKind::MapValueAt)
                    | (ContentKind::MapValueAt, ContentKind::Part)
            ))
}

/// `in, whether something unknown lies below, and whether a limit cut made the
/// whole path unknown (from a `cut` hop on, the route names no access path).
#[derive(Clone, Debug, PartialEq, Eq)]
struct VPath {
    items: Vec<Content>,
    rest: bool,
    unknown: bool,
}

impl VPath {
    fn empty() -> VPath {
        VPath {
            items: Vec::new(),
            rest: false,
            unknown: false,
        }
    }
    fn of(items: &[Content]) -> VPath {
        VPath {
            items: items.to_vec(),
            rest: false,
            unknown: false,
        }
    }
    /// `x.c = value`: the value goes under `c`.
    fn store(&self, c: Content) -> VPath {
        if self.unknown {
            return self.clone();
        }
        let mut items = vec![c];
        items.extend(self.items.iter().copied());
        let mut rest = self.rest;
        let fits = crate::algebra::fitting(&items);
        if fits < items.len() {
            items.truncate(fits);
            rest = true;
        }
        VPath {
            items,
            rest,
            unknown: false,
        }
    }
    /// `y = x.c`: `None` when the value at `x` has nothing under `c`.
    fn load(&self, c: Content) -> Option<VPath> {
        if self.unknown {
            return Some(self.clone());
        }
        match self.items.first() {
            Some(h) if ck_matches(*h, c) => Some(VPath {
                items: self.items[1..].to_vec(),
                rest: self.rest,
                unknown: false,
            }),
            Some(_) => None,
            // the whole value (or something unknown below) is tainted
            None => Some(self.clone()),
        }
    }
    /// The first content matches `c`, or the path is shorter than that.
    fn starts_with(&self, c: Content) -> bool {
        !self.unknown && self.items.first().is_some_and(|h| ck_matches(*h, c))
    }
    /// Apply a row `in_path -> out_path` (keeps or not) to this path.
    fn through_row(&self, in_path: &[Content], out_path: &[Content], keeps: bool) -> Option<VPath> {
        if self.unknown {
            return Some(self.clone());
        }
        let n = in_path.len().min(self.items.len());
        if !self.items[..n]
            .iter()
            .zip(&in_path[..n])
            .all(|(a, b)| ck_matches(*a, *b))
        {
            return None;
        }
        let mut items: Vec<Content> = out_path.to_vec();
        let mut rest = false;
        if self.items.len() > in_path.len() && keeps {
            items.extend(self.items[in_path.len()..].iter().copied());
            rest = self.rest;
        }
        let fits = crate::algebra::fitting(&items);
        if fits < items.len() {
            items.truncate(fits);
            rest = true;
        }
        Some(VPath {
            items,
            rest,
            unknown: false,
        })
    }
    /// Accept a sink on `sink_path`: one path is a prefix of the other.
    fn meets(&self, sink_path: &[Content]) -> bool {
        if self.unknown {
            return true;
        }
        let n = sink_path.len().min(self.items.len());
        (0..n).all(|t| ck_matches(self.items[t], sink_path[t]))
    }
}

/// The states (a node with the path of the object) that one walk over the
/// steps that keep an object can visit.
const KEPT_STATES: usize = 4096;

/// The steps of a function that keep an object, by the node.
#[derive(Default)]
struct ObjectWays {
    /// From a node: the next node, and the content that the step reads or
    /// (`true`) writes.
    steps: BTreeMap<u32, Vec<(u32, Option<Content>, bool)>>,
    /// The same steps from their end to their start: the other names that the
    /// object of a node has.
    names: BTreeMap<u32, Vec<(u32, Option<Content>, bool)>>,
    /// The places that a node was read from.
    holders: BTreeMap<u32, Vec<(u32, Content)>>,
    /// The nodes that a call takes.
    given: BTreeSet<u32>,
    /// The nodes that a call gives.
    made: BTreeSet<u32>,
}

struct Checker<'a> {
    prog: &'a Program,
    cat: &'a Catalog,
    /// Per function: the representative of each node under `Same`.
    reps: BTreeMap<u32, Vec<u32>>,
    func_refs: std::collections::BTreeSet<u32>,
    /// The functions by their repo-qualified iid: how a hop of the stable
    /// route form names its function and its callee.
    by_iid: BTreeMap<String, u32>,
    /// The routes of the finding name their functions by iid (a file of
    /// the stable form); a file of the numeric form names them by index.
    named: bool,
    hops: usize,
    glue: usize,
    loose_hops: usize,
    /// The call hops that are open, innermost last.
    calls: Vec<CallCtx>,
    /// Per function: the concrete type of each node (the declared one, or
    /// the one every copy into it agrees on), and the classes of what each
    /// node holds (the copy fixpoint). The label stamps of the recomputed
    /// marks read these; the cache is per check-routes run. `Rc` keeps a
    /// hit cheap: the fixpoints are shared, not copied per hop.
    type_state: BTreeMap<u32, std::rc::Rc<(Vec<u32>, Vec<Vec<TypeClass>>)>>,
    /// The answers of `keep_walk`, and the ways of the objects per function.
    kept: BTreeMap<(u32, String, Vec<Content>, String, Vec<Content>), (bool, bool)>,
    object_ways: BTreeMap<u32, std::rc::Rc<ObjectWays>>,
    /// The name indexes of the program tables, built once per run, on the
    /// first lookup that needs them: the routes of the stable form name a
    /// field, a map key, a global, a const or an extern by name, and a
    /// linear scan of a table of thousands of entries for each hop would be
    /// slow. A file of the numeric form names everything by table index and
    /// touches no index at all.
    field_by_render: std::cell::OnceCell<std::collections::HashMap<String, u32>>,
    field_by_name: std::cell::OnceCell<std::collections::HashMap<String, u32>>,
    const_by_text: std::cell::OnceCell<std::collections::HashMap<String, u32>>,
    symbol_by_name: std::cell::OnceCell<std::collections::HashMap<String, u32>>,
    extern_by_name: std::cell::OnceCell<std::collections::HashMap<String, u32>>,
    /// The nodes a port stands for, per function and port: a node scan per
    /// call, cached.
    port_cache: std::cell::RefCell<std::collections::HashMap<(u32, String), Vec<u32>>>,
    /// The callees whose solve crossed the facts bound, as the guesses of
    /// the route under check claim them; `bounded_any` when the route's
    /// guess set is collapsed and may hold a solve-bound guess for any
    /// callee. The typed default of such a callee is the route's honest
    /// derivation (the solver replaced the function by its default).
    bounded: std::collections::BTreeSet<String>,
    bounded_any: bool,
}

/// What a call hop tells the rows and defaults inside it.
struct CallCtx {
    callee: Callee,
    site: u32,
    input: String,
    output: String,
    has_receiver: bool,
}

/// The marks one route alone gives: the label state of that route at the
/// sink, against the class of the record.
struct RouteMarks {
    plain: bool,
    value_types: std::collections::BTreeSet<String>,
    position_ok: bool,
}

type Cur = Option<(u32, u32)>;

struct Walk {
    cur: Cur,
    path: VPath,
    /// Set by a glue hop: the next hop may take a value that no hop gave.
    /// The next hop clears it.
    loose: bool,
    /// The capture index of the capture load just before this point: the
    /// next call hop must give the value to the parameter of that capture.
    cap_pending: Option<Content>,
    /// The label effect the route composes from its seed: the barrier and
    /// position labels of every node the value crossed. Its state at the
    /// sink is what the recomputed marks come from.
    labels: Labels,
    /// The source frame of the route when the source rule sits on a whole
    /// endpoint parameter: the closed-set seed mark is decided in this
    /// frame, from the path the flow reads below the parameter (a rule on
    /// a part decides its mark at the rule itself, at the model hop).
    seed: Option<SeedFrame>,
    /// The input path of the flow at the endpoint parameter: the contents
    /// of the loads the route applies below the source value, in order.
    /// This is the checker's replica of the input path that the solver's
    /// `closed_seed_mark` decides on.
    flow_in: Vec<Content>,
}

/// The source frame of a route's seed (see `Walk::seed`).
struct SeedFrame {
    func: u32,
    param: u32,
    kind: String,
}

impl<'a> Checker<'a> {
    fn new(prog: &'a Program, cat: &'a Catalog) -> Checker<'a> {
        let mut func_refs = std::collections::BTreeSet::new();
        for f in &prog.funcs {
            for n in &f.flow.nodes {
                if n.kind() == NodeKind::NodeFuncRef {
                    if let Some(g) = prog.func_by_iid(&n.func) {
                        func_refs.insert(g);
                    }
                }
            }
        }
        let mut by_iid = BTreeMap::new();
        for (i, f) in prog.funcs.iter().enumerate() {
            if !f.iid.is_empty() {
                by_iid.insert(f.iid.clone(), i as u32);
            }
        }
        // the name indexes build on first use (see the field comments); one
        // walk over each table, first match wins as a linear `position`
        // would give
        Checker {
            prog,
            cat,
            reps: BTreeMap::new(),
            func_refs,
            by_iid,
            named: false,
            hops: 0,
            glue: 0,
            loose_hops: 0,
            calls: Vec::new(),
            type_state: BTreeMap::new(),
            kept: BTreeMap::new(),
            object_ways: BTreeMap::new(),
            field_by_render: std::cell::OnceCell::new(),
            field_by_name: std::cell::OnceCell::new(),
            const_by_text: std::cell::OnceCell::new(),
            symbol_by_name: std::cell::OnceCell::new(),
            extern_by_name: std::cell::OnceCell::new(),
            port_cache: std::cell::RefCell::new(std::collections::HashMap::new()),
            bounded: std::collections::BTreeSet::new(),
            bounded_any: false,
        }
    }

    fn fields_by_render(&self) -> &std::collections::HashMap<String, u32> {
        self.field_by_render.get_or_init(|| {
            let mut m = std::collections::HashMap::new();
            for (i, f) in self.prog.fields.iter().enumerate() {
                m.entry(solve_field_render(self.prog, f))
                    .or_insert(i as u32);
            }
            m
        })
    }

    fn fields_by_name(&self) -> &std::collections::HashMap<String, u32> {
        self.field_by_name.get_or_init(|| {
            let mut m = std::collections::HashMap::new();
            for (i, f) in self.prog.fields.iter().enumerate() {
                m.entry(f.name.clone()).or_insert(i as u32);
            }
            m
        })
    }

    fn consts_by_text(&self) -> &std::collections::HashMap<String, u32> {
        self.const_by_text.get_or_init(|| {
            let mut m = std::collections::HashMap::new();
            for (i, c) in self.prog.consts.iter().enumerate() {
                m.entry(c.clone()).or_insert(i as u32);
            }
            m
        })
    }

    fn symbols_by_name(&self) -> &std::collections::HashMap<String, u32> {
        self.symbol_by_name.get_or_init(|| {
            let mut m = std::collections::HashMap::new();
            for (i, s) in self.prog.symbols.iter().enumerate() {
                m.entry(s.clone()).or_insert(i as u32);
            }
            m
        })
    }

    fn externs_by_name(&self) -> &std::collections::HashMap<String, u32> {
        self.extern_by_name.get_or_init(|| {
            let mut m = std::collections::HashMap::new();
            for (i, e) in self.prog.externs.iter().enumerate() {
                m.entry(e.clone()).or_insert(i as u32);
            }
            m
        })
    }

    fn rep(&mut self, f: u32, n: u32) -> u32 {
        if !self.reps.contains_key(&f) {
            let func = &self.prog.funcs[f as usize];
            let mut rep: Vec<u32> = (0..func.flow.nodes.len() as u32).collect();
            fn find(rep: &mut [u32], x: u32) -> u32 {
                let mut r = x;
                while rep[r as usize] != r {
                    r = rep[r as usize];
                }
                r
            }
            for s in &func.flow.same {
                let (a, b) = (find(&mut rep, s.a), find(&mut rep, s.b));
                if a != b {
                    rep[a.max(b) as usize] = a.min(b);
                }
            }
            for i in 0..rep.len() as u32 {
                let r = find(&mut rep, i);
                rep[i as usize] = r;
            }
            self.reps.insert(f, rep);
        }
        self.reps[&f][n as usize]
    }

    fn same(&mut self, f: u32, a: u32, b: u32) -> bool {
        self.rep(f, a) == self.rep(f, b)
    }

    /// The concrete types and the value classes of one function: the type
    /// each node holds (the declared one, or the one every copy into it
    /// agrees on), and the classes of what a copy-only node holds (the
    /// copy fixpoint). The checker's replica of the solver's per-function
    /// type state (`solve::local::concrete_types`, `value_classes_of`).
    fn type_state(&mut self, f: u32) -> std::rc::Rc<(Vec<u32>, Vec<Vec<TypeClass>>)> {
        if let Some(t) = self.type_state.get(&f) {
            return t.clone();
        }
        let func = &self.prog.funcs[f as usize];
        let n = func.flow.nodes.len();
        let mut concrete = vec![0u32; n];
        for (i, nd) in func.flow.nodes.iter().enumerate() {
            if nd.type_class() != TypeClass::TypeInterface && nd.r#type != 0 {
                concrete[i] = nd.r#type;
            }
        }
        loop {
            let mut changed = false;
            let mut seen: BTreeMap<u32, Option<u32>> = BTreeMap::new();
            for st in &func.flow.steps {
                if st.op() != Op::Copy {
                    continue;
                }
                let to = st.to as usize;
                if to >= n || func.flow.nodes[to].type_class() != TypeClass::TypeInterface {
                    continue;
                }
                let t = concrete[st.from as usize];
                let e = seen.entry(st.to).or_insert(Some(t));
                if *e != Some(t) {
                    *e = None;
                }
            }
            for (to, t) in seen {
                if let Some(t) = t {
                    if t != 0 && concrete[to as usize] == 0 {
                        concrete[to as usize] = t;
                        changed = true;
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let mut origins: Vec<Vec<u32>> = vec![Vec::new(); n];
        let mut written = vec![false; n];
        for st in &func.flow.steps {
            let to = st.to as usize;
            if to < n {
                if st.op() == Op::Copy && st.content.is_none() {
                    origins[to].push(st.from);
                } else {
                    written[to] = true;
                }
            }
        }
        // a constant says nothing about the other values
        let is_constant = |x: &u32| func.flow.nodes[*x as usize].kind() == NodeKind::NodeConst;
        for from in &mut origins {
            if !from.iter().all(is_constant) {
                from.retain(|x| !is_constant(x));
            }
        }
        let mut classes: Vec<Vec<TypeClass>> = (0..n)
            .map(|i| {
                if written[i] || origins[i].is_empty() {
                    vec![func.flow.nodes[i].type_class()]
                } else {
                    Vec::new()
                }
            })
            .collect();
        let mut round = 0;
        while round < n + 2 {
            round += 1;
            let mut changed = false;
            for (i, o) in origins.iter().enumerate() {
                if written[i] || o.is_empty() {
                    continue;
                }
                for from in o {
                    for c in classes[*from as usize].clone() {
                        if !classes[i].contains(&c) {
                            classes[i].push(c);
                            changed = true;
                        }
                    }
                }
            }
            if !changed {
                break;
            }
        }
        let t = std::rc::Rc::new((concrete, classes));
        self.type_state.insert(f, t.clone());
        t
    }

    /// The stamp the value earns at the node `node` of function `f`: the
    /// barrier names of the node's class or declared type, and — when the
    /// type can hold no text and the access path goes through parts the
    /// type describes — `text_free` and the type stamp. The checker's
    /// replica of the solver's node barrier stamp (`solve::local`), on the
    /// same Flow IR and catalog, so the recomputed marks are the solver's.
    fn node_stamp(&mut self, f: u32, node: u32, path: &VPath) -> Option<Labels> {
        let ts = self.type_state(f);
        let (concrete, classes) = &*ts;
        let func = &self.prog.funcs[f as usize];
        let nd = func.flow.nodes.get(node as usize)?;
        let type_idx = if nd.r#type != 0 {
            nd.r#type
        } else {
            concrete.get(node as usize).copied().unwrap_or(0)
        };
        let path_ok = !path.rest
            && !path.unknown
            && path.items.iter().all(|c| {
                matches!(
                    c.kind(),
                    ContentKind::Field
                        | ContentKind::Element
                        | ContentKind::MapValue
                        | ContentKind::MapKey
                        | ContentKind::Deref
                )
            });
        let mut names: std::collections::BTreeSet<String> = Default::default();
        if !self.cat.barrier_names.is_empty() {
            // one of several values can be of another class
            let classes = classes.get(node as usize).filter(|all| all.len() == 1);
            for c in classes.into_iter().flatten() {
                let name = type_class_name(*c);
                if self.cat.barrier_names.contains(name) {
                    names.insert(name.to_string());
                }
            }
            if type_idx != 0 {
                if let Some(t) = self.prog.types.get(type_idx as usize) {
                    if self.cat.barrier_names.contains(t) {
                        names.insert(t.clone());
                    }
                }
            }
        }
        if self.prog.has_text_free_types
            && type_idx != 0
            && path_ok
            && self.prog.text_free_types.contains(&type_idx)
        {
            names.insert("text_free".to_string());
            if let Some(t) = self.prog.types.get(type_idx as usize) {
                names.insert(format!("simple:{t}"));
            }
        }
        if names.is_empty() {
            None
        } else {
            Some(Labels {
                ty_clear: true,
                ty_add: names.into(),
                ..Labels::default()
            })
        }
    }

    /// The field labels a load of the property earns: the catalog rows that
    /// name the property, whose target type the load's decl types declare.
    /// The closed-set seed mark's condition: the flow's input path at the
    /// endpoint parameter starts with a closed part of that parameter (the
    /// checker's replica of `solve::Solver::closed_seed_mark`, over the
    /// path the walk reads below the source value).
    fn flow_starts_closed(&self, f: u32, param: u32, kind: &str, flow_in: &[Content]) -> bool {
        self.prog.funcs[f as usize]
            .endpoints
            .iter()
            .filter(|e| e.kind == kind)
            .flat_map(|e| e.closed.iter())
            .any(|cp| cp.param == param && starts_closed(flow_in, &cp.path))
    }

    fn field_label_stamp(&self, st: &proto::Step) -> Option<Labels> {
        if st.op() != Op::Load || st.decl_types.is_empty() {
            return None;
        }
        let c = content_of(st.content.as_ref()?);
        if c.kind() != ContentKind::Field {
            return None;
        }
        let prop = self.prog.fields.get(c.payload() as usize)?.name.clone();
        let rules = self.cat.field_labels_index.get(&prop)?;
        let mut out = Labels::none();
        for i in rules {
            let fl = &self.cat.field_labels[*i as usize];
            if !st.decl_types.contains(&fl.target.type_id) {
                continue;
            }
            out = out.then(&fl.labels);
        }
        if out.is_none() {
            None
        } else {
            Some(out)
        }
    }

    /// The node of function `f` that stands for port `p` of the function.
    /// A node scan per call; the result is cached per function and port.
    fn port_nodes(&self, f: u32, port: &str) -> Vec<u32> {
        if let Some(ns) = self.port_cache.borrow().get(&(f, port.to_string())) {
            return ns.clone();
        }
        let ns = self.port_nodes_uncached(f, port);
        self.port_cache
            .borrow_mut()
            .insert((f, port.to_string()), ns.clone());
        ns
    }

    fn port_nodes_uncached(&self, f: u32, port: &str) -> Vec<u32> {
        let func = &self.prog.funcs[f as usize];
        let num = |prefix: &str| -> Option<u32> {
            port.strip_prefix(prefix)?.strip_suffix(')')?.parse().ok()
        };
        let want = |kind: NodeKind, idx: u32| -> Vec<u32> {
            func.flow
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, n)| n.kind() == kind && n.index == idx)
                .map(|(i, _)| i as u32)
                .collect()
        };
        if let Some(k) = num("Param(") {
            return want(NodeKind::NodeParam, k);
        }
        if let Some(k) = num("ArgOut(") {
            return want(NodeKind::NodeParam, k);
        }
        if let Some(j) = num("Return(") {
            return want(NodeKind::NodeReturn, j);
        }
        if port == "Receiver" || port == "ReceiverOut" {
            return want(NodeKind::NodeReceiver, 0);
        }
        if let Some(n) = num("Node(") {
            // the port of a cut: the node the derivation continues from
            return func
                .flow
                .nodes
                .iter()
                .enumerate()
                .filter(|(_, x)| x.index == n)
                .map(|(i, _)| i as u32)
                .collect();
        }
        if let Some(n) = port.strip_prefix('n').and_then(|r| r.parse::<u32>().ok()) {
            // the cut port as the solver writes it: `Port::Node(n)` renders
            // as `n{n}` (algebra/port.rs), and `n` is the position of the
            // node in the function's node list (a step's `from`/`to` name
            // nodes the same way). A write back after the cut takes the
            // value from this node.
            return if (n as usize) < func.flow.nodes.len() {
                vec![n]
            } else {
                Vec::new()
            };
        }
        Vec::new()
    }

    /// The node of the caller that carries the value at call position `pos`
    /// of a site.
    fn site_arg(&self, f: u32, site: u32, pos: u32) -> Option<u32> {
        self.prog.funcs[f as usize].flow.sites[site as usize]
            .args
            .get(pos as usize)
            .copied()
    }

    /// Call position of a callee port, given whether the call has a receiver.
    fn position(has_recv: bool, port: &str) -> Option<u32> {
        let num = |prefix: &str| -> Option<u32> {
            port.strip_prefix(prefix)?.strip_suffix(')')?.parse().ok()
        };
        if port == "Receiver" || port == "ReceiverOut" {
            return Some(0);
        }
        let k = num("Param(").or_else(|| num("ArgOut("))?;
        Some(if has_recv { k + 1 } else { k })
    }

    /// `route` and `tier` come from the caller: the primary record's own
    /// route, or an alternative's (an alternative shares every other field
    /// of the record, and cloning the record per alternative copied its
    /// whole primary route for nothing).
    fn check_route(
        &mut self,
        fd: &JFinding,
        route: &[JHop],
        guesses: &[String],
    ) -> Result<RouteMarks, String> {
        let hops = route;
        // The callees whose solve crossed the facts bound, as the route's
        // own guess set claims them: the solver replaced such a function by
        // its bodyless default, so the typed default hop at a call of it is
        // the route's honest derivation, not a mix with another candidate.
        // A collapsed guess set names the kinds only: any callee may then be
        // the bounded one.
        self.bounded.clear();
        self.bounded_any = false;
        for g in guesses {
            if let Some(rest) = g.strip_prefix("solve-bound: the facts of ") {
                if let Some(name) =
                    rest.strip_suffix(" crossed the solve bound, the function is defaulted")
                {
                    self.bounded.insert(name.to_string());
                }
            } else if g.starts_with("solve-bound:") {
                self.bounded_any = true;
            }
        }
        if hops.is_empty() {
            return Err("the route has no hop".into());
        }
        // A route of the stable form names its functions by iid; a route of
        // a file of the numeric form names them by program index.
        self.named = hops.iter().any(|h| !h.iid.is_empty());
        self.calls.clear();
        let mut w = Walk {
            cur: None,
            path: VPath::empty(),
            loose: false,
            cap_pending: None,
            labels: Labels::none(),
            seed: None,
            flow_in: Vec::new(),
        };
        let mut i = 0;
        self.segment(hops, &mut i, 0, &mut w)?;
        if i != hops.len() {
            return Err(format!("hop {i} is not part of a segment of depth 0"));
        }
        // first and last hop
        // calls that start inside the callee come first: the route opens
        // with the call hop of a source below, then the hops inside it.
        // Glue hops give no value and name no source: skip them too.
        let first_at = hops
            .iter()
            .position(|h| {
                !(matches!(h.kind.as_str(), "cut" | "link" | "dynamic")
                    || (h.kind == "call" && h.input == "start"))
            })
            .unwrap_or(0);
        let first = &hops[first_at];
        let last = &hops[hops.len() - 1];
        if first.kind != "model" || !matches!(first.rule_kind.as_str(), "source" | "endpoint") {
            return Err(format!(
                "the route starts with a {} hop, not a source row",
                first.kind
            ));
        }
        // the part of the source value (see `ports`) is no part of the name of the rule
        let source = fd.source.rule.split(" @ ").next().unwrap_or("");
        if first.rule_kind == "endpoint" {
            let rule = self
                .cat
                .sources
                .get(first.rule_index as usize)
                .ok_or("no such source rule")?;
            let f = self.func_ok(first)?;
            if rule.label() != source || self.prog.funcs[f as usize].name != fd.source.function {
                return Err("the first hop is not the source of the finding".into());
            }
        } else if self.cat.sources[first.rule_index as usize].label() != source
            || first.line != fd.source.line
        {
            return Err("the first hop is not the source of the finding".into());
        }
        if last.kind != "model" || last.rule_kind != "sink" {
            return Err(format!(
                "the route ends with a {} hop, not a sink row",
                last.kind
            ));
        }
        // a field (property) sink reports its `<Type>#<prop>`, not a callee
        let sink_rule = match &self.cat.sinks[last.rule_index as usize].field {
            Some(fl) => fl.spec.clone(),
            None => {
                let callee = &self.cat.sinks[last.rule_index as usize].callee;
                let site = last.site.ok_or("a sink hop without a site")?;
                let func = self.func_ok(last)?;
                if site as usize >= self.prog.funcs[func as usize].sites.len() {
                    return Err("the site is not in the function".into());
                }
                crate::like::row_name(self.prog, callee, self.prog.site_gid(func, site)).to_string()
            }
        };
        if sink_rule != fd.sink.rule || last.line != fd.sink.line {
            return Err("the last hop is not the sink of the finding".into());
        }
        // the finding's class is the row's class or any `sinks_of` class
        // of the row's family: the solve carries the shared rows once, and
        // the per-class decision happens when the findings are written
        let sink = &self.cat.sinks[last.rule_index as usize];
        if sink.class != fd.sink.class && !sink.family.iter().any(|(c, _)| c == &fd.sink.class) {
            return Err(format!(
                "the sink is of class {}, the finding says {}",
                sink.class, fd.sink.class
            ));
        }
        // The marks that this route alone gives: the label state at the
        // sink (the route ends at the sink hop), against the class of the
        // record — the checker's replica of the solver's per-route marks
        // (solve::mod::offer_hit). No finding changes here: the caller
        // compares these with the marks the record claims.
        let state = w.labels.state();
        let ci = self.cat.classes.iter().position(|c| *c == fd.sink.class);
        let barrier: &[crate::catalog::BarrierName] = ci
            .map(|ci| self.cat.class_barriers[ci].as_slice())
            .unwrap_or(&[]);
        let req = ci.map_or(0, |ci| self.cat.class_requires_position[ci]);
        let is_type_stamp = |n: &String| n == "text_free" || n.starts_with("simple:");
        let in_barrier = |n: &String| {
            let bare = n.strip_prefix("simple:").unwrap_or(n);
            barrier.iter().any(|b| b.label_name() == bare)
        };
        let bare_in_barrier: Vec<&String> =
            state.simple.iter().filter(|n| !is_type_stamp(n)).collect();
        let all_bare_in_barrier =
            !bare_in_barrier.is_empty() && bare_in_barrier.iter().all(|n| in_barrier(n));
        let all_simple_in_barrier = !barrier.is_empty() && state.simple.iter().all(in_barrier);
        let text_free_cut = barrier.iter().any(|b| b.label_name() == "text_free")
            && !state.plain
            && state.simple.contains("text_free");
        let type_cut =
            (!barrier.is_empty() && !state.plain && (all_bare_in_barrier || all_simple_in_barrier))
                || text_free_cut;
        let mut value_types: std::collections::BTreeSet<String> = Default::default();
        if type_cut {
            for n in state
                .simple
                .iter()
                .filter(|n| in_barrier(n) || is_type_stamp(n))
            {
                value_types.insert(n.clone());
            }
        }
        for n in state.simple.iter().filter(|n| is_type_stamp(n)) {
            value_types.insert(n.clone());
        }
        Ok(RouteMarks {
            plain: !type_cut,
            value_types,
            position_ok: req == 0 || state.pos & req != 0,
        })
    }

    /// Check the hops at `depth` from `*i` until a hop of lower depth.
    fn segment(
        &mut self,
        hops: &[JHop],
        i: &mut usize,
        depth: u32,
        w: &mut Walk,
    ) -> Result<(), String> {
        while *i < hops.len() && hops[*i].depth >= depth {
            let h = &hops[*i];
            if h.depth > depth {
                return Err(format!("hop {} is deeper than its call", *i));
            }
            let idx = *i;
            *i += 1;
            self.hops += 1;
            self.hop(hops, idx, i, w)
                .map_err(|e| format!("hop {idx} ({}: {}): {e}", h.kind, h.text))?;
        }
        Ok(())
    }

    /// The function a hop names: by its repo-qualified iid (the stable
    /// form), else by its program index (a file of the numeric form). The
    /// symbol must match either way.
    fn func_ok(&self, h: &JHop) -> Result<u32, String> {
        let f = if !h.iid.is_empty() {
            *self.by_iid.get(&h.iid).ok_or_else(|| {
                format!(
                    "the hop names no function of the program: its iid is {}",
                    h.iid.replace('\u{1}', "\\x01")
                )
            })?
        } else if (h.fid as usize) < self.prog.funcs.len() {
            h.fid
        } else {
            return Err("the hop names no function of the program".into());
        };
        if self.prog.funcs[f as usize].name != h.function {
            return Err("the function name of the hop is not the function of its id".into());
        }
        Ok(f)
    }

    /// The callee a hop names: by name (the repo-qualified iid of a
    /// function of the program, or the name of an extern), else by its
    /// number in the one space of functions and externs (a file of the
    /// numeric form).
    fn callee_ok(&self, h: &JHop) -> Result<Callee, String> {
        if let Some(name) = &h.callee_name {
            if let Some(&g) = self.by_iid.get(name) {
                return Ok(Callee::Func(g));
            }
            if let Some(&i) = self.externs_by_name().get(name) {
                return Ok(Callee::Extern(i));
            }
            return Err(format!(
                "the hop names no function or extern of the program: its callee is {name}"
            ));
        }
        let Some(id) = h.callee else {
            return Err("the hop names no callee".into());
        };
        if (id as usize) < self.prog.funcs.len() {
            Ok(Callee::Func(id))
        } else if let Some(i) = id.checked_sub(self.prog.funcs.len() as u32) {
            if (i as usize) < self.prog.externs.len() {
                Ok(Callee::Extern(i))
            } else {
                Err("the callee is outside the program".into())
            }
        } else {
            Err("the callee is outside the program".into())
        }
    }

    fn hop(
        &mut self,
        hops: &[JHop],
        idx: usize,
        i: &mut usize,
        w: &mut Walk,
    ) -> Result<(), String> {
        let h = &hops[idx];
        let f = self.func_ok(h)?;
        let loose = std::mem::take(&mut w.loose);
        // only the call hop directly after a capture load may use it
        let cap_pending = std::mem::take(&mut w.cap_pending);
        if loose {
            self.loose_hops += 1;
        }
        match h.kind.as_str() {
            "writeback" if h.step.is_none() && h.callee_name.is_none() && h.callee.is_none() => {
                // the written place is below the captured variable of the
                // function value, which sits under the path of the hop
                self.glue += 1;
                for t in h.path.split('.').rev() {
                    let c = self.content_token_named(t, self.named);
                    w.path = w
                        .path
                        .store(c.ok_or("a captured variable with a path that is no path")?);
                }
                w.cur = None;
                w.loose = true;
                Ok(())
            }
            "writeback" if h.step.is_none() => self.kept(h, f, w, loose),
            "step" | "writeback" => {
                let step_i = h.step.ok_or("a step hop without a step")? as usize;
                let func = &self.prog.funcs[f as usize];
                let st = func
                    .flow
                    .steps
                    .get(step_i)
                    .ok_or("the step is not in the function")?;
                let back = h.kind == "writeback";
                let (take, give) = if back {
                    (st.to, st.from)
                } else {
                    (st.from, st.to)
                };
                if let Some((cf, cn)) = w.cur {
                    if cf != f || !self.same(f, cn, take) {
                        return Err(format!(
                            "the step takes n{take}, but the previous hop gave n{cn} (function {cf})"
                        ));
                    }
                } else if !loose {
                    return Err("the step has no value to take".into());
                }
                let p = &w.path;
                let np = match (st.op(), back) {
                    (Op::Copy, false) => {
                        // A copy guarded by a constant test whose outcome
                        // says the value holds one of the constants (or one
                        // of the keys the map can hold) passes like any
                        // copy: the value it gives carries the `closed_set`
                        // mark, which the labels of the route report; the
                        // classes that list `closed_set` cut it. A route
                        // through the guarded copy is a normal step here.
                        if let Some(c) = &st.clear {
                            if p.starts_with(content_of(c)) {
                                return Err(
                                    "the copy clears the content that the value is under".into()
                                );
                            }
                        }
                        p.clone()
                    }
                    // a write through the copy of a reference is a write
                    // through the reference; the copy that makes a new
                    // version of a cell is another cell, and shares only
                    // what is behind the other contents of the cell
                    (Op::Copy, true) => {
                        let other = st.clear.as_ref().map(content_of);
                        if st.guard.is_some()
                            || other.is_some_and(|c| {
                                p.starts_with(c) || (p.items.len() < 2 && !p.rest && !p.unknown)
                            })
                        {
                            return Err("a write cannot go back over this copy".into());
                        }
                        p.clone()
                    }
                    (Op::Load, false) => p
                        .load(content_of(
                            st.content.as_ref().ok_or("a load without content")?,
                        ))
                        .ok_or("the load reads a sibling of the content that the value is under")?,
                    (Op::Store, false) => p.store(content_of(
                        st.content.as_ref().ok_or("a store without content")?,
                    )),
                    (Op::Load, true) => p.store(content_of(
                        st.content.as_ref().ok_or("a load without content")?,
                    )),
                    // a write below the place that holds an object is a
                    // write into the object
                    (Op::Store, true) => p
                        .load(content_of(
                            st.content.as_ref().ok_or("a store without content")?,
                        ))
                        .ok_or("the write is not below the place that holds the object")?,
                    (Op::Derive, false) => match st.how() {
                        DeriveHow::DeriveConvert | DeriveHow::DeriveSlice => p.clone(),
                        DeriveHow::DeriveConcat
                        | DeriveHow::DeriveOther
                        | DeriveHow::DeriveLocalPath => VPath::empty(),
                        DeriveHow::DeriveTypeName | DeriveHow::DeriveAddress => VPath::empty(),
                        _ => return Err("an arithmetic derive carries no taint".into()),
                    },
                    // a slice of an array and a named form of a reference
                    // are the same memory
                    (Op::Derive, true)
                        if matches!(
                            st.how(),
                            DeriveHow::DeriveConvert | DeriveHow::DeriveSlice
                        ) =>
                    {
                        p.clone()
                    }
                    (Op::Derive, true) => return Err("a derive cannot be a write back".into()),
                };
                w.path = np;
                w.cur = Some((f, give));
                // the marks the route earns at this step (the checker's
                // replicas of the solver's stamps, `solve::local`): a copy
                // under a passing constant-test guard (EQUALS, MAP_KEYS)
                // marks the value `closed_set`; a %T/%p derive marks it
                // `content_free` and the `start` position.
                if st.op() == Op::Copy && !back {
                    if let Some(g) = &st.guard {
                        if g.test != 0 {
                            if let Some(t) = func.flow.tests.get((g.test - 1) as usize) {
                                if (t.kind == proto::ConstTestKind::ConstTestEquals as i32
                                    || t.kind == proto::ConstTestKind::ConstTestMapKeys as i32)
                                    && crate::ir::const_test_one_of(t, g.outcome())
                                {
                                    w.labels = w.labels.then(&crate::solve::closed_set_label());
                                }
                            }
                        }
                    }
                }
                if st.op() == Op::Derive
                    && !back
                    && matches!(
                        st.how(),
                        DeriveHow::DeriveTypeName | DeriveHow::DeriveAddress
                    )
                {
                    w.labels = w.labels.then(&Labels {
                        pos_add: crate::algebra::POS_START,
                        ty_clear: true,
                        ty_add: ["content_free".to_string()].into_iter().collect(),
                        ..Labels::default()
                    });
                }
                if st.op() == Op::Derive && !back && st.how() == DeriveHow::DeriveLocalPath {
                    w.labels = w.labels.then(&Labels {
                        ty_clear: true,
                        ty_add: ["local_path".to_string()].into_iter().collect(),
                        ..Labels::default()
                    });
                }
                // the input path of the flow at the endpoint parameter (the
                // checker's replica of the path the solver's seed mark
                // decides on): every load below the source value grows it,
                // and the mark rides from the load that enters a closed
                // part on
                if st.op() == Op::Load && !back {
                    if let Some(c) = st.content.as_ref() {
                        w.flow_in.push(content_of(c));
                    }
                    let marked = match &w.seed {
                        Some(sd) => {
                            self.flow_starts_closed(sd.func, sd.param, &sd.kind, &w.flow_in)
                        }
                        None => false,
                    };
                    if marked {
                        w.labels = w.labels.then(&crate::solve::closed_set_label());
                    }
                }
                // the label machine: the value sits at the node it landed
                // on (its barrier stamps apply from here on), and a load
                // of a catalog field earns the field's labels
                if let Some(stamp) = self.node_stamp(f, give, &w.path) {
                    w.labels = w.labels.then(&stamp);
                }
                if let Some(stamp) = self.field_label_stamp(st) {
                    if st.op() == Op::Load && !back {
                        w.labels = w.labels.then(&stamp);
                    }
                }
                Ok(())
            }
            "seed" => {
                // the start of a derivation inside a function: a parameter port
                let nodes = self.port_nodes(f, &h.input);
                if let Some(&n) = nodes.first() {
                    if let Some((cf, cn)) = w.cur {
                        // a cut broke the derivation chain: the node that the
                        // value came from is not known past it
                        if !w.path.unknown
                            && (cf != f || !nodes.iter().any(|&m| self.same(f, cn, m)))
                        {
                            return Err(format!(
                                "the seed {} is not the node that the call gave (n{cn})",
                                h.input
                            ));
                        }
                    }
                    w.cur = Some((f, n));
                    if let Some(stamp) = self.node_stamp(f, n, &w.path) {
                        w.labels = w.labels.then(&stamp);
                    }
                } else {
                    // a function-value port or a global: glue
                    self.glue += 1;
                    w.cur = None;
                    w.loose = true;
                }
                Ok(())
            }
            "cut" => {
                self.glue += 1;
                // From the cut on the route names no access path: the row that
                // the limit cut holds any input path. The cut names the port
                // the derivation continues from. A cut at a node (`n{k}`) —
                // the solver's `Port::Node(n)` — names the node the
                // derivation continues from: the value is anchored there, so
                // the hops after the cut stay checked. A cut at a named port
                // (`Param(i)`, a return, a receiver) names the origin of the
                // fact the limit cut, not where the derivation continues: the
                // value that flows is already anchored (the route names the
                // cut where it happened — the proof hops of the arrival come
                // before it, the hops that the cut row feeds come after), so
                // the checker keeps it; a route that carries no value yet
                // takes the anchor. A port that holds no node at all leaves
                // the value-less indulgence.
                w.path = VPath {
                    items: Vec::new(),
                    rest: true,
                    unknown: true,
                };
                let names_node = h
                    .input
                    .strip_prefix('n')
                    .is_some_and(|r| r.parse::<u32>().is_ok());
                if names_node || w.cur.is_none() {
                    let nodes = self.port_nodes(f, &h.input);
                    if let Some(&n) = nodes.first() {
                        w.cur = Some((f, n));
                    }
                }
                // A cut hop consumes the value-less indulgence on purpose: a
                // route may not take an unanchored value after a hop that
                // names no node (tests/check_mutations.rs pins this).
                Ok(())
            }
            "dynamic" => {
                self.glue += 1;
                // The load of a captured variable names the full load path:
                // the location of the function value and the capture. Each
                // content comes off the access path, like the solver's load
                // row. The call of the function value must give the value to
                // the parameter of that capture.
                if !h.input.is_empty() {
                    // The load path may end in `*`: the row that made the
                    // capture load was cut (the guess `widened` pays for it),
                    // and reads every path that extends the named contents.
                    let mut items = Vec::new();
                    let mut below = false;
                    for t in h.input.split('.') {
                        if t == "*" {
                            below = true;
                            continue;
                        }
                        items.push(
                            self.content_token_named(t, self.named)
                                .ok_or("a dynamic hop with a path that is no path")?,
                        );
                    }
                    let cap = items
                        .last()
                        .copied()
                        .filter(|c| c.kind() == ContentKind::Capture);
                    for c in items {
                        w.path = w.path.load(c).ok_or(
                            "the capture load takes a path, but the value is not under it",
                        )?;
                    }
                    if below {
                        w.path.rest = true;
                    }
                    w.cap_pending = cap;
                }
                w.cur = None;
                w.loose = true;
                Ok(())
            }
            "link" => {
                self.glue += 1;
                w.cur = None;
                w.loose = true;
                Ok(())
            }
            "model" => self.model(h, f, w, loose),
            "default" => {
                // A remote client call's typed default leaf is a Default
                // hop whose text starts with "remote: " and that carries
                // the site (as Call hops do): the checker joins (function,
                // site) to the Flow IR Site and sees `remote = true`. The
                // shape checks are the default's, and the callee must have
                // no catalog row (the row would win, no guess).
                if h.text.starts_with("remote: ") {
                    let si = h.site.ok_or("a remote default hop without a site")?;
                    let site = self.prog.funcs[f as usize]
                        .sites
                        .get(si as usize)
                        .ok_or("the remote default names no site of the function")?;
                    if !site.remote {
                        return Err("the remote default names a site that is not remote".into());
                    }
                }
                let callee = self.callee_ok(h)?;
                let name = self.prog.callee_name(callee);
                if let Callee::Func(g) = callee {
                    if self.prog.funcs[g as usize].has_body()
                        && !self.bounded.contains(name)
                        && !self.bounded_any
                    {
                        return Err("the callee has a body: no typed default".into());
                    }
                }
                // the call hop that holds the default says which value goes
                // where; the default must be the one it names
                let ctx = self
                    .calls
                    .last()
                    .ok_or("a default hop that is not inside a call hop")?;
                // ONE rule for the solver and the checker: which parts of
                // the typed default the callee gets (`Catalog::default_parts`),
                // on the same names the solver matched the rows with.
                let gsite = self.prog.site_gid(f, ctx.site);
                // A function value that the call gets is no method of the
                // interface that the call names.
                let candidates = &self.prog.funcs[f as usize].sites[ctx.site as usize].candidates;
                let names = if candidates.iter().any(|c| c.callee == callee) {
                    crate::solve::row_names(self.prog, self.cat, gsite, name)
                } else {
                    vec![name.to_string()]
                };
                let into_result = ctx.output.starts_with("Return(");
                match self.cat.default_parts(&names) {
                    crate::catalog::DefaultParts::None => {
                        return Err("the callee has a catalog row: no typed default".into())
                    }
                    crate::catalog::DefaultParts::ResultOnly if !into_result => return Err(
                        "the callee has only source or sink rows: the default has no leaf_out part"
                            .into(),
                    ),
                    _ => {}
                }
                if ctx.callee != callee {
                    return Err("the default is for another callee than the call hop".into());
                }
                let want_in = Port::at_position(ctx.has_receiver, h.arg);
                let want_out = if into_result {
                    Port::Return(h.result)
                } else {
                    Port::out_at_position(ctx.has_receiver, h.result)
                };
                if format!("{want_in:?}") != ctx.input || format!("{want_out:?}") != ctx.output {
                    return Err(format!(
                        "the default goes from {want_in:?} to {want_out:?}, the call hop from {} to {}",
                        ctx.input, ctx.output
                    ));
                }
                // The typed default row reads any input path and returns the
                // value as a whole: the output path is empty. A cut before
                // the default left the path unknown — the route names no
                // access path from the cut on, and a store after the default
                // must not bring a concrete one back.
                w.path = w
                    .path
                    .through_row(&[], &[], false)
                    .ok_or("the default row takes any input path")?;
                Ok(())
            }
            "call" => self.call(hops, idx, i, f, w, loose, cap_pending),
            other => Err(format!("unknown hop kind {other}")),
        }
    }

    /// A write below the place where the callee of a call keeps an argument
    /// is a write into the argument. The checker looks for the way of the
    /// argument to that place in the body of the callee.
    fn kept(&mut self, h: &JHop, f: u32, w: &mut Walk, loose: bool) -> Result<(), String> {
        let si = h.site.ok_or("a kept argument without a call site")?;
        let Callee::Func(g) = self.callee_ok(h)? else {
            return Err("a callee without a body keeps no argument".into());
        };
        let site = self.prog.funcs[f as usize]
            .flow
            .sites
            .get(si as usize)
            .ok_or("the site is not in the function")?
            .clone();
        let mut items = Vec::new();
        for t in h.path.split('.').filter(|t| !t.is_empty() && *t != "e") {
            items.push(
                self.content_token_named(t, self.named)
                    .ok_or("a kept argument with a path that is no path")?,
            );
        }
        for c in &items {
            w.path = w
                .path
                .load(*c)
                .ok_or("the write is not below the place that keeps the argument")?;
        }
        // the port, and the path to the object below it
        let (input, below) = h.input.split_once(' ').unwrap_or((&h.input, ""));
        let mut object = Vec::new();
        for t in below.split('.').filter(|t| !t.is_empty()) {
            object.push(
                self.content_token_named(t, self.named)
                    .ok_or("a kept object with a path that is no path")?,
            );
        }
        for c in object.iter().rev() {
            w.path = w.path.store(*c);
        }
        if !self.keeps(g, input, &object, &h.output, &items) {
            return Err(format!(
                "the callee does not keep {} at {} {}",
                h.input, h.output, h.path
            ));
        }
        if loose
            || w.cur.is_none()
            || Self::of_function_value(input)
            || Self::of_function_value(&h.output)
        {
            // the call of a function value: its nodes have no names here
            self.glue += 1;
            w.cur = None;
            w.loose = true;
            return Ok(());
        }
        let has_recv = site.has_receiver && site.dispatch() != proto::Dispatch::FuncValue;
        let node = |port: &str| -> Option<u32> {
            if let Some(j) = port
                .strip_prefix("Return(")
                .and_then(|x| x.strip_suffix(')'))
            {
                return site.results.get(j.parse::<usize>().ok()?).copied();
            }
            site.args
                .get(Self::position(has_recv, port)? as usize)
                .copied()
        };
        // a captured variable follows the parameters; the function that made
        // the closure stored it there
        let ndecl = self.prog.funcs[g as usize].ndecl;
        let capture =
            |port: &str| Self::position(has_recv, port)?.checked_sub(ndecl + has_recv as u32);
        let captured = |k: u32| -> Option<u32> {
            let flow = &self.prog.funcs[f as usize].flow;
            let mut made = flow.steps.iter().filter(|st| {
                let closure = &flow.nodes[st.to as usize];
                st.op() == Op::Store
                    && st.content.as_ref().map(content_of) == Some(self.prog.captures.place(g, k))
                    && closure.kind() == NodeKind::NodeFuncRef
                    && closure.func == self.prog.funcs[g as usize].iid
            });
            made.next()
                .filter(|_| made.next().is_none())
                .map(|st| st.from)
        };
        let place = |port: &str| match capture(port) {
            Some(k) => captured(k).ok_or(true),
            None => node(port).ok_or(false),
        };
        let (from, to) = match (place(&h.output), place(input)) {
            (Ok(from), Ok(to)) => (from, to),
            (Err(false), _) | (_, Err(false)) => {
                return Err("the call has no value for a kept argument".into());
            }
            _ => {
                // another function made the closure
                self.glue += 1;
                w.cur = None;
                w.loose = true;
                return Ok(());
            }
        };
        if let Some((cf, cn)) = w.cur {
            if cf != f || !self.same(f, cn, from) {
                return Err(format!(
                    "the call keeps the argument in n{from}, but the previous hop gave n{cn} (function {cf})"
                ));
            }
        }
        w.cur = Some((f, to));
        Ok(())
    }

    /// The nodes of a port of `g`. For a port of a function value that `g`
    /// calls: what each call of a function value gets or gives at this place.
    fn input_nodes(&self, g: u32, port: &str) -> Vec<u32> {
        let Some((_, place)) = port
            .rsplit_once('.')
            .filter(|_| Self::of_function_value(port))
        else {
            return self.port_nodes(g, port);
        };
        let number = |p: &str| {
            place
                .strip_prefix(p)?
                .trim_end_matches([')', ']'])
                .parse::<usize>()
                .ok()
        };
        let calls = self.prog.funcs[g as usize]
            .flow
            .sites
            .iter()
            .filter(|s| s.dispatch() == proto::Dispatch::FuncValue);
        let at = |s: &proto::Site| match number("Parameter(") {
            Some(k) => s.args.get(k).copied(),
            None => s.results.get(number("ReturnValue[").unwrap_or(0)).copied(),
        };
        calls.filter_map(at).collect()
    }

    /// Is this the name of a parameter or a result of a function value?
    fn of_function_value(port: &str) -> bool {
        port.contains(".Parameter(") || port.contains(".ReturnValue")
    }

    /// Does the body of `g` keep the object that `input` holds under `object`
    /// at `output` under `path`? A walk over the steps that keep the object. A call inside the
    /// body that takes the object can keep it in a way this walk does not
    /// read: then the answer is yes, and the hop counts as glue.
    fn keeps(
        &mut self,
        g: u32,
        input: &str,
        object: &[Content],
        output: &str,
        path: &[Content],
    ) -> bool {
        let key = (
            g,
            input.to_string(),
            object.to_vec(),
            output.to_string(),
            path.to_vec(),
        );
        let known = self.kept.get(&key).copied();
        let (found, in_call) =
            known.unwrap_or_else(|| self.keep_walk(g, input, object, output, path));
        self.kept.insert(key, (found, in_call));
        if !found && in_call {
            self.glue += 1;
        }
        found || in_call
    }

    /// The walk of `keeps`: whether it found the way, and whether a call takes
    /// the object. A walk over `KEPT_STATES` says the same as a call: the
    /// object can be kept in a way that was not read.
    fn keep_walk(
        &mut self,
        g: u32,
        input: &str,
        object: &[Content],
        output: &str,
        path: &[Content],
    ) -> (bool, bool) {
        let ways = self.object_ways(g);
        let ends: Vec<u32> = self
            .input_nodes(g, output)
            .into_iter()
            .map(|n| self.rep(g, n))
            .collect();
        let mut work: Vec<(u32, Vec<Content>)> = self
            .input_nodes(g, input)
            .into_iter()
            .map(|n| (self.rep(g, n), object.to_vec()))
            .collect();
        let mut seen: BTreeSet<(u32, Vec<Content>)> = BTreeSet::new();
        // a function value that only a callee of `g` calls has no node here
        let mut in_call = work.is_empty() && Self::of_function_value(input)
            || ends.is_empty() && Self::of_function_value(output);
        // two places that hold one object after the call: the object can be
        // older than both, so the walk goes to each name of it
        let after =
            input.starts_with("Return(") || input.starts_with("ArgOut(") || input == "ReceiverOut";
        while let Some((n, p)) = work.pop() {
            if seen.len() >= KEPT_STATES {
                return (false, true);
            }
            if !seen.insert((n, p.clone())) {
                continue;
            }
            if ends.contains(&n)
                && p.len() == path.len()
                && p.iter().zip(path).all(|(a, b)| ck_matches(*a, *b))
            {
                return (true, in_call);
            }
            in_call |= ways.given.contains(&n) || after && ways.made.contains(&n);
            let names = ways.names.get(&n).into_iter().flatten().filter(|_| after);
            for (to, c, put) in ways.steps.get(&n).into_iter().flatten().chain(names) {
                let q = match (c, put) {
                    (None, _) => p.clone(),
                    (Some(c), true) if fits_below(*c, &p) => [&[*c], &p[..]].concat(),
                    (Some(c), false) if p.first().is_some_and(|h| ck_matches(*h, *c)) => {
                        p[1..].to_vec()
                    }
                    _ => continue,
                };
                work.push((*to, q));
            }
            // what is put into an object is in each place that holds the object
            if !p.is_empty() {
                for (from, c) in ways
                    .holders
                    .get(&n)
                    .into_iter()
                    .flatten()
                    .filter(|(_, c)| fits_below(*c, &p))
                {
                    work.push((*from, [&[*c], &p[..]].concat()));
                }
            }
        }
        (false, in_call)
    }

    fn object_ways(&mut self, g: u32) -> std::rc::Rc<ObjectWays> {
        if let Some(w) = self.object_ways.get(&g) {
            return w.clone();
        }
        let prog = self.prog;
        let flow = &prog.funcs[g as usize].flow;
        let mut out = ObjectWays::default();
        for st in &flow.steps {
            let (from, to) = (self.rep(g, st.from), self.rep(g, st.to));
            let content = st.content.as_ref().map(content_of);
            let same = st.op() == Op::Copy
                || (st.op() == Op::Derive
                    && matches!(st.how(), DeriveHow::DeriveConvert | DeriveHow::DeriveSlice));
            match (st.op(), content) {
                _ if same => {
                    out.steps.entry(from).or_default().push((to, None, false));
                    out.names.entry(to).or_default().push((from, None, false));
                }
                (Op::Store, Some(c)) => {
                    out.steps.entry(from).or_default().push((to, Some(c), true));
                    out.names
                        .entry(to)
                        .or_default()
                        .push((from, Some(c), false));
                }
                (Op::Load, Some(c)) => {
                    out.steps
                        .entry(from)
                        .or_default()
                        .push((to, Some(c), false));
                    out.names.entry(to).or_default().push((from, Some(c), true));
                    out.holders.entry(to).or_default().push((from, c));
                }
                _ => {}
            }
        }
        out.given = flow
            .sites
            .iter()
            .flat_map(|s| &s.args)
            .map(|n| self.rep(g, *n))
            .collect();
        out.made = flow
            .sites
            .iter()
            .flat_map(|s| &s.results)
            .map(|n| self.rep(g, *n))
            .collect();
        let out = std::rc::Rc::new(out);
        self.object_ways.insert(g, out.clone());
        out
    }

    fn model(&mut self, h: &JHop, f: u32, w: &mut Walk, loose: bool) -> Result<(), String> {
        if h.rule_kind == "endpoint" {
            let param = h.arg;
            let rule = self
                .cat
                .sources
                .get(h.rule_index as usize)
                .ok_or("no such source rule")?;
            let kind = rule
                .endpoint
                .as_ref()
                .ok_or("the rule is not an endpoint rule")?;
            let entry = self.prog.funcs[f as usize]
                .endpoints
                .iter()
                .find(|e| e.kind == *kind && e.params.contains(&param))
                .ok_or("the function does not declare this parameter as input")?;
            let node = self
                .port_nodes(f, &format!("Param({param})"))
                .first()
                .copied()
                .ok_or("the parameter has no node")?;
            w.cur = Some((f, node));
            let starts = entry.starts(param, &rule.out.path);
            let start = starts
                .get(h.result as usize)
                .ok_or("the entry has no such part of the request")?;
            w.path = VPath::of(start.at.items());
            // A whole-parameter rule keeps the value at the parameter: the
            // flows below it decide the closed-set seed mark by their
            // input path at the parameter (tracked from here on). A rule
            // on a part re-bases every flow to the rule's path: its mark
            // is the one below, decided by the rule's path alone.
            let whole = rule.out.path.items().is_empty() && !rule.out.path.rest();
            if whole {
                w.seed = Some(SeedFrame {
                    func: f,
                    param,
                    kind: kind.clone(),
                });
                w.flow_in = start.input.items().to_vec();
            } else {
                w.seed = None;
            }
            // the source row starts where the catalog says its value sits
            if rule.position != 0 {
                w.labels = w.labels.then(&Labels::position(rule.position));
            }
            // A closed part of this parameter that the rule's path starts
            // with: the source row carries the closed-set mark (the
            // checker's replica of the solver's endpoint stamp,
            // `solve::local`; `solve::path_starts_closed`).
            if self.prog.funcs[f as usize]
                .endpoints
                .iter()
                .filter(|e| e.kind == *kind)
                .flat_map(|e| e.closed.iter())
                .any(|cp| {
                    cp.param == param && crate::solve::path_starts_closed(&rule.out.path, &cp.path)
                })
            {
                w.labels = w.labels.then(&crate::solve::closed_set_label());
            }
            if let Some(stamp) = self.node_stamp(f, node, &w.path) {
                w.labels = w.labels.then(&stamp);
            }
            return Ok(());
        }
        // A field (property) hop: no call site; the hop carries the
        // LOAD/STORE step, and the checker verifies it against the step.
        if h.site.is_none() {
            if let Some(step) = h.step {
                return self.field_model(h, f, step, w, loose);
            }
        }
        let site = h.site.ok_or("a model hop without a site")?;
        let func = &self.prog.funcs[f as usize];
        let s = func
            .flow
            .sites
            .get(site as usize)
            .ok_or("the site is not in the function")?
            .clone();
        let gsite = self.prog.site_gid(f, site);
        // `row_names` only reads the program tables and the catalog (names of
        // methods and of the interfaces that a type satisfies): it holds no
        // solver state and does no search, so the checker does not repeat the
        // solver's reasoning by calling it.
        let mut cands: Vec<String> = Vec::new();
        for c in &func.sites[site as usize].candidates {
            let name = self.prog.callee_name(c.callee);
            cands.extend(crate::solve::row_names(self.prog, self.cat, gsite, name));
        }
        cands.extend(func.sites[site as usize].interface_method.clone());
        match h.rule_kind.as_str() {
            "source" => {
                let r = self
                    .cat
                    .sources
                    .get(h.rule_index as usize)
                    .ok_or("no such source rule")?;
                let is_rule = |n: &String| {
                    r.names_calls() && self.cat.is_rule_for(&r.callee, r.every_version, n)
                };
                if !cands.iter().any(is_rule) {
                    return Err("the rule does not name a callee of the site".into());
                }
                let node = match r.out.slot {
                    Slot::Return(j) => s.results.get(j as usize).copied(),
                    Slot::Arg(n) | Slot::ArgOut(n) => s.args.get(n as usize).copied(),
                    Slot::CallParam(..) | Slot::CallReturn(..) => None,
                }
                .ok_or("the source slot is not in the call")?;
                w.cur = Some((f, node));
                w.path = VPath::of(r.out.path.items());
                if r.position != 0 {
                    w.labels = w.labels.then(&Labels::position(r.position));
                }
                if let Some(stamp) = self.node_stamp(f, node, &w.path) {
                    w.labels = w.labels.then(&stamp);
                }
                Ok(())
            }
            "sink" => {
                let r = self
                    .cat
                    .sinks
                    .get(h.rule_index as usize)
                    .ok_or("no such sink rule")?;
                if !cands
                    .iter()
                    .any(|n| self.cat.is_rule_for(&r.callee, r.every_version, n))
                {
                    return Err("the rule does not name a callee of the site".into());
                }
                let node = *s
                    .args
                    .get(r.arg as usize)
                    .ok_or("the sink argument is not in the call")?;
                if let Some((cf, cn)) = w.cur {
                    if cf != f || !self.same(f, cn, node) {
                        return Err(format!("the sink reads n{node}, but the value is at n{cn}"));
                    }
                } else if !loose {
                    return Err("the sink has no value to take".into());
                }
                if !w.path.meets(r.path.items()) {
                    return Err("the path of the value does not meet the path of the sink".into());
                }
                Ok(())
            }
            "summary" => {
                let r = self
                    .cat
                    .summaries
                    .get(h.rule_index as usize)
                    .ok_or("no such summary rule")?;
                // the rule must name the callee of the call hop that holds it,
                // and read and write the ports that the call hop names
                let ctx = self
                    .calls
                    .last()
                    .ok_or("a summary hop that is not inside a call hop")?;
                if h.site != Some(ctx.site) {
                    return Err("the summary is for another site than the call hop".into());
                }
                let callee_name = self.prog.callee_name(ctx.callee).to_string();
                let names = crate::solve::row_names(self.prog, self.cat, gsite, &callee_name);
                if !names
                    .iter()
                    .any(|n| self.cat.is_rule_for(&r.callee, r.every_version, n))
                {
                    return Err("the rule does not name the callee of the call hop".into());
                }
                let place_port = |p: &Place| match p.slot {
                    Slot::Arg(n) => Port::at_position(ctx.has_receiver, n),
                    Slot::ArgOut(n) => Port::out_at_position(ctx.has_receiver, n),
                    Slot::Return(j) => Port::Return(j),
                    Slot::CallParam(n, k) => {
                        let func = self.called_place(gsite, p);
                        Port::call_at_position(ctx.has_receiver, n, func, Cont::Parameter(k))
                    }
                    Slot::CallReturn(n, j) => {
                        let func = self.called_place(gsite, p);
                        Port::call_at_position(ctx.has_receiver, n, func, Cont::result(j))
                    }
                };
                // the call hop has the names of the fields and keys
                let name = |p: &Place| crate::solve::port_token(self.prog, &place_port(p));
                let (row_in, row_out) = (name(&r.from), name(&r.to));
                if row_in != ctx.input || row_out != ctx.output {
                    return Err(format!(
                        "the row goes from {row_in} to {row_out}, the call hop from {} to {}",
                        ctx.input, ctx.output
                    ));
                }
                let np = w
                    .path
                    .through_row(r.from.path.items(), r.to.path.items(), r.keeps_value)
                    .ok_or("the path of the value does not meet the input path of the row")?;
                w.path = np;
                Ok(())
            }
            other => Err(format!("unknown rule kind {other}")),
        }
    }

    /// Where the function sits that a library function calls, with the keys
    /// that the arguments of the call give.
    fn called_place(&self, gsite: u32, p: &Place) -> Path {
        if p.func_keyed.is_empty() {
            return p.func;
        }
        let (f, site) = self.prog.site_of_gid(gsite);
        let flow = &self.prog.funcs[f as usize].flow;
        let (origins, args) = (
            argument_keys::origins(flow),
            &flow.sites[site as usize].args,
        );
        argument_keys::at_call(self.cat, p.func, &p.func_keyed, |arg| {
            argument_keys::key_of(self.prog, flow, &origins, *args.get(arg as usize)?)
        })
    }

    /// A field (property) hop: the LOAD/STORE step of a property row. The
    /// checker verifies the step, the field and the decl types, and names
    /// the reason on a mismatch.
    fn field_model(
        &mut self,
        h: &JHop,
        f: u32,
        step: u32,
        w: &mut Walk,
        loose: bool,
    ) -> Result<(), String> {
        let st = self.prog.funcs[f as usize]
            .flow
            .steps
            .get(step as usize)
            .ok_or("the step is not in the function")?
            .clone();
        let content = st.content.as_ref().ok_or("the step has no content")?;
        let c = crate::ir::content_of(content);
        if c.kind() != crate::algebra::ContentKind::Field {
            return Err("the step does not read a field".into());
        }
        let prop = self
            .prog
            .fields
            .get(c.payload() as usize)
            .map(|x| x.name.clone())
            .unwrap_or_default();
        let type_names = |ts: &[u32]| -> Vec<String> {
            ts.iter()
                .map(|&t| {
                    self.prog
                        .types
                        .get(t as usize)
                        .cloned()
                        .unwrap_or_else(|| format!("type{t}"))
                })
                .collect()
        };
        match h.rule_kind.as_str() {
            "source" => {
                let r = self
                    .cat
                    .sources
                    .get(h.rule_index as usize)
                    .ok_or("no such source rule")?;
                let ft = r.field.as_ref().ok_or("the rule is not a field row")?;
                if st.op() != proto::Op::Load {
                    return Err(format!("the step is not a LOAD of {prop}"));
                }
                if prop != ft.prop {
                    return Err(format!("the step reads {prop}, the row names {}", ft.prop));
                }
                if !st.decl_types.contains(&ft.type_id) {
                    return Err(format!(
                        "the step's decl_types are {:?}, the row names {}",
                        type_names(&st.decl_types),
                        ft.spec
                    ));
                }
                // the loaded value, or the part that the row names: all of it
                w.cur = Some((f, st.to));
                w.path = VPath {
                    items: r.out.path.items().to_vec(),
                    rest: true,
                    unknown: false,
                };
                if r.position != 0 {
                    w.labels = w.labels.then(&Labels::position(r.position));
                }
                if let Some(stamp) = self.node_stamp(f, st.to, &w.path) {
                    w.labels = w.labels.then(&stamp);
                }
                Ok(())
            }
            "sink" => {
                let r = self
                    .cat
                    .sinks
                    .get(h.rule_index as usize)
                    .ok_or("no such sink rule")?;
                let ft = r.field.as_ref().ok_or("the rule is not a field row")?;
                if st.op() != proto::Op::Store {
                    return Err(format!("the step is not a STORE of {prop}"));
                }
                if prop != ft.prop {
                    return Err(format!("the step stores {prop}, the row names {}", ft.prop));
                }
                if !st.decl_types.contains(&ft.type_id) {
                    return Err(format!(
                        "the step's decl_types are {:?}, the row names {}",
                        type_names(&st.decl_types),
                        ft.spec
                    ));
                }
                let node = st.from;
                if let Some((cf, cn)) = w.cur {
                    if cf != f || !self.same(f, cn, node) {
                        return Err(format!(
                            "the sink stores n{node}, but the value is at n{cn}"
                        ));
                    }
                } else if !loose {
                    return Err("the sink has no value to take".into());
                }
                if !w.path.meets(r.path.items()) {
                    return Err("the path of the value does not meet the path of the sink".into());
                }
                Ok(())
            }
            other => Err(format!("unknown rule kind {other}")),
        }
    }

    fn call(
        &mut self,
        hops: &[JHop],
        idx: usize,
        i: &mut usize,
        f: u32,
        w: &mut Walk,
        loose: bool,
        cap_pending: Option<Content>,
    ) -> Result<(), String> {
        let h = &hops[idx];
        let site = h.site.ok_or("a call hop without a site")?;
        let callee = self.callee_ok(h)?;
        let func = &self.prog.funcs[f as usize];
        let s = func
            .flow
            .sites
            .get(site as usize)
            .ok_or("the site is not in the function")?
            .clone();
        let is_candidate = func.sites[site as usize]
            .candidates
            .iter()
            .any(|c| c.callee == callee);
        if !is_candidate {
            // a function value: the callee is a function that the program
            // takes as a value
            let ok = matches!(callee, Callee::Func(g) if self.func_refs.contains(&g));
            if !ok {
                return Err("the callee is not a candidate of the site".into());
            }
            self.glue += 1;
            w.loose = true;
        }
        // The positions of a function value call: the solver's opening
        // instance binds it with has_receiver = false (`apply_func_value`
        // makes no receiver shift), so the checker reads the row's ports
        // the same way — with the site's receiver shift a `ArgOut(k)` row
        // lands one argument off, and the write back that consumes the
        // fact takes a node no hop gave.
        let has_recv = s.has_receiver && s.dispatch() != proto::Dispatch::FuncValue;
        // a captured variable of a function value is a parameter after the
        // declared ones: the call does not list it
        let captured = |pos: u32| matches!(callee, Callee::Func(g) if pos >= self.prog.funcs[g as usize].ndecl + has_recv as u32);
        let port_is_receiver = h.input == "Receiver" || h.input == "ReceiverOut";
        if port_is_receiver && !has_recv {
            return Err(format!("the call has no receiver for {}", h.input));
        }
        // the value goes into the callee at call position `pos`
        if h.input != "start" {
            match Self::position(has_recv, &h.input) {
                // a captured variable of the callee: the site argument is the
                // closure value itself, not the captured data; the capture
                // load hop before the call (or the capture the solver took in
                // the caller) carries the data
                Some(pos) if captured(pos) => {
                    if let Some(c) = cap_pending {
                        if let Callee::Func(g) = callee {
                            let (of, k) = self.prog.captures.variable(c);
                            if self.prog.captures.on() && of != Some(g) {
                                return Err("the call runs another function than the closure that holds the variable".into());
                            }
                            let want = self.prog.funcs[g as usize].ndecl + has_recv as u32 + k;
                            if pos != want {
                                return Err(format!(
                                    "the capture {k} is parameter {want} of the callee, the call gives {pos}"
                                ));
                            }
                        }
                    }
                    self.glue += 1;
                    w.loose = true;
                }
                Some(pos) => match (self.site_arg(f, site, pos), w.cur) {
                    (Some(n), Some((cf, cn))) => {
                        if cf != f || !self.same(f, cn, n) {
                            return Err(format!(
                                "the call takes n{n} as {}, but the value is at n{cn}",
                                h.input
                            ));
                        }
                    }
                    (None, _) => {
                        return Err(format!("the call has no argument for {}", h.input));
                    }
                    (Some(_), None) => {
                        if !loose {
                            return Err("the call has no value to give".into());
                        }
                    }
                },
                None => {
                    // a function-value or global port
                    self.glue += 1;
                    w.loose = true;
                }
            }
        }
        // the hops inside the callee. The derivation inside replays the
        // callee's own proof chain: its path state is the access path of the
        // row that the call hop names (the path at which the callee's
        // summary reads the value). The caller's own path belongs to the
        // caller's frame; it is only kept when it does not contradict the
        // row (one is a prefix of the other, as the solver's composition
        // proved), and when the caller's walk lost the path there is
        // nothing to contradict.
        // The caller's own path belongs to the caller's frame: the hops after
        // the call continue it, so it is saved over the inner derivation.
        let caller_path = w.path.clone();
        if !h.path.is_empty() {
            let mut items = Vec::new();
            let mut rest = false;
            for t in h.path.split('.') {
                if t == "*" {
                    rest = true;
                    continue;
                }
                // `e` is the empty path: the value is the whole node
                if t == "e" {
                    continue;
                }
                items.push(
                    self.content_token_named(t, self.named)
                        .ok_or("a call hop with a path that is no path")?,
                );
            }
            // The prefix test uses the match relation, not equality: the row
            // may read the value at a looser content than the walk carries
            // (the map value `{}` against the value at one constant key
            // `{k20}`), like the summary row's own `through_row` does.
            let prefix = |a: &[Content], b: &[Content]| {
                a.len() <= b.len() && (0..a.len()).all(|t| ck_matches(a[t], b[t]))
            };
            // a glue hop before the call (a link, a seed of a global) leaves
            // the path of another frame: the row's read path is the only
            // state the inner derivation can start from
            if w.path.unknown {
                // A cut dissolved the access path: the route names no path
                // from the cut on, and a call hop must not bring a concrete
                // one back (a store after the default would else read as a
                // concrete path again and a later load would fail as a
                // sibling of a path the cut already dissolved).
            } else if loose || prefix(&w.path.items, &items) || prefix(&items, &w.path.items) {
                if items.is_empty() && !rest {
                    // The row reads the value WHOLE (`e`, or a body'd callee
                    // whose hop names no path): the callee's parameter IS the
                    // value, so the walk inside starts at the caller's path
                    // relative to that value. The inner derivation then
                    // transforms it (a store inside the callee re-hosts it),
                    // and the epilogue keeps what it left. For a model the
                    // epilogue overwrites this state anyway.
                } else {
                    w.path = VPath {
                        items,
                        rest,
                        unknown: false,
                    };
                }
            } else if !rest {
                // The solver's composition proves the row meets the caller's
                // value by a prefix; a walk path that is neither a prefix nor
                // has a prefix cannot be the value the row reads: the route
                // contradicts itself. A widened row (`*`) reads any path below the
                // named one: there the walk keeps its path, and a later hop
                // that reads a sibling of it fails on its own.
                return Err(format!(
                    "the call hop path {} contradicts the walk path {:?}: neither is a prefix of the other",
                    h.path, w.path
                ));
            }
        }
        let inner_start = *i;
        w.cur = None;
        self.calls.push(CallCtx {
            callee,
            site,
            input: h.input.clone(),
            output: h.output.clone(),
            has_receiver: has_recv,
        });
        let inner = self.segment(hops, i, h.depth + 1, w);
        self.calls.pop();
        inner?;
        let inner_end = *i;
        if h.output.starts_with("Return(") {
            // The result that the call site owns is a fresh node of the
            // caller; it holds the value where the callee's proof left it.
            // - The inner derivation ran (the callee has a body): the path
            //   the inner derivation left is relative to the callee's out
            //   node, and the result node IS that node in the caller's
            //   frame — the walk keeps it. Overwriting it with the caller's
            //   path from before the call loses what the body proved: a
            //   callee that stores the value under a field returns the
            //   value under that field (route-wrap-call: `NewMeta` stores
            //   the value under `Meta.Device`, so the result holds it under
            //   `[Meta.Device, ...]`, not under the caller's pre-call path).
            // - No hop inside (a model or leaf row, no body), and the row
            //   reads the value WHOLE (the call hop names no path: `e`,
            //   like the identity row `Param(0) -> Return(0)`): the value
            //   comes back as the same object with the same relative path,
            //   so the caller's path before the call transfers to the
            //   result. The mutation test
            //   `route_checker_rejects_a_path_that_cannot_compose` pins
            //   this: with the caller's path lost, a load of another field
            //   after the call would compose.
            // - No hop inside, and the row reads the value under a path
            //   (WithFields reads the map value: `{}`): the value re-hosts
            //   at the row's out port. The route names no out path, and the
            //   hops after the call walk the result node itself (the caller
            //   loads `Entry.Data` right after the WithFields call): the
            //   walk starts at the whole result node. Carrying the caller's
            //   path onto the fresh node would make that load read a
            //   "sibling".
            if inner_end > inner_start {
                // the path the inner derivation left stays
            } else if h.path.is_empty() || h.path == "e" {
                w.path = caller_path;
            } else {
                w.path = VPath::empty();
            }
        }
        if let Callee::Func(g) = callee {
            if self.prog.funcs[g as usize].has_body() {
                if inner_end == inner_start {
                    return Err("a callee with a body has no hop inside".into());
                }
                let first = &hops[inner_start];
                // the seed names the port the value enters at. An open-call
                // port carries the call of the value after the port
                // (".Call..."): that part is the callee's own proof, not the
                // entry port. A named port like `Global(pkg.g)` carries dots
                // of its own inside the parentheses, so the port ends before
                // the first dot that sits outside them.
                let row_port = port_head(&h.input);
                // the derivation ends at the node of the output port. An
                // open-call row (the row reads the result of calling a
                // function value: the port continues into `.ReturnValue`)
                // whose proof ends at the dynamic marker is the guess form:
                // the call of the value ran as a guess (an opening past its
                // bound), and the row's out port is that guess ("the call of
                // the value gives its result to the return of the callee"),
                // not a flow the walk can name to a return node. The last
                // anchor in this frame is the result node the inner call
                // left; the checker takes the derivation there. A proven
                // call names hops after the marker and keeps the node check.
                let open_call = h.input != "start" && {
                    let head = port_head(&h.input);
                    h.input[head.len()..].ends_with(".ReturnValue")
                };
                let guessed_call = open_call && hops[inner_end - 1].kind == "dynamic";
                // The seed names the port the value enters at. For the guess
                // form the derivation of the guessed row starts at the row's
                // own in-port — the full open-call port, not its head: the
                // head names only where the value came in, the `.ReturnValue`
                // part is the guessed call the row was composed through. The
                // solver seeds such a derivation at the full port; the seed
                // resolves to no node there (a function-value port), so the
                // walk runs loose from it — the marker still anchors the end.
                if h.input != "start"
                    && first.kind == "seed"
                    && first.input != row_port
                    && !(guessed_call && first.input == h.input)
                {
                    return Err(format!(
                        "the callee derivation starts at {}, the call says {}",
                        first.input, row_port
                    ));
                }
                if !guessed_call {
                    if let Some((cf, cn)) = w.cur {
                        let outs = self.port_nodes(g, &h.output);
                        if cf == g && !outs.is_empty() && !outs.iter().any(|&m| self.same(g, cn, m))
                        {
                            return Err(format!(
                                "the callee derivation ends at n{cn}, not at {}",
                                h.output
                            ));
                        }
                    }
                }
            }
        }
        // the value comes back to the caller
        let num = |prefix: &str| -> Option<u32> {
            h.output
                .strip_prefix(prefix)?
                .strip_suffix(')')?
                .parse()
                .ok()
        };
        let back = if let Some(j) = num("Return(") {
            let n = s
                .results
                .get(j as usize)
                .ok_or_else(|| format!("the call site has no result {j} for {}", h.output))?;
            Some(*n)
        } else if let Some(k) = num("ArgOut(") {
            let pos = if has_recv { k + 1 } else { k };
            if captured(pos) {
                // A captured variable of the closure: the opening binds
                // the write-back to the capture node it made (the value
                // point of the cell the caller stored —
                // `apply_func_value`/`capture_node`), never to the call's
                // argument at that position, even when the site's
                // argument list reaches it. The walk cannot name that
                // node: the next hop re-anchors (the write back names the
                // step that consumes the fact, like the other glue hops).
                None
            } else {
                match self.site_arg(f, site, pos) {
                    Some(n) => Some(n),
                    None => return Err(format!("the call has no argument for {}", h.output)),
                }
            }
        } else if h.output == "ReceiverOut" {
            if !has_recv {
                return Err("the call has no receiver for ReceiverOut".into());
            }
            Some(
                self.site_arg(f, site, 0)
                    .ok_or("the call has no receiver value")?,
            )
        } else if let Some(c) = h
            .output
            .strip_prefix("SinkClass(")
            .and_then(|x| x.strip_suffix(')'))
        {
            // a sink class row: the derivation ends in a sink of that class
            // inside the callee, and no value comes back to the caller
            let ci: u32 = c
                .parse()
                .map_err(|_| format!("the call says a bad sink class {}", h.output))?;
            if ci as usize >= self.cat.classes.len() {
                return Err(format!(
                    "the call says sink class {}, which the catalog has not",
                    c
                ));
            }
            if inner_end == inner_start {
                return Err("the callee of a sink class row has no hop inside".into());
            }
            let inner_last = &hops[inner_end - 1];
            if inner_last.kind != "model" || inner_last.rule_kind != "sink" {
                return Err(
                    "the callee derivation of a sink class row does not end in a sink".into(),
                );
            }
            let want = &self.cat.sinks[inner_last.rule_index as usize].class;
            if *want != self.cat.classes[ci as usize] {
                return Err(format!(
                    "the sink is of class {}, the call says {}",
                    want, c
                ));
            }
            self.glue += 1;
            w.loose = true;
            None
        } else {
            // a function-value or global port
            None
        };
        w.cur = back.map(|n| (f, n));
        if w.cur.is_none() {
            self.glue += 1;
            w.loose = true;
        } else {
            let (cf, cn) = w.cur.unwrap();
            if let Some(stamp) = self.node_stamp(cf, cn, &w.path) {
                w.labels = w.labels.then(&stamp);
            }
        }
        Ok(())
    }
}

/// One content of a rendered path. A route of the numeric form names a
/// field `f3` and a map key `{k20}` by their program-table indexes; a
/// route of the stable form names them by name: the field by its
/// `Type.name` (or bare) name, the key by its constant text (`{k$<global>}
/// for a global variable), with the characters the path grammar uses
/// percent-encoded (`solve::escape_name`). The name lookups read the
/// indexes that the checker built once per run.
impl<'a> Checker<'a> {
    fn content_token_named(&self, s: &str, named: bool) -> Option<Content> {
        let num = |p: &str| s.strip_prefix(p).and_then(|r| r.parse::<u32>().ok());
        // percent-decode the name of a field or a map key: %XX (uppercase
        // hex) back to the character; every other character is literal
        let plain = |t: &str| -> String {
            let mut out = String::new();
            let mut it = t.chars().peekable();
            while let Some(c) = it.next() {
                if c == '%' {
                    let mut rest = it.clone();
                    let h = rest.next().and_then(|x| x.to_digit(16));
                    let l = rest.next().and_then(|x| x.to_digit(16));
                    if let (Some(h), Some(l)) = (h, l) {
                        it.next();
                        it.next();
                        out.push((h * 16 + l) as u8 as char);
                        continue;
                    }
                }
                out.push(c);
            }
            out
        };
        let field_by_name = |name: &str| -> Option<u32> {
            // `Type.name` (the render of a field with an owner) first, then the
            // bare name
            self.fields_by_render()
                .get(name)
                .or_else(|| self.fields_by_name().get(name))
                .copied()
        };
        Some(match s {
            "[]" => Content::element(),
            "{}" => Content::map_value(),
            "{key}" => Content::map_key(),
            "^" => Content::deref(),
            "?" => Content::unknown(),
            _ if s.starts_with('f') => {
                if named {
                    Content::field(field_by_name(&plain(&s[1..]))?)
                } else {
                    Content::field(num("f")?)
                }
            }
            _ if s.starts_with("cap") => self.prog.captures.parse(self.prog, &plain(&s[3..]))?,
            _ if s.starts_with("{k") && s.ends_with('}') => {
                if named {
                    let name = plain(&s[2..s.len() - 1]);
                    if let Some(g) = name.strip_prefix('$') {
                        // the key of a global variable
                        Content::map_value_at(self.global_key(g)?)
                    } else {
                        Content::map_value_at(*self.consts_by_text().get(&name)?)
                    }
                } else {
                    Content::map_value_at(num_k(s)?)
                }
            }
            _ => return None,
        })
    }

    /// The map key that a global variable stands for
    /// (`ir::Program::global_key`, over the symbol index built once per
    /// run).
    fn global_key(&self, symbol: &str) -> Option<u32> {
        Some(crate::ir::GLOBAL_KEY | *self.symbols_by_name().get(symbol)?)
    }
}

/// Does the access path `items` start with the closed part `part`? The
/// checker's form of `solve::path_starts_closed` over a walk's path items.
/// Strict, like the solver: a `Part` in the walk (a catalog named part) does
/// not start a closed map key — the solver set no mark on such a route.
fn starts_closed(items: &[Content], part: &[Content]) -> bool {
    part.len() <= items.len() && part.iter().zip(items).all(|(c, p)| c.matches(*p))
}

fn solve_field_render(prog: &Program, f: &crate::ir::FieldInfo) -> String {
    if f.owner != 0 {
        format!(
            "{}.{}",
            prog.types
                .get(f.owner as usize)
                .cloned()
                .unwrap_or_default(),
            f.name
        )
    } else {
        f.name.clone()
    }
}

/// The const index of a numeric `{k<n>}` token.
fn num_k(s: &str) -> Option<u32> {
    s.trim_start_matches("{k")
        .trim_end_matches('}')
        .parse()
        .ok()
}

/// The port part of a hop port token: everything before the first dot that
/// sits outside parentheses. A named port like `Global(pkg.g)` carries dots
/// of its own inside the parentheses; an open-call port continues after the
/// port with `.Call...`.
fn port_head(port: &str) -> &str {
    let mut depth = 0usize;
    for (i, c) in port.char_indices() {
        match c {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            '.' if depth == 0 => return &port[..i],
            _ => {}
        }
    }
    port
}

/// The marks one record claims for one route: the record's own for the
/// primary, the alternative's for an alternative.
struct Marks<'a> {
    value_types: &'a [String],
    position_ok: bool,
    plain: bool,
    widened_only: bool,
    guesses: &'a [String],
    guess_sets: &'a [Vec<String>],
}

/// Check every record of a findings file of the stable form (or the
/// numeric form) against the program, and recompute the marks of each
/// checked route.
pub fn check_routes(prog: &Program, cat: &Catalog, fs: &[JFinding]) -> Report {
    let mut c = Checker::new(prog, cat);
    let mut failures = Vec::new();
    let mut mismatches: Vec<String> = Vec::new();
    let mut mismatch_records = 0usize;
    let marks_of_checks = std::cell::Cell::new(0);
    for (n, f) in fs.iter().enumerate() {
        let where_at = |alt: Option<usize>| -> String {
            let alt = alt
                .map(|k| format!(" (alternative {k})"))
                .unwrap_or_default();
            format!(
                "finding {n} ({} {}:{} -> {} {}:{}):{alt} ",
                f.source.rule, f.source.file, f.source.line, f.sink.rule, f.sink.file, f.sink.line
            )
        };
        // A cut hop stops the check of the access path. Only a limit makes
        // one, and a limit always adds a guess: a finding of tier 1 has none.
        let tier_cut = |route: &[JHop], tier: u8| -> Result<(), String> {
            if tier == 1 && route.iter().any(|h| h.kind == "cut") {
                Err("a route of tier 1 has a cut hop".to_string())
            } else {
                Ok(())
            }
        };
        // One checked route: the route failure (as before), plus the marks
        // the record claims for the route against what the route alone
        // gives. The claims of the primary are the record's own; the claims
        // of an alternative are the alternative's (a merged record's
        // alternatives keep the marks of their routes, while the record's
        // own marks are the join of all its routes). A route that fails its
        // check names no marks.
        let handle = |res: Result<RouteMarks, String>,
                      route: &[JHop],
                      tier: u8,
                      key: &str,
                      claims: Marks,
                      route_name: &str,
                      at: &String,
                      failures: &mut Vec<Failure>|
         -> Vec<String> {
            let m = match res {
                Err(e) => {
                    failures.push(Failure {
                        index: n,
                        tier,
                        reason: format!("{}{e}", at),
                    });
                    return Vec::new();
                }
                Ok(m) => m,
            };
            if let Err(e) = tier_cut(route, tier) {
                failures.push(Failure {
                    index: n,
                    tier,
                    reason: format!("{}{e}", at),
                });
                return Vec::new();
            }
            let more = |x: &String| claims.value_types.contains(x);
            let from_check = prog.checked_places
                && m.value_types.iter().all(more)
                && claims.value_types.len() > m.value_types.len()
                && (m.plain || !claims.plain);
            let mut m = m;
            if from_check {
                marks_of_checks.set(marks_of_checks.get() + 1);
                m.value_types = claims.value_types.iter().cloned().collect();
                m.plain = claims.plain;
            }
            compare_marks(
                key,
                route_name,
                tier,
                claims.value_types,
                claims.position_ok,
                claims.plain,
                claims.widened_only,
                claims.guesses,
                claims.guess_sets,
                m,
            )
        };
        let key = where_key(f, n);
        let mut record_mismatches = handle(
            c.check_route(f, &f.route, &f.guesses),
            &f.route,
            f.tier,
            &key,
            Marks {
                value_types: &f.value_types,
                position_ok: f.position_ok,
                plain: f.plain,
                widened_only: f.widened_only,
                guesses: &f.guesses,
                guess_sets: &f.guess_sets,
            },
            "primary",
            &where_at(None),
            &mut failures,
        );
        for (k, a) in f.alternatives.iter().enumerate() {
            let lines = handle(
                c.check_route(f, &a.route, &a.guesses),
                &a.route,
                a.tier,
                &key,
                Marks {
                    value_types: &a.value_types,
                    position_ok: a.position_ok,
                    plain: a.plain,
                    widened_only: a.widened_only,
                    guesses: &a.guesses,
                    guess_sets: &a.guess_sets,
                },
                &format!("alt{k}"),
                &where_at(Some(k)),
                &mut failures,
            );
            record_mismatches.extend(lines);
        }
        if !record_mismatches.is_empty() {
            mismatch_records += 1;
            mismatches.extend(record_mismatches);
        }
    }
    Report {
        findings: fs.len(),
        hops: c.hops,
        glue: c.glue,
        loose: c.loose_hops,
        failures,
        mark_mismatches: mismatches,
        mark_mismatch_records: mismatch_records,
        marks_of_checks: marks_of_checks.get(),
    }
}

/// The key the mismatch lines name: the record's stable key when the file
/// has one, else its position in the file.
fn where_key(f: &JFinding, n: usize) -> String {
    if f.key.is_empty() {
        format!("finding-{n}")
    } else {
        f.key.clone()
    }
}

/// The mismatches of one checked route: the marks the record claims for
/// the route against the marks the route alone gives. The recomputed tier
/// and widened_only come from the route's own guesses (the solver's rule:
/// no guess is tier 1, a widened guess set is a widened route).
fn compare_marks(
    key: &str,
    route: &str,
    tier: u8,
    value_types: &[String],
    position_ok: bool,
    plain: bool,
    widened_only: bool,
    guesses: &[String],
    guess_sets: &[Vec<String>],
    got: RouteMarks,
) -> Vec<String> {
    let mut out = Vec::new();
    let mut push = |mark: &str, claimed: String, recomputed: String| {
        out.push(format!(
            "mark-mismatch key={key} route={route} mark={mark} claimed={claimed} recomputed={recomputed}"
        ));
    };
    if plain != got.plain {
        push("plain", plain.to_string(), got.plain.to_string());
    }
    let got_vt: Vec<String> = got.value_types.into_iter().collect();
    let mut claimed_vt: Vec<String> = value_types.to_vec();
    claimed_vt.sort();
    if claimed_vt != got_vt {
        push("value_types", claimed_vt.join(","), got_vt.join(","));
    }
    if position_ok != got.position_ok {
        push(
            "position_ok",
            position_ok.to_string(),
            got.position_ok.to_string(),
        );
    }
    let rec_widened = guess_sets.iter().any(|s| s.iter().any(|g| g == "widened"));
    if widened_only != rec_widened {
        push(
            "widened_only",
            widened_only.to_string(),
            rec_widened.to_string(),
        );
    }
    let rec_tier = if guesses.is_empty() { 1 } else { 2 };
    if tier != rec_tier {
        push("tier", tier.to_string(), rec_tier.to_string());
    }
    out
}

#[cfg(test)]
mod port_head {
    use super::port_head;

    /// The port ends before the first dot outside parentheses: a named port
    /// carries dots of its own (`Global(pkg.g)` of the global-var cases used
    /// to split at the first dot and fail the seed check in the call hop).
    #[test]
    fn the_port_ends_before_a_dot_outside_parentheses() {
        assert_eq!(port_head("Param(0)"), "Param(0)");
        assert_eq!(port_head("Return(1)"), "Return(1)");
        assert_eq!(
            port_head("Global(example.test/pkg.g)"),
            "Global(example.test/pkg.g)"
        );
        assert_eq!(
            port_head("Global(example.test/pkg.g).Call"),
            "Global(example.test/pkg.g)"
        );
        assert_eq!(port_head("Param(0).Call.Parameter(2)"), "Param(0)");
    }
}
