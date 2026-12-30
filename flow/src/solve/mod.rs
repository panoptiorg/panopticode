//! The solver: local solve of one function, call composition, recursion,
//! findings and routes.

mod frames;
mod hops;
mod local;
mod order;
mod parallel;
mod places;
mod shared_arena;
mod signatures;
mod walk;
use crate::say;
pub use frames::{Run, SinkFrame, SinkFrameKey, SinkMember, SinkMemberEntry};
pub(crate) use local::package_of;
use parallel::Plan;
pub use parallel::{Disturb, ThreadCounts};
pub use places::ValueCall;
use signatures::{OpenSignatures, Signatures};
use walk::{rests_on, ways_to, Price, RouteEnd, SinkHit, Way, WayStep, Ways};

use crate::algebra::*;
use crate::catalog::Catalog;
use crate::ir::{Callee, EndpointInfo, FieldInfo, Func, Program};
use crate::proto::{BodyState, FlowFunction, NodeKind, Outcome, TypeClass};
use std::cell::Cell;
use std::cmp::Reverse;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap, HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Why a row or a fact holds.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub enum How {
    /// The start of a derivation: an input port, or a function value.
    Seed(Port),
    /// A step of the Flow IR of a function.
    Step { func: u32, step: u32 },
    /// A write into a node that a load of a reference type gave: the
    /// object is the one behind the loaded content, so the write goes back
    /// to that content.
    WriteBack { func: u32, step: u32 },
    /// The step `load` reads the object that the step `store` put into the
    /// same place: a write into the value read is a write into the object.
    Held { func: u32, load: u32, store: u32 },
    /// The callee of a call keeps the object that its port `from` holds under
    /// `input` in its output port under `path` (a constructor that stores a
    /// pointer, a getter): a write below that place is a write into this
    /// object. `from` is an argument, or what the callee gives to a function
    /// value or gets from it.
    Kept {
        site: u32,
        callee: u32,
        from: Port,
        input: Path,
        output: Port,
        path: Path,
    },
    /// The body of a function value writes through the variable that it
    /// captured: the write is under `path` of the function value (its
    /// location and the capture content). `site` as for `Dynamic`.
    Captured { func: u32, site: u32, path: Path },
    /// A call: the derivation of the callee row that was applied.
    Call {
        site: u32,
        callee: u32,
        /// The input port of the callee row (none for a row that starts inside the callee).
        input: Option<Port>,
        /// The output port of the callee row.
        output: Port,
        /// The path the callee row reads the value at, under its input port:
        /// the path the value is under inside the callee. The route says it,
        /// so the checker holds the right access path in the callee's frame.
        path: Path,
        via: DerivId,
    },
    /// A catalog row.
    Model { rule: Rule, site: u32 },
    /// A field (property) row: a LOAD step made a source, or a STORE step
    /// fired a sink. `step` is the index in the function's steps.
    Field { rule: Rule, func: u32, step: u32 },
    /// A parameter that the frontend declares as untrusted input.
    /// `part`: which of the parts of the parameter that hold the request.
    Endpoint {
        rule: u32,
        func: u32,
        param: u32,
        part: u32,
    },
    /// The typed default: argument `i` reaches result `j`.
    Default { callee: u32, i: u32, j: u32 },
    /// The wider typed default: argument position `arg` is written into the
    /// receiver or a pointer argument at position `target`.
    DefaultOut { callee: u32, arg: u32, target: u32 },
    /// A limit cut a path or a row at this port of the function. A row
    /// limit carries the (input, output) port pair it cut.
    Cut {
        func: u32,
        port: Port,
        kind: CutKind,
        pair: Option<(Port, Port)>,
    },
    /// Data given to, or taken from, a function value that is a parameter.
    /// `cap` is the load path of a captured variable (the location of the
    /// function value and the capture content: the checker takes it off the
    /// access path); `site` is the call site of the function value, or 0
    /// when the call is not in this function.
    Dynamic {
        func: u32,
        site: u32,
        port: Option<Port>,
        cap: Option<Path>,
    },
    /// The typed default leaf of a REMOTE client call (FACT_REMOTE_SITES):
    /// argument `i` reaches result `j`, but the result comes from the
    /// remote server, not from this program. The guess is `RemoteResult`
    /// and the route carries the `remote_result` mark. `site` is the site
    /// index in the function, as `Call` carries it: a checker joins
    /// (function, site) to the Flow IR Site and sees `remote = true`.
    Remote {
        site: u32,
        callee: u32,
        i: u32,
        j: u32,
    },
}

#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub enum Rule {
    Source(u32),
    Sink(u32),
    Summary(u32),
}

/// The limit that made a cut.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug)]
pub enum CutKind {
    /// A path grew longer than the length limit K in a row composition.
    PathLength,
    /// A function held more rows than the limit; the row moved to the deep key.
    RowLimit,
    /// A node held more paths than the limit; the path collapsed to its head.
    NodeLimit,
    /// A component did not reach its fixed point within the round limit.
    RoundLimit,
    /// A component went over the work limit before its fixed point.
    WorkLimit,
}

/// Does the access path `path` (the path from an endpoint parameter to the
/// value a flow reads) start with the closed part `part`? The closed part
/// is a prefix of the flow's input path: a part inside the closed leaf is
/// inside the closed set too. A larger part (the whole input, a parent
/// struct) is a path the closed part does not prefix.
pub(crate) fn path_starts_closed(path: &Path, part: &[Content]) -> bool {
    let items = path.items();
    if part.len() > items.len() {
        return false;
    }
    part.iter().zip(items).all(|(c, p)| c.matches(*p))
}

/// The `closed_set` label: the value can only hold one of a set of
/// constants or the zero value (the mark of a constant-test guard or of an
/// endpoint's closed part). It joins like any label (`Labels::then`,
/// `Labels::join`) and rides the fact to the sink.
pub(crate) fn closed_set_label() -> Labels {
    Labels {
        ty_clear: true,
        ty_add: ["closed_set".to_string()].into_iter().collect(),
        ..Labels::default()
    }
}

/// The `unreachable_call` mark: the route's sink (or a call its route
/// flows through) sits at a closed call site with no targets, so the call
/// cannot run. It decides no class cut; it is a mark on the finding (the
/// default profile drops it, `all` keeps it).
pub(crate) fn unreachable_call_label() -> Labels {
    Labels {
        unreachable_call: true,
        ..Labels::default()
    }
}

/// The census of the row-only candidates that `add_row_only_candidates`
/// added: the closed interface sites whose static callee carries catalog
/// rows, by the kinds of the rows that match, and how many of the sites
/// have no targets at all (their calls cannot run).
#[derive(Default, Debug, Clone, Copy)]
pub struct RowOnlyCensus {
    pub sites: u64,
    pub sink: u64,
    pub source: u64,
    pub summary: u64,
    pub empty_targets: u64,
}

/// A closed interface site whose static callee carries catalog rows gets
/// the static callee as a row-only candidate: a catalog row on an
/// interface method applies at every interface call whose static callee
/// (the method the call names) is that method, whatever the targets of the
/// site are. Closed dispatch narrows the bodies the engine enters, never
/// the rows that match: the frontend leaves the interface-method stand-in
/// out of the targets of a closed site (by design), and without the
/// row-only candidate a row on the interface method would find no callee
/// to match when a row also names the concrete target (`row_names` adds
/// the interface method only where no row names the candidate).
///
/// The candidate is row-only: it is an extern (the interface method has no
/// body of its own), it is added only when the catalog models the method
/// (a source, sink, summary or neutral row names it), so it runs as a
/// modeled instance and never takes the typed default. A site whose static
/// callee has no row gets no extra candidate and no default, as the closed
/// rule made it. A site whose targets are all gone (the frontend named
/// none) cannot run: the row-only candidate still applies its rows, and
/// every finding on it carries the `unreachable_call` mark.
///
/// The frontend also names no target for a call that the steps of the function
/// state in full (`SiteInfo::stated`). This call does run.
///
/// Open sites are untouched: with the closed-dispatch flag off the
/// frontend writes the stand-in into the targets itself, and the behaviour
/// is the one this function must not change.
pub fn add_row_only_candidates(prog: &mut Program, cat: &Catalog) -> RowOnlyCensus {
    use crate::catalog::RuleKind;
    let mut out = RowOnlyCensus::default();
    // decide first (a read of the program), then edit: the callee needs
    // `&mut prog` to intern the extern name
    let mut todo: Vec<(u32, u32, String, bool)> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        for (si, site) in f.sites.iter().enumerate() {
            let Some(method) = &site.interface_method else {
                continue;
            };
            let empty = site.candidates.is_empty();
            // each target counts with its own code or with the row; there is no other target
            let no_need = !empty && cat.own_code_first(method);
            if site.closed && cat.models(method) && !no_need {
                todo.push((fi as u32, si as u32, method.clone(), empty));
            }
        }
    }
    for (fi, si, method, empty) in todo {
        // The row-only candidate is an extern even when a function of the
        // program shares the name: it is row-only, no body is entered.
        let callee = prog.extern_callee(&method);
        let site = &mut prog.funcs[fi as usize].sites[si as usize];
        if !site.candidates.iter().any(|c| c.callee == callee) {
            site.candidates.push(crate::ir::Candidate {
                callee,
                recv_type: 0,
            });
        }
        site.row_only = true;
        site.unreachable = empty && !site.stated;
        out.sites += 1;
        out.empty_targets += empty as u64;
        out.sink += cat.any_named(RuleKind::Sink, &method) as u64;
        out.source += cat.any_named(RuleKind::Source, &method) as u64;
        out.summary += cat.any_named(RuleKind::Summary, &method) as u64;
    }
    out
}

/// What `add_render_sites` did: the calls it added, and the sink
/// arguments of rows with `via` that it left to be read themselves, because
/// the concrete type of the argument is not known, or the type has no
/// method of that name with a body.
#[derive(Default, Debug, Clone, Copy)]
pub struct RenderCensus {
    pub rows_with_via: u64,
    pub added: u64,
    pub type_not_known: u64,
    pub no_method_body: u64,
}

/// A sink row with `via` reads the argument through a method of the
/// argument's own type: a query object passed whole to an executor is
/// read as the text that its own `ToSql` returns. For each call site of
/// such a row where the concrete type of the argument is known (the
/// copies into it agree), the row's path split does not apply to that type
/// (`path_types`), and the type has a method of that name with a body, a
/// call of that method on the argument is added to the function (after its
/// own sites, at the line of the site), and the site records the result
/// node that the row reads (`SiteInfo::renders`). The added call is a call
/// like any other: the method's summary, with its guesses, carries the
/// argument's contents into the result, and the route shows the call. At
/// any other site the row reads the argument itself, as before, and the
/// census counts it. Call it after the candidates are final and before
/// the solve; it seals the program again (the site ids change).
pub fn add_render_sites(prog: &mut Program, cat: &Catalog) -> RenderCensus {
    use crate::catalog::RuleKind;
    use crate::proto::{Dispatch, Node, Site, SiteKind};
    let mut out = RenderCensus::default();
    out.rows_with_via = cat.sinks.iter().filter(|s| s.via.is_some()).count() as u64;
    if out.rows_with_via == 0 {
        return out;
    }
    // the functions with a body by name: a method is "(<receiver type>).<name>"
    let by_name: BTreeMap<&str, u32> = prog
        .funcs
        .iter()
        .enumerate()
        .filter(|(_, f)| f.has_body())
        .map(|(i, f)| (f.name.as_str(), i as u32))
        .collect();
    // the method of a type: the Go method set of the value. The type table
    // keeps one name for a value and a pointer (the loader drops the
    // star), so the pointer form comes from the class of the value, not
    // from the name: a pointer to a struct (`*T`) has the methods of the
    // pointer and of the value receiver, a value of `T` only those of the
    // value receiver. A type name that keeps its own star (`*T`, a program
    // built in memory) reads through it: `(*ty).m` is then the
    // pointer-receiver form, and the name without the star the value form.
    let method_of = |ty: &str, m: &str, class: TypeClass| -> Option<u32> {
        let ptr = matches!(class, TypeClass::TypePointer | TypeClass::TypeStructPointer);
        if ptr {
            if let Some(&g) = by_name.get(format!("(*{ty}).{m}").as_str()) {
                return Some(g);
            }
        }
        if let Some(&g) = by_name.get(format!("({ty}).{m}").as_str()) {
            return Some(g);
        }
        if ptr {
            let base = ty.strip_prefix('*')?;
            by_name.get(format!("({base}).{m}").as_str()).copied()
        } else {
            None
        }
    };
    // decide first (a read of the program), then edit
    // (function, site, argument, method, result, method function)
    let mut todo: Vec<(u32, u32, u32, String, u32, u32)> = Vec::new();
    for (fi, f) in prog.funcs.iter().enumerate() {
        let mut concrete: Option<Vec<(u32, TypeClass)>> = None;
        for (si, info) in f.sites.iter().enumerate() {
            let site = &f.flow.sites[si];
            if site.dispatch() == Dispatch::FuncValue {
                continue;
            }
            let gsite = prog.site_gid(fi as u32, si as u32);
            let mut names: Vec<String> = Vec::new();
            for c in &info.candidates {
                for n in row_names(prog, cat, gsite, prog.callee_name(c.callee)) {
                    if !names.contains(&n) {
                        names.push(n);
                    }
                }
            }
            for i in cat.rules_named(RuleKind::Sink, &names) {
                let s = &cat.sinks[i as usize];
                let Some(m) = s.via.as_deref() else {
                    continue;
                };
                let Some(&a) = site.args.get(s.arg as usize) else {
                    continue;
                };
                // the concrete type: the node's own type when it is not an
                // interface, else the type that every copy into it brings
                // (with the class of the value that holds it)
                let c = concrete.get_or_insert_with(|| local::concrete_types_of(&f.flow));
                let (t, class) = c
                    .get(a as usize)
                    .copied()
                    .unwrap_or((0, TypeClass::TypeOpaque));
                let Some(ty) = (t != 0).then(|| prog.types.get(t as usize)).flatten() else {
                    out.type_not_known += 1;
                    continue;
                };
                // the row's path split applies at this type: no rendering
                let split = if s.path_types.is_empty() {
                    s.path != Path::EMPTY
                } else {
                    s.path_types.iter().any(|p| p == ty)
                };
                if split {
                    continue;
                }
                let Some(g) = method_of(ty, m, class) else {
                    out.no_method_body += 1;
                    continue;
                };
                let key = (fi as u32, si as u32, s.arg, m.to_string(), s.via_result, g);
                if !todo.contains(&key) {
                    todo.push(key);
                }
            }
        }
    }
    for (fi, si, arg, method, result, g) in todo {
        // the result nodes take the types of the method's own results
        let mut rets: Vec<(u32, i32, u32)> = prog.funcs[g as usize]
            .flow
            .nodes
            .iter()
            .filter(|n| n.kind() == NodeKind::NodeReturn)
            .map(|n| (n.index, n.type_class, n.r#type))
            .collect();
        rets.sort();
        rets.dedup_by_key(|r| r.0);
        if !rets.iter().any(|r| r.0 == result) {
            out.no_method_body += 1;
            continue;
        }
        let f = &mut prog.funcs[fi as usize];
        let new_site = f.flow.sites.len() as u32;
        let orig = &f.flow.sites[si as usize];
        let (a, line, col, cgf_site) =
            (orig.args[arg as usize], orig.line, orig.col, orig.cgf_site);
        let mut results = Vec::new();
        let mut node = 0u32;
        for (j, class, ty) in &rets {
            let n = f.flow.nodes.len() as u32;
            f.flow.nodes.push(Node {
                kind: NodeKind::NodeResult as i32,
                index: *j,
                site: new_site,
                type_class: *class,
                r#type: *ty,
                line,
                col,
                ..Default::default()
            });
            if *j == result {
                node = n;
            }
            results.push(n);
        }
        f.flow.sites.push(Site {
            cgf_site,
            kind: SiteKind::SiteCall as i32,
            dispatch: Dispatch::Static as i32,
            has_receiver: true,
            args: vec![a],
            results,
            line,
            col,
            ..Default::default()
        });
        f.sites.push(crate::ir::SiteInfo {
            candidates: vec![crate::ir::Candidate {
                callee: Callee::Func(g),
                recv_type: 0,
            }],
            ..Default::default()
        });
        f.sites[si as usize].renders.push(crate::ir::Render {
            arg,
            method,
            result,
            site: new_site,
            node,
        });
        out.added += 1;
    }
    prog.seal();
    out
}

impl CutKind {
    /// The name in the stats and in reports.
    pub fn label(self) -> &'static str {
        match self {
            CutKind::PathLength => "path length",
            CutKind::RowLimit => "row limit",
            CutKind::NodeLimit => "node limit",
            CutKind::RoundLimit => "round limit",
            CutKind::WorkLimit => "work limit",
        }
    }
}

#[derive(Clone, PartialEq, Hash, Debug)]
pub struct Deriv {
    pub how: How,
    pub prev: DerivId,
}

/// The arena of derivations. It only grows.
#[derive(Default)]
pub struct Arena {
    derivs: Vec<Deriv>,
    /// The numbers of the derivations, each at the first free place from the
    /// place that its hash names. The size is a power of two.
    index: Vec<u32>,
    /// When several threads solve, their arena has the derivations.
    linked: Option<Box<shared_arena::Linked>>,
}

/// A free place of the index of an `Arena`.
const FREE: u32 = u32::MAX;
/// The first size of the index.
const FIRST_INDEX: usize = 1 << 10;

impl Arena {
    pub fn alloc(&mut self, how: How, prev: DerivId) -> DerivId {
        if let Some(linked) = &mut self.linked {
            return linked.alloc(Deriv { how, prev });
        }
        if self.index.len() <= 2 * self.derivs.len() {
            let mut index = vec![FREE; (2 * self.index.len()).max(FIRST_INDEX)];
            for (i, d) in self.derivs.iter().enumerate() {
                let mut at = Self::place(d, index.len());
                while index[at] != FREE {
                    at = (at + 1) & (index.len() - 1);
                }
                index[at] = i as u32;
            }
            self.index = index;
        }
        let new = Deriv { how, prev };
        let mut at = Self::place(&new, self.index.len());
        while self.index[at] != FREE {
            if self.derivs[self.index[at] as usize] == new {
                return DerivId(self.index[at]);
            }
            at = (at + 1) & (self.index.len() - 1);
        }
        let _t = crate::probe::Timer::begin(crate::probe::Event::DerivAlloc);
        let id = self.derivs.len() as u32;
        self.index[at] = id;
        self.derivs.push(new);
        DerivId(id)
    }

    fn place(d: &Deriv, size: usize) -> usize {
        use std::hash::BuildHasher;
        crate::algebra::Fast::default().hash_one(d) as usize & (size - 1)
    }
    pub fn get(&self, id: DerivId) -> &Deriv {
        match &self.linked {
            None => &self.derivs[id.0 as usize],
            Some(linked) => linked.get(id),
        }
    }
    /// Copy the derivation chain of `id` from `src` into this arena and
    /// return the id it has here. Derivations already copied keep their
    /// mapping; a chain that meets one of them stops there. This is how the
    /// derivations that the rows and members of an export keep move from
    /// the arena of one solve into the arena of the run.
    /// Copy the derivation chain of `id` from `src` into this arena and
    /// return the id it has here. Derivations already copied keep their
    /// mapping; a chain that meets one of them stops there. This is how the
    /// derivations that the rows and members of an export keep move from
    /// the arena of one solve into the arena of the run.
    ///
    /// The walk is iterative: the chains it copies can be hundreds of
    /// thousands of derivations deep (a function whose solve cycles past a
    /// bound), and a recursive walk would overflow the stack. `How::Call`
    /// copies its `via` chain before the `prev` chain.
    pub fn copy_chain(
        &mut self,
        src: &Arena,
        id: DerivId,
        map: &mut BTreeMap<DerivId, DerivId>,
    ) -> DerivId {
        if id == DerivId::NONE {
            return id;
        }
        if let Some(n) = map.get(&id) {
            return *n;
        }
        enum Job {
            /// Resolve a chain id: to its mapping, to NONE, or by copying.
            Node(DerivId),
            /// Assemble a resolved node: its `via` (stage 0) then its `prev`
            /// (stage 1) sit on top of the done stack.
            Build {
                id: DerivId,
                how: Box<How>,
                stage: u8,
            },
        }
        let mut work: Vec<Job> = vec![Job::Node(id)];
        // one resolved id per completed child request
        let mut done: Vec<DerivId> = Vec::new();
        while let Some(job) = work.pop() {
            match job {
                Job::Node(x) => {
                    if x == DerivId::NONE {
                        done.push(x);
                        continue;
                    }
                    if let Some(n) = map.get(&x) {
                        done.push(*n);
                        continue;
                    }
                    let d = src.get(x);
                    // a call derivation carries the derivation of the fact
                    // it started from in `via`, a side reference off the
                    // `prev` chain: copy it too
                    if let How::Call {
                        site,
                        callee,
                        input,
                        output,
                        path,
                        via,
                    } = &d.how
                    {
                        work.push(Job::Build {
                            id: x,
                            how: Box::new(How::Call {
                                site: *site,
                                callee: *callee,
                                input: *input,
                                output: *output,
                                path: *path,
                                via: DerivId::NONE,
                            }),
                            stage: 0,
                        });
                        work.push(Job::Node(*via));
                    } else {
                        work.push(Job::Build {
                            id: x,
                            how: Box::new(d.how.clone()),
                            stage: 1,
                        });
                        work.push(Job::Node(d.prev));
                    }
                }
                Job::Build { id, mut how, stage } => {
                    if stage == 0 {
                        let via = done.pop().expect("the via chain resolves first");
                        if let How::Call { via: v, .. } = &mut *how {
                            *v = via;
                        }
                        let prev = src.get(id).prev;
                        work.push(Job::Build { id, how, stage: 1 });
                        work.push(Job::Node(prev));
                    } else {
                        let prev = done.pop().expect("the prev chain resolves first");
                        let nid = self.alloc(*how, prev);
                        map.insert(id, nid);
                        done.push(nid);
                    }
                }
            }
        }
        done.pop().expect("the root chain resolves")
    }
    pub fn len(&self) -> usize {
        self.linked.as_ref().map_or(self.derivs.len(), |l| l.len())
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    /// The places for derivations, and the places of the index.
    fn places(&self) -> (usize, usize) {
        self.linked
            .as_ref()
            .map_or((self.derivs.capacity(), self.index.len()), |l| l.places())
    }
}

/// Counts of the events where a limit was hit. Nothing is dropped silently.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Stats {
    /// The passes that started functions with the function values of shared
    /// places, the function solves of these passes, and the values given.
    pub place_passes: u64,
    pub place_solves: u64,
    pub place_seeds: u64,
    /// The functions that still waited for a value of a place after the last
    /// pass.
    pub place_pass_limit: u64,
    /// The answers to the questions which functions a place holds, by kind.
    pub place_answers: BTreeMap<&'static str, u64>,
    /// The functions with more work on the order of their writes than the
    /// limit: later answers there are guesses.
    pub order_limits: u64,
    /// A path was cut at K.
    pub path_cuts: u64,
    /// The rows that were not kept because of `Limits::most_guesses`.
    pub over_guesses: u64,
    /// A node held more paths than the limit; the new path collapsed.
    pub paths_per_node: u64,
    /// A function held more rows than the limit; the new row collapsed.
    pub rows_per_function: u64,
    /// An arrival that ran over a pair budget was widened to a prefix row.
    pub widened_by_prefix: u64,
    /// An arrival reached the DEEP -> DEEP state of its pair.
    pub widened_to_deep: u64,
    /// An exact key was stored into a pair that a limit had touched:
    /// the exact facts inside a budget stay exact (the eviction swaps).
    pub pair_rows_kept_exact: u64,
    /// Catalog lookups that matched through the generic (stripped) name:
    /// the callee is an instance `(*pkg.T[int]).Build[int]` and only the
    /// row `(pkg.T).Build` names it.
    pub catalog_matched_generic: u64,
    /// A chain of function values was deeper than the port can name.
    pub function_value_depth: u64,
    /// A strongly connected component did not settle in the round limit.
    pub scc_round_limit: u64,
    /// A strongly connected component did not settle within the work limit.
    pub scc_work_limit: u64,
    /// How many times a component was solved again with smaller limits.
    pub scc_coarse_steps: u64,
    /// Components that a limit closed (their pairs are widened).
    pub scc_widened_components: u64,
    /// (input port, output port) pairs that a limit of a component widened.
    pub scc_widened_pairs: u64,
    /// Rounds that the SCC fixpoints took, summed.
    pub scc_rounds: u64,
    /// The largest number of rounds that one component took.
    pub scc_max_rounds: u64,
    /// Components whose fixpoint needed more than 2 rounds.
    pub scc_components_over_two: u64,
    /// A weight dropped its most expensive guess sets to stay in its bound.
    pub weight_truncations: u64,
    /// The fair-share trades under the function cap: the calls of the
    /// victim scan, the pairs it walked (one call walks one index entry
    /// in the ordered count set) and the rows it read.
    pub fair_share_calls: u64,
    /// to `fair_share_calls` is the average pairs-per-call cost.
    pub fair_share_pairs: u64,
    pub fair_share_rows: u64,
    /// Deep or wide arrivals that a stored row already dominated: the
    /// stamp, the cut record and the join were skipped.
    pub overflow_dominated: u64,
    /// `row limit` cut hops by the arm that wrote them (A the pair
    /// budget, B the function cap, C the base-row bound, D the deep
    /// form, E the eviction of a traded exact key, F the re-widen).
    pub row_limit_cuts_by_arm: std::collections::BTreeMap<&'static str, u64>,
    /// Evictions by the site that dropped the victim: the fair share of
    /// the base rows, the fair share of the exact rows, the rank trade.
    pub evictions_by_site: std::collections::BTreeMap<&'static str, u64>,
    /// An arrival of a key this solve has already evicted: the solve
    /// re-derived it from the prefix row built at the eviction.
    pub evicted_rearrivals: u64,
    /// Such a re-arrival took a slot again (fair share or the rank trade).
    pub evicted_readmissions: u64,
    /// A victim that was itself a re-admitted evicted key.
    pub evicted_reevictions: u64,
    /// Re-arrivals of evicted keys declined before the stamp: their
    /// stored prefix row already dominated them, so the derivations a
    /// stamp would allocate for the groups would be thrown away with the
    /// rejected join.
    pub evicted_rearrival_derivs: u64,
    /// The exact rows the solve stored, by the source port kind of the
    /// row's pair: where the stored flows start. One count per insert of
    /// a new exact key.
    pub exact_rows_by_source_port: std::collections::BTreeMap<&'static str, u64>,
    /// The same for the base rows.
    pub base_rows_by_source_port: std::collections::BTreeMap<&'static str, u64>,
    /// The top sites of the `row limit` cuts, per (function, port pair).
    pub row_limit_cut_sites: std::collections::BTreeMap<(u32, Port, Port), RowLimitCutSite>,

    /// The names of the functions defaulted at the memory limit. The count
    /// is `events.functions_defaulted_by_memory`.
    pub functions_defaulted_by_memory: Vec<String>,
    /// Findings whose route has a cut hop, by the kind of the cut. A finding
    /// with cut hops of two kinds counts once per kind.
    pub cut_findings: std::collections::BTreeMap<&'static str, usize>,
    /// Findings of tier 1 whose route has a hop of each glue kind
    /// (dynamic, link, seed-func, cut).
    pub glue_findings: std::collections::BTreeMap<&'static str, usize>,
    /// Facts that the function solves stored under a new key, summed.
    pub local_facts: u64,
    /// Work items that the function solves applied, summed. A count far above
    /// `local_facts` means that facts were applied again after a weight change.
    pub local_applies: u64,
    /// The functions in which a path or a row was cut.
    pub widened_functions: std::collections::BTreeSet<u32>,
    /// The call sites (global ids) that got a row only through the wider
    /// typed default.
    pub leaf_out_sites: std::collections::BTreeSet<u32>,
    /// The call sites (global ids) at which the typed default leaf ran on
    /// a remote site: the callee lives in another service, the guess is
    /// `RemoteResult`, not `Leaf`.
    pub remote_leaf_sites: std::collections::BTreeSet<u32>,
    /// The calls of a function value that ran as the bodyless callback
    /// default: the `CallbackResult` guess rows (the `callback_result`
    /// mark).
    pub callback_defaults: u64,
    /// Stored keys per (input port, output port) pair, as a histogram over
    /// all function solves. Bucket `i` holds the pairs with exactly `i`
    /// keys; the last bucket holds the pairs with at least
    /// `PAIR_PATH_BUCKETS - 1`.
    pub pair_paths_hist: [u64; PAIR_PATH_BUCKETS],
    /// Openings of function values that a solve made (the first arrival of
    /// each opening key).
    pub openings: u64,
    /// Arrivals at an opening key that was made before: the fact composes
    /// with the rows of the one instance, no node, no constraint.
    pub openings_reused: u64,
    /// The largest depth that a chain of openings reached.
    pub opening_depth_max: u64,
    /// Openings that a bound refused: the depth bound or the last guard on
    /// the made nodes. The call runs as a guess.
    pub openings_cut: u64,
    /// Function values that a call did not run, because their parameters or
    /// their results are other ones.
    pub values_of_other_signature: u64,
    /// Guesses that were not followed, because a fact with an open path
    /// covers them.
    pub covered_arrivals: u64,
    /// Guesses that left when a fact with an open path arrived that covers
    /// them.
    pub covered_facts: u64,
    /// Calls of a function value that a bound refused and that ran as the
    /// bodyless default: no copy of the body, the arguments and captures
    /// reach the result with the `calls` guess. One per opening key past
    /// the bound (the same key as an opening: open root, value port,
    /// location, callee).
    pub openings_defaulted: u64,
    /// Nodes that the bodyless defaults made: the hidden arg and result
    /// nodes and the capture nodes of the defaulted calls. A fixed number
    /// per defaulted key, so it stays inside the bound of the openings.
    pub nodes_made_by_defaults: u64,
    /// Instances that the solves made (one per opening or call).
    pub instances_made: u64,
    /// The open call ports over all summaries.
    pub open_ports: u64,
    /// The open call ports of the one summary that holds the most.
    pub open_ports_max_per_function: u64,
    /// The name of that summary's function.
    pub open_ports_max_function: String,
    /// The open ports that the per-function bound cut: the row went up
    /// with the `calls` guess on it.
    pub open_ports_cut: u64,
    /// Nodes that the function solves made after their setup: the openings
    /// are the only maker of nodes mid-solve.
    pub nodes_made_by_openings: u64,
    /// The last guard on the made nodes fired: the solve of one function
    /// stopped opening (the state, once per solve).
    pub open_node_guard: u64,
    /// Functions whose solve crossed the facts bound once and were solved
    /// again from the start with the openings off.
    pub functions_resolved_without_openings: u64,
    /// Functions whose solve with the object writes crossed the facts bound
    /// and were solved again without them.
    pub functions_resolved_without_object_writes: u64,
    /// Functions that crossed the facts bound with the limits of the run and
    /// were solved with smaller limits (`Solver::coarse_steps`).
    pub functions_solved_coarse: u64,
    /// Functions whose without-openings solve also crossed the facts bound:
    /// their summary is the bodyless default with the `SolveBound` guess.
    pub functions_defaulted_by_bound: u64,
    /// Copies guarded by a constant test whose test says the value holds
    /// one of a set of constants or the zero value (EQUALS, MAP_KEYS):
    /// the copy passes, and the value carries the `closed_set` mark.
    pub const_test_marks: u64,
    /// The sink sites (file:line, callee, class) of the functions defaulted
    /// by the facts bound. A defaulted function keeps no frames — the
    /// frames of the stopped solve depended on the work order up to the
    /// stop — so its internal findings are lost; this list states what the
    /// stopped solve held.
    pub sinks_unsolved_by_bound: Vec<String>,
    /// Call arguments a call passed beyond the declared parameters of the
    /// callee (JavaScript drops them). They bind to nothing; the count says
    /// how often a call relied on that.
    pub call_args_dropped: u64,
    /// The 10 functions with the most made nodes: (name, static nodes, made
    /// nodes). A made count far above the static size names the function to
    /// look at.
    pub largest_made_functions: Vec<(String, usize, usize)>,
    /// Findings that the type barrier of their sink class cut, by class
    /// name: a value whose type at the sink argument is in the class's
    /// `barrier_types` makes no finding of the class.
    pub barrier_cut_by_class: std::collections::BTreeMap<String, u64>,
    /// The same cuts with the barrier named: class -> {barrier name ->
    /// count}. The position cut counts under `position`. Diagnostic only.
    pub barrier_cut_by_name:
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, u64>>,
    /// Field (property) rows that matched a LOAD or a STORE step, per row
    /// (`source <Type>#<prop>` / `sink <Type>#<prop>`). Diagnostic only.
    pub field_rows_matched: std::collections::BTreeMap<String, u64>,
    /// Field (property) rows that cannot match because the steps of the
    /// run carry no `decl_types` (the manifest lacks FACT_DECL_TYPES).
    /// Diagnostic only.
    pub field_rows_not_applicable: u64,
    /// Field (property) source values that a LOAD step made. Diagnostic
    /// only.
    pub field_sources_made: u64,
    /// Field (property) sinks that a STORE step fired. Diagnostic only.
    pub field_sink_hits: u64,
    /// Label-only field rows applied at a LOAD, per row
    /// (`<Type>#<prop>`). Diagnostic only.
    pub field_labels_applied: std::collections::BTreeMap<String, u64>,
    /// Sink compositions under a barrier class whose row reached the
    /// argument under a path whose stored values were not known: the
    /// barrier could not decide, and the finding stands.
    pub barrier_unknown_path: u64,
    /// The fact census of every function solve that crossed the facts
    /// bound, one entry per crossing (the first solve and the
    /// without-openings solve). Diagnostic only: it is computed at the
    /// crossing, before the facts are dropped, and it changes no result.
    pub bound_census: Vec<BoundCensus>,
    /// Function-value facts (`Port::FuncRef` input) that a widening
    /// dropped instead of spreading: a widened function value can never
    /// resolve a call (it is callable only with empty paths and `keeps`,
    /// see `apply_func_value`), so it carries nothing. The drops all sit
    /// at the widening points (`widen_pair`, the pair-widened arrival, the
    /// node collapse, the row cap); the single insertion point
    /// (`join_insert`) keeps every widened fact, because the composed cut
    /// forms that arrive from other functions are the ones that bind the
    /// calls and carry the findings.
    pub fn_value_facts_dropped_at_widen: u64,
    /// Calls whose instance took the catalog rows instead of the body
    /// summary: a callee that a summary or neutral row models uses its rows
    /// even when it has a body in scope (row wins where a row exists).
    pub rows_over_body: u64,
    /// The bodyless defaults of the unmodeled candidates of an interface
    /// call site that were skipped because another candidate of the site
    /// has a row or a body: the default of an unmodeled implementation
    /// would move the whole value into the result beside the modeled
    /// knowledge of the others.
    pub iface_default_skipped: u64,
    /// Guards that a Flow IR emitter put on a step whose op is not COPY.
    /// A guard clears only on a copy, so such a guard does nothing; the
    /// count names the load, not a clear. Diagnostic only: not a load
    /// error, older emitters must still load.
    pub guards_on_non_copy: u64,
    /// One entry per marked constant-test copy, up to the first 200:
    /// where the mark happened and what the test said. Diagnostic only.
    pub const_test_mark_sites: Vec<ConstTestMarkSite>,
    /// How many guarded copies an origin test fixed the URL start on
    /// (ORIGIN_IN, SAME_ORIGIN, passing outcome). Diagnostic counter.
    pub origin_test_fixes: u64,
    /// One entry per origin-fixed copy, up to the first 200: where the fix
    /// happened and what the test said. Diagnostic only.
    pub origin_test_fix_sites: Vec<OriginTestFixSite>,
}

impl Stats {
    /// Add the counts of the next solves.
    fn add(&mut self, more: Stats) {
        let Stats {
            place_passes,
            place_solves,
            place_seeds,
            place_pass_limit,
            place_answers,
            order_limits,
            path_cuts,
            over_guesses,
            paths_per_node,
            rows_per_function,
            widened_by_prefix,
            widened_to_deep,
            pair_rows_kept_exact,
            catalog_matched_generic,
            function_value_depth,
            scc_round_limit,
            scc_work_limit,
            scc_coarse_steps,
            scc_widened_components,
            scc_widened_pairs,
            scc_rounds,
            scc_max_rounds,
            scc_components_over_two,
            weight_truncations,
            fair_share_calls,
            fair_share_pairs,
            fair_share_rows,
            overflow_dominated,
            row_limit_cuts_by_arm,
            evictions_by_site,
            evicted_rearrivals,
            evicted_readmissions,
            evicted_reevictions,
            evicted_rearrival_derivs,
            exact_rows_by_source_port,
            base_rows_by_source_port,
            row_limit_cut_sites,
            mut functions_defaulted_by_memory,
            cut_findings,
            glue_findings,
            local_facts,
            local_applies,
            widened_functions,
            leaf_out_sites,
            remote_leaf_sites,
            callback_defaults,
            pair_paths_hist,
            openings,
            openings_reused,
            opening_depth_max,
            openings_cut,
            values_of_other_signature,
            covered_arrivals,
            covered_facts,
            openings_defaulted,
            nodes_made_by_defaults,
            instances_made,
            open_ports,
            open_ports_max_per_function,
            open_ports_max_function,
            open_ports_cut,
            nodes_made_by_openings,
            open_node_guard,
            functions_resolved_without_openings,
            functions_resolved_without_object_writes,
            functions_solved_coarse,
            functions_defaulted_by_bound,
            const_test_marks,
            mut sinks_unsolved_by_bound,
            call_args_dropped,
            mut largest_made_functions,
            barrier_cut_by_class,
            barrier_cut_by_name,
            field_rows_matched,
            field_rows_not_applicable,
            field_sources_made,
            field_sink_hits,
            field_labels_applied,
            barrier_unknown_path,
            mut bound_census,
            fn_value_facts_dropped_at_widen,
            rows_over_body,
            iface_default_skipped,
            guards_on_non_copy,
            const_test_mark_sites,
            origin_test_fixes,
            origin_test_fix_sites,
        } = more;
        for (to, n) in [
            (&mut self.place_passes, place_passes),
            (&mut self.place_solves, place_solves),
            (&mut self.place_seeds, place_seeds),
            (&mut self.place_pass_limit, place_pass_limit),
            (&mut self.order_limits, order_limits),
            (&mut self.path_cuts, path_cuts),
            (&mut self.over_guesses, over_guesses),
            (&mut self.paths_per_node, paths_per_node),
            (&mut self.rows_per_function, rows_per_function),
            (&mut self.widened_by_prefix, widened_by_prefix),
            (&mut self.widened_to_deep, widened_to_deep),
            (&mut self.pair_rows_kept_exact, pair_rows_kept_exact),
            (&mut self.catalog_matched_generic, catalog_matched_generic),
            (&mut self.function_value_depth, function_value_depth),
            (&mut self.scc_round_limit, scc_round_limit),
            (&mut self.scc_work_limit, scc_work_limit),
            (&mut self.scc_coarse_steps, scc_coarse_steps),
            (&mut self.scc_widened_components, scc_widened_components),
            (&mut self.scc_widened_pairs, scc_widened_pairs),
            (&mut self.scc_rounds, scc_rounds),
            (&mut self.scc_components_over_two, scc_components_over_two),
            (&mut self.weight_truncations, weight_truncations),
            (&mut self.fair_share_calls, fair_share_calls),
            (&mut self.fair_share_pairs, fair_share_pairs),
            (&mut self.fair_share_rows, fair_share_rows),
            (&mut self.overflow_dominated, overflow_dominated),
            (&mut self.evicted_rearrivals, evicted_rearrivals),
            (&mut self.evicted_readmissions, evicted_readmissions),
            (&mut self.evicted_reevictions, evicted_reevictions),
            (&mut self.evicted_rearrival_derivs, evicted_rearrival_derivs),
            (&mut self.local_facts, local_facts),
            (&mut self.local_applies, local_applies),
            (&mut self.callback_defaults, callback_defaults),
            (&mut self.openings, openings),
            (&mut self.openings_reused, openings_reused),
            (&mut self.openings_cut, openings_cut),
            (
                &mut self.values_of_other_signature,
                values_of_other_signature,
            ),
            (&mut self.covered_arrivals, covered_arrivals),
            (&mut self.covered_facts, covered_facts),
            (&mut self.openings_defaulted, openings_defaulted),
            (&mut self.nodes_made_by_defaults, nodes_made_by_defaults),
            (&mut self.instances_made, instances_made),
            (&mut self.open_ports, open_ports),
            (&mut self.open_ports_cut, open_ports_cut),
            (&mut self.nodes_made_by_openings, nodes_made_by_openings),
            (&mut self.open_node_guard, open_node_guard),
            (
                &mut self.functions_resolved_without_openings,
                functions_resolved_without_openings,
            ),
            (
                &mut self.functions_resolved_without_object_writes,
                functions_resolved_without_object_writes,
            ),
            (&mut self.functions_solved_coarse, functions_solved_coarse),
            (
                &mut self.functions_defaulted_by_bound,
                functions_defaulted_by_bound,
            ),
            (&mut self.const_test_marks, const_test_marks),
            (&mut self.call_args_dropped, call_args_dropped),
            (
                &mut self.field_rows_not_applicable,
                field_rows_not_applicable,
            ),
            (&mut self.field_sources_made, field_sources_made),
            (&mut self.field_sink_hits, field_sink_hits),
            (&mut self.barrier_unknown_path, barrier_unknown_path),
            (
                &mut self.fn_value_facts_dropped_at_widen,
                fn_value_facts_dropped_at_widen,
            ),
            (&mut self.rows_over_body, rows_over_body),
            (&mut self.iface_default_skipped, iface_default_skipped),
            (&mut self.guards_on_non_copy, guards_on_non_copy),
            (&mut self.origin_test_fixes, origin_test_fixes),
        ] {
            *to += n;
        }
        self.scc_max_rounds = self.scc_max_rounds.max(scc_max_rounds);
        self.opening_depth_max = self.opening_depth_max.max(opening_depth_max);
        if open_ports_max_per_function > self.open_ports_max_per_function {
            self.open_ports_max_per_function = open_ports_max_per_function;
            self.open_ports_max_function = open_ports_max_function;
        }
        for (to, n) in self.pair_paths_hist.iter_mut().zip(pair_paths_hist) {
            *to += n;
        }
        fn sum<K: Ord, N: std::ops::AddAssign + Default>(
            to: &mut BTreeMap<K, N>,
            more: BTreeMap<K, N>,
        ) {
            more.into_iter()
                .for_each(|(k, n)| *to.entry(k).or_default() += n);
        }
        sum(&mut self.place_answers, place_answers);
        sum(&mut self.row_limit_cuts_by_arm, row_limit_cuts_by_arm);
        sum(&mut self.evictions_by_site, evictions_by_site);
        sum(
            &mut self.exact_rows_by_source_port,
            exact_rows_by_source_port,
        );
        sum(&mut self.base_rows_by_source_port, base_rows_by_source_port);
        sum(&mut self.cut_findings, cut_findings);
        sum(&mut self.glue_findings, glue_findings);
        sum(&mut self.barrier_cut_by_class, barrier_cut_by_class);
        sum(&mut self.field_rows_matched, field_rows_matched);
        sum(&mut self.field_labels_applied, field_labels_applied);
        for (class, names) in barrier_cut_by_name {
            sum(self.barrier_cut_by_name.entry(class).or_default(), names);
        }
        for (at, site) in row_limit_cut_sites {
            match self.row_limit_cut_sites.get_mut(&at) {
                Some(old) => {
                    // the first cut stays, the last one is new
                    sum(&mut old.arms, site.arms);
                    old.last_pair_exact = site.last_pair_exact;
                    old.last_pair_base = site.last_pair_base;
                    old.last_facts = site.last_facts;
                }
                None => {
                    self.row_limit_cut_sites.insert(at, site);
                }
            }
        }
        self.widened_functions.extend(widened_functions);
        self.leaf_out_sites.extend(leaf_out_sites);
        self.remote_leaf_sites.extend(remote_leaf_sites);
        self.functions_defaulted_by_memory
            .append(&mut functions_defaulted_by_memory);
        self.sinks_unsolved_by_bound
            .append(&mut sinks_unsolved_by_bound);
        self.bound_census.append(&mut bound_census);
        // these lists have only the first ones, and only the largest ones
        let room = |have: usize| MOST_TEST_SITES.saturating_sub(have);
        self.const_test_mark_sites.extend(
            const_test_mark_sites
                .into_iter()
                .take(room(self.const_test_mark_sites.len())),
        );
        self.origin_test_fix_sites.extend(
            origin_test_fix_sites
                .into_iter()
                .take(room(self.origin_test_fix_sites.len())),
        );
        self.largest_made_functions
            .append(&mut largest_made_functions);
        self.keep_largest_made();
    }

    fn keep_largest_made(&mut self) {
        let all = &mut self.largest_made_functions;
        all.sort_by(|a, b| b.2.cmp(&a.2).then_with(|| a.0.cmp(&b.0)));
        all.truncate(10);
    }
}

/// The entries of the lists of the constant tests and of the origin tests.
const MOST_TEST_SITES: usize = 200;

/// One origin-fixed copy: where the guard sat and what the test said.
/// Diagnostic only; the list holds at most the first 200 fixes.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct OriginTestFixSite {
    /// The name of the function the guarded copy sits in.
    pub function: String,
    /// The file and line of the function, when the frontend wrote them.
    pub site: String,
    /// The 1-based index of the constant test.
    pub test: u32,
    /// The kind of the origin test (`origin_in`, `same_origin`).
    pub kind: String,
    /// The outcome the guard asked for (`true`, `false`, ...).
    pub outcome: String,
    /// The test is negated (the value's origin is NONE OF the constants).
    pub negated: bool,
    /// The constant texts the test compares against (empty for
    /// SAME_ORIGIN).
    pub consts: Vec<String>,
}

/// One marked constant-test copy: where the guard sat and what the test
/// said. Diagnostic only; the list holds at most the first 200 marks.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct ConstTestMarkSite {
    /// The name of the function the guarded copy sits in.
    pub function: String,
    /// The file and line of the function, when the frontend wrote them.
    pub site: String,
    /// The 1-based index of the constant test.
    pub test: u32,
    /// The outcome the guard asked for (`true`, `false`, ...).
    pub outcome: String,
    /// The test is negated (the value is NONE OF the constants).
    pub negated: bool,
    /// The constant texts the test compares against.
    pub consts: Vec<String>,
}

/// The canonical rank of an exact or base key: the total path length
/// first, then the whole key by its content order. The rank is a strict
/// total order that does not depend on the arrival: it leaves no ties
/// between distinct keys (two keys that differ only in `keeps` compare
/// by `keeps`), so the key a budget trades away does not depend on the
/// order of arrival or on the iteration order of a collection.
pub fn rank_key(k: &RowKey) -> (usize, RowKey) {
    (k.in_path.len() + k.out_path.len(), *k)
}

/// The kind of a port, as the census names it: the enum variant without
/// its payload.
pub fn port_kind(p: Port) -> &'static str {
    match p {
        Port::Param(_) => "Param",
        Port::Receiver => "Receiver",
        Port::Return(_) => "Return",
        Port::ArgOut(_) => "ArgOut",
        Port::ReceiverOut => "ReceiverOut",
        Port::Global(_) => "Global",
        Port::Src(..) => "Source",
        Port::Endpoint(..) => "Endpoint",
        Port::Sink(..) => "Sink",
        Port::SinkClass(_) => "SinkClass",
        Port::Fn(..) => "FunctionValue",
        Port::FuncRef(_) => "FuncRef",
        Port::Node(_) => "Node",
    }
}

/// The arm that wrote a `row limit` cut hop. Every stamp goes through
/// the same `widened` call, so the run counts each stamp under the arm
/// whose limit the arrival ran over. The letters name the arms in the
/// stats keys and the census line.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RowLimitArm {
    /// The exact-key budget of the (input port, output port) pair
    /// refused the arrival, with no better-ranked key to trade.
    PairBudget,
    /// The row cap of the whole function (`rows_per_function`) was over
    /// when the arrival ran over a pair budget.
    FunctionCap,
    /// The base rows of the pair (the node-collapse forms) ran over
    /// their pair bound, with the function cap not over.
    BaseBound,
    /// The arrival reached the DEEP -> DEEP state of the pair.
    Deep,
    /// The arrival took the exact slot of a worse-ranked stored key, and
    /// the evicted key went to the overflow forms.
    Eviction,
    /// The re-widen moved the stored wide rows of a pair to a shorter
    /// prefix (each re-stamped row counts here).
    Rewiden,
}

impl RowLimitArm {
    /// The letter of the arm in the stats keys and the census line.
    pub fn label(self) -> &'static str {
        match self {
            Self::PairBudget => "A",
            Self::FunctionCap => "B",
            Self::BaseBound => "C",
            Self::Deep => "D",
            Self::Eviction => "E",
            Self::Rewiden => "F",
        }
    }
}

/// The first `row limit` cut of one (function, input port, output port)
/// site: the arms that stamped there, and the sizes the solve held at
/// the first cut.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct RowLimitCutSite {
    /// The arms that stamped at the site, by label, with their counts.
    pub arms: std::collections::BTreeMap<&'static str, u64>,
    /// The exact keys of the pair at the first cut.
    pub pair_exact: u64,
    /// The base (collapsed) rows of the pair at the first cut.
    pub pair_base: u64,
    /// The facts of the function at the first cut.
    pub facts: u64,
    /// The exact keys of the pair at the last cut so far.
    pub last_pair_exact: u64,
    /// The base rows of the pair at the last cut so far.
    pub last_pair_base: u64,
    /// The facts of the function at the last cut so far.
    pub last_facts: u64,
    /// The limits in force at the first cut.
    pub limit_paths_per_pair: u64,
    pub limit_rows_per_function: u64,
    pub limit_overflow_rows_per_pair: u64,
    pub limit_paths_per_node: u64,
}

/// One cut site that a written finding's route names in a `row limit`
/// cut hop: the arms that stamped there, the findings that name it, and
/// the sizes at the first and the last cut of the site.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize)]
pub struct RowLimitCutOnFinding {
    /// The function that holds the pair.
    pub function: String,
    /// The function id in the program.
    pub fid: u32,
    /// The file of the function.
    pub file: String,
    pub line: u32,
    /// The port the hop names, as the hop text names it (`n86`).
    pub node: String,
    /// The (input port, output port) pair, as the hop text names it.
    pub pair: String,
    /// The arms that stamped at the site, by letter, with their counts.
    pub arms: std::collections::BTreeMap<&'static str, u64>,
    /// The findings whose route names this site.
    pub findings: u64,
    /// The findings of tier 2 whose every cut hop (of any limit kind)
    /// names this site: tier 2 only because of it.
    pub findings_tier2_only: u64,
    /// The exact keys of the pair at the first cut.
    pub first_pair_exact: u64,
    pub first_pair_base: u64,
    pub first_facts: u64,
    pub last_pair_exact: u64,
    pub last_pair_base: u64,
    pub last_facts: u64,
    pub limit_paths_per_pair: u64,
    pub limit_rows_per_function: u64,
    pub limit_overflow_rows_per_pair: u64,
    pub limit_paths_per_node: u64,
}

/// The fact census of one crossing of the facts bound: what the facts of
/// the stopped solve were, so the growth is named, not guessed at.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BoundCensus {
    /// The name of the function that crossed.
    pub function: String,
    /// Its file and the line of its declaration.
    pub file: String,
    pub line: u32,
    /// 1 = the first solve crossed, 2 = the without-openings solve crossed.
    pub crossing: u32,
    /// The static size S the bound was built from.
    pub static_size: u64,
    /// The facts the solve held at the crossing.
    pub facts: u64,
    /// Distinct (node, path) pairs of the facts whose input port is a node.
    pub distinct_node_paths: u64,
    /// Distinct nodes that hold such a fact.
    pub distinct_nodes: u64,
    /// Histogram of facts per (node, path), in log2 buckets: bucket `i`
    /// holds the pairs with more than 2^i-1 and at most 2^i facts.
    pub facts_per_node_path: Vec<u64>,
    /// Facts whose input port is not a node (a parameter, a source, ...).
    pub facts_on_ports: u64,
    /// The 20 nodes with the most facts.
    pub top_nodes: Vec<BoundCensusNode>,
    /// Histogram of path lengths over the input and output paths of all
    /// facts; bucket `i` is the length `i`, `widened` is a widened path.
    pub path_length: std::collections::BTreeMap<String, u64>,
    /// Histogram of the path content kinds over the same paths.
    pub path_content: std::collections::BTreeMap<String, u64>,
    /// The 20 roots (the origins of the input ports) with the most facts.
    pub top_roots: Vec<(String, u64)>,
    /// Histogram of the guess sets of a fact, in log2 buckets: bucket `i`
    /// holds the facts whose largest group weight holds more than 2^i-1
    /// and at most 2^i minimal guess sets.
    pub guess_sets_per_fact: Vec<u64>,
    /// The 20 guess atoms that the most facts carry.
    pub top_guess_atoms: Vec<(String, u64)>,
    /// Distinct guess atoms over all facts.
    pub distinct_guess_atoms: u64,
    /// The (input, output) pairs the limits of this solve widened.
    pub widened_pairs: u64,
    /// Node collapses the limits of this solve did.
    pub node_collapses: u64,
    /// Row caps the limits of this solve hit.
    pub row_caps: u64,
}

/// One node of `BoundCensus::top_nodes`.
#[derive(Clone, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct BoundCensusNode {
    /// The node index in the function.
    pub node: u32,
    /// The node kind, as the proto names it.
    pub kind: String,
    /// The type of the node (the type table entry; empty when none).
    pub type_class: String,
    /// The line and column of the node in the source.
    pub line: u32,
    pub col: u32,
    /// Facts that arrive at this node.
    pub facts: u64,
    /// Distinct paths of those facts.
    pub paths: u64,
}

/// The number of buckets of `Stats::pair_paths_hist`.
pub const PAIR_PATH_BUCKETS: usize = 32;

/// The progress report of a run: one line on stderr each `every`. It only
/// reports; it changes no result.
pub struct Progress {
    start: std::time::Instant,
    last: std::time::Instant,
    every: std::time::Duration,
    /// The component in work (1-based), the number of components, the bodies
    /// of the component, the round of its fixpoint.
    scc: (usize, usize, usize, usize),
    /// Function solves that ended.
    solves: u64,
    /// Nanoseconds spent writing progress lines, measured exactly so the
    /// phase times can subtract it.
    spent_ns: u64,
    /// When set, every line lands here as well: the tests read the lines
    /// without a subprocess. stderr keeps its line.
    capture: Option<std::sync::Arc<std::sync::Mutex<Vec<String>>>>,
}

impl Progress {
    pub fn every(seconds: u64) -> Progress {
        let now = std::time::Instant::now();
        Progress {
            start: now,
            last: now,
            every: std::time::Duration::from_secs(seconds.max(1)),
            scc: (0, 0, 0, 0),
            solves: 0,
            spent_ns: 0,
            capture: None,
        }
    }

    /// A progress report that is due at once: for the tests, which read one
    /// line of a small synthetic solve.
    pub fn every_ms(ms: u64) -> Progress {
        let now = std::time::Instant::now();
        Progress {
            start: now,
            last: now,
            every: std::time::Duration::from_millis(ms),
            scc: (0, 0, 0, 0),
            solves: 0,
            spent_ns: 0,
            capture: None,
        }
    }

    /// Send every line into the returned buffer as well as stderr: the
    /// tests read the lines from it.
    pub fn capture_on(&mut self) -> std::sync::Arc<std::sync::Mutex<Vec<String>>> {
        let sink = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        self.capture = Some(sink.clone());
        sink
    }

    /// One line: into the capture buffer when it is on, and to stderr.
    fn emit(&self, line: String) {
        if let Some(c) = &self.capture {
            c.lock().expect("progress capture").push(line.clone());
        }
        eprintln!("{line}");
    }

    /// The nanoseconds spent writing progress lines.
    pub fn spent_ns(&self) -> u64 {
        self.spent_ns
    }

    fn due(&mut self) -> bool {
        if self.last.elapsed() < self.every {
            return false;
        }
        self.last = std::time::Instant::now();
        true
    }

    /// The part of a line that each phase shares.
    fn head(&self, stats: &Stats, arena: &Arena) -> String {
        format!(
            "progress t={}s scc={}/{} scc_bodies={} round={} solves={} local_facts={} local_applies={} derivs={} derivs_mb={} path_cuts={} node_limit={} row_limit={} weight_truncations={}",
            self.start.elapsed().as_secs(),
            self.scc.0,
            self.scc.1,
            self.scc.2,
            self.scc.3,
            self.solves,
            stats.local_facts,
            stats.local_applies,
            arena.len(),
            arena.len() * std::mem::size_of::<Deriv>() / (1 << 20),
            stats.path_cuts,
            stats.paths_per_node,
            stats.rows_per_function,
            stats.weight_truncations,
        )
    }
}

/// The smaller limits for a function that crosses the facts bound: paths of
/// a node, paths of a pair, overflow rows of a pair, rows of the function,
/// and whether the function values stay closed.
pub(crate) const COARSE_STEPS: [(usize, u32, usize, usize, bool); 4] = [
    (16, 64, 16, 4096, false),
    (16, 64, 16, 4096, true),
    (4, 16, 4, 1024, true),
    (1, 4, 1, 256, true),
];

/// The smaller limits for the functions of a component that needs too much
/// work ([`Limits::work_per_group`]): paths of a node, paths of a pair, overflow
/// rows of a pair, rows of a function.
const GROUP_STEPS: [(usize, u32, usize, usize); 2] = [(16, 32, 8, 1024), (4, 8, 4, 256)];

/// The work of a group of functions that call each other, in solves that need
/// all of `Limits::work_per_solve`: with own code, and with library code only.
const WORK_OF_GROUP: u64 = 10;
const WORK_OF_LIBRARY_GROUP: u64 = 2;

/// The passes that a component gets to settle with widened summaries.
const CLOSE_ROUNDS: usize = 4;

fn kinds_of<W: Weight>(groups: &[Group<W>]) -> KindSet {
    groups.iter().fold(0, |all, g| all | g.mask)
}

/// The same ways with the guess `widened`. The proofs get a cut hop.
fn widened_groups<W: Weight>(
    arena: &mut Arena,
    groups: &[Group<W>],
    func: u32,
    port: Port,
    kind: CutKind,
) -> Arc<[Group<W>]> {
    let widened = W::guess(crate::algebra::Guess::Widened);
    let pair = None;
    let cut = |g: &Group<W>| Group {
        w: g.w.times(&widened),
        proof: arena.alloc(
            How::Cut {
                func,
                port,
                kind,
                pair,
            },
            g.proof,
        ),
        via: DerivId::NONE,
        mask: g.mask,
    };
    groups.iter().map(cut).collect()
}

/// Is the row a function that arrives as it is? Only such a value opens a call.
fn is_called_value<W: Weight>(r: &Row<W>) -> bool {
    let is_function = matches!(r.in_port, Port::FuncRef(_));
    is_function && r.keeps && r.in_path.is_itself() && r.out_path.is_itself()
}

/// Add the row, or join it with the one that has its key.
fn join_row<W: Weight>(rows: &mut BTreeMap<RowKey, Row<W>>, row: Row<W>) {
    match rows.get_mut(&row.key()) {
        Some(known) => {
            known.join_in(&row);
        }
        None => {
            rows.insert(row.key(), row);
        }
    }
}

#[derive(Clone)]
pub struct Limits {
    /// Follow function values that sit in a table or in a field: a step
    /// that the callee takes out of a table under an unknown key can be
    /// each step of the table, and the arguments and the result of the call
    /// go up through a helper as they do for a function value that is the
    /// parameter itself.
    pub function_tables: bool,
    /// The default of a call without a body and without a row passes an
    /// error argument to the results that are errors or data: a function
    /// that gets an error mostly wraps or converts it.
    pub wrapped_errors: bool,
    /// A call of another service without a row gives nothing back, and the
    /// client keeps nothing of the request. Without it the answer and the
    /// client hold the request, as a guess. What another service
    /// does with a request is in its own program: its table of answers
    /// gives the rows, and a service without a table mostly answers with
    /// data of its own.
    pub silent_services: bool,
    /// The rows to a sink class have a limit of their own, so that a large
    /// function does not lose its sinks. Without it they count for the limits
    /// of the facts, and the sinks of a row past a limit are not found.
    pub exact_sink_rows: bool,
    /// A row from a source, a function or a global to a sink or a global is
    /// complete: no caller changes one of its ends. It stays in the summary
    /// of the function where it arises. Without this each function above
    /// holds a copy of it, and in a large program most rows are such copies.
    pub complete_rows_once: bool,
    /// Two results of a call, or a result and an argument, can hold the same
    /// object. With this mark a summary says it, and a write of the caller
    /// through one of them is seen through the other one.
    pub shared_results: bool,
    /// The same for package variables: a function can put one object in two
    /// places of a variable, or an object of one variable into another one.
    pub shared_variables: bool,
    /// A call of a function value runs only a function with the parameters
    /// and the results of the call. For a language with exact function types.
    pub exact_signatures: bool,
    /// A callee calls a function that comes from a place below a cut path. The
    /// call goes on to the callers only when the type of the place leads to a
    /// function (see `function_types`).
    pub function_types: bool,
    /// Do not follow a guess that a fact with an open path covers.
    pub skip_covered: bool,
    /// The exact model of the call of a function value. A captured variable
    /// is its cell. What the value returns reaches the results of the call,
    /// each result its own node, and from there only what the body of the
    /// calling function does with it. What the value writes through a
    /// reference parameter reaches the argument of the call, and what it
    /// writes into a captured variable reaches the variable of the function
    /// that made the value. A value that a function gets inside of an
    /// object (a field, a list, a table) goes the same way as a value that
    /// is the parameter itself. Without it the first result reaches every
    /// result of the function that makes the call, and a write through a
    /// captured cell is lost.
    pub exact_callbacks: bool,
    /// A write through one name of an object reaches the object, and from
    /// there each place that holds it: `h.b = b; h.b.s = x` writes `b.s`.
    /// Only a write goes back over a store. Data that was only copied into
    /// the holder does not, so two objects in one place stay apart.
    pub object_writes: bool,
    /// A store gives a place a new value, and a later read does not get the
    /// old one: `t.name = "***"; log(t)` logs all of `t` but the name. It holds
    /// when the store runs on each way from the moment that brought the old
    /// value to the read. A function that always overwrites a place below its
    /// parameter counts as a store at the call. It needs `object_writes`, and
    /// facts with the order of the steps.
    pub overwrites: bool,
    /// What the checks of the program tell of a value: after `if err :=
    /// check(in); err != nil { return err }` a read of `in.ID` gives a value
    /// that passed the check, also in a function that is called later. The
    /// rules (`[[guard]]`) say which label it gets. It needs `overwrites`, and
    /// facts with FACT_CHECKS.
    pub checked_places: bool,
    /// The facts of the function that is solved now, with the object writes;
    /// 0: the first try. The solver sets it.
    pub object_facts: u64,
    /// A text, a number and a bool have no fields and point to nothing: a
    /// value with a path that starts with one is another type (the failed
    /// branch of a type test) and does not flow.
    pub typed_paths: bool,
    /// A value of a struct type has the fields of this struct and no other
    /// part. For a language without inheritance: there the type of a variable
    /// is the type of its object. It needs `typed_paths`.
    pub struct_paths: bool,
    /// The guess at an interface call is the type of the object. A route that
    /// enters and leaves an object by methods of one type has one guess, and
    /// not one for each call.
    pub object_types: bool,
    /// Each note of an interface call counts as a guess (see `Guess::is_note`).
    /// Then `most_guesses` also ends the long ways through interfaces with many
    /// types: the run finds fewer routes and needs less memory.
    pub count_notes: bool,
    /// A call of a function value from a package variable, or from a field
    /// of an object that only the outside gives, reaches the functions that
    /// the program puts into this variable or field.
    pub function_places: bool,
    pub paths_per_node: usize,
    /// The distinct keys one (input port, output port) pair of a function
    /// may hold. The pair over the budget keeps its exact rows and widens
    /// the arrival that runs over by prefix; the deep form is reached only
    /// when even the one-item head does not fit the overflow budget. The
    /// default is 64. A small budget widens many pairs: their findings lose
    /// the proof, and the deep rows make spurious pairs. A large budget
    /// pushes more nodes over `paths_per_node`.
    pub paths_per_pair: u32,
    /// The prefix rows one (input port, output port) pair may hold for its
    /// overflow arrivals. An arrival that runs over the pair budget is
    /// widened to the largest head that fits this budget; when even the
    /// one-item head does not fit, the pair goes deep. The default is 16.
    pub overflow_rows_per_pair: usize,
    pub rows_per_function: usize,
    pub scc_rounds: usize,
    /// The facts that the global step may hold.
    pub global_facts: usize,
    /// The steps of the global step in a program where one call can reach many
    /// functions. The cheapest ways come first, so the ways that are left out
    /// need the most guesses. 0 = no bound.
    pub global_steps: u64,
    /// The concrete sinks that one (source site, class) may list in the
    /// findings; the cheapest are kept.
    pub finding_cap: usize,
    /// With more seeds than this for one (source, sink class), the seeds walk
    /// together to the sinks. Fewer seeds walk alone: then other sources use
    /// their walks again.
    pub walks_alone: usize,
    /// The guess sets that the last phase follows to one place for one look of
    /// the value. With more of them the number of guesses of a finding is more
    /// often the lowest one, and the phase takes more time.
    pub guess_ways: usize,
    /// The guesses that a finding may have; notes do not count (see
    /// `Guess::is_note`). A route never loses a guess on its way, so a row
    /// with more is not kept: it is in no such finding.
    pub most_guesses: usize,
    /// The run stops when the peak resident set size of the process is over
    /// this number of bytes. 0 = no limit.
    pub max_rss_bytes: u64,
    /// The work that one component may spend over all its rounds: the applied
    /// constraints and the rows that were put together. In a language with
    /// free arguments, a component over it is solved again with smaller limits
    /// (see `GROUP_STEPS`), and in the end all its pairs are widened. In a
    /// language with exact types it stops and is closed at once: its pairs are
    /// widened, and each function is solved again with the widened summaries
    /// (`Solver::close_unsettled`). There a function that is in no component has
    /// this bound for each solve; over it the function is solved again with
    /// smaller limits (`COARSE_STEPS`). 0 = no bound.
    ///
    /// The default is about two times the work of the largest component that
    /// is known to settle. A smaller bound costs more than it saves: a closed
    /// component has wider summaries, and each caller pays for them.
    pub work_per_group: u64,
    /// The work of one function solve in a language with free arguments, see
    /// `work_per_group`. There one call can reach many functions, and the
    /// facts alone do not tell the work. A solve over it stops, and the
    /// function is solved again with smaller limits (`COARSE_STEPS`).
    /// The last of them has no such bound, so the work alone never takes the
    /// body of a function away. 0 = no bound.
    /// Functions that call each other may need this together for 10 solves, or
    /// for 2 when all of them are library code; then `GROUP_STEPS` follow.
    pub work_per_solve: u64,
    /// The passes after the first one that give functions to the calls of a
    /// field or a variable: a function that a place gives can put other
    /// functions into other places. What changes in the last pass is a guess.
    pub place_passes: usize,
    /// How deep the openings of function values may nest: the opening of a
    /// value whose body opens another value, and so on. Over the bound the
    /// call is not opened as a proven call; a finding through it carries the
    /// `calls` guess. A chain of healthy wrappers nests 2–3 deep; the
    /// default leaves room far above that.
    pub opening_depth: usize,
    /// The open call ports that one function summary may hold. Each helper
    /// level carries the open ports of its callees up, so a wiring function
    /// with many function-value parameters would grow the summary of every
    /// caller. Over the bound the port is cut once for the solve: the row
    /// still goes up, but with the `calls` guess on it, so a finding
    /// through it is tier 2 and names the callee.
    pub open_ports_per_function: usize,
    /// The facts of one function solve, over `facts_per_static * S` with S
    /// the static size of the function (static nodes + sites + function
    /// values), cross the bound: the solve stops and runs again without the
    /// openings; a second crossing defaults the function to its bodyless
    /// default with the `SolveBound` guess. The constant is 2^8: a
    /// usual function needs fewer than 200 facts for each S, while a solve
    /// whose facts grow without its nodes (work in the reopened openings)
    /// crosses it.
    pub facts_per_static: u64,
}

impl Limits {
    /// Can no finding take the row, because it has more guesses than a finding
    /// may have?
    pub fn has_too_many_guesses<W: Weight>(&self, groups: &[Group<W>]) -> bool {
        self.most_guesses != usize::MAX
            && groups
                .iter()
                .all(|g| guesses_in(g.w.set_cost()) > self.most_guesses)
    }
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            function_tables: false,
            wrapped_errors: false,
            silent_services: false,
            exact_sink_rows: false,
            overwrites: false,
            checked_places: false,
            complete_rows_once: false,
            shared_results: false,
            shared_variables: false,
            exact_signatures: false,
            function_types: false,
            skip_covered: false,
            exact_callbacks: false,
            object_writes: false,
            object_facts: 0,
            typed_paths: false,
            struct_paths: false,
            object_types: false,
            count_notes: false,
            function_places: false,
            paths_per_node: 16,
            paths_per_pair: 64,
            overflow_rows_per_pair: 16,
            rows_per_function: 4096,
            scc_rounds: 64,
            global_facts: 2_000_000,
            global_steps: 200_000,
            finding_cap: 1024,
            walks_alone: 512,
            guess_ways: 4,
            most_guesses: usize::MAX,
            max_rss_bytes: 0,
            work_per_group: 40_000_000,
            work_per_solve: 300_000,
            place_passes: 8,
            opening_depth: 32,
            open_ports_per_function: 64,
            facts_per_static: 256,
        }
    }
}

impl Limits {
    /// Is the process over the memory limit?
    fn over_memory(&self) -> bool {
        self.max_rss_bytes != 0 && crate::mem::peak_rss_bytes() > self.max_rss_bytes
    }
}

/// Counts of the global step of the findings.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct GlobalStats {
    /// Distinct facts "this source value is in this global variable at this path".
    pub facts: u64,
    /// Derivations of a fact that were the cheapest for a kind when found.
    pub chains: u64,
    /// Facts that were composed with the rows that read their variable.
    pub applies: u64,
    /// A new fact was not taken because the step held `Limits::global_facts`,
    /// or a way was left out after `Limits::global_steps`.
    pub fact_limit: u64,
    /// The bytes of the chains and of the fact table, counted while the
    /// step was alive.
    pub mem_bytes: u64,
    /// The bytes of the chains alone (`mem_bytes` counts the fact table
    /// too); the census splits the two stores.
    pub chains_bytes: u64,
}

/// Counts of the frame walk of the findings.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct FrameStats {
    /// The places where a source or a global fact met a class row.
    pub seeds: u64,
    /// The states that the walk took.
    pub states_visited: u64,
    /// Concrete sinks dropped by the cap per (source site, class).
    pub cap: u64,
    /// The walks that the findings ran: one for each distinct start, and one
    /// for each distinct list of starts that walk together.
    pub walks_run: u64,
    /// The seeds the walk did not run: they repeat a seed of the same
    /// group with the same frame shape, label state and weight (they
    /// differ only in the delivery chain, whose route never wins).
    pub seeds_deduped: u64,
    /// The seeds that walked together with the others of their source.
    pub seeds_together: u64,
    /// The bytes of the seeds: the inline part and the per-seed link hop.
    /// The chain parts the seeds share are their own store (`seeds_shared_*`).
    pub seeds_bytes: usize,
    /// The chain-shared seed parts (prefix hops, weight, labels) held once
    /// per distinct chain behind an `Rc`: the element count and the bytes.
    pub seeds_shared: u64,
    pub seeds_shared_bytes: usize,
    /// How often a kept walk was used again. The hit rate is this over
    /// `walks_run`.
    pub walk_cache_hits: u64,
    /// The peak of the bytes of the cached walk states (the cache has a
    /// limit), and the bytes of every walk the phase built, live or freed.
    pub walk_states_peak_bytes: usize,
    pub walk_states_created_bytes: usize,
}

/// One line of the memory census: a store, the number of its elements, the
/// bytes of a typical element and the product. The bytes of a typical
/// element are the mean over the store: `bytes / elements`. `bytes` counts
/// `size_of` of the inline part plus the owned heap (a `Vec` by its
/// capacity, a `String` by its capacity, a `BTreeMap` entry with 32 bytes
/// of node overhead), walked over the real elements of the store.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug)]
pub struct MemoryLine {
    pub store: String,
    pub elements: u64,
    pub bytes_each: u64,
    pub bytes: u64,
}

/// A guard that a function exports: when result `result` has `outcome`, the
/// argument at call position `arg` has lost `kinds`. With a non-empty `path`,
/// only the content at that path below the argument has: the callee checked
/// that part of the argument (a field it read and validated), not the value
/// itself.
#[derive(Clone, Eq, PartialEq, Ord, PartialOrd, Debug)]
pub struct GuardRow {
    pub result: u32,
    pub outcome: Outcome,
    pub arg: u32,
    pub kinds: KindSet,
    pub path: Path,
    /// The value label the row puts on the checked content (a mark, not a
    /// delete); none for a legacy row that only removes kinds.
    pub label: Labels,
    /// The same mark for the data that the function itself puts into the place;
    /// none: it is not known that this data passed the check.
    pub written: Labels,
    /// The checked place holds a text, a number or a bool.
    pub value: bool,
}

/// A result that is the value at a place of an argument, as the result of a
/// getter is. Only when the argument is nil it can be a constant.
#[derive(Clone, Copy, Eq, PartialEq, Ord, PartialOrd, Debug)]
pub struct ReadRow {
    pub result: u32,
    pub arg: u32,
    pub path: Path,
}

#[derive(Clone, PartialEq, Debug)]
pub struct Summary<W> {
    pub rows: Vec<Row<W>>,
    pub guards: Vec<GuardRow>,
    /// The outcomes that a result never has: a function that always gives an
    /// error. Empty without `Limits::checked_places`.
    pub never: Vec<(u32, Outcome)>,
    /// The results that are a value of an argument. Empty without
    /// `Limits::checked_places`.
    pub reads: Vec<ReadRow>,
    /// The members of the sink-class rows, keyed by (input port, input path,
    /// class). A caller reads only the class row, never the members.
    pub frames: BTreeMap<SinkFrameKey, SinkFrame<W>>,
}

impl<W: Weight> Summary<W> {
    /// About the memory of the summary, in bytes.
    fn memory(&self) -> usize {
        use std::mem::size_of;
        let row = |r: &Row<W>| size_of::<Row<W>>() + r.groups.capacity() * size_of::<Group<W>>();
        size_of::<Self>()
            + self.rows.iter().map(row).sum::<usize>()
            + self.guards.capacity() * size_of::<GuardRow>()
            + self.reads.capacity() * size_of::<ReadRow>()
            + self
                .frames
                .values()
                .map(|f| f.memory() + size_of::<SinkFrameKey>())
                .sum::<usize>()
    }

    /// Equal in meaning: the ports, paths, keeps flag, kinds and the guess
    /// sets of the rows and of the frame members. Proofs and derivation ids
    /// do not count: they are new in every round while the meaning is equal.
    fn same(&self, other: &Summary<W>) -> bool {
        self.guards == other.guards
            && self.never == other.never
            && self.reads == other.reads
            && self.rows.len() == other.rows.len()
            && self
                .rows
                .iter()
                .zip(&other.rows)
                .all(|(a, b)| a.same_content(b))
            && self.frames.len() == other.frames.len()
            && self.frames.keys().eq(other.frames.keys())
            && self
                .frames
                .iter()
                .zip(other.frames.values())
                .all(|(a, b)| a.1.same(b))
    }

    /// What each input reaches, and with which kinds: the outputs, and the
    /// members of the sink frames. The paths do not count, only that a
    /// function value has none: such a value opens its calls.
    fn reached(&self) -> HashMap<(Port, Port, bool, Option<SinkMember>), KindSet> {
        let mut all = HashMap::default();
        for r in &self.rows {
            let end = (r.in_port, r.out_port, is_called_value(r), None);
            *all.entry(end).or_default() |= kinds_of(&r.groups);
        }
        for ((port, _, class), frame) in &self.frames {
            for run in &frame.runs {
                let kinds = kinds_of(&run.groups);
                for member in run.members() {
                    let member = Some(member.without_path());
                    let end = (*port, Port::SinkClass(*class), false, member);
                    *all.entry(end).or_default() |= kinds;
                }
            }
        }
        all
    }

    /// Does an input reach something here that it does not reach in `old`?
    fn reaches_more_than(&self, old: &Summary<W>) -> bool {
        let known = old.reached();
        let mut all = self.reached().into_iter();
        all.any(|(end, kinds)| kinds & !known.get(&end).unwrap_or(&0) != 0)
    }

    /// Take these rows instead of the own ones. An own row stays when its
    /// input does not reach its output there.
    fn take_rows(&mut self, rows: Vec<Row<W>>) {
        let mut known: HashMap<(Port, Port), KindSet> = HashMap::default();
        for r in &rows {
            *known.entry((r.in_port, r.out_port)).or_default() |= kinds_of(&r.groups);
        }
        let mut all: BTreeMap<RowKey, Row<W>> = rows.into_iter().map(|r| (r.key(), r)).collect();
        for r in std::mem::take(&mut self.rows) {
            let known = known.get(&(r.in_port, r.out_port)).unwrap_or(&0);
            if kinds_of(&r.groups) & !known != 0 {
                join_row(&mut all, r);
            }
        }
        self.rows = all.into_values().collect();
    }

    /// Join `old` (the summary of the round before) into this one and count
    /// the rows whose meaning changed: rows kept, weights the cheapest of
    /// both, members of a frame merged by meaning. The join makes the
    /// sequence of summaries monotone: a row once derived stays, a widened
    /// pair stays widened (its widened key is kept), and a weight can only
    /// improve.
    fn joined(mut self, old: &Summary<W>) -> (Summary<W>, usize) {
        let mut changed = 0usize;
        let mut rows: BTreeMap<RowKey, Row<W>> =
            self.rows.drain(..).map(|r| (r.key(), r)).collect();
        let old_keys: BTreeSet<RowKey> = old.rows.iter().map(|r| r.key()).collect();
        for k in rows.keys() {
            if !old_keys.contains(k) {
                changed += 1;
            }
        }
        for o in &old.rows {
            match rows.get_mut(&o.key()) {
                Some(n) => {
                    let was = n.groups.clone();
                    let was_labels = n.labels;
                    n.join_in(o);
                    if !same_weights(&was, &o.groups) || n.labels != was_labels {
                        changed += 1;
                    }
                }
                None => {
                    rows.insert(o.key(), o.clone());
                }
            }
        }
        self.rows = rows.into_values().collect();
        let mut lists = frames::Lists::default();
        let mut order = frames::Order::default();
        for (k, of) in &old.frames {
            let nf = self.frames.entry(*k).or_default();
            let mut merged: Vec<SinkMemberEntry<W>> = nf.entries().collect();
            let before: Vec<SinkMemberEntry<W>> = of.entries().collect();
            changed += frames::join_before(&mut merged, &before);
            order.sort(&mut merged);
            merged.dedup_by(|a, b| a.same(b));
            *nf = SinkFrame::new(&merged, &mut lists);
        }
        if self.guards != old.guards {
            let mut g = old.guards.clone();
            g.extend(self.guards.iter().cloned());
            g.sort();
            g.dedup();
            self.guards = g;
        }
        self.never.extend(
            old.never
                .iter()
                .filter(|n| !self.never.contains(n))
                .copied()
                .collect::<Vec<_>>(),
        );
        self.never.sort();
        self.reads.extend(
            old.reads
                .iter()
                .filter(|r| !self.reads.contains(r))
                .copied()
                .collect::<Vec<_>>(),
        );
        self.reads.sort();
        (self, changed)
    }
}

/// One round of a multi-function component, recorded when `record_rounds`
/// is on: the work of the round and the summaries after it. The recording
/// is for tests and reports; it changes no result.
#[derive(Clone, Debug)]
pub struct RoundLog<W: Weight> {
    pub component: usize,
    pub round: usize,
    pub facts: u64,
    pub applies: u64,
    /// Rows whose meaning changed against the round before.
    pub rows_changed: usize,
    /// The summary of each body after the round.
    pub summaries: Vec<(u32, Summary<W>)>,
    /// The length of the derivation arena at the end of the round. A round
    /// that changes no row must not grow it.
    pub derivs: usize,
}

/// The identity of a finding: source rule, source site, source parameter,
/// sink rule, sink site, sink argument.
/// The key of one finding: (source site, sink site, sink rule). Hits that
/// share the key differ only in the route or the guess set; one finding —
/// the best by (tier, fewest guesses, shortest route) — stands for them.
type FindingKey = (bool, u32, u32, u32, u32, u32);

/// The key of one hit of the frame walk: the full identity (source rule,
/// source site, source param, sink rule, sink site, sink arg).
type SinkKey = (u32, u32, u32, u32, u32, u32);

/// One derivation of a fact of the global step: the row from the source to
/// the global variable, the derivation that it continues, and the row (with
/// the function of its summary) that it added.
struct GlobalChain<'a, W> {
    row: Row<W>,
    parent: Option<u32>,
    last: (u32, &'a Row<W>),
}

struct GlobalStep<'a, W> {
    chains: Vec<GlobalChain<'a, W>>,
    /// For each fact, the derivations that say something new.
    facts: BTreeMap<RowKey, Ways<W, u32>>,
    /// The derivations to go on with. The cheapest comes first, so a fact is
    /// rarely applied again.
    work: BinaryHeap<Reverse<(Price, u32)>>,
    read: Read,
    stats: GlobalStats,
    max_facts: usize,
    limits: &'a Limits,
}

impl<'a, W: Weight> GlobalStep<'a, W> {
    /// Take the derivation when it says something new about its fact.
    fn offer(&mut self, c: GlobalChain<'a, W>) {
        if !self.read.meets(&c.row) || self.limits.has_too_many_guesses(&c.row.groups) {
            return;
        }
        let key = c.row.key();
        if self.facts.len() >= self.max_facts && !self.facts.contains_key(&key) {
            self.stats.fact_limit += 1;
            return;
        }
        let id = self.chains.len() as u32;
        if self.facts.entry(key).or_default().note(
            &c.row.labels,
            &c.row.groups,
            self.limits.guess_ways,
            || id,
        ) {
            let prices = c
                .row
                .groups
                .iter()
                .map(|g| walk::price(&c.row.labels, &g.w));
            self.work
                .extend(prices.min().map(|price| Reverse((price, id))));
            self.chains.push(c);
            self.stats.chains += 1;
        }
    }

    /// Did no cheaper derivation replace this one?
    fn live(&self, id: u32) -> bool {
        self.facts
            .get(&self.chains[id as usize].row.key())
            .is_some_and(|ways| ways.states().any(|x| x == id))
    }

    /// The rows of the derivation, first to last, each with the function of
    /// its summary.
    fn parts(&self, id: u32) -> Vec<(u32, &'a Row<W>)> {
        let mut out = Vec::new();
        let mut cur = Some(id);
        while let Some(i) = cur {
            let c = &self.chains[i as usize];
            out.push(c.last);
            cur = c.parent;
        }
        out.reverse();
        out
    }
}

/// What comes into the top frame of a walk. Seeds with an equal start and one
/// top frame have the same walk.
struct Start<W> {
    /// One group for a direct source, the groups of the global fact else.
    init: Vec<Group<W>>,
    /// The label effect of the way to the frame input (see `Labels`).
    labels: Labels,
}

/// A row that hands a value on to the sinks of a class: the top frame of a
/// walk.
struct Top<'a, W> {
    /// The function whose summary holds the row.
    owner: u32,
    row: &'a Row<W>,
    /// The first of the rows of the function with the same frame.
    frame: u32,
}

impl<W> Top<'_, W> {
    fn key(&self) -> SinkFrameKey {
        let Port::SinkClass(class) = self.row.out_port else {
            unreachable!()
        };
        (self.row.in_port, self.row.in_path, class)
    }
}

/// One seed of the frame walk: a class row that a real source, or a fact in a
/// package variable, meets. A source can have millions of them, so a seed has
/// only numbers; `Seeds` has what they stand for.
#[derive(Copy, Clone)]
struct Seed {
    top: u32,
    /// The derivation of the fact that the row reads; `DIRECT` for a row that
    /// starts at the source itself.
    chain: u32,
    /// What the value is at the start (an index into `Seeds::starts`).
    start: u32,
}

const DIRECT: u32 = u32::MAX;

/// The seeds of a run and what their numbers stand for.
struct Seeds<'a, W> {
    tops: Vec<Top<'a, W>>,
    /// The starts, and the numbers of those that share a key.
    starts: Vec<Start<W>>,
    known_starts: HashMap<StartKey, Vec<u32>, Fast>,
    /// The hops of each derivation in use, built when a route needs them.
    delivery: std::cell::RefCell<HashMap<u32, std::rc::Rc<Route>>>,
}

impl<W: Weight> Seeds<'_, W> {
    /// The number of a start: equal starts have one number.
    fn start(&mut self, init: &[Group<W>], labels: &Labels) -> u32 {
        // no finding tells these
        let labels = Labels {
            copied: false,
            write_depth: 0,
            no_parts: false,
            itself_only: false,
            ..*labels
        };
        let weights = init.iter().map(|g| (g.mask, g.w.number())).collect();
        let key = (
            labels.pos_replace,
            labels.pos_add,
            labels.look(),
            labels.origin_fixed,
            labels.unreachable_call,
            weights,
        );
        let same = self.known_starts.entry(key).or_default();
        let is_equal = |s: &Start<W>| {
            s.labels == labels
                && s.init
                    .iter()
                    .map(|g| (g.mask, &g.w))
                    .eq(init.iter().map(|g| (g.mask, &g.w)))
        };
        if let Some(i) = same.iter().find(|i| is_equal(&self.starts[**i as usize])) {
            return *i;
        }
        let i = self.starts.len() as u32;
        same.push(i);
        self.starts.push(Start {
            init: init.to_vec(),
            labels,
        });
        i
    }
}

/// The labels of a start, and the kinds and the number of each weight.
type StartKey = (u8, u8, Look, bool, bool, Vec<(KindSet, usize)>);

/// The rows that read package variables into the sinks. A variable can have
/// hundreds of thousands of them, and thousands of facts. The rows of a group
/// read one variable at one path for the same kinds, so one look says for all
/// of them if they take a fact (see `composes`). The groups of a variable lie
/// in a tree of their paths: a fact looks only at the groups on its own path.
#[derive(Default)]
struct Readers {
    /// The rows of each group: of each frame, the first one.
    rows: Vec<Vec<u32>>,
    group_at: HashMap<(Port, Path, u32, (bool, bool)), u32>,
    frames: std::collections::HashSet<(u32, u32)>,
    /// The top of the tree of each variable.
    tree_of: HashMap<Port, u32>,
    tree: Vec<PathNode>,
}

/// The parts of the variables that some end reads.
#[derive(Default)]
struct Read {
    parts: HashMap<Port, HashSet<Path>>,
    known: std::cell::RefCell<HashMap<(Port, Path), bool>>,
}

impl Read {
    /// Does an end read something of what the row gives to its variable?
    fn meets<W>(&self, row: &Row<W>) -> bool {
        let meets = || {
            let parts = self.parts.get(&row.out_port);
            parts.is_some_and(|parts| parts.iter().any(|p| row.out_path.meets(*p)))
        };
        let mut known = self.known.borrow_mut();
        *known
            .entry((row.out_port, row.out_path))
            .or_insert_with(meets)
    }
}

/// A path in the tree of the paths that read one variable.
#[derive(Default)]
struct PathNode {
    groups: Vec<u32>,
    below: Vec<(Content, u32)>,
}

impl Readers {
    fn add<W: Weight>(&mut self, top: u32, frame: u32, row: &Row<W>) {
        let next = self.rows.len() as u32;
        let parts = (row.labels.no_parts, row.labels.itself_only);
        let key = (row.in_port, row.in_path, row.mask(), parts);
        let group = *self.group_at.entry(key).or_insert(next);
        if group == next {
            self.rows.push(Vec::new());
            let mut at = *self
                .tree_of
                .entry(row.in_port)
                .or_insert(self.tree.len() as u32);
            if at as usize == self.tree.len() {
                self.tree.push(PathNode::default());
            }
            for c in row.in_path.items() {
                at = match self.tree[at as usize].below.iter().find(|x| x.0 == *c) {
                    Some(x) => x.1,
                    None => {
                        let id = self.tree.len() as u32;
                        self.tree.push(PathNode::default());
                        self.tree[at as usize].below.push((*c, id));
                        id
                    }
                };
            }
            self.tree[at as usize].groups.push(group);
        }
        if self.frames.insert((group, frame)) {
            self.rows[group as usize].push(top);
        }
    }

    /// The parts of the variables that these rows read, directly or after
    /// copies.
    fn with_copies<'a, W: 'a>(&self, copies: impl Iterator<Item = &'a Row<W>>) -> Read {
        let mut into: HashMap<Port, Vec<&Row<W>>> = HashMap::new();
        copies.for_each(|r| into.entry(r.out_port).or_default().push(r));
        let mut read = Read::default();
        let mut work: Vec<(Port, Path)> = self.group_at.keys().map(|k| (k.0, k.1)).collect();
        while let Some((variable, path)) = work.pop() {
            if !read.parts.entry(variable).or_default().insert(path) {
                continue;
            }
            let copies = into.entry(variable).or_default();
            copies.retain(|r| {
                let is_read = r.out_path.meets(path);
                if is_read {
                    work.push((r.in_port, r.in_path));
                }
                !is_read
            });
        }
        read
    }

    /// The groups that read the variable at the path, above it or below it,
    /// until `found` says that it has enough. `composes` has the last word.
    fn on_path(&self, variable: Port, path: Path, mut found: impl FnMut(u32) -> bool) -> bool {
        let mut at: Vec<u32> = self.tree_of.get(&variable).copied().into_iter().collect();
        for c in path.items() {
            let mut next = Vec::new();
            for n in at {
                let node = &self.tree[n as usize];
                if node.groups.iter().any(|g| found(*g)) {
                    return true;
                }
                next.extend(node.below.iter().filter(|x| x.0.matches(*c)).map(|x| x.1));
            }
            at = next;
        }
        while let Some(n) = at.pop() {
            let node = &self.tree[n as usize];
            if node.groups.iter().any(|g| found(*g)) {
                return true;
            }
            at.extend(node.below.iter().map(|x| x.1));
        }
        false
    }
}

/// The bytes of walks that the findings keep for later seeds. A walk that is
/// dropped runs again when a seed needs it.
const WALKS_KEPT: usize = 512 << 20;

/// Where a walk starts: at a row with a top frame, with the number of a start.
type WalkStart = (u32, u32);

/// The starts of a walk: one, or all those that a source has for a sink class.
#[derive(Clone, Eq, PartialEq, Hash)]
enum WalkStarts {
    One(WalkStart),
    All(std::rc::Rc<[WalkStart]>),
}

impl WalkStarts {
    fn list(&self) -> &[WalkStart] {
        match self {
            WalkStarts::One(start) => std::slice::from_ref(start),
            WalkStarts::All(list) => list,
        }
    }
}

/// A walk that is kept, so the seeds with the same starts walk the frames once.
/// `states` is there for the routes of each of these seeds.
struct WalkCache<W: Weight> {
    starts: WalkStarts,
    states: Vec<WayStep<W>>,
    hits: Vec<SinkHit<W>>,
    /// The bytes of the states and the hits (what freeing gives back).
    bytes: usize,
    /// The last group that used the walk.
    last: u32,
    /// How many seeds used it.
    uses: u32,
    walked: bool,
}

impl<W: Weight> From<WalkStarts> for WalkCache<W> {
    fn from(starts: WalkStarts) -> Self {
        let (states, hits) = (Vec::new(), Vec::new());
        WalkCache {
            starts,
            states,
            hits,
            bytes: 0,
            last: 0,
            uses: 0,
            walked: false,
        }
    }
}

impl<W: Weight> WalkCache<W> {
    /// `live`: the bytes that all walks of the cache hold.
    fn drop_walk(&mut self, live: &mut usize) {
        if self.walked {
            *live -= self.bytes;
            (self.states, self.hits, self.bytes, self.walked) = (Vec::new(), Vec::new(), 0, false);
        }
    }
}

/// What a sink class says to a value.
struct Verdict {
    /// The class has no barrier for the value.
    plain: bool,
    /// The value can be at a position that the class requires.
    position_ok: bool,
    /// The type stamps of the value, and the names of the barrier.
    types: BTreeSet<String>,
}

impl Verdict {
    fn takes(&self) -> bool {
        self.plain && self.position_ok
    }
}

/// The names that say what type a value has. The other names say that the value
/// went through a barrier.
fn is_type_stamp(name: &str) -> bool {
    name == "text_free" || name.starts_with("simple:")
}

#[derive(Copy, Clone, Eq, PartialEq, Hash, Debug)]
pub enum HopKind {
    /// A global variable joins the hops above (a write) to the hops below (a read).
    Link,
    /// The route starts at an input port of a function.
    Seed,
    /// A step of the Flow IR of a function.
    Step,
    /// A load step used backwards: a write into the loaded reference.
    WriteBack,
    /// A call: the rows of the callee follow as deeper hops.
    Call,
    /// A catalog row (source, sink or summary).
    Model,
    /// The typed default of a callee without body or model.
    Default,
    /// Data goes to, or comes from, a function value that is a parameter.
    Dynamic,
    /// A limit cut a path or a row here.
    Cut,
}

/// The hops of a route. The routes of a run share most of their hops, so
/// equal hops are one object.
pub type Route = Vec<std::rc::Rc<Hop>>;

/// One hop of a route.
#[derive(Clone, Debug, Eq, PartialEq, Hash)]
pub struct Hop {
    pub kind: HopKind,
    /// The function that the hop is in (its name).
    pub func: Text,
    /// The function id, `u32::MAX` when the hop is not in a function of the program.
    pub fid: u32,
    /// How deep inside callee rows the hop is; 0 = the function of the finding.
    pub depth: u32,
    pub text: Text,
    /// `Step`: index of the step.
    pub step: Option<u32>,
    /// `Call`, `Model`, `Dynamic`: the site (index in `fid`).
    pub site: Option<u32>,
    /// `Call`, `Default`: the callee (one number space for functions and externs).
    pub callee: Option<u32>,
    /// `Call`: the callee row `input -> output`; `Seed`: the port.
    pub input: Text,
    pub output: Text,
    /// `Call`: the access path at which the callee's row reads the value
    /// (the path of the derivation inside the callee).
    pub path: Text,
    /// `Model`: the rule kind and its index in the catalog.
    pub rule: Option<(Text, u32)>,
    /// `Default`: argument and result.
    pub arg_res: Option<(u32, u32)>,
    /// `Cut`: the limit that made the cut.
    pub cut: Option<CutKind>,
    /// `Cut` of a row limit: the (input port, output port) pair the cut
    /// names, as the hop text does. Output only; no effect on the finding.
    pub cut_pair: Option<Box<(Port, Port)>>,
}

impl Hop {
    fn new(kind: HopKind, func: &str, fid: u32, depth: u32, text: String) -> Hop {
        Hop {
            kind,
            func: func.into(),
            fid,
            depth,
            text: text.into(),
            step: None,
            site: None,
            callee: None,
            input: Text::default(),
            output: Text::default(),
            path: Text::default(),
            rule: None,
            arg_res: None,
            cut: None,
            cut_pair: None,
        }
    }
}

impl fmt::Display for Hop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}{}: {}",
            "  ".repeat(self.depth as usize),
            self.func,
            self.text
        )
    }
}

#[derive(Clone, Debug)]
pub struct Finding {
    /// The function whose summary holds the finding.
    pub owner: u32,
    /// The catalog source rule (a call rule, or an endpoint rule).
    pub source_rule: u32,
    /// The (global) call site of the source call; for an endpoint parameter, the function.
    pub source_site: u32,
    /// For an endpoint parameter, its index; else 0.
    pub source_param: u32,
    pub sink_rule: u32,
    pub sink_class: String,
    pub sink_site: u32,
    pub sink_arg: u32,
    pub kinds: KindSet,
    /// 1: every step is code or model. 2: at least one guess.
    pub tier: u8,
    pub guesses: Vec<Guess>,
    /// Every minimal guess set of the finding (the cheapest one is `guesses`).
    pub guess_sets: Vec<Vec<Guess>>,
    /// The weight dropped sets: `guess_sets` may lack some.
    pub guess_sets_truncated: bool,
    /// OUTPUT ONLY, no effect on the finding: a call can reach the
    /// function of the source from an entry of the program (an endpoint,
    /// or a function nothing calls). A call graph with guessed dispatch
    /// misses callers, so `false` is a question for a human, not a drop.
    pub reached_from_entry: bool,
    /// The marks of the finding are the marks of its route, the best one that
    /// exists (see `standing`). The cut of a class is a view, not a deletion.
    /// `plain`: the class has no barrier for the value. `position_ok`: the
    /// value can be at a position that the class requires. `value_types`: the
    /// type stamps of the value and the names of the barrier. A finding passes
    /// its class when it is `plain` and `position_ok`. `origin_fixed` is the
    /// exception: some route passed a passing origin test.
    pub plain: bool,
    pub value_types: Vec<String>,
    pub position_ok: bool,
    pub origin_fixed: bool,
    /// The finding's sink (or a call its route flows through) sits at a
    /// closed call site with no targets: the call cannot run. The default
    /// profile drops such a finding; `all` keeps it.
    pub unreachable_call: bool,
    /// The value comes from the result of a remote client call that no contract
    /// answers: each guess set of the route has this guess. The default profile
    /// drops such a finding; `all` keeps it. The file shows the mark
    /// `remote_result` in the record's `route_marks` (a mark name, not a type
    /// label).
    pub remote_result: bool,
    /// The value goes through the call of a function value without a body:
    /// each guess set of the route has the `CallbackResult` guess. The default
    /// profile drops such a finding; `all` keeps it. The file shows the mark
    /// `callback_result` in the record's `route_marks`.
    pub callback_result: bool,
    /// The cheapest route of the finding would not pass the class while a
    /// dearer route passes.
    pub behind_typed: bool,
    /// Every sink callee the finding stands for: the sink rows of one
    /// call site, argument and class — the interface method's row and the
    /// rows of the dispatch candidates — are one finding, and this lists
    /// the callee of each of its sink rows.
    pub sink_callees: Vec<String>,
    /// Every route of the finding uses a widened fact (a limit cut a path
    /// on each of them): the finding exists only because of the widening.
    pub widened_only: bool,
    /// One flow, two source rows: the index of the representative of the
    /// group this finding belongs to — findings with the same sink (site,
    /// arg) and class whose routes are one flow keep one of themselves.
    /// One level, no chains: the representative itself has none.
    pub covered_by: Option<u32>,
    /// The indexes of the findings this representative covers: the other
    /// members of its one-flow group.
    pub also_sources: Vec<u32>,
    /// Internal: the route of the finding comes from a route that passes
    /// the class.
    pub route_passes: bool,
    /// The routes that share the stable key of the finding but lost the
    /// primary rank (see `merge_by_stable_key`). Each keeps its own route,
    /// guesses and marks.
    pub alternatives: Vec<FindingAlt>,
    pub route: Route,
}

impl Finding {
    /// How good the route is as the route of the finding, the best one first:
    /// a view can show it, and then the number of guesses. A route that no view
    /// shows has a class that does not take the value, a call that cannot run,
    /// or a guess about code that is not there.
    fn standing(&self) -> (bool, Price) {
        let is_foreign = self.remote_result || self.callback_result;
        (
            !(self.plain && self.position_ok),
            (self.unreachable_call, is_foreign, guess_cost(&self.guesses)),
        )
    }

    /// Takes in what another route to the same sink says of the pair. The marks
    /// that say what the value is stay those of the own route.
    fn join(&mut self, other: &Finding) {
        if self.standing() == other.standing() {
            self.kinds |= other.kinds;
        }
        self.origin_fixed |= other.origin_fixed;
        self.behind_typed |= other.behind_typed;
        self.reached_from_entry |= other.reached_from_entry;
        let new = |c: &&String| !self.sink_callees.contains(c);
        self.sink_callees.extend(
            other
                .sink_callees
                .iter()
                .filter(new)
                .cloned()
                .collect::<Vec<_>>(),
        );
        self.sink_callees.sort();
    }

    pub fn route_text(&self) -> String {
        self.route
            .iter()
            .map(|h| format!("  {h}"))
            .collect::<Vec<_>>()
            .join("\n")
    }
}

/// The shape of the call graph, for the progress line, the stats file and
/// the tests.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct CallGraphStats {
    pub functions: usize,
    pub components: usize,
    pub components_over_one: usize,
    pub largest_component: usize,
    pub self_recursive: usize,
    pub call_edges: usize,
    pub sites: usize,
    pub sites_with_body_target: usize,
    pub interface_sites_with_body_target: usize,
    pub body_targets: usize,
}

/// The wall time of the phases of a run, in nanoseconds. The memory checks
/// and the progress lines that ran inside a phase are subtracted from it and
/// reported under their own name, so the phases add up to the wall time.
#[derive(Debug, Default)]
pub struct PhaseTimes {
    /// The call graph (sites with a body target, recursion).
    pub call_graph_ns: std::cell::Cell<u64>,
    /// The strongly connected components.
    pub components_ns: std::cell::Cell<u64>,
    /// The solve of the components.
    pub solve_ns: std::cell::Cell<u64>,
    /// Time in the solve loop that no function solve took: the progress
    /// report, the `deps` check per round, the store of each new summary.
    pub outside_ns: std::cell::Cell<u64>,
    /// The scan of the summaries that collects the seeds of the findings.
    pub findings_scan_ns: std::cell::Cell<u64>,
    /// The global step of the findings.
    pub findings_global_ns: std::cell::Cell<u64>,
    /// The seeds that the global facts make.
    pub findings_seeds_ns: std::cell::Cell<u64>,
    /// The frame walk of the findings.
    pub findings_frames_ns: std::cell::Cell<u64>,
    /// The route building of the findings (`hit_route`).
    pub findings_routes_ns: std::cell::Cell<u64>,
}

/// The wall time and the work of one function solve. The wall time splits
/// into `setup_ns`, `work_ns` and `export_ns` exactly; the sub-parts of the
/// setup and of the export are exact timers too and do not overlap. The
/// setup carries the catalog match and the reads of the callee rows apart;
/// the export carries the rows, the guards and the frames apart, and the
/// compare with the summary of the round before (`export_compare_ns`, timed
/// in `solve_all`).
#[derive(Clone, Debug, Default)]
pub struct FnTime {
    pub func: u32,
    /// The solve stopped at the bound of its work (`Limits::work_per_solve`).
    pub over_work: bool,
    /// The round of the component fixpoint the solve ran in (1 for the first
    /// round; a component that settles in one round reports 1).
    pub rounds: usize,
    pub wall_ns: u64,
    pub setup_ns: u64,
    pub work_ns: u64,
    pub export_ns: u64,
    /// Setup: the per-function state (the `Local` allocations and the first
    /// memory check).
    pub setup_state_ns: u64,
    /// Setup: the same-union, the concrete types, the seeds and the roles.
    pub setup_nodes_ns: u64,
    /// Setup: the constraints that the steps become.
    pub setup_steps_ns: u64,
    /// Setup: the call sites (their sub-parts are `setup_catalog_ns` and
    /// `setup_callee_rows_ns`).
    pub setup_sites_ns: u64,
    /// Setup: the match against the catalog per site (names, model rows,
    /// barriers, catalog sources and sinks), without the reads of the callee
    /// rows.
    pub setup_catalog_ns: u64,
    /// Setup: the rows that the callee summaries give, read and cloned.
    pub setup_callee_rows_ns: u64,
    /// Export: the rows that the roles re-key (each is a row copy with its
    /// proofs); the count of the copies is `export_copies`.
    pub export_rows_ns: u64,
    /// Export: the guard rows.
    pub export_guards_ns: u64,
    /// Export: the frames.
    pub export_frames_ns: u64,
    /// The compare with the summary of the round before, when there is one.
    pub export_compare_ns: u64,
    pub nodes: usize,
    pub steps: usize,
    pub sites: usize,
    pub constraints: usize,
    pub facts: usize,
    pub applies: u64,
    pub local_facts: u64,
    /// Rows that the instances of this function hold (the callee rows that
    /// the setup read or instantiated).
    pub callee_rows: u64,
    /// Rows of callee summaries that the setup consulted.
    pub callee_rows_read: u64,
    /// Rows instantiated into the instances of this function.
    pub callee_rows_inst: u64,
    /// The largest callee summary that the setup read: row count and callee.
    pub max_callee_rows: u64,
    pub max_callee: u32,
    /// Rows that the export re-keyed (row copies with their proofs).
    pub export_copies: u64,
    /// Catalog rows whose pattern `pattern_matches` tested during the solve
    /// of this function (the setup match of the sites, and the guard rows of
    /// the export). A count that grows with the size of the catalog means
    /// that the match still scans rows.
    pub catalog_rows_tested: u64,
    /// Catalog rows whose pattern matched during the solve of this function.
    pub catalog_rows_matched: u64,
    /// Catalog rows that matched only after the generic-name normalization
    /// (the brackets and the pointer star are dropped on both sides).
    pub generic_matches: u64,
    /// Derivations that the arena allocated during the solve.
    pub derivs_alloc: u64,
    pub rows: usize,
    pub frames: usize,
    pub frame_members: usize,
    pub heap_pushes: u64,
    pub path_cuts: u64,
    pub node_limit: u64,
    pub row_limit: u64,
    /// The static size of the function: its static nodes + sites + function
    /// values (FuncRef nodes and call candidates) — the terms of the
    /// open-node budget of the solve.
    pub fn_static_size: usize,
    /// Nodes that the solve made after the setup (the openings make them).
    pub fn_nodes_made: usize,
    /// The (input, output) port pairs that a limit widened in this solve.
    pub fn_pairs_widened: usize,
    /// Function-value facts this solve dropped at a widening.
    pub fn_fn_value_drops: u64,
    /// The openings this solve made, and the ones that ran as the bodyless
    /// default past a bound.
    pub fn_openings: u64,
    pub fn_openings_defaulted: u64,
    /// The facts the first solve held when it crossed the facts bound (0
    /// when it did not cross; the entry's `facts` is then the only solve).
    pub fn_facts_crossing: usize,
    /// The facts the second solve (without the openings) held at its end,
    /// when the first solve crossed.
    pub fn_facts_second: usize,
    /// The wall time of the first solve, when it crossed.
    pub fn_wall_ns_first: u64,
    /// The without-openings solve also crossed: the summary is the
    /// bodyless default with the `SolveBound` guess.
    pub bound_defaulted: bool,
}

/// The opening-growth report of a list of function names by index: the
/// tests hold the names separately from the solver's borrow of the program.
pub fn opening_progress_names(func_names: &[String], fn_times: &[FnTime]) -> OpeningProgress {
    let mut nodes_hist = vec![0u64; OPENING_LOG2_BUCKETS];
    let mut facts_hist = vec![0u64; OPENING_LOG2_BUCKETS];
    let mut top: Vec<OpeningTopFn> = fn_times
        .iter()
        .map(|t| OpeningTopFn {
            function: func_names.get(t.func as usize).cloned().unwrap_or_default(),
            static_size: t.fn_static_size as u64,
            nodes_made: t.fn_nodes_made as u64,
            facts: t.facts as u64,
            pairs_widened: t.fn_pairs_widened as u64,
            openings: t.fn_openings,
            openings_defaulted: t.fn_openings_defaulted,
            solve_seconds: t.wall_ns as f64 / 1e9,
            facts_crossing: t.fn_facts_crossing as u64,
            facts_second: t.fn_facts_second as u64,
            solve_seconds_first: t.fn_wall_ns_first as f64 / 1e9,
            bound_defaulted: t.bound_defaulted,
        })
        .collect();
    for e in &top {
        let s = e.static_size.max(1) as f64;
        nodes_hist[log2_bucket(e.nodes_made as f64 / s)] += 1;
        facts_hist[log2_bucket(e.facts as f64 / s)] += 1;
    }
    top.sort_by(|a, b| {
        let ra = a.nodes_made as f64 / a.static_size.max(1) as f64;
        let rb = b.nodes_made as f64 / b.static_size.max(1) as f64;
        rb.partial_cmp(&ra)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.function.cmp(&b.function))
    });
    let top_nodes: Vec<OpeningTopFn> = top.iter().take(20).cloned().collect();
    top.sort_by(|a, b| {
        let ra = a.facts as f64 / a.static_size.max(1) as f64;
        let rb = b.facts as f64 / b.static_size.max(1) as f64;
        rb.partial_cmp(&ra)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.function.cmp(&b.function))
    });
    let top_facts: Vec<OpeningTopFn> = top.iter().take(20).cloned().collect();
    OpeningProgress {
        nodes_made_over_static_log2: nodes_hist,
        facts_over_static_log2: facts_hist,
        solved_functions: fn_times.len() as u64,
        top_nodes_made_over_static: top_nodes,
        top_facts_over_static: top_facts,
    }
}

/// One of the functions with the largest ratio in `OpeningProgress`: its
/// static size, what the solve made, and the cost of the solve.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Default)]
pub struct OpeningTopFn {
    pub function: String,
    /// The static size S: static nodes + sites + function values (the
    /// FuncRef nodes and the call candidates) — the terms of the open-node
    /// budget.
    pub static_size: u64,
    pub nodes_made: u64,
    pub facts: u64,
    pub pairs_widened: u64,
    pub openings: u64,
    pub openings_defaulted: u64,
    pub solve_seconds: f64,
    /// The facts the first solve held when it crossed the facts bound (0
    /// when it did not cross).
    pub facts_crossing: u64,
    /// The facts of the second solve (without the openings).
    pub facts_second: u64,
    /// The wall time of the first solve, when it crossed.
    pub solve_seconds_first: f64,
    /// The without-openings solve also crossed: the function is defaulted.
    pub bound_defaulted: bool,
}

/// The growth of the openings over the solved functions: the log2
/// histograms of the made nodes and of the facts over the static size S,
/// and the top functions by each ratio. The histograms set a later bound
/// on the ratios; this report changes no result.
#[derive(serde::Serialize, serde::Deserialize, Clone, Debug, PartialEq, Default)]
pub struct OpeningProgress {
    /// Bucket i counts the solved functions whose nodes_made / S is in
    /// [2^i, 2^(i+1)); bucket 0 also holds a ratio under 1 and an S of 0.
    pub nodes_made_over_static_log2: Vec<u64>,
    /// The same histogram over facts (the facts at the end of the solve).
    pub facts_over_static_log2: Vec<u64>,
    /// The solved functions the histograms count (one entry per solve).
    pub solved_functions: u64,
    /// The 20 functions with the largest nodes_made / S.
    pub top_nodes_made_over_static: Vec<OpeningTopFn>,
    /// The 20 functions with the largest facts / S.
    pub top_facts_over_static: Vec<OpeningTopFn>,
}

/// The number of buckets of `OpeningProgress::…_log2`.
pub const OPENING_LOG2_BUCKETS: usize = 64;

/// The log2 bucket of a ratio: bucket 0 under 1, bucket i for [2^i, 2^(i+1)).
fn log2_bucket(ratio: f64) -> usize {
    if !(ratio >= 1.0) {
        return 0;
    }
    ((ratio.log2().floor() as usize) + 1).min(OPENING_LOG2_BUCKETS) - 1
}

/// Build the opening-growth report of `fn_times` (one entry per solved
/// function) against the static sizes from `prog`.
pub fn opening_progress(prog: &Program, fn_times: &[FnTime]) -> OpeningProgress {
    let names: Vec<String> = prog.funcs.iter().map(|f| f.name.clone()).collect();
    opening_progress_names(&names, fn_times)
}

/// The strongly connected components of a graph, each one after the components
/// that it leads to.
fn components(next: &[Vec<u32>]) -> Vec<Vec<u32>> {
    const NEW: u32 = u32::MAX;
    let n = next.len();
    let (mut index, mut low, mut on) = (vec![NEW; n], vec![0; n], vec![false; n]);
    let (mut stack, mut out, mut number) = (Vec::new(), Vec::new(), 0);
    // the nodes on the way down, each with the number of the edges that are done
    let mut way: Vec<(usize, usize)> = Vec::new();
    for start in 0..n {
        way.extend((index[start] == NEW).then_some((start, 0)));
        while let Some((v, done)) = way.last_mut() {
            let (v, i) = (*v, *done);
            *done += 1;
            if i == 0 {
                (index[v], low[v], on[v]) = (number, number, true);
                number += 1;
                stack.push(v as u32);
            }
            if let Some(w) = next[v].get(i).map(|w| *w as usize) {
                match index[w] {
                    NEW => way.push((w, 0)),
                    at if on[w] => low[v] = at.min(low[v]),
                    _ => {}
                }
                continue;
            }
            way.pop();
            if let Some((u, _)) = way.last() {
                low[*u] = low[v].min(low[*u]);
            }
            if low[v] == index[v] {
                let from = stack.iter().rposition(|w| *w == v as u32);
                let mut comp = stack.split_off(from.expect("the node is on the stack"));
                comp.iter().for_each(|w| on[*w as usize] = false);
                comp.sort();
                out.push(comp);
            }
        }
    }
    out
}

/// What the solver finds out before the first solve.
struct Setup {
    /// The fields whose value lies inside the object, not behind a reference.
    /// Empty without `Limits::object_writes`.
    inline_fields: Vec<local::Inline>,
    structs: local::Structs,
    reported_classes: local::ReportedClasses,
    signatures: Signatures,
    function_types: Option<crate::function_types::FunctionTypes>,
    /// Empty without `Limits::object_writes`.
    shared_writes: crate::variables::SharedWrites,
    /// Empty without `Limits::overwrites`.
    renewed: Vec<local::Renewed>,
    library_writes: local::LibraryWrites,
}

/// What a solve reads of the functions that it calls: the results of their
/// last solves.
struct Callees<'a, W> {
    summaries: &'a [Option<Summary<W>>],
    open: &'a [OpenSignatures],
    /// A solver that works together with others has the lists of its own
    /// functions only.
    others: Option<&'a parallel::Others<'a, W>>,
}

impl<W> Copy for Callees<'_, W> {}
impl<W> Clone for Callees<'_, W> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<'a, W> Callees<'a, W> {
    /// See `parallel::Others::is_missing`.
    fn is_missing(&self) -> bool {
        self.others.is_some_and(|o| o.is_missing())
    }

    /// See `parallel::Others::pause`.
    fn pause(&self) {
        if let Some(o) = self.others {
            o.pause();
        }
    }

    fn summary(&self, g: u32) -> Option<&'a Summary<W>> {
        match self.others.map(|o| o.find(g)) {
            None => self.summaries[g as usize].as_ref(),
            Some(parallel::Known::Own(i)) => self.summaries[i].as_ref(),
            Some(parallel::Known::Of(summary, _)) => summary,
        }
    }

    /// `callee` can also be a function without a body: nothing is known of it.
    fn open_call(&self, callee: u32, at: (Base, Path)) -> signatures::Call {
        let open = match self.others.map(|o| o.find(callee)) {
            None => self.open.get(callee as usize)?,
            Some(parallel::Known::Own(i)) => &self.open[i],
            Some(parallel::Known::Of(_, open)) => open,
        };
        signatures::open_call(open, at)
    }
}

/// The lists have one entry for each function of the program.
pub struct Solver<'p, W: Weight> {
    pub prog: &'p Program,
    pub cat: &'p Catalog,
    pub limits: Limits,
    pub summaries: Vec<Option<Summary<W>>>,
    pub arena: Arena,
    pub stats: Stats,
    /// The threads that solve. The result is the same for each number.
    pub threads: usize,
    pub thread_counts: ThreadCounts,
    /// For the tests.
    pub disturb: Disturb,
    /// Record one `RoundLog` per round of a multi-function component. The
    /// recording is for tests and reports; it changes no result.
    pub record_rounds: bool,
    pub round_log: Vec<RoundLog<W>>,
    /// Set it to get progress lines on stderr.
    pub progress: Option<Progress>,
    /// The run stopped at the memory limit. The summaries and the findings
    /// are then not complete and must not be used.
    pub memory_stop: Cell<bool>,
    /// Counts of the last call of `findings`.
    pub global: Cell<GlobalStats>,
    /// Counts of the frame walk of the last call of `findings`.
    pub frames: Cell<FrameStats>,
    /// Nanoseconds spent in `hit_route` during the last call of `findings`.
    route_ns: Cell<u64>,
    /// The hops of the routes that `findings` made, each one once.
    hop_pool: std::cell::RefCell<hops::HopPool>,
    /// Hits of the last call of `findings` that lost to the finding of the
    /// same (source site, sink site, sink rule): they differ only in the
    /// route or the guess set, so one finding stands for them.
    pub findings_merged: Cell<u64>,
    /// Hits of the last call of `findings` dropped because their sink site
    /// sits in a synthetic promoted-method wrapper (line 0): the same sink
    /// contract matched at the call in user code that entered the wrapper.
    pub wrapper_sink_dropped: Cell<u64>,
    /// Findings of the last call of `findings` whose every route uses a
    /// widened fact (a limit cut a path on each of them).
    pub findings_widened_only: Cell<u64>,
    /// The label cuts of the last call of `findings`, by sink class: the
    /// hits whose route carried no required position label or only barrier
    /// types of the class. Merged into the reported
    /// `barrier_cut_by_class`.
    pub barrier_cuts: std::cell::RefCell<std::collections::BTreeMap<String, u64>>,
    /// The same cuts with the barrier named: class -> {barrier name ->
    /// count}. Merged into the reported `barrier_cut_by_name`.
    pub barrier_cuts_by_name: std::cell::RefCell<
        std::collections::BTreeMap<String, std::collections::BTreeMap<String, u64>>,
    >,
    /// The wall time of the phases inside `solve_all` and `findings`.
    pub times: PhaseTimes,
    /// One record per function solve, in solve order.
    pub fn_times: Vec<FnTime>,
    /// The trace: an output-only recording for one sink site and a set of
    /// functions. It changes no result; set it before `solve_all`.
    pub trace: Option<crate::trace::Trace>,
    /// The facts-bound state of each function, reached once: 0 = not
    /// crossed, 1 = solved again without the openings, 2 = defaulted to the
    /// bodyless default with the `SolveBound` guess. The facts of a solve
    /// only grow, so the decision is order-free: if the complete solve
    /// would pass the bound, every order crosses it at some point.
    pub bound_state: Vec<u8>,
    /// The work of all solves of this solver, as `Limits::work_per_solve`
    /// counts it.
    work_done: u64,
    /// What is left of `Limits::work_per_group` for the functions that are
    /// solved now and call each other. The solve that needs more stops
    /// (`is_stopped`), and its summary is of no use. None: each function has
    /// its own bound.
    work_left: Option<u64>,
    is_stopped: bool,
    /// The work of one solve while a component is closed.
    work_of_one: Option<u64>,
    /// The step of `GROUP_STEPS` that the component of each function has
    /// reached; 0: none.
    pub group_step: Vec<u8>,
    /// The functions that are solved without the object writes, because
    /// they make too many facts there (see `solve_with_less_writes`).
    pub writes_off: Vec<bool>,
    /// The facts that the object writes of a function can make, after its
    /// plain solve; 0: it had none.
    writes_bound: Vec<u64>,
    /// A function that crosses the facts bound also without its openings is
    /// solved with smaller limits before it is defaulted. The states 3, 4,
    /// ... of `bound_state` are the entries of `COARSE_STEPS`. A cut path
    /// carries the `widened` guess, so no row of such a solve claims more
    /// than it knows, and the body with its sinks stays visible.
    pub coarse_steps: bool,
    /// The summary of each defaulted function, computed once and returned
    /// for every later solve of it.
    bound_default_summaries: Vec<Option<Summary<W>>>,
    places: places::Places,
    /// The open calls of each function, from its last solve.
    open_signatures: Vec<OpenSignatures>,
    setup: Setup,
    /// For a solver that works together with others: the lists have only the
    /// functions of the component that it solves now (see `parallel`).
    others: Option<Box<parallel::Others<'p, W>>>,
}

impl<'p, W: Weight> Solver<'p, W> {
    pub fn new(prog: &'p Program, cat: &'p Catalog) -> Solver<'p, W> {
        let mut new = Solver::of(prog, cat, prog.funcs.len());
        new.setup.structs = local::Structs::new(prog);
        new.setup.reported_classes = local::ReportedClasses::new(cat);
        new.stats.field_rows_not_applicable = prog.packages_without_decl_types;
        new
    }

    /// A solver whose lists have `n` functions.
    fn of(prog: &'p Program, cat: &'p Catalog, n: usize) -> Solver<'p, W> {
        Solver {
            prog,
            cat,
            limits: Limits::default(),
            summaries: vec![None; n],
            arena: Arena::default(),
            stats: Stats::default(),
            threads: 1,
            thread_counts: ThreadCounts::default(),
            disturb: Disturb::default(),
            record_rounds: false,
            round_log: Vec::new(),
            progress: None,
            memory_stop: Cell::new(false),
            global: Cell::new(GlobalStats::default()),
            frames: Cell::new(FrameStats::default()),
            route_ns: Cell::new(0),
            hop_pool: Default::default(),
            findings_merged: Cell::new(0),
            wrapper_sink_dropped: Cell::new(0),
            findings_widened_only: Cell::new(0),
            barrier_cuts: std::cell::RefCell::new(std::collections::BTreeMap::new()),
            barrier_cuts_by_name: std::cell::RefCell::new(std::collections::BTreeMap::new()),
            times: PhaseTimes::default(),
            fn_times: Vec::new(),
            trace: None,
            bound_state: vec![0; n],
            work_done: 0,
            work_left: None,
            is_stopped: false,
            work_of_one: None,
            group_step: vec![0; n],
            writes_off: vec![false; n],
            writes_bound: vec![0; n],
            coarse_steps: false,
            bound_default_summaries: vec![None; n],
            open_signatures: vec![OpenSignatures::new(); n],
            setup: Setup {
                inline_fields: Vec::new(),
                structs: local::Structs::default(),
                reported_classes: local::ReportedClasses::default(),
                signatures: Signatures::default(),
                function_types: None,
                shared_writes: Default::default(),
                renewed: Vec::new(),
                library_writes: Default::default(),
            },
            others: None,
            places: places::Places {
                found: vec![places::Found::default(); n],
                told: vec![false; n],
                seeds: vec![Vec::new(); n],
                asked: vec![Default::default(); n],
                carried: Default::default(),
            },
        }
    }

    /// The summary rows counted by the kind of their input port and of their
    /// output port ("Param>Sink"), and the five largest summaries.
    pub fn row_census(&self) -> (BTreeMap<String, u64>, Vec<(String, u64)>) {
        let mut by: BTreeMap<String, u64> = BTreeMap::new();
        let mut sizes: Vec<(String, u64)> = Vec::new();
        for (f, s) in self.summaries.iter().enumerate() {
            let Some(s) = s else { continue };
            for r in &s.rows {
                *by.entry(format!(
                    "{}>{}",
                    port_kind(r.in_port),
                    port_kind(r.out_port)
                ))
                .or_default() += 1;
            }
            sizes.push((self.fname(f as u32).to_string(), s.rows.len() as u64));
        }
        sizes.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        sizes.truncate(5);
        (by, sizes)
    }

    /// One progress line between two function solves: the shared counters,
    /// then the size of the summaries (rows, the largest summary, the guesses
    /// that the rows hold and the largest guess set).
    fn report(&mut self, func: u32) {
        {
            let Some(p) = self.progress.as_mut() else {
                return;
            };
            p.solves += 1;
            if !p.due() {
                return;
            }
        }
        let t0 = std::time::Instant::now();
        let (mut rows, mut max_rows, mut guesses, mut max_set, mut sets) =
            (0usize, 0usize, 0usize, 0usize, 0usize);
        for s in self.summaries.iter().flatten() {
            rows += s.rows.len();
            max_rows = max_rows.max(s.rows.len());
            for r in &s.rows {
                for g in &r.groups {
                    for set in g.w.all_sets() {
                        sets += 1;
                        guesses += set.len();
                        max_set = max_set.max(set.len());
                    }
                }
            }
        }
        let head = {
            let Some(p) = self.progress.as_mut() else {
                return;
            };
            p.head(&self.stats, &self.arena)
        };
        let line = format!(
            "{} rows={} max_rows_fn={} guess_sets={} guesses={} max_guess_set={} last_fn={}",
            head,
            rows,
            max_rows,
            sets,
            guesses,
            max_set,
            self.fname(func),
        );
        if let Some(p) = self.progress.as_ref() {
            p.emit(line);
        }
        if let Some(p) = self.progress.as_mut() {
            p.spent_ns += t0.elapsed().as_nanos() as u64;
        }
    }

    /// The entry of the function `f` in the lists.
    fn at(&self, f: u32) -> usize {
        match &self.others {
            None => f as usize,
            Some(o) => o.at(f).expect("a function of this component"),
        }
    }

    /// The functions that function `f` needs a summary of.
    fn deps(&self, f: u32) -> Vec<u32> {
        let func = &self.prog.funcs[f as usize];
        let mut d = Vec::new();
        for s in &func.sites {
            for c in &s.candidates {
                if let Callee::Func(g) = c.callee {
                    d.push(g);
                }
            }
        }
        for n in &func.flow.nodes {
            if n.kind() == NodeKind::NodeFuncRef {
                if let Some(g) = self.prog.func_by_iid(&n.func) {
                    d.push(g);
                }
            }
        }
        d.sort();
        d.dedup();
        d
    }

    /// Whether a function runs without a caller: a function with an
    /// endpoint, or a function that no function of the program calls,
    /// directly or through a function value. A closure literal is never an
    /// entry by this rule without a name test: the program holds it as a
    /// function value (a `NodeFuncRef`), which is an incoming edge of the
    /// call graph, so only a literal that nothing references at all would
    /// count as an entry — and then nothing could ever call it.
    fn is_entry(&self, indeg: &[u32], f: u32) -> bool {
        !self.prog.funcs[f as usize].endpoints.is_empty() || indeg[f as usize] == 0
    }

    /// The functions that `f` calls: the direct candidates, and the
    /// functions whose value a call of a function value uses — a function
    /// value that the flow of `f` can bring to a `FuncValue` call site.
    /// The walk is local to `f`: a value that another function calls is an
    /// edge that only the solve (with its guessed dispatch) could name, so
    /// the mark says `false` for it and a human judges it.
    fn called_functions(&self, f: u32) -> Vec<u32> {
        let func = &self.prog.funcs[f as usize];
        let mut d: Vec<u32> = Vec::new();
        for s in &func.sites {
            for c in &s.candidates {
                if let Callee::Func(g) = c.callee {
                    d.push(g);
                }
            }
        }
        // the nodes that can hold the value that a call of a function value
        // uses: the call sites' value nodes, and everything a copy, a load
        // or a store can bring the value from
        let sites: Vec<u32> = func
            .flow
            .sites
            .iter()
            .filter(|s| s.dispatch() == crate::proto::Dispatch::FuncValue)
            .map(|s| s.func_value)
            .collect();
        if !sites.is_empty() {
            let mut can_hold: BTreeSet<u32> = sites.iter().copied().collect();
            let mut work: Vec<u32> = can_hold.iter().copied().collect();
            while let Some(n) = work.pop() {
                for st in &func.flow.steps {
                    if st.to == n && !can_hold.contains(&st.from) {
                        can_hold.insert(st.from);
                        work.push(st.from);
                    }
                }
            }
            for (i, n) in func.flow.nodes.iter().enumerate() {
                if n.kind() == NodeKind::NodeFuncRef && can_hold.contains(&(i as u32)) {
                    if let Some(g) = self.prog.func_by_iid(&n.func) {
                        d.push(g);
                    }
                }
            }
        }
        d.sort();
        d.dedup();
        d
    }

    /// The functions that a call can reach from the entries. OUTPUT ONLY:
    /// it marks each finding with `reached_from_entry` and feeds the
    /// `seeds_dead` stats. It drops no finding: whether the code is
    /// reached is a second question after "the source can reach the sink",
    /// and a call graph with guessed dispatch and unresolved function
    /// values misses callers, so `false` is a question for a human, not a
    /// drop. The entries: a function with an endpoint, or a function that
    /// no function of the program calls or holds as a value (so a closure
    /// literal that the program references is no entry, without a name
    /// test). The reach follows the calls: a value that is only stored is
    /// no call.
    fn reached_from_entry(&self) -> BTreeSet<u32> {
        let n = self.prog.funcs.len() as u32;
        let mut indeg = vec![0u32; n as usize];
        for f in 0..n {
            for g in self.deps(f) {
                indeg[g as usize] += 1;
            }
        }
        let mut reached: BTreeSet<u32> = BTreeSet::new();
        let mut work: Vec<u32> = (0..n).filter(|&f| self.is_entry(&indeg, f)).collect();
        while let Some(f) = work.pop() {
            if !reached.insert(f) {
                continue;
            }
            for g in self.called_functions(f) {
                if !reached.contains(&g) {
                    work.push(g);
                }
            }
        }
        reached
    }

    /// Strongly connected components of the call graph, callees first.
    fn sccs(&self) -> Vec<Vec<u32>> {
        let n = self.prog.funcs.len() as u32;
        let deps: Vec<Vec<u32>> = (0..n).map(|f| self.deps(f)).collect();
        components(&deps)
    }

    /// The shape of the call graph: components, recursion, and the call
    /// sites that name a target with a body (the ones a summary serves).
    pub fn call_graph(&self) -> CallGraphStats {
        let comps = self.sccs();
        let mut sites = 0usize;
        let mut with_body = 0usize;
        let mut iface_with_body = 0usize;
        let mut body_targets = 0usize;
        for func in &self.prog.funcs {
            for s in &func.sites {
                sites += 1;
                let bodies = s
                    .candidates
                    .iter()
                    .filter(|c| {
                        matches!(c.callee, Callee::Func(g)
                            if self.prog.funcs[g as usize].flow.body() == BodyState::BodyAnalysed)
                    })
                    .count();
                if bodies > 0 {
                    with_body += 1;
                    if s.interface_method.is_some() {
                        iface_with_body += 1;
                    }
                }
                body_targets += bodies;
            }
        }
        CallGraphStats {
            functions: self.prog.funcs.len(),
            components: comps.len(),
            components_over_one: comps.iter().filter(|c| c.len() > 1).count(),
            largest_component: comps.iter().map(|c| c.len()).max().unwrap_or(0),
            self_recursive: (0..self.prog.funcs.len() as u32)
                .filter(|f| self.deps(*f).contains(f))
                .count(),
            call_edges: (0..self.prog.funcs.len() as u32)
                .map(|f| self.deps(f).len())
                .sum(),
            sites,
            sites_with_body_target: with_body,
            interface_sites_with_body_target: iface_with_body,
            body_targets,
        }
    }

    /// Solve all functions, callees first. A strongly connected component
    /// starts with empty summaries and repeats until no summary changes.
    pub fn solve_all(&mut self) {
        if self.limits.object_writes {
            self.setup.inline_fields = local::inline_fields(self.prog);
        }
        if self.limits.exact_signatures {
            self.setup.signatures = Signatures::new(self.prog, &self.setup.structs);
        }
        if self.limits.function_types {
            self.setup.function_types = Some(crate::function_types::FunctionTypes::new(self.prog));
        }
        let t = std::time::Instant::now();
        let cg = self.call_graph();
        self.times.call_graph_ns.set(t.elapsed().as_nanos() as u64);
        if self.progress.is_some() {
            eprintln!(
                "progress phase=solve functions={} components={} components_over_one={} largest_component={} self_recursive={} call_edges={} sites={} sites_with_body_target={} interface_sites_with_body_target={} body_targets={}",
                cg.functions,
                cg.components,
                cg.components_over_one,
                cg.largest_component,
                cg.self_recursive,
                cg.call_edges,
                cg.sites,
                cg.sites_with_body_target,
                cg.interface_sites_with_body_target,
                cg.body_targets
            );
        }
        let t = std::time::Instant::now();
        let comps = self.sccs();
        self.times.components_ns.set(t.elapsed().as_nanos() as u64);
        let ready = |step: &str| {
            if self.progress.is_some() {
                eprintln!(
                    "progress phase=prepare step={step} t={}s",
                    t.elapsed().as_secs()
                );
            }
        };
        ready("components");
        // the call graph for what a call can write: also each function that a
        // function value can hold
        let runs = match self.limits.overwrites {
            true => local::with_function_values(self.prog, |f| self.deps(f)),
            false => Vec::new(),
        };
        let writers = components(&runs);
        if self.limits.object_writes {
            self.setup.shared_writes = match self.limits.overwrites {
                true => crate::variables::shared_writes(self.prog, &writers, true, |f| {
                    runs[f as usize].clone()
                }),
                false => {
                    crate::variables::shared_writes(self.prog, &comps, false, |f| self.deps(f))
                }
            };
            ready("shared-writes");
        }
        let printers = self.prog.printers.clone();
        Path::set_printers(
            printers.unwrap_or_else(|| crate::prints::printers(self.prog, self.cat)),
        );
        ready("printers");
        if self.limits.overwrites {
            let shared = (
                &self.setup.shared_writes,
                self.setup.inline_fields.as_slice(),
            );
            self.setup.renewed = local::renewed(self.prog, self.cat, shared, &comps);
            ready("renewed-places");
            if self.limits.checked_places {
                self.setup.library_writes = local::LibraryWrites::of(
                    self.prog,
                    self.cat,
                    (&self.setup.shared_writes, &self.setup.renewed),
                    &writers,
                    |f| runs[f as usize].clone(),
                );
                ready("library-writes");
            }
        }
        let t_solve = std::time::Instant::now();
        let total = comps.len();
        let mut comp_of = vec![0u32; self.prog.funcs.len()];
        for (comp, ci) in comps.iter().zip(0..) {
            comp.iter().for_each(|f| comp_of[*f as usize] = ci);
        }
        let mut done = 0;
        let mut calls: Vec<Vec<u32>> = Vec::new();
        if self.has_threads() {
            for (comp, ci) in comps.iter().zip(0..) {
                let mut of: Vec<u32> = comp
                    .iter()
                    .flat_map(|f| self.deps(*f))
                    .filter(|g| comp_of[*g as usize] < ci)
                    .collect();
                of.sort();
                of.dedup();
                calls.push(of);
            }
            let (always, decide) = (vec![true; total], vec![BTreeSet::new(); total]);
            let plan = Plan {
                comps: &comps,
                comp_of: &comp_of,
                calls: &calls,
                always,
                decide,
                compare: false,
            };
            done = self.solve_pass(plan).1;
        }
        for (ci, comp) in comps.iter().enumerate().skip(done) {
            self.solve_component(ci, total, comp);
        }
        if self.limits.function_places {
            self.solve_places(&comps, &comp_of, &calls);
        }
        self.times.solve_ns.set(t_solve.elapsed().as_nanos() as u64);
        // the open call ports over the summaries: the total, and the one
        // function that holds the most
        let mut open_total = 0u64;
        let mut open_max = 0u64;
        let mut open_max_fn = String::new();
        for (i, s) in self.summaries.iter().enumerate() {
            let Some(s) = s else { continue };
            let n = s
                .rows
                .iter()
                .filter(|r| matches!(r.in_port, Port::Fn(..)))
                .count() as u64;
            open_total += n;
            if n > open_max {
                open_max = n;
                open_max_fn = self.prog.funcs[i].name.clone();
            }
        }
        self.stats.open_ports = open_total;
        self.stats.open_ports_max_per_function = open_max;
        self.stats.open_ports_max_function = open_max_fn;
        if self.progress.is_some() {
            let (by, top) = self.row_census();
            let by: Vec<String> = by.iter().map(|(k, v)| format!("{k}:{v}")).collect();
            let top: Vec<String> = top.iter().map(|(n, v)| format!("{v} {n}")).collect();
            eprintln!(
                "progress phase=solve_done rows_by_ports={} largest_summaries={}",
                by.join(","),
                top.join(" | ")
            );
        }
    }

    /// Solve the functions of one component until no summary changes.
    fn solve_component(&mut self, ci: usize, total: usize, comp: &[u32]) {
        // the component order and the empty summaries of the first round
        // are time outside the function solves
        let tout = std::time::Instant::now();
        let bodies: Vec<u32> = comp
            .iter()
            .copied()
            .filter(|f| self.prog.funcs[*f as usize].flow.body() == BodyState::BodyAnalysed)
            .collect();
        self.times
            .outside_ns
            .set(self.times.outside_ns.get() + tout.elapsed().as_nanos() as u64);
        let l = &self.limits;
        let full = (
            l.paths_per_node,
            l.paths_per_pair,
            l.overflow_rows_per_pair,
            l.rows_per_function,
        );
        let mut step = bodies.first().map_or(0, |f| self.group_step[self.at(*f)]) as usize;
        // Not for a language with exact types, like Go: there a group that goes
        // over the limit is closed, and that keeps the flows that do not need
        // the calls inside the group.
        let free = |f: &u32| self.prog.funcs[*f as usize].language.free_arguments;
        let smaller = self.coarse_steps && bodies.iter().any(free);
        let last = if smaller { GROUP_STEPS.len() } else { 0 };
        loop {
            let to = match step {
                0 => full,
                n => GROUP_STEPS[n - 1],
            };
            let l = &mut self.limits;
            l.paths_per_node = to.0.min(full.0);
            l.paths_per_pair = to.1.min(full.1);
            l.overflow_rows_per_pair = to.2.min(full.2);
            l.rows_per_function = to.3.min(full.3);
            if self.settles(ci, total, &bodies, step == last) {
                break;
            }
            step += 1;
            self.stats.scc_coarse_steps += 1;
            say!(
                "flow: {} functions that call each other need too much work ({} is one of them): they are solved again with smaller limits, step {step}",
                bodies.len(),
                self.prog.funcs[bodies[0] as usize].name,
            );
            for f in &bodies {
                let at = self.at(*f);
                self.group_step[at] = step as u8;
            }
        }
        let l = &mut self.limits;
        (
            l.paths_per_node,
            l.paths_per_pair,
            l.overflow_rows_per_pair,
            l.rows_per_function,
        ) = full;
    }

    /// The work that functions which call each other may need together.
    fn most_work_of_group(&self, bodies: &[u32]) -> u64 {
        let of = |f: &u32| &self.prog.funcs[*f as usize];
        let most = match self.limits.work_per_group {
            0 => u64::MAX,
            most => most,
        };
        let each = self.limits.work_per_solve;
        if each == 0 || !bodies.iter().any(|f| of(f).language.free_arguments) {
            return most;
        }
        let solves = match bodies.iter().all(|f| of(f).is_library) {
            true => WORK_OF_LIBRARY_GROUP,
            false => WORK_OF_GROUP,
        };
        most.min(each.saturating_mul(solves))
    }

    /// The rounds over a component. False: it needs too much work, and the
    /// limits can still be smaller (not `is_last`).
    fn settles(&mut self, ci: usize, total: usize, bodies: &[u32], is_last: bool) -> bool {
        let tout = std::time::Instant::now();
        for f in bodies {
            let at = self.at(*f);
            self.summaries[at] = Some(Summary {
                rows: Vec::new(),
                guards: Vec::new(),
                never: Vec::new(),
                reads: Vec::new(),
                frames: BTreeMap::new(),
            });
        }
        self.times
            .outside_ns
            .set(self.times.outside_ns.get() + tout.elapsed().as_nanos() as u64);
        let mut rounds = 0;
        let mut is_closed = false;
        let comp_applies0 = self.stats.local_applies;
        let work_before = self.work_done;
        let most_work = self.most_work_of_group(bodies);
        // With free arguments each solve has its own small bound, and the round
        // ends in any case.
        let in_group = bodies.len() > 1 && self.solves_closed(bodies);
        self.work_left = in_group.then_some(most_work);
        loop {
            rounds += 1;
            self.stats.scc_rounds += 1;
            let round_t = std::time::Instant::now();
            let round_facts0 = self.stats.local_facts;
            let round_applies0 = self.stats.local_applies;
            let mut changed_funcs: Vec<u32> = Vec::new();
            let mut changed_rows = 0usize;
            if let Some(p) = self.progress.as_mut() {
                p.scc = (ci + 1, total, bodies.len(), rounds);
            }
            // A callee comes before its callers. What an open call or an
            // object write tells goes the other way, from a caller to its
            // callees, so with these every second round runs backwards.
            let backwards =
                rounds % 2 == 0 && self.limits.exact_callbacks && self.limits.object_writes;
            // One round can need many times more work than the round before.
            let mut is_cut = false;
            for i in 0..bodies.len() {
                let f = &bodies[if backwards { bodies.len() - 1 - i } else { i }];
                let at = self.at(*f);
                let new = self.solve_function(*f, rounds);
                let is_over = self.work_done - work_before >= most_work;
                if is_over && !is_last && bodies.len() > 1 {
                    return false;
                }
                if std::mem::take(&mut self.is_stopped) {
                    is_cut = true;
                    break;
                }
                if self.others.as_ref().is_some_and(|o| o.is_missing()) {
                    return true;
                }
                // the join with the summary of the round before is part
                // of the export of this function solve
                let tcmp = std::time::Instant::now();
                let old = self.summaries[at].take().unwrap();
                let (new, rows_changed) = new.joined(&old);
                let cmp_ns = tcmp.elapsed().as_nanos() as u64;
                // a frame member or a guard can change while the rows
                // stand: the meaning compare decides the next round
                let same = new.same(&old);
                if !same {
                    changed_funcs.push(*f);
                    changed_rows += rows_changed;
                }
                if let Some(ft) = self.fn_times.last_mut() {
                    if ft.func == *f {
                        ft.export_compare_ns = cmp_ns;
                    }
                }
                // the store frees the summary of the round before; that
                // and the progress report are time outside the solves
                let tout = std::time::Instant::now();
                self.summaries[at] = Some(new);
                self.report(*f);
                self.times
                    .outside_ns
                    .set(self.times.outside_ns.get() + tout.elapsed().as_nanos() as u64);
                is_cut = in_group && is_over && i + 1 < bodies.len();
                if is_cut {
                    break;
                }
            }
            let tout = std::time::Instant::now();
            let recursive = bodies.len() > 1 || bodies.iter().any(|f| self.deps(*f).contains(f));
            self.times
                .outside_ns
                .set(self.times.outside_ns.get() + tout.elapsed().as_nanos() as u64);
            let facts = self.stats.local_facts - round_facts0;
            let applies = self.stats.local_applies - round_applies0;
            if self.record_rounds && bodies.len() > 1 {
                let summaries = bodies
                    .iter()
                    .map(|f| (*f, self.summaries[*f as usize].as_ref().unwrap().clone()))
                    .collect();
                self.round_log.push(RoundLog {
                    component: ci,
                    round: rounds,
                    facts,
                    applies,
                    rows_changed: changed_rows,
                    summaries,
                    derivs: self.arena.len(),
                });
            }
            if rounds > 8 && self.progress.is_some() {
                eprintln!(
                    "progress phase=scc_round component={}/{} round={} functions={} rows_changed={} facts={} applies={} seconds={:.3}",
                    ci + 1,
                    total,
                    rounds,
                    bodies.len(),
                    changed_rows,
                    facts,
                    applies,
                    round_t.elapsed().as_secs_f64()
                );
            }
            if !is_cut && (changed_funcs.is_empty() || !recursive) {
                break;
            }
            // The limits close a component that does not settle, so no
            // finding walks a summary that did not reach its fixed point as
            // tier 1. This is for every function of the component: one that
            // did not change in this round read the summaries of the round
            // before.
            let limit = if self.work_done - work_before >= most_work {
                self.stats.scc_work_limit += 1;
                CutKind::WorkLimit
            } else if rounds >= self.limits.scc_rounds {
                self.stats.scc_round_limit += 1;
                CutKind::RoundLimit
            } else {
                continue;
            };
            self.work_left = None;
            self.close_unsettled(bodies, limit, rounds);
            is_closed = true;
            break;
        }
        self.work_left = None;
        if !bodies.is_empty() {
            self.stats.scc_max_rounds = self.stats.scc_max_rounds.max(rounds as u64);
            if rounds > 2 {
                self.stats.scc_components_over_two += 1;
            }
            if self.progress.is_some() && bodies.len() > 1 {
                eprintln!(
                    "progress phase=scc_done component={}/{} rounds={} functions={} applies={} work={} closed={}",
                    ci + 1,
                    total,
                    rounds,
                    bodies.len(),
                    self.stats.local_applies - comp_applies0,
                    self.work_done - work_before,
                    is_closed
                );
            }
        }
        true
    }

    /// Are the functions of a closed component solved again? Not with free
    /// arguments: there one call can reach many functions, and nearly every
    /// flow of a component goes through the recursion.
    fn solves_closed(&self, funcs: &[u32]) -> bool {
        let free = |f: &u32| self.prog.funcs[*f as usize].language.free_arguments;
        self.coarse_steps && !funcs.iter().any(free)
    }

    /// Close a component that a limit stopped before its fixed point. The
    /// summaries are widened. With exact types each function is then solved
    /// again with the widened summaries of the others. A widened pair stands
    /// for all the paths that more rounds could find, so this settles as soon
    /// as no input reaches a new output or a new sink. Then a flow through the
    /// recursion can have the guess `widened`, and a flow that does not need the
    /// recursion stays as it is. A widened pair does not say that the output is
    /// the same object as the input. So a write through another name of the
    /// object, which the rounds did not find, stays unknown.
    fn close_unsettled(&mut self, funcs: &[u32], kind: CutKind, rounds: usize) {
        self.stats.scc_widened_components += 1;
        if !self.solves_closed(funcs) {
            return self.widen(funcs, kind);
        }
        let l = &mut self.limits;
        let full = (
            l.paths_per_node,
            l.paths_per_pair,
            l.overflow_rows_per_pair,
            l.rows_per_function,
        );
        let (node, pair, overflow, rows) = GROUP_STEPS[0];
        l.paths_per_node = node.min(full.0);
        l.paths_per_pair = pair.min(full.1);
        l.overflow_rows_per_pair = overflow.min(full.2);
        l.rows_per_function = rows.min(full.3);
        // no pass over the functions needs much more than the rounds before
        let parts = funcs.len().max(8) as u64;
        self.work_of_one = Some(l.work_per_group.div_ceil(parts));
        self.solve_widened(funcs, kind, rounds);
        self.work_of_one = None;
        let l = &mut self.limits;
        (
            l.paths_per_node,
            l.paths_per_pair,
            l.overflow_rows_per_pair,
            l.rows_per_function,
        ) = full;
    }

    fn solve_widened(&mut self, funcs: &[u32], kind: CutKind, rounds: usize) {
        for pass in 0..CLOSE_ROUNDS {
            self.widen(funcs, kind);
            let mut solved = Vec::new();
            let mut has_more = false;
            // Every second pass runs backwards, as the rounds do: then a new
            // end goes through a chain of calls in one pass, in any order of
            // its functions.
            let backwards = (rounds + pass) % 2 == 1;
            for i in 0..funcs.len() {
                let f = funcs[if backwards { funcs.len() - 1 - i } else { i }];
                let at = self.at(f);
                let new = self.solve_function(f, rounds);
                if self.others.as_ref().is_some_and(|o| o.is_missing()) {
                    return;
                }
                let old = self.summaries[at].take().unwrap();
                has_more |= new.reaches_more_than(&old);
                solved.push((f, new.rows.clone()));
                // the others know the sinks by the widened paths
                self.summaries[at] = Some(new.joined(&old).0);
            }
            if !has_more {
                for (f, rows) in solved {
                    let at = self.at(f);
                    self.summaries[at].as_mut().unwrap().take_rows(rows);
                    self.widen_deep_frames(f, kind);
                }
                return;
            }
        }
        self.widen(funcs, kind);
    }

    /// Give the frame of the deep path all the members that the frames of its
    /// input and class have, with the guess `widened`. A function that was
    /// solved before `f` knows the sinks of `f` by this path.
    fn widen_deep_frames(&mut self, f: u32, kind: CutKind) {
        if !self.limits.exact_sink_rows {
            return;
        }
        let at = self.at(f);
        let known = &mut self.summaries[at].as_mut().unwrap().frames;
        let mut deep: BTreeMap<SinkFrameKey, Vec<SinkMemberEntry<W>>> = BTreeMap::new();
        for ((port, path, class), frame) in known.iter() {
            let all = deep.entry((*port, Path::DEEP, *class)).or_default();
            for run in &frame.runs {
                let groups = match *path == Path::DEEP {
                    true => Arc::clone(&run.groups),
                    false => {
                        let sink = Port::SinkClass(*class);
                        widened_groups(&mut self.arena, &run.groups, f, sink, kind)
                    }
                };
                all.extend(run.members().iter().map(|m| SinkMemberEntry {
                    member: *m,
                    groups: Arc::clone(&groups),
                    labels: *run.labels(),
                }));
            }
        }
        let mut lists = frames::Lists::default();
        for (key, sinks) in deep {
            let frame = SinkFrame::new(&frames::union(sinks.into_iter()), &mut lists);
            known.insert(key, frame);
        }
    }

    /// Widen every (input port, output port) pair of the summaries of `funcs`:
    /// the paths go deep, the guess `widened` joins the weight, the proofs
    /// get a cut hop that names the port and the limit. A finding through
    /// such a pair is of tier 2 and its route shows the cut.
    ///
    /// When the functions are solved again, a row that is already so wide stays
    /// as it is. It loses its labels: a way that a later round finds can have
    /// none. A function value without a path stays next to its widened row,
    /// because only such a value opens its calls.
    fn widen(&mut self, funcs: &[u32], kind: CutKind) {
        let widened = W::guess(crate::algebra::Guess::Widened);
        let again = self.solves_closed(funcs);
        let is_wide =
            |groups: &[Group<W>]| again && groups.iter().all(|g| g.w.times(&widened) == g.w);
        let mut pairs = 0u64;
        for f in funcs {
            let at = self.at(*f);
            let Some(s) = &mut self.summaries[at] else {
                continue;
            };
            let mut wide: BTreeMap<RowKey, Row<W>> = BTreeMap::new();
            for r in std::mem::take(&mut s.rows) {
                if again && is_called_value(&r) {
                    join_row(&mut wide, r.clone());
                }
                let is_deep = r.in_path == Path::DEEP && r.out_path == Path::DEEP && !r.keeps;
                let r = if is_deep && is_wide(&r.groups) {
                    Row {
                        labels: Labels::none(),
                        ..r
                    }
                } else {
                    pairs += 1;
                    let port = r.out_port;
                    Row::new(r.in_port, Path::DEEP, port, Path::DEEP, false, r.groups)
                        .times_weight(&widened)
                        .map_proofs(|proof, _| {
                            self.arena.alloc(
                                How::Cut {
                                    func: *f,
                                    port,
                                    kind,
                                    pair: None,
                                },
                                proof,
                            )
                        })
                };
                join_row(&mut wide, r);
            }
            s.rows = wide.into_values().collect();
            if self.limits.exact_sink_rows {
                // Each row has now the deep path, and that path gets all the
                // sinks. The other functions of the component know them by
                // the paths of the rows before.
                let mut deep: BTreeMap<SinkFrameKey, Vec<SinkMemberEntry<W>>> = BTreeMap::new();
                for ((port, _, class), frame) in &s.frames {
                    deep.entry((*port, Path::DEEP, *class))
                        .or_default()
                        .extend(frame.entries());
                }
                let mut lists = frames::Lists::default();
                for (key, sinks) in deep {
                    s.frames.insert(
                        key,
                        SinkFrame::new(&frames::union(sinks.into_iter()), &mut lists),
                    );
                }
            }
            for (key, frame) in s.frames.iter_mut() {
                let port = Port::SinkClass(key.2);
                for run in frame.runs.iter_mut().filter(|r| !is_wide(&r.groups)) {
                    run.groups = widened_groups(&mut self.arena, &run.groups, *f, port, kind);
                }
            }
        }
        self.stats.scc_widened_pairs += pairs;
        if self.progress.is_some() {
            let names: Vec<String> = funcs
                .iter()
                .map(|f| self.prog.funcs[*f as usize].name.clone())
                .collect();
            eprintln!(
                "progress phase=scc_limit kind={} functions={} pairs={}",
                kind.label(),
                names.join(", "),
                pairs
            );
        }
    }

    /// The findings of the program, one per (source, sink) pair, best first.
    ///
    /// A summary exports, per (input port, input path, sink class), one row
    /// "this input reaches a sink of class c in this function or below it";
    /// the concrete sinks live in the frame of that row. A finding seed is
    /// the place where a real source, or a global fact of the global step,
    /// meets a class row. From the seed the frames are walked down and the
    /// concrete sinks are listed.
    /// The source of a row that starts at one: rule, site and parameter. In the
    /// by-field mode the parameter also names the part of it that the row reads.
    fn source_of(&self, row: &Row<W>) -> Option<(u32, u32, u32)> {
        let (rule, site, param) = match row.in_port {
            Port::Src(r, s) => (r, s, 0),
            Port::Endpoint(r, f, p) => (r, f, p),
            _ => return None,
        };
        let part = crate::ports::on()
            .then(|| crate::ports::tag(param, &path_token(self.prog, &row.in_path)));
        Some((rule, site, part.unwrap_or(param)))
    }

    /// Stop the finding walk at the memory limit: keep the counts, mark the
    /// run as stopped, and return no findings.
    fn stop_findings(&self, stats: GlobalStats, frames: FrameStats) -> Vec<Finding> {
        self.global.set(stats);
        self.frames.set(frames);
        self.memory_stop.set(true);
        Vec::new()
    }

    pub fn findings(&self) -> Vec<Finding> {
        self.global.set(GlobalStats::default());
        self.frames.set(FrameStats::default());
        if self.memory_stop.get() {
            return Vec::new();
        }
        let mut best: BTreeMap<FindingKey, Finding> = BTreeMap::new();
        let mut seeds = Seeds {
            tops: Vec::new(),
            starts: Vec::new(),
            known_starts: HashMap::default(),
            delivery: Default::default(),
        };
        // for each source, the class rows that start at it, and the facts that
        // it has in package variables
        let mut sources: BTreeMap<(u32, u32, u32), (Vec<u32>, Vec<u32>)> = BTreeMap::new();
        let mut writes: Vec<(u32, &Row<W>)> = Vec::new();
        let mut copies: BTreeMap<Port, Vec<(u32, &Row<W>)>> = BTreeMap::new();
        let mut readers = Readers::default();
        let (mut n_copies, mut n_reads) = (0usize, 0usize);
        let t = std::time::Instant::now();
        for (owner, s) in self.summaries.iter().enumerate() {
            let Some(s) = s else { continue };
            let owner = owner as u32;
            let mut frames: HashMap<SinkFrameKey, u32> = HashMap::new();
            for row in &s.rows {
                let top = seeds.tops.len() as u32;
                match (row.in_port, row.out_port) {
                    (
                        Port::Src(..) | Port::Endpoint(..) | Port::Global(_),
                        Port::SinkClass(class),
                    ) => {
                        let frame = *frames
                            .entry((row.in_port, row.in_path, class))
                            .or_insert(top);
                        seeds.tops.push(Top { owner, row, frame });
                        match self.source_of(row) {
                            // a source that meets a sink in one summary is a
                            // flow of that function
                            Some(source) => sources.entry(source).or_default().0.push(top),
                            None => {
                                n_reads += 1;
                                readers.add(top, frame, row);
                            }
                        }
                    }
                    (Port::Src(..) | Port::Endpoint(..), Port::Global(_)) => {
                        writes.push((owner, row));
                    }
                    (Port::Global(_), Port::Global(_)) => {
                        n_copies += 1;
                        copies.entry(row.in_port).or_default().push((owner, row));
                    }
                    _ => {}
                }
            }
        }
        if self.progress.is_some() {
            let (frames, members, max_members) = self.frame_census();
            eprintln!(
                "progress phase=findings seeds_direct={} rows_source_to_global={} rows_global_to_global={} rows_global_to_sink_class={} frames={} frame_members={} max_frame_members={}",
                seeds.tops.len() - n_reads,
                writes.len(),
                n_copies,
                n_reads,
                frames,
                members,
                max_members
            );
        }
        self.times
            .findings_scan_ns
            .set(t.elapsed().as_nanos() as u64);
        // The global step. A fact is "this source value is in this global
        // variable at this path". The step closes the facts of the writes
        // under the rows that copy one global variable into another. It keeps,
        // for each fact and each kind, the cheapest derivation; a derivation
        // that is not cheaper than the one the fact has is dropped, so each
        // fact is applied again only when it got cheaper.
        // A variable that no such row reads, also not after more copies, is
        // left out: its facts make no finding.
        let t = std::time::Instant::now();
        let read = readers.with_copies(copies.values().flatten().map(|(_, r)| *r));
        copies
            .values_mut()
            .for_each(|rows| rows.retain(|(_, r)| read.meets(r)));
        if self.progress.is_some() {
            eprintln!(
                "progress phase=findings variables_read={} parts_read={} rows_read_to_read={}",
                read.parts.len(),
                read.parts.values().map(HashSet::len).sum::<usize>(),
                copies.values().map(Vec::len).sum::<usize>()
            );
        }
        let mut step: GlobalStep<W> = GlobalStep {
            chains: Vec::new(),
            facts: BTreeMap::new(),
            work: BinaryHeap::new(),
            read,
            stats: GlobalStats::default(),
            max_facts: self.limits.global_facts,
            limits: &self.limits,
        };
        for (owner, row) in writes {
            step.offer(GlobalChain {
                row: row.clone(),
                parent: None,
                last: (owner, row),
            });
        }
        let is_free = self.prog.funcs.iter().any(|f| f.language.free_arguments);
        let most_steps = match self.limits.global_steps {
            most if is_free && most > 0 => most,
            _ => u64::MAX,
        };
        while let Some(Reverse((_, id))) = step.work.pop() {
            if !step.live(id) {
                continue;
            }
            if step.stats.applies == most_steps {
                step.stats.fact_limit += 1 + step.work.len() as u64;
                eprintln!(
                    "flow: {} ways through shared variables are left out, the ways with the fewest guesses came first",
                    step.stats.fact_limit
                );
                break;
            }
            step.stats.applies += 1;
            if step.stats.applies.is_multiple_of(1024) && self.limits.over_memory() {
                return self.stop_findings(step.stats, FrameStats::default());
            }
            let row = step.chains[id as usize].row.clone();
            let Some(next) = copies.get(&row.out_port) else {
                continue;
            };
            for (owner, r) in next {
                if let Some(composed) = compose(&row, r) {
                    step.offer(GlobalChain {
                        row: composed,
                        parent: Some(id),
                        last: (*owner, *r),
                    });
                }
            }
        }
        step.stats.facts = step.facts.len() as u64;
        let (chains_bytes, facts_bytes) = Self::global_step_bytes(&step);
        step.stats.mem_bytes = chains_bytes + facts_bytes;
        step.stats.chains_bytes = chains_bytes;
        self.global.set(step.stats);
        self.times
            .findings_global_ns
            .set(t.elapsed().as_nanos() as u64);
        if self.progress.is_some() {
            eprintln!(
                "progress phase=findings global_facts={} global_chains={} global_applies={} global_fact_limit={}",
                step.stats.facts, step.stats.chains, step.stats.applies, step.stats.fact_limit
            );
        }
        // each fact, with each row that reads its variable into a sink of a
        // class: the seed is the frame of the reading row, with the weight of
        // the global fact
        let t = std::time::Instant::now();
        for ways in step.facts.values() {
            let mut ids: Vec<u32> = ways.states().collect();
            ids.sort();
            ids.dedup();
            for id in ids {
                let row = &step.chains[id as usize].row;
                let takes = |g: u32| {
                    crate::algebra::composes(
                        row,
                        seeds.tops[readers.rows[g as usize][0] as usize].row,
                    )
                };
                if readers.on_path(row.out_port, row.out_path, takes) {
                    let Some(source) = self.source_of(row) else {
                        continue;
                    };
                    sources.entry(source).or_default().1.push(id);
                }
            }
        }
        if self.progress.is_some() {
            // the package variables that lead from the most facts to the most rows
            type Counts = (u64, u64, BTreeMap<usize, u64>);
            let mut by_variable: BTreeMap<Port, Counts> = BTreeMap::new();
            for rows in &readers.rows {
                by_variable
                    .entry(seeds.tops[rows[0] as usize].row.in_port)
                    .or_default()
                    .1 += rows.len() as u64;
            }
            for chain in sources.values().flat_map(|x| &x.1) {
                let row = &step.chains[*chain as usize].row;
                let of = by_variable.entry(row.out_port).or_default();
                of.0 += 1;
                *of.2.entry(Self::min_set_cost(&row.groups)).or_default() += 1;
            }
            let mut most: Vec<(Port, Counts)> = by_variable.into_iter().collect();
            most.sort_by_key(|(p, (f, r, _))| (std::cmp::Reverse(f * r), *p));
            for (variable, (facts, rows, guesses)) in most.iter().take(12) {
                let name = port_token(self.prog, variable);
                eprintln!("progress phase=findings variable={name} facts={facts} facts_by_guesses={guesses:?} frames={rows}");
            }
        }
        if self.progress.is_some() {
            eprintln!(
                "progress phase=findings sources={} facts_with_reader={} reader_groups={} paths={} seconds={:.1}",
                sources.len(),
                sources.values().map(|x| x.1.len()).sum::<usize>(),
                readers.rows.len(),
                readers.tree.len(),
                t.elapsed().as_secs_f64()
            );
        }
        let mut fstats = FrameStats::default();
        let mut tried = 0u64;
        let mut seeds_time = t.elapsed();
        // The seeds of one source and sink class share one finding cap: each
        // group is walked, and the cheapest hits over all its seeds stay. A cap
        // for each seed would let the same (source, class) give one cap worth
        // of findings per seed.
        let mut walks: Vec<WalkCache<W>> = Vec::new();
        let mut walk_of: HashMap<WalkStarts, u32, Fast> = HashMap::default();
        // the hash of the starts of each joint walk
        let mut asked: std::collections::HashSet<u64> = Default::default();
        let entered = self.reached_from_entry();
        let mut live = 0usize;
        let mut kept: Vec<u32> = Vec::new();
        let mut shown = std::time::Instant::now();
        let (n_sources, mut group, mut max_own) = (sources.len(), 0u32, 0usize);
        for (n, (source, (rows, facts))) in sources.into_iter().enumerate() {
            let built = std::time::Instant::now();
            // where the value starts, and the rows that take it from there
            let mut ways: Vec<(u32, u32, Vec<u32>)> = Vec::new();
            for top in rows {
                // the members of the frame have the labels of their own ways, and
                // the row has those of all of them together
                let row = seeds.tops[top as usize].row;
                let labels = self
                    .closed_seed_mark(&row.in_port, &row.in_path)
                    .unwrap_or_default();
                let start = seeds.start(&[Group::new(self.cat.all_kinds(), W::one())], &labels);
                ways.push((DIRECT, start, vec![top]));
            }
            // the groups that an earlier fact with the same start has reached
            let mut reached: std::collections::HashSet<(u32, u32)> = Default::default();
            for chain in facts {
                let from = &step.chains[chain as usize].row;
                let start = seeds.start(&from.groups, &self.start_labels(from));
                fstats.seeds_shared += 1;
                let mut tops: Vec<u32> = Vec::new();
                readers.on_path(from.out_port, from.out_path, |g| {
                    tried += 1;
                    let rows = &readers.rows[g as usize];
                    if reached.contains(&(start, g)) {
                        fstats.seeds_deduped += rows.len() as u64;
                    } else if crate::algebra::composes(from, seeds.tops[rows[0] as usize].row) {
                        reached.insert((start, g));
                        tops.extend(rows);
                    }
                    false
                });
                tops.sort_unstable();
                ways.push((chain, start, tops));
            }
            // A seed that repeats an earlier seed of its source with the same
            // walk is not kept: its walk is the same in every cost and mark,
            // and it can win no route, because equal costs keep the first.
            let mut own: Vec<Seed> = Vec::new();
            let mut known: std::collections::HashSet<WalkStart, Fast> = Default::default();
            for (chain, start, tops) in ways {
                if self.limits.over_memory() {
                    return self.stop_findings(step.stats, fstats);
                }
                for top in tops {
                    if known.insert((seeds.tops[top as usize].frame, start)) {
                        own.push(Seed { top, chain, start });
                    } else {
                        fstats.seeds_deduped += 1;
                    }
                }
            }
            let class = |s: &Seed| seeds.tops[s.top as usize].key().2;
            own.sort_by_key(class);
            fstats.seeds += own.len() as u64;
            max_own = max_own.max(own.capacity());
            seeds_time += built.elapsed();
            seeds.delivery.borrow_mut().clear();
            for own in own.chunk_by_mut(|a, b| class(a) == class(b)) {
                group += 1;
                // Many seeds walk together. Another source can have the same
                // starts, so they are in one order for all sources.
                let one = |s: &Seed| (seeds.tops[s.top as usize].frame, s.start);
                let is_joint = own.len() > self.limits.walks_alone;
                let starts: Vec<WalkStarts> = if is_joint {
                    fstats.seeds_together += own.len() as u64;
                    own.sort_by_cached_key(one);
                    vec![WalkStarts::All(own.iter().map(one).collect())]
                } else {
                    own.iter().map(|s| WalkStarts::One(one(s))).collect()
                };
                // A joint walk is large, and most of them serve one group. So
                // only the second group with the same starts keeps its walk.
                let is_kept = !is_joint
                    || !asked.insert(std::hash::BuildHasher::hash_one(
                        walk_of.hasher(),
                        &starts[0],
                    ));
                let walk_with = |starts: WalkStarts| {
                    *walk_of.entry(starts).or_insert_with_key(|starts| {
                        walks.push(starts.clone().into());
                        walks.len() as u32 - 1
                    })
                };
                let walks_of: Vec<u32> = starts.into_iter().map(walk_with).collect();
                // the same (source, sink) pair reached by several walks is one
                // finding: the ways of the walks join
                let mut by_key: BTreeMap<SinkKey, SinkHit<W>> = BTreeMap::new();
                for (i, id) in walks_of.iter().enumerate() {
                    if self.progress.is_some() && shown.elapsed().as_secs() >= 10 {
                        shown = std::time::Instant::now();
                        eprintln!(
                            "progress phase=findings source={n}/{n_sources} walk={i}/{} seeds={} starts={} finding_seeds={} findings={} walks_run={} walk_cache_hits={} states={} live_mb={} seconds={:.1}",
                            walks_of.len(),
                            own.len(),
                            seeds.starts.len(),
                            fstats.seeds,
                            best.len(),
                            fstats.walks_run,
                            fstats.walk_cache_hits,
                            fstats.states_visited,
                            live >> 20,
                            t.elapsed().as_secs_f64()
                        );
                    }
                    let walk = &mut walks[*id as usize];
                    walk.last = group;
                    walk.uses += 1;
                    match walk.walked {
                        true => fstats.walk_cache_hits += 1,
                        false => {
                            kept.extend(is_kept.then_some(*id));
                            self.walk_fill(&seeds, source, walk, &mut fstats, &mut live);
                        }
                    }
                    for hit in &walk.hits {
                        // the walk can come from a seed of another source: the hit
                        // belongs to the source of this group
                        let key = (
                            source.0, source.1, source.2, hit.key.3, hit.key.4, hit.key.5,
                        );
                        let ways = hit.routes.iter().map(|way| {
                            let mut way = way.clone();
                            way.from.start += i as u32;
                            way
                        });
                        if let Some(old) = by_key.get_mut(&key) {
                            old.routes.join(ways, self.limits.guess_ways);
                            // one finding stands for both
                            self.findings_merged.set(self.findings_merged.get() + 1);
                            continue;
                        }
                        let mut routes = Ways::default();
                        routes.join(ways, self.limits.guess_ways);
                        by_key.insert(key, SinkHit { key, routes });
                    }
                }
                let mut picked: Vec<SinkHit<W>> = by_key.into_values().collect();
                picked.sort_by_cached_key(|h| {
                    let price = self.price_of(h);
                    (price.is_none(), price, h.key.4, h.key.5)
                });
                if picked.len() > self.limits.finding_cap {
                    fstats.cap += (picked.len() - self.limits.finding_cap) as u64;
                    picked.truncate(self.limits.finding_cap);
                }
                for hit in picked {
                    let states_of = |start: u32| {
                        let walk = if walks_of.len() == 1 {
                            0
                        } else {
                            start as usize
                        };
                        walks[walks_of[walk] as usize].states.as_slice()
                    };
                    self.offer_hit(&mut best, hit, own, states_of, (&seeds, &step, &entered));
                }
                // The routes of the findings of this group are built, so a walk
                // that goes away here changes no finding.
                if !is_kept {
                    walks[walks_of[0] as usize].drop_walk(&mut live);
                }
                if live > WALKS_KEPT {
                    // First the walks with the fewest uses, and of these the
                    // last ones: the sources ask for the same walks in the
                    // same order, so the oldest walk is the next to be used.
                    kept.retain(|w| walks[*w as usize].walked);
                    kept.sort_by_key(|w| {
                        (
                            walks[*w as usize].uses,
                            std::cmp::Reverse(walks[*w as usize].last),
                        )
                    });
                    for w in &kept {
                        if live > WALKS_KEPT / 2 {
                            walks[*w as usize].drop_walk(&mut live);
                        }
                    }
                    kept.retain(|w| walks[*w as usize].walked);
                }
                if self.limits.over_memory() {
                    self.times
                        .findings_frames_ns
                        .set(t.elapsed().as_nanos() as u64);
                    return self.stop_findings(step.stats, fstats);
                }
            }
            // No seed is left that names a walk by its number.
            if walks.len() > 2 * kept.len() {
                walks.retain(|w| w.walked);
                walk_of = walks
                    .iter()
                    .zip(0..)
                    .map(|(w, i)| (w.starts.clone(), i))
                    .collect();
                kept = (0..walks.len() as u32).collect();
            }
        }
        if self.progress.is_some() {
            eprintln!(
                "progress phase=findings finding_seeds={} sink_rows_tried={tried} groups={group} starts={}",
                fstats.seeds,
                seeds.starts.len()
            );
        }
        fstats.seeds_bytes = std::mem::size_of::<Seed>() * max_own
            + std::mem::size_of::<Top<'_, W>>() * seeds.tops.capacity();
        fstats.seeds_shared_bytes = seeds
            .starts
            .iter()
            .map(|s| {
                std::mem::size_of::<Start<W>>()
                    + s.init.capacity() * std::mem::size_of::<Group<W>>()
            })
            .sum();
        self.times
            .findings_seeds_ns
            .set(seeds_time.as_nanos() as u64);
        self.times
            .findings_frames_ns
            .set((t.elapsed() - seeds_time).as_nanos() as u64);
        self.times.findings_routes_ns.set(self.route_ns.replace(0));
        self.frames.set(fstats);
        // The marked findings, counted under their class and the names
        // that marked them: a finding the class would cut is kept and
        // counted (a view), not dropped. A finding passes its class when
        // plain (or the class has no barrier list) AND the required
        // position is possible. The reported maps carry these counts.
        {
            let mut cuts = self.barrier_cuts.borrow_mut();
            cuts.clear();
            let mut by_name = self.barrier_cuts_by_name.borrow_mut();
            by_name.clear();
            for f in best.values() {
                let ci = self.cat.classes.iter().position(|c| c == &f.sink_class);
                let barrier_empty = ci.is_none_or(|i| self.cat.class_barriers[i].is_empty());
                let req = ci.map_or(0, |i| self.cat.class_requires_position[i]);
                if (f.plain || barrier_empty) && (req == 0 || f.position_ok) {
                    continue;
                }
                *cuts.entry(f.sink_class.clone()).or_insert(0) += 1;
                let e = by_name.entry(f.sink_class.clone()).or_default();
                for n in &f.value_types {
                    *e.entry(n.clone()).or_insert(0) += 1;
                }
                if !f.position_ok {
                    *e.entry("position".to_string()).or_insert(0) += 1;
                }
            }
        }
        if self.progress.is_some() {
            eprintln!(
                "progress phase=findings findings={} frame_states_visited={} finding_cap={} frame_walks_run={} frame_walk_cache_hits={} walk_states_peak_mb={}",
                best.len(),
                fstats.states_visited,
                fstats.cap,
                fstats.walks_run,
                fstats.walk_cache_hits,
                fstats.walk_states_peak_bytes >> 20
            );
        }
        let mut fs: Vec<Finding> = best.into_values().collect();
        self.hop_pool.take();
        // The dedup above is by run-local numbers (the site gids and the
        // rule indexes). Two records that name the same source and sink
        // (the same stable key) survive it when their sites differ; the
        // stable key says one finding: merge them, every route kept.
        let before = fs.len();
        fs = merge_by_stable_key(self.prog, self.cat, fs);
        self.findings_merged
            .set(self.findings_merged.get() + (before - fs.len()) as u64);
        // One flow, two source rows: findings with the SAME sink (site,
        // arg) and the same class whose routes are one flow — the route of
        // one passes the source site of the other, and from that site on
        // the two routes carry the same hop sequence — stand for one flow
        // read twice. The group keeps one finding, the representative,
        // chosen by: (a) the lowest tier; (b) the most exact source — a
        // field/getter/call source row over a whole-endpoint seed, then
        // fewer guesses; (c) the source nearest the sink (the shortest
        // route); (d) the stable finding key. Every other member is
        // covered_by the representative (one level, no chains) and the
        // representative lists its members in also_sources. The choice
        // depends only on the group, never on the order the findings were
        // made. A mark, not a drop: the profile picks.
        let source_rank = |f: &Finding| -> u8 {
            match self.cat.sources.get(f.source_rule as usize) {
                Some(s) if s.field.is_some() => 0,
                Some(s) if s.endpoint.is_some() => 2,
                _ => 1,
            }
        };
        let mut hop_numbers =
            hops::HopNumbers::new(|h: &Hop| (h.kind, h.fid, h.step, h.site, h.callee));
        // The hop of the source on the own route of a finding.
        let own_source = |f: &Finding| -> Option<usize> {
            // An endpoint source names its function, not a step or a site.
            // Its route hop is a model hop with no site, step or callee
            // ("endpoint parameter N") — no other model hop has that shape.
            let rule = self.cat.sources.get(f.source_rule as usize);
            let is_endpoint = rule.is_some_and(|s| s.endpoint.is_some());
            f.route.iter().position(|h| {
                if is_endpoint {
                    h.fid == f.source_site
                        && h.site.is_none()
                        && h.step.is_none()
                        && h.callee.is_none()
                        && h.kind == HopKind::Model
                } else {
                    match self.prog.step_of_gid(f.source_site) {
                        Some((func, step)) => h.fid == func && h.step == Some(step),
                        None => {
                            let (func, site) = self.prog.site_of_gid(f.source_site);
                            h.fid == func && h.site == Some(site)
                        }
                    }
                }
            })
        };
        // The covered pairs give groups; each group keeps one representative.
        fn root_of(parent: &mut Vec<usize>, x: usize) -> usize {
            let mut r = x;
            while parent[r] != r {
                r = parent[r];
            }
            let mut c = x;
            while parent[c] != c {
                let n = parent[c];
                parent[c] = r;
                c = n;
            }
            r
        }
        let mut parent: Vec<usize> = (0..fs.len()).collect();
        let mut same_sink: BTreeMap<(u32, u32, &str), Vec<usize>> = BTreeMap::new();
        for (i, f) in fs.iter().enumerate() {
            same_sink
                .entry((f.sink_site, f.sink_arg, f.sink_class.as_str()))
                .or_default()
                .push(i);
        }
        for members in same_sink.values().filter(|m| m.len() > 1) {
            // The route of A must pass the source of B, and from that hop on
            // the two routes must be the same hop sequence: one flow read
            // twice, not two routes that merely touch the same site. The
            // ends of the routes have numbers, equal ends the same one, so
            // B looks up the routes that have its own end.
            let mut numbers: HashMap<(u32, usize), usize, crate::algebra::Fast> =
                HashMap::default();
            let mut routes_with: Vec<Vec<usize>> = Vec::new();
            let mut own_end = Vec::with_capacity(members.len());
            for &m in members {
                let own = own_source(&fs[m]);
                let mut end = usize::MAX;
                let mut own_number = None;
                for (i, h) in fs[m].route.iter().enumerate().rev() {
                    let new = numbers.len();
                    end = *numbers.entry((hop_numbers.of(h), end)).or_insert(new);
                    if end == routes_with.len() {
                        routes_with.push(Vec::new());
                    }
                    routes_with[end].push(m);
                    if own == Some(i) {
                        own_number = Some(end);
                    }
                }
                own_end.push(own_number);
            }
            for (&b, end) in members.iter().zip(&own_end) {
                for &a in end.iter().flat_map(|&e| &routes_with[e]) {
                    let same_source = fs[a].source_site == fs[b].source_site
                        && fs[a].source_rule == fs[b].source_rule;
                    if a != b && !same_source {
                        let (covered, covering) =
                            (root_of(&mut parent, b), root_of(&mut parent, a));
                        parent[covered] = covering;
                    }
                }
            }
        }
        drop(same_sink);
        // `min_by_key` over a stable key makes the choice order-free.
        let mut groups: std::collections::BTreeMap<usize, Vec<usize>> = Default::default();
        for i in 0..fs.len() {
            groups.entry(root_of(&mut parent, i)).or_default().push(i);
        }
        for members in groups.into_values() {
            if members.len() < 2 {
                continue;
            }
            let key = |i: usize| {
                let f = &fs[i];
                let (is_cut, (is_dead, is_foreign, _)) = f.standing();
                (
                    (is_cut, is_dead, is_foreign, f.tier),
                    source_rank(f),
                    f.guesses.len(),
                    f.route.len(),
                    f.owner,
                    f.source_site,
                    f.source_rule,
                    f.source_param,
                    f.sink_rule,
                )
            };
            let rep = members.iter().copied().min_by_key(|&i| key(i)).unwrap();
            for &m in &members {
                if m != rep {
                    fs[m].covered_by = Some(rep as u32);
                }
            }
            fs[rep].also_sources = members
                .into_iter()
                .filter(|&m| m != rep)
                .map(|m| m as u32)
                .collect();
            fs[rep].also_sources.sort_unstable();
        }
        // The output order is the stable order of the findings: by their
        // key, which carries the repo id and the names of the source and
        // the sink. The numeric order of the dedup map follows the site
        // gids, which move when a run loads another repo next to this one;
        // the stable order does not. The cover indices follow the move.
        let keys: Vec<String> = fs
            .iter()
            .map(|f| stable_key_of(self.prog, self.cat, f))
            .collect();
        let mut order: Vec<usize> = (0..fs.len()).collect();
        order.sort_by(|&a, &b| keys[a].cmp(&keys[b]).then(a.cmp(&b)));
        let mut at = vec![0u32; fs.len()];
        for (n, &i) in order.iter().enumerate() {
            at[i] = n as u32;
        }
        let mut out: Vec<Finding> = Vec::with_capacity(fs.len());
        let mut taken: Vec<Option<Finding>> = fs.into_iter().map(Some).collect();
        for &i in &order {
            out.push(taken[i].take().unwrap());
        }
        for f in &mut out {
            if let Some(c) = f.covered_by {
                f.covered_by = Some(at[c as usize]);
            }
            for s in &mut f.also_sources {
                *s = at[*s as usize];
            }
            f.also_sources.sort_unstable();
        }
        let n_widened = out.iter().filter(|f| f.widened_only).count() as u64;
        self.findings_widened_only.set(n_widened);
        out
    }

    /// The findings whose route has a cut hop, by the kind of the cut. A
    /// finding with cut hops of two kinds counts once per kind.
    pub fn cut_finding_kinds(
        &self,
        fs: &[Finding],
    ) -> std::collections::BTreeMap<&'static str, usize> {
        let mut out = std::collections::BTreeMap::new();
        for f in fs {
            let mut kinds: std::collections::BTreeSet<CutKind> = std::collections::BTreeSet::new();
            for h in &f.route {
                if let Some(k) = h.cut {
                    kinds.insert(k);
                }
            }
            for k in kinds {
                *out.entry(k.label()).or_insert(0) += 1;
            }
        }
        out
    }

    /// The cut sites that written findings name in a `row limit` cut
    /// hop: one entry per (function, fid, file, port pair, node), with
    /// the arm counts of the site, the findings that name it, how many
    /// of them are tier 2 only because of it (every cut hop of their
    /// route names this site), and the sizes at the first and the last
    /// cut of the site. Sorted by the findings, then the site.
    pub fn row_limit_cuts_on_findings(&self, fs: &[Finding]) -> Vec<RowLimitCutOnFinding> {
        // (fid, pair, node) -> (findings, tier2-only findings)
        let mut counts: std::collections::BTreeMap<(u32, (Port, Port), String), (u64, u64)> =
            std::collections::BTreeMap::new();
        for f in fs {
            // the sites of the row-limit cut hops of the route, and
            // whether every cut hop of the route (any limit kind) is at
            // one site
            let mut sites: std::collections::BTreeSet<(u32, (Port, Port), String)> =
                std::collections::BTreeSet::new();
            let mut all_cuts_at_one: Option<(u32, (Port, Port), String)> = None;
            let mut cuts_beyond = false;
            for h in &f.route {
                let Some(kind) = h.cut else { continue };
                let key = (
                    h.fid,
                    h.cut_pair
                        .as_deref()
                        .copied()
                        .unwrap_or((Port::Receiver, Port::Receiver)),
                    h.input.to_string(),
                );
                if kind == CutKind::RowLimit {
                    sites.insert(key.clone());
                }
                match &all_cuts_at_one {
                    None => all_cuts_at_one = Some(key),
                    Some(one) if *one == key => {}
                    _ => cuts_beyond = true,
                }
            }
            for key in sites {
                let e = counts.entry(key).or_default();
                e.0 += 1;
                if f.tier == 2 && !cuts_beyond {
                    e.1 += 1;
                }
            }
        }
        let mut out: Vec<RowLimitCutOnFinding> = counts
            .into_iter()
            .map(|((fid, pair, node), (n, t2))| {
                let fi = &self.prog.funcs[fid as usize];
                let site = self.stats.row_limit_cut_sites.get(&(fid, pair.0, pair.1));
                RowLimitCutOnFinding {
                    function: fi.name.clone(),
                    fid,
                    file: fi.file.clone(),
                    line: fi.line,
                    node,
                    pair: format!("{:?} -> {:?}", pair.0, pair.1),
                    arms: site.map_or(Default::default(), |s| s.arms.clone()),
                    findings: n,
                    findings_tier2_only: t2,
                    first_pair_exact: site.map_or(0, |s| s.pair_exact),
                    first_pair_base: site.map_or(0, |s| s.pair_base),
                    first_facts: site.map_or(0, |s| s.facts),
                    last_pair_exact: site.map_or(0, |s| s.last_pair_exact),
                    last_pair_base: site.map_or(0, |s| s.last_pair_base),
                    last_facts: site.map_or(0, |s| s.last_facts),
                    limit_paths_per_pair: site.map_or(0, |s| s.limit_paths_per_pair),
                    limit_rows_per_function: site.map_or(0, |s| s.limit_rows_per_function),
                    limit_overflow_rows_per_pair: site
                        .map_or(0, |s| s.limit_overflow_rows_per_pair),
                    limit_paths_per_node: site.map_or(0, |s| s.limit_paths_per_node),
                }
            })
            .collect();
        out.sort_by(|a, b| {
            b.findings
                .cmp(&a.findings)
                .then_with(|| a.function.cmp(&b.function))
                .then_with(|| a.pair.cmp(&b.pair))
                .then_with(|| a.node.cmp(&b.node))
        });
        out
    }

    /// The findings of tier 1 whose route has a hop of each glue kind: a
    /// dynamic hop (function value), a link between the parts of a global,
    /// a seed at a function-value or global port, a limit cut. A finding
    /// with hops of two kinds counts once per kind.
    pub fn glue_finding_kinds(
        &self,
        fs: &[Finding],
    ) -> std::collections::BTreeMap<&'static str, usize> {
        let named_port = |input: &str| {
            input.starts_with("Param(")
                || input.starts_with("ArgOut(")
                || input.starts_with("Return(")
                || input == "Receiver"
        };
        let mut out = std::collections::BTreeMap::new();
        for f in fs.iter().filter(|f| f.tier == 1) {
            let mut kinds: std::collections::BTreeSet<&'static str> =
                std::collections::BTreeSet::new();
            for h in &f.route {
                match h.kind {
                    HopKind::Dynamic => {
                        kinds.insert("dynamic");
                    }
                    HopKind::Link => {
                        kinds.insert("link");
                    }
                    HopKind::Cut => {
                        kinds.insert("cut");
                    }
                    HopKind::Seed if !named_port(&h.input) => {
                        kinds.insert("seed-func");
                    }
                    _ => {}
                }
            }
            for k in kinds {
                *out.entry(k).or_insert(0) += 1;
            }
        }
        out
    }

    fn min_set_cost(groups: &[Group<W>]) -> usize {
        groups
            .iter()
            .map(|g| g.w.set_cost())
            .min()
            .unwrap_or(usize::MAX)
    }

    /// The closed-set mark of a flow whose input path at an endpoint
    /// parameter starts with a closed part of that parameter (see
    /// `EndpointInfo::closed`): the part can only hold one of a set of
    /// constants or the zero value, so the value is in the closed set. The
    /// seed of the finding carries the mark, and every route from the seed
    /// joins it. A flow of a larger part (the whole parameter, a parent
    /// struct) has an input path the closed part does not prefix: no mark.
    /// `None` when the port is not an endpoint parameter or no closed part
    /// prefixes the path.
    fn closed_seed_mark(&self, port: &Port, path: &Path) -> Option<Labels> {
        let Port::Endpoint(rule, fid, param) = port else {
            return None;
        };
        let kind = self.cat.sources[*rule as usize].endpoint.as_ref()?;
        let marked = self.prog.funcs[*fid as usize]
            .endpoints
            .iter()
            .filter(|e| &e.kind == kind)
            .flat_map(|e| e.closed.iter())
            .any(|cp| cp.param == *param && path_starts_closed(path, &cp.path));
        marked.then(closed_set_label)
    }

    /// The labels of a flow at the place where it starts. A flow whose input
    /// path at the endpoint parameter starts with a closed part of it has the
    /// closed-set mark (a whole-parameter rule reads every part; the mark is
    /// per input path).
    fn start_labels(&self, row: &Row<W>) -> Labels {
        match self.closed_seed_mark(&row.in_port, &row.in_path) {
            Some(mark) => row.labels.then(&mark),
            None => row.labels,
        }
    }

    /// The sink frames of the summaries: how many, how many members in all,
    /// and the largest member count of one frame.
    pub fn frame_census(&self) -> (u64, u64, u64) {
        let mut frames = 0u64;
        let mut members = 0u64;
        let mut max_members = 0u64;
        for s in self.summaries.iter().flatten() {
            for f in s.frames.values() {
                frames += 1;
                members += f.size() as u64;
                max_members = max_members.max(f.size() as u64);
            }
        }
        (frames, members, max_members)
    }

    /// The bytes of one row: the inline part plus the heap of its groups
    /// and of the weight inside each group.
    fn row_bytes(r: &Row<W>) -> usize {
        std::mem::size_of::<Row<W>>()
            + r.groups.capacity() * std::mem::size_of::<Group<W>>()
            + r.groups.iter().map(|g| g.w.heap_bytes()).sum::<usize>()
    }

    /// The bytes of the global step: the chains and the fact table, counted
    /// while the step is alive (the step is dropped after the findings).
    fn global_step_bytes(step: &GlobalStep<'_, W>) -> (u64, u64) {
        let chains = step.chains.capacity() * std::mem::size_of::<GlobalChain<'_, W>>()
            + step
                .chains
                .iter()
                .map(|c| Self::row_bytes(&c.row))
                .sum::<usize>();
        let facts = step.facts.len()
            * (std::mem::size_of::<RowKey>() + std::mem::size_of::<Ways<W, u32>>() + 32)
            + step.facts.values().map(|ways| ways.bytes()).sum::<usize>();
        (chains as u64, facts as u64)
    }

    /// The memory census of the large stores. The counting rule is on
    /// `MemoryLine`: `size_of` of the inline part plus the owned heap, by
    /// capacity for a `Vec` or a `String` and with 32 bytes of node
    /// overhead for a `BTreeMap` entry, walked over the real elements.
    pub fn memory_census(&self, prog: &Program, fs: &[Finding]) -> Vec<MemoryLine> {
        fn vec_bytes<T>(v: &Vec<T>) -> usize {
            v.capacity() * std::mem::size_of::<T>()
        }
        fn str_bytes(s: &str) -> usize {
            s.len()
        }
        let mut out: Vec<MemoryLine> = Vec::new();
        fn line(out: &mut Vec<MemoryLine>, store: &'static str, elements: usize, bytes: usize) {
            if elements > 0 {
                out.push(MemoryLine {
                    store: store.to_string(),
                    elements: elements as u64,
                    bytes_each: (bytes / elements) as u64,
                    bytes: bytes as u64,
                });
            }
        }

        // The Flow IR as loaded: the functions with their graphs and the
        // program-wide tables, counted per function of the program.
        let mut ir = 0usize;
        for f in &prog.funcs {
            ir += std::mem::size_of::<Func>()
                + str_bytes(&f.name)
                + str_bytes(&f.file)
                + str_bytes(&f.iid);
            ir += vec_bytes(&f.endpoints)
                + f.endpoints
                    .iter()
                    .map(|_| std::mem::size_of::<EndpointInfo>())
                    .sum::<usize>();
            let fl = &f.flow;
            ir += std::mem::size_of::<FlowFunction>()
                + str_bytes(&fl.iid)
                + vec_bytes(&fl.nodes)
                + vec_bytes(&fl.steps)
                + vec_bytes(&fl.same)
                + vec_bytes(&fl.sites)
                + fl.sites
                    .iter()
                    .map(|s| vec_bytes(&s.args) + vec_bytes(&s.results) + vec_bytes(&s.targets))
                    .sum::<usize>();
            ir += vec_bytes(&f.sites);
        }
        for t in [&prog.externs, &prog.types, &prog.consts, &prog.symbols] {
            ir += vec_bytes(t)
                + t.iter()
                    .map(|s| str_bytes(s) + std::mem::size_of::<String>())
                    .sum::<usize>();
        }
        ir += vec_bytes(&prog.fields)
            + prog
                .fields
                .iter()
                .map(|_| std::mem::size_of::<FieldInfo>())
                .sum::<usize>();
        line(&mut out, "flow IR", prog.funcs.len(), ir);

        // The string tables of the program: symbols, types, consts, externs.
        let strings: usize = prog
            .symbols
            .iter()
            .chain(prog.types.iter())
            .chain(prog.consts.iter())
            .chain(prog.externs.iter())
            .map(|s| str_bytes(s) + std::mem::size_of::<String>())
            .sum();
        line(
            &mut out,
            "string tables",
            prog.symbols.len() + prog.types.len() + prog.consts.len() + prog.externs.len(),
            strings,
        );

        // The arena of derivations.
        let (places, index) = self.arena.places();
        line(
            &mut out,
            "derivation arena",
            self.arena.len(),
            places * std::mem::size_of::<Deriv>(),
        );

        // The interning index of the arena: the number of a derivation, or a
        // free place.
        line(
            &mut out,
            "arena intern index",
            index,
            index * std::mem::size_of::<u32>(),
        );

        // The rows and the guards of all summaries, counted per row.
        let mut rows = 0usize;
        let mut row_bytes = 0usize;
        for s in self.summaries.iter().flatten() {
            for r in &s.rows {
                rows += 1;
                row_bytes += Self::row_bytes(r);
            }
            row_bytes += s.guards.capacity() * std::mem::size_of::<GuardRow>();
        }
        line(&mut out, "summary rows", rows, row_bytes);

        // The sink frames of the summaries, and their members: a run and its
        // place in the shared list of the members.
        let (mut frames, mut frame_bytes, mut members, mut member_bytes) = (0, 0, 0, 0);
        for f in self
            .summaries
            .iter()
            .flatten()
            .flat_map(|s| s.frames.values())
        {
            frames += 1;
            frame_bytes += std::mem::size_of::<(SinkFrameKey, SinkFrame<W>)>() + 32;
            members += f.size();
            member_bytes += std::mem::size_of_val(&f.runs[..]);
        }
        line(&mut out, "summary frames", frames, frame_bytes);
        line(&mut out, "frame members", members, member_bytes);

        // The facts and chains of the global step (recorded while alive).
        let g = self.global.get();
        if g.facts > 0 {
            let facts_bytes = g.mem_bytes.saturating_sub(g.chains_bytes);
            out.push(MemoryLine {
                store: "global facts".to_string(),
                elements: g.facts,
                bytes_each: facts_bytes / g.facts.max(1),
                bytes: facts_bytes,
            });
        }
        if g.chains > 0 {
            out.push(MemoryLine {
                store: "global chains".to_string(),
                elements: g.chains,
                bytes_each: g.chains_bytes / g.chains.max(1),
                bytes: g.chains_bytes,
            });
        }

        // The seeds of the frame walk and the stores they stand on: the
        // inline seeds with their link hops, the chain parts the readers
        // of one fact share, and the dedup index that held every seed
        // shape while the seeds were built.
        let f = self.frames.get();
        if f.seeds > 0 && f.seeds_bytes > 0 {
            out.push(MemoryLine {
                store: "finding seeds".to_string(),
                elements: f.seeds,
                bytes_each: (f.seeds_bytes / f.seeds.max(1) as usize) as u64,
                bytes: f.seeds_bytes as u64,
            });
        }
        if f.seeds_shared > 0 {
            out.push(MemoryLine {
                store: "finding seed shared facts".to_string(),
                elements: f.seeds_shared,
                bytes_each: (f.seeds_shared_bytes / f.seeds_shared.max(1) as usize) as u64,
                bytes: f.seeds_shared_bytes as u64,
            });
        }
        if f.walk_states_peak_bytes > 0 {
            out.push(MemoryLine {
                store: "frame walk states (peak live bytes)".to_string(),
                elements: 1,
                bytes_each: f.walk_states_peak_bytes as u64,
                bytes: f.walk_states_peak_bytes as u64,
            });
        }
        if f.walk_cache_hits > 0 || f.walks_run > 0 {
            out.push(MemoryLine {
                store: format!(
                    "frame walk cache hits (of {} walks run)",
                    f.walks_run + f.walk_cache_hits
                ),
                elements: f.walk_cache_hits,
                bytes_each: 0,
                bytes: 0,
            });
        }

        // The findings with their routes, before the write.
        let mut hops = std::collections::HashSet::new();
        let mut fb = std::mem::size_of_val(fs);
        for f in fs {
            fb += vec_bytes(&f.guesses)
                + f.guess_sets.iter().map(vec_bytes).sum::<usize>()
                + vec_bytes(&f.guess_sets)
                + str_bytes(&f.sink_class)
                + vec_bytes(&f.route);
            for h in f
                .route
                .iter()
                .filter(|h| hops.insert(std::rc::Rc::as_ptr(h)))
            {
                fb += std::mem::size_of::<Hop>()
                    + str_bytes(&h.func)
                    + str_bytes(&h.text)
                    + str_bytes(&h.input)
                    + str_bytes(&h.output)
                    + str_bytes(&h.path);
            }
        }
        line(&mut out, "findings with routes", fs.len(), fb);

        out
    }

    /// Runs the walk of a cache entry. The bytes of the states and hits land in
    /// the live accounting here.
    fn walk_fill(
        &self,
        seeds: &Seeds<'_, W>,
        source: (u32, u32, u32),
        walk: &mut WalkCache<W>,
        fstats: &mut FrameStats,
        live: &mut usize,
    ) {
        let starts = walk.starts.list().iter().map(|(top, start)| {
            let top = &seeds.tops[*top as usize];
            ((top.owner, top.key()), &seeds.starts[*start as usize])
        });
        let (mut hits, states) = self.walk_to_sinks(source, starts, fstats);
        let states = ways_to(&mut hits, states);
        let bytes = std::mem::size_of_val(walk.starts.list())
            + states.len() * std::mem::size_of::<WayStep<W>>()
            + hits.len() * std::mem::size_of::<SinkHit<W>>()
            + hits.iter().map(|h| h.routes.bytes()).sum::<usize>();
        fstats.walk_states_created_bytes += bytes;
        *live += bytes;
        fstats.walk_states_peak_bytes = fstats.walk_states_peak_bytes.max(*live);
        (walk.states, walk.hits, walk.bytes, walk.walked) = (states, hits, bytes, true);
    }

    /// What the sink class says to a value with these labels. A type stamp (a
    /// declared type, `text_free`) only adds knowledge about the value: it cuts
    /// when the class lists it, and it never takes a cut of the other names away.
    fn verdict(&self, class: u32, labels: &Labels) -> Verdict {
        let barrier = &self.cat.class_barriers[class as usize];
        let required = self.cat.class_requires_position[class as usize];
        let LabelsState { pos, plain, .. } = labels.state();
        let names = &*labels.ty_add;
        let is_listed = |n: &str| {
            barrier
                .iter()
                .any(|b| b.label_name() == n.strip_prefix("simple:").unwrap_or(n))
        };
        let mut own = names.iter().filter(|n| !is_type_stamp(n)).peekable();
        let is_cut = !barrier.is_empty()
            && !plain
            && ((own.peek().is_some() && own.all(|n| is_listed(n)))
                || names.iter().all(|n| is_listed(n))
                || (names.contains("text_free") && is_listed("text_free")));
        let types = names
            .iter()
            .filter(|n| is_type_stamp(n) || (is_cut && is_listed(n)))
            .cloned()
            .collect();
        Verdict {
            plain: !is_cut,
            position_ok: required == 0 || pos & required != 0,
            types,
        }
    }

    /// Is the sink the library call inside a wrapper that the compiler made for
    /// a promoted method? The call in the code of the user that enters the
    /// wrapper has the same callee, and it is the finding. A wrapper has no line,
    /// and its name is `(*pkg.T).Method`.
    fn is_in_wrapper(&self, sink_site: u32) -> bool {
        // the store of a field sink is no call
        self.prog.step_of_gid(sink_site).is_none() && {
            let (f, site) = self.prog.site_of_gid(sink_site);
            let func = &self.prog.funcs[f as usize];
            func.flow.sites[site as usize].line == 0 && func.name.starts_with("(*")
        }
    }

    /// Makes the findings of a sink hit: one for each class that takes the sink
    /// row. The route of a finding is the best one for its class, and its marks
    /// are the marks of this route, so a finding never looks better than each
    /// of its routes.
    ///
    /// One flow at one call site is one finding: the sink rows of a site (the
    /// row of the interface method, the rows of its candidates) share it, and
    /// the finding lists each sink callee. The best route stands.
    fn offer_hit<'s>(
        &self,
        best: &mut BTreeMap<FindingKey, Finding>,
        hit: SinkHit<W>,
        own: &[Seed],
        states_of: impl Fn(u32) -> &'s [WayStep<W>],
        (seeds, step, entered): (&Seeds<'_, W>, &GlobalStep<'_, W>, &BTreeSet<u32>),
    ) where
        W: 's,
    {
        let (source_rule, source_site, source_param, sink_rule, sink_site, sink_arg) = hit.key;
        if self.is_in_wrapper(sink_site) {
            self.wrapper_sink_dropped
                .set(self.wrapper_sink_dropped.get() + 1);
            return;
        }
        let sink = &self.cat.sinks[sink_rule as usize];
        for (class, accepts) in &sink.family {
            let ci = self.cat.class_index(class);
            let judged: Vec<(Verdict, &Way<W, RouteEnd<W>>)> = hit
                .routes
                .iter()
                .map(|way| (self.verdict(ci, &way.from.labels), way))
                .collect();
            let faults =
                |r: &(Verdict, &Way<W, RouteEnd<W>>)| (!r.0.takes(), r.1.price.0, r.1.price.1);
            let fits = || judged.iter().filter(|r| r.1.kinds & accepts != 0);
            let order = |a: &&_, b: &&_| {
                faults(a)
                    .cmp(&faults(b))
                    .then_with(|| a.1.w.cost_cmp(&b.1.w))
            };
            let Some(chosen) = fits().min_by(order) else {
                continue;
            };
            let (verdict, way) = chosen;
            if guesses_in(way.price.2) > self.limits.most_guesses {
                continue;
            }
            // the other routes with the same marks: each of them is a way to
            // the finding as it stands
            let peers = || fits().filter(|r| faults(r) == faults(chosen)).map(|r| r.1);
            let w = peers().fold(way.w.clone(), |w, r| w.join(&r.w));
            let guesses = w.cheapest().to_vec();
            let needs_no_more = |r: &&Way<W, RouteEnd<W>>| r.w.some_set(&mut |s| s == guesses);
            let seed = &own[way.from.start as usize];
            let owner = seeds.tops[seed.top as usize].owner;
            let mut new = Finding {
                owner,
                source_rule,
                source_site,
                source_param,
                sink_rule,
                sink_class: class.clone(),
                sink_site,
                sink_arg,
                kinds: accepts
                    & peers()
                        .filter(needs_no_more)
                        .fold(0, |all, r| all | r.kinds),
                tier: if guesses.is_empty() { 1 } else { 2 },
                guess_sets: w.all_sets(),
                guess_sets_truncated: w.is_truncated(),
                guesses,
                reached_from_entry: entered.contains(&owner),
                plain: verdict.plain,
                value_types: verdict.types.iter().cloned().collect(),
                position_ok: verdict.position_ok,
                origin_fixed: judged.iter().any(|r| r.1.from.labels.origin_fixed),
                unreachable_call: way.from.labels.unreachable_call,
                remote_result: rests_on(&way.w, REMOTE_RESULT_BIT),
                callback_result: rests_on(&way.w, CALLBACK_RESULT_BIT),
                behind_typed: verdict.takes()
                    && fits().any(|r| !r.0.takes() && r.1.price < way.price),
                sink_callees: vec![sink.callee.clone()],
                route_passes: verdict.takes(),
                widened_only: peers().all(|r| r.w.some_set(&mut |s| s.contains(&Guess::Widened))),
                covered_by: None,
                also_sources: Vec::new(),
                alternatives: Vec::new(),
                route: Route::new(),
            };
            // An endpoint source names its function, another source its site:
            // the two number spaces overlap.
            let is_endpoint = self.cat.sources[source_rule as usize].endpoint.is_some();
            let param = if crate::ports::on() { source_param } else { 0 };
            let key = (is_endpoint, source_site, param, sink_site, sink_arg, ci);
            let route = || {
                let t = std::time::Instant::now();
                let bit = (way.kinds & accepts).trailing_zeros();
                let states = states_of(way.from.start);
                let route = self.hit_route_parts(
                    (seed, seeds, step),
                    way.from.parent,
                    &way.from.entry,
                    bit,
                    states,
                );
                self.route_ns
                    .set(self.route_ns.get() + t.elapsed().as_nanos() as u64);
                route
            };
            let Some(old) = best.get_mut(&key) else {
                new.route = route();
                best.insert(key, new);
                continue;
            };
            self.findings_merged.set(self.findings_merged.get() + 1);
            let order = new.standing().cmp(&old.standing());
            if order.is_le() {
                new.route = route();
            }
            // of two routes that are as good, the shorter one stands
            if order.is_lt() || (order.is_eq() && new.route.len() < old.route.len()) {
                std::mem::swap(old, &mut new);
            }
            old.join(&new);
        }
    }

    /// The hops of the derivation of a fact in a package variable.
    fn delivery(&self, step: &GlobalStep<'_, W>, id: u32) -> Route {
        let kinds = step.chains[id as usize].row.mask();
        let mut out = Vec::new();
        for (i, (owner, row)) in step.parts(id).into_iter().enumerate() {
            if i > 0 {
                out.extend(self.link_hop(owner, row));
            }
            let proof = row
                .groups
                .iter()
                .find(|x| x.mask & kinds != 0)
                .map_or(DerivId::NONE, |x| x.proof);
            out.extend(self.route_at(owner, proof, 0).iter().cloned());
        }
        out
    }

    /// The hop from a write of a package variable to the function whose row
    /// reads it.
    fn link_hop(&self, func: u32, row: &Row<W>) -> Option<std::rc::Rc<Hop>> {
        let Port::Global(variable) = row.in_port else {
            return None;
        };
        let name = self
            .prog
            .symbols
            .get(variable as usize)
            .map_or("", |s| s.as_str());
        let text = format!("global {name}: written in the hops above, read in the hops below");
        Some(self.hop_pool.borrow_mut().one(Hop::new(
            HopKind::Link,
            self.fname(func),
            func,
            0,
            text,
        )))
    }

    /// The route of a concrete sink: the hops before the frame (the global
    /// chain), then, for each frame on the way, the hops from its input port
    /// to the member, the call hop into the callee, and, at the end, the sink
    /// row. A route never ends in a call hop: the last hop is the sink row.
    fn hit_route_parts(
        &self,
        (seed, seeds, step): (&Seed, &Seeds<'_, W>, &GlobalStep<'_, W>),
        parent: u32,
        entry: &SinkMemberEntry<W>,
        bit: u32,
        states: &[WayStep<W>],
    ) -> Route {
        let top = &seeds.tops[seed.top as usize];
        let mut route = Route::new();
        if seed.chain != DIRECT {
            let known = seeds.delivery.borrow().get(&seed.chain).cloned();
            let hops = known.unwrap_or_else(|| {
                let new = std::rc::Rc::new(self.delivery(step, seed.chain));
                seeds
                    .delivery
                    .borrow_mut()
                    .insert(seed.chain, std::rc::Rc::clone(&new));
                new
            });
            route.extend(hops.iter().cloned());
            route.extend(self.link_hop(top.owner, top.row));
        }
        // the transitions from the seed to the sink, in route order: the
        // first is the member that hit the sink, then the members of the
        // states above its frame
        let mut trans: Vec<(u32, &SinkMemberEntry<W>)> =
            vec![(states[parent as usize].func, entry)];
        let mut at = Some(parent);
        while let Some(id) = at {
            let st = &states[id as usize];
            at = st.parent;
            if let Some(m) = &st.member {
                // the member lives in the frame of the parent state
                let pf = st.parent.map_or(top.owner, |p| states[p as usize].func);
                trans.push((pf, m));
            }
        }
        trans.reverse();
        let mut depth = 0u32;
        for (func, m) in trans {
            let mp = m
                .groups
                .iter()
                .find(|x| x.mask & (1 << bit) != 0)
                .map_or(DerivId::NONE, |x| x.proof);
            route.extend(self.route_at(func, mp, depth).iter().cloned());
            let member = (m.member.address(), func, depth);
            route.push(
                self.hop_pool
                    .borrow_mut()
                    .member(member, || self.member_hop(&m.member, func, depth)),
            );
            depth += matches!(*m.member, SinkMember::Call { .. }) as u32;
        }
        route.shrink_to_fit();
        route
    }

    /// The hop of a frame member in function `func`: the sink, or the call
    /// that leads to the next frame.
    fn member_hop(&self, member: &SinkMember, func: u32, depth: u32) -> Hop {
        match member {
            SinkMember::Local { rule, site, .. } => {
                let (text, fi, step, site) = match self.prog.step_of_gid(*site) {
                    // a field (property) sink: the STORE step is the hop
                    Some((f, step)) => {
                        let field = self.cat.sinks[*rule as usize].field.as_ref();
                        let spec = field.map(|f| f.spec.clone()).unwrap_or_default();
                        (format!("store {spec}"), f, Some(step), None)
                    }
                    None => {
                        let name = crate::like::row_name(
                            self.prog,
                            &self.cat.sinks[*rule as usize].callee,
                            *site,
                        );
                        let (f, site) = self.prog.site_of_gid(*site);
                        (format!("model sink {name}"), f, None, Some(site))
                    }
                };
                let mut h = Hop::new(HopKind::Model, self.fname(fi), fi, depth, text);
                (h.step, h.site) = (step, site);
                h.rule = Some(("sink".into(), *rule));
                h
            }
            SinkMember::Call {
                site,
                callee,
                input,
                key,
            } => {
                let (fi, si) = self.prog.site_of_gid(*site);
                let caller = &self.prog.funcs[fi as usize];
                let line = caller.flow.sites[si as usize].line;
                let name = self.prog.callee_name(self.prog.callee_from_id(*callee));
                let inp = input.map_or("start".to_string(), |p| port_token(self.prog, &p));
                let path = path_token(self.prog, &key.1);
                let text = format!(
                    "call {name} (site {si}, line {line}) row {inp} -> SinkClass({}) at {path}{}",
                    key.2,
                    self.place_text(func, fi, si, *callee)
                );
                let mut h = Hop::new(HopKind::Call, &caller.name, fi, depth, text);
                h.site = Some(si);
                h.callee = Some(*callee);
                h.input = inp.into();
                h.output = format!("SinkClass({})", key.2).into();
                h.path = path.into();
                h
            }
        }
    }

    /// The route of a derivation in function `owner`: each hop that the proof
    /// used, in order, with each call opened into the derivation inside the
    /// callee.
    pub fn route(&self, owner: u32, id: DerivId) -> Vec<Hop> {
        let mut out = Vec::new();
        self.walk(id, owner, &mut out, 0);
        out
    }

    /// The route of a derivation at a depth inside the frame walk.
    fn route_at(&self, owner: u32, id: DerivId, depth: u32) -> std::rc::Rc<Route> {
        let part = (owner, id, depth);
        let known = self.hop_pool.borrow().part(&part);
        known.unwrap_or_else(|| {
            let mut hops = Vec::new();
            self.walk(id, owner, &mut hops, depth);
            self.hop_pool.borrow_mut().keep_part(part, hops)
        })
    }

    pub(super) fn fname(&self, f: u32) -> &str {
        &self.prog.funcs[f as usize].name
    }

    fn walk(&self, id: DerivId, cur: u32, out: &mut Vec<Hop>, depth: u32) {
        let mut items = Vec::new();
        let mut at = id;
        while !at.is_none() {
            items.push(at);
            at = self.arena.get(at).prev;
        }
        items.reverse();
        self.walk_items(&items, cur, out, depth);
    }

    /// Hops of a derivation, oldest first. The last call that starts inside the
    /// callee (a source in the callee, a function value that it returns) has
    /// the derivation of the callee row as its past: the call hop comes
    /// first, then those hops one level deeper.
    ///
    /// A limit cut (`How::Cut`) replaced the paths of the row it cut, so the
    /// steps of its proof were made for one input path that the row no longer
    /// names. The cut sits in the chain where it happened: its proof hops
    /// (the steps of the arrival the limit cut) come before it, the hops
    /// that the cut row feeds come after — the order the checker needs,
    /// because the proof's last hop gives the node the cut anchors and the
    /// consumers take it. The checker takes the path as unknown from the
    /// cut on.
    fn walk_items(&self, items: &[DerivId], cur: u32, out: &mut Vec<Hop>, depth: u32) {
        let free = items
            .iter()
            .rposition(|d| matches!(self.arena.get(*d).how, How::Call { input: None, .. }));
        if let Some(k) = free {
            let How::Call { callee, .. } = self.arena.get(items[k]).how else {
                unreachable!()
            };
            self.emit(items[k], cur, out, depth);
            if depth < 64 {
                let inner = match self.prog.callee_from_id(callee) {
                    Callee::Func(g) => g,
                    Callee::Extern(_) => cur,
                };
                self.walk_items(&items[..k], inner, out, depth + 1);
            }
            self.walk_items(&items[k + 1..], cur, out, depth);
            return;
        }
        for d in items {
            self.emit(*d, cur, out, depth);
        }
    }

    /// The content of a step, as the routes show it.
    fn step_content(&self, c: Option<&crate::proto::Content>) -> String {
        match c.map(crate::ir::content_of) {
            Some(c) => match c.kind() {
                ContentKind::Field => self.prog.field_name(c.payload()),
                ContentKind::MapValueAt | ContentKind::Part => content_disp(self.prog, &c),
                _ => format!("{c:?}"),
            },
            None => "?".into(),
        }
    }

    /// The hop of a write that goes back over a step.
    fn write_back_hop(&self, func: u32, step: u32, depth: u32) -> Hop {
        let f = &self.prog.funcs[func as usize];
        let st = &f.flow.steps[step as usize];
        let (from, to, line) = (st.from, st.to, f.flow.nodes[st.from as usize].line);
        let place = self.step_content(st.content.as_ref());
        let text = match st.op() {
            crate::proto::Op::Store => {
                format!("write into the object n{from} that n{to} holds at {place} (line {line})")
            }
            crate::proto::Op::Copy => {
                format!("write into the object n{from} through its copy n{to} (line {line})")
            }
            _ => format!("write back into {place} of n{from} from n{to} (line {line})"),
        };
        let mut h = Hop::new(HopKind::WriteBack, &f.name, func, depth, text);
        h.step = Some(step);
        h
    }

    /// The hops of a write that goes back to the object that holds the place.
    fn emit_write(&self, how: &How, out: &mut Vec<Hop>, depth: u32) {
        match how {
            How::Held { func, load, store } => {
                out.extend([*load, *store].map(|step| self.write_back_hop(*func, step, depth)));
            }
            How::WriteBack { func, step } => out.push(self.write_back_hop(*func, *step, depth)),
            How::Kept {
                site,
                callee,
                from,
                input,
                output,
                path,
            } => {
                let (fi, si) = self.prog.site_of_gid(*site);
                let f = &self.prog.funcs[fi as usize];
                let recv = f.flow.sites[si as usize].has_receiver as u32;
                let what = match from {
                    Port::Receiver => "argument 0".to_string(),
                    Port::Param(i) => format!("argument {}", i + recv),
                    p => port_token(self.prog, p),
                };
                let mut h = Hop::new(
                    HopKind::WriteBack,
                    &f.name,
                    fi,
                    depth,
                    format!(
                        "write into {what}{} of the call of {} (line {}), which keeps it at {}{}",
                        if input.is_itself() {
                            String::new()
                        } else {
                            format!(".{}", path_token(self.prog, input))
                        },
                        self.prog.callee_name(self.prog.callee_from_id(*callee)),
                        f.flow.sites[si as usize].line,
                        port_token(self.prog, output),
                        if path.is_itself() {
                            String::new()
                        } else {
                            format!(".{}", path_token(self.prog, path))
                        },
                    ),
                );
                h.site = Some(si);
                h.callee = Some(*callee);
                h.input = port_token(self.prog, from).into();
                if !input.is_itself() {
                    h.input = format!("{} {}", h.input, path_token(self.prog, input)).into();
                }
                h.output = port_token(self.prog, output).into();
                h.path = path_token(self.prog, path).into();
                out.push(h);
            }
            How::Captured { func, site, path } => {
                let p = path_token(self.prog, path);
                let mut h = Hop::new(
                    HopKind::WriteBack,
                    self.fname(*func),
                    *func,
                    depth,
                    format!("write into the captured variable {p} of the function value"),
                );
                h.site = Some(*site);
                h.path = p.into();
                out.push(h);
            }
            _ => {}
        }
    }

    fn emit(&self, d: DerivId, cur: u32, out: &mut Vec<Hop>, depth: u32) {
        let field = |c| self.step_content(c);
        {
            let d = self.arena.get(d);
            match &d.how {
                How::Seed(p) => {
                    let mut h = Hop::new(
                        HopKind::Seed,
                        self.fname(cur),
                        cur,
                        depth,
                        format!("start at {}", port_token(self.prog, p)),
                    );
                    h.input = port_token(self.prog, p).into();
                    out.push(h);
                }
                How::Step { func, step } => {
                    let f = &self.prog.funcs[*func as usize];
                    let st = &f.flow.steps[*step as usize];
                    let line = f.flow.nodes[st.to as usize].line;
                    let what = match st.op() {
                        crate::proto::Op::Copy => "copy".to_string(),
                        crate::proto::Op::Load => format!("load {}", field(st.content.as_ref())),
                        crate::proto::Op::Store => format!("store {}", field(st.content.as_ref())),
                        crate::proto::Op::Derive => format!("derive {:?}", st.how()),
                    };
                    let mut h = Hop::new(
                        HopKind::Step,
                        &f.name,
                        *func,
                        depth,
                        format!("{what} n{} -> n{} (line {line})", st.from, st.to),
                    );
                    h.step = Some(*step);
                    out.push(h);
                }
                How::Held { .. }
                | How::WriteBack { .. }
                | How::Kept { .. }
                | How::Captured { .. } => {
                    self.emit_write(&d.how, out, depth);
                }
                How::Call {
                    site,
                    callee,
                    input,
                    output,
                    path,
                    via,
                } => {
                    let (fi, si) = self.prog.site_of_gid(*site);
                    let caller = &self.prog.funcs[fi as usize];
                    let line = caller.flow.sites[si as usize].line;
                    let name = self.prog.callee_name(self.prog.callee_from_id(*callee));
                    let inp = input.map_or("start".to_string(), |p| port_token(self.prog, &p));
                    let mut h = Hop::new(
                        HopKind::Call,
                        &caller.name,
                        fi,
                        depth,
                        format!(
                            "call {name} (site {si}, line {line}) row {inp} -> {}{}",
                            port_token(self.prog, output),
                            self.place_text(cur, fi, si, *callee)
                        ),
                    );
                    h.site = Some(si);
                    h.callee = Some(*callee);
                    h.input = inp.into();
                    h.output = port_token(self.prog, output).into();
                    // the path the value is under inside the callee: the
                    // callee row reads it at this path under its input port
                    h.path = path_token(self.prog, path).into();
                    out.push(h);
                    if depth < 64 && !via.is_none() {
                        let inner = match self.prog.callee_from_id(*callee) {
                            Callee::Func(g) => g,
                            Callee::Extern(_) => fi,
                        };
                        self.walk(*via, inner, out, depth + 1);
                    }
                }
                How::Field { rule, func, step } => {
                    // a field (property) row: the LOAD/STORE step of the
                    // property is the hop. A summary row has no step, so a
                    // field summary derivation never exists.
                    let (what, idx, text) = match rule {
                        Rule::Source(i) => {
                            let f = &self.cat.sources[*i as usize].field;
                            let spec = f.as_ref().map(|f| f.spec.clone()).unwrap_or_default();
                            ("source", *i, format!("load {spec}"))
                        }
                        Rule::Sink(i) => {
                            let f = &self.cat.sinks[*i as usize].field;
                            let spec = f.as_ref().map(|f| f.spec.clone()).unwrap_or_default();
                            ("sink", *i, format!("store {spec}"))
                        }
                        Rule::Summary(_) => ("summary", 0, "field summary".to_string()),
                    };
                    let mut h = Hop::new(HopKind::Model, self.fname(*func), *func, depth, text);
                    h.step = Some(*step);
                    h.rule = Some((what.into(), idx));
                    out.push(h);
                }
                How::Model { rule, site } => {
                    let (fi, si) = self.prog.site_of_gid(*site);
                    let (what, name, idx) = match rule {
                        Rule::Source(i) => ("source", &self.cat.sources[*i as usize].callee, *i),
                        Rule::Sink(i) => ("sink", &self.cat.sinks[*i as usize].callee, *i),
                        Rule::Summary(i) => {
                            ("summary", &self.cat.summaries[*i as usize].callee, *i)
                        }
                    };
                    let name = crate::like::row_name(self.prog, name, *site);
                    let mut h = Hop::new(
                        HopKind::Model,
                        self.fname(fi),
                        fi,
                        depth,
                        format!("model {what} {name}"),
                    );
                    h.site = Some(si);
                    h.rule = Some((what.into(), idx));
                    out.push(h);
                }
                How::Endpoint {
                    rule,
                    func,
                    param,
                    part,
                } => {
                    let mut h = Hop::new(
                        HopKind::Model,
                        self.fname(*func),
                        *func,
                        depth,
                        format!("endpoint parameter {param}"),
                    );
                    h.rule = Some(("endpoint".into(), *rule));
                    h.arg_res = Some((*param, *part));
                    out.push(h);
                }
                How::Cut {
                    func,
                    port,
                    kind,
                    pair,
                } => {
                    // The arm names in the text: the row limit cut names
                    // the pair it ran over when the stamp carries one.
                    let what = match kind {
                        CutKind::PathLength => "path limit cut".to_string(),
                        CutKind::RowLimit => match pair {
                            Some((i, o)) => format!(
                                "row limit cut at {} (pair {} -> {})",
                                port_token(self.prog, port),
                                port_token(self.prog, i),
                                port_token(self.prog, o)
                            ),
                            None => format!("row limit cut at {}", port_token(self.prog, port)),
                        },
                        CutKind::NodeLimit => {
                            format!("node limit cut at {}", port_token(self.prog, port))
                        }
                        CutKind::RoundLimit => {
                            format!("round limit cut at {}", port_token(self.prog, port))
                        }
                        CutKind::WorkLimit => {
                            format!("work limit cut at {}", port_token(self.prog, port))
                        }
                    };
                    let mut h = Hop::new(HopKind::Cut, self.fname(*func), *func, depth, what);
                    h.cut = Some(*kind);
                    h.cut_pair = pair.map(Box::new);
                    // the node the derivation continues from: the checker
                    // anchors the value there
                    h.input = port_token(self.prog, port).into();
                    out.push(h);
                }
                How::Dynamic {
                    func,
                    site,
                    port,
                    cap,
                } => {
                    let mut h = Hop::new(
                        HopKind::Dynamic,
                        self.fname(*func),
                        *func,
                        depth,
                        match cap {
                            Some(c) => {
                                let p = path_token(self.prog, c);
                                if *site != 0 {
                                    format!("capture load {p} of the function value (site {site})")
                                } else {
                                    format!("capture load {p} of the function value")
                                }
                            }
                            None => match port {
                                Some(p) => format!(
                                    "call of a function value (site {site}): data at {}",
                                    port_token(self.prog, p)
                                ),
                                None => format!("call of a function value (site {site})"),
                            },
                        },
                    );
                    h.site = Some(*site);
                    if let Some(c) = cap {
                        // the full load path: the checker takes it off the
                        // access path content by content
                        h.input = path_token(self.prog, c).into();
                    }
                    h.output = port
                        .map_or(String::new(), |p| port_token(self.prog, &p))
                        .into();
                    out.push(h);
                }
                How::DefaultOut {
                    callee,
                    arg,
                    target,
                } => {
                    let name = self.prog.callee_name(self.prog.callee_from_id(*callee));
                    let mut h = Hop::new(
                        HopKind::Default,
                        self.fname(cur),
                        cur,
                        depth,
                        format!(
                            "leaf_out: {name} argument {arg} is written into the argument at position {target}"
                        ),
                    );
                    h.callee = Some(*callee);
                    h.arg_res = Some((*arg, *target));
                    out.push(h);
                }
                How::Default { callee, i, j } => {
                    let name = self.prog.callee_name(self.prog.callee_from_id(*callee));
                    let mut h = Hop::new(
                        HopKind::Default,
                        self.fname(cur),
                        cur,
                        depth,
                        format!("assumed: {name} argument {i} reaches result {j}"),
                    );
                    h.callee = Some(*callee);
                    h.arg_res = Some((*i, *j));
                    out.push(h);
                }
                How::Remote { site, callee, i, j } => {
                    // a Default hop that carries both `callee` and `site`
                    // (as Call hops do) and whose text starts with
                    // "remote: ": a checker joins (function, site) to the
                    // Flow IR Site and sees `remote = true`.
                    let name = self.prog.callee_name(self.prog.callee_from_id(*callee));
                    let mut h = Hop::new(
                        HopKind::Default,
                        self.fname(cur),
                        cur,
                        depth,
                        format!("remote: the result of {name} comes from another service"),
                    );
                    h.site = Some(*site);
                    h.callee = Some(*callee);
                    h.arg_res = Some((*i, *j));
                    out.push(h);
                }
            }
        }
    }
}

// ---- the stable route form ----
//
// The route of a finding must not carry run-local table indexes: a hop
// names its function by the repo-qualified iid the loader keys, and the
// access paths name fields and map keys by name, not by index. These
// renderers replace the Debug forms (`f3`, `{k113}`, `Src(0@41)`,
// `Global(5)`) wherever a hop reaches the findings file. The checker
// (check.rs) parses exactly these forms back.

/// Percent-encode the characters the path grammar uses. A path is a list of
/// contents joined with `.`; a content token is `f<field>`, `{k<key>}`,
/// `{k$<global>}`, `[]`, `{}`, `{key}`, `^`, `cap<k>` or `?`, and the whole
/// path ends in `.*` when something below is unknown. So a field name or a
/// map key that is rendered inside a token carries `%` `.` `{` `}` `[` `]`
/// `*` `$` as `%XX` (uppercase hex), and every other character is literal.
/// Decoding strips the structural prefix (`f`, `{k`, `{k$`) and the suffix
/// (`}` or the end of the dot-run), then percent-decodes the name. A field
/// with an owner renders as `Type.name` (its dot encoded), so two fields of
/// the same name under two types stay apart.
pub fn escape_name(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '%' | '.' | '{' | '}' | '[' | ']' | '*' | '$' => {
                let mut buf = [0u8; 4];
                for b in c.encode_utf8(&mut buf).as_bytes() {
                    out.push_str(&format!("%{b:02X}"));
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// The rendered name of a field: `Type.name` when the field has an owner
/// type, else the bare name; `field<i>` when the table has no such field.
fn field_render(prog: &Program, i: u32) -> String {
    match prog.fields.get(i as usize) {
        Some(f) if f.owner != 0 => {
            let t = prog
                .types
                .get(f.owner as usize)
                .cloned()
                .unwrap_or_default();
            format!("{t}.{}", f.name)
        }
        Some(f) => f.name.clone(),
        None => format!("field{i}"),
    }
}

/// One content as a path token, by name (the inverse lives in check.rs).
pub fn content_token(prog: &Program, c: &Content) -> String {
    match c.kind() {
        ContentKind::Field => format!("f{}", escape_name(&field_render(prog, c.payload()))),
        ContentKind::Element => "[]".into(),
        ContentKind::MapValue => "{}".into(),
        // A named part renders as a map key did (`{"name"}` was a map value
        // at a constant key before it was its own kind): the stable finding
        // keys and the hop renders of the findings on record stay the same,
        // and the checker parses the token back.
        ContentKind::MapValueAt | ContentKind::Part => {
            let k = c.payload();
            if k & crate::ir::GLOBAL_KEY != 0 {
                let s = k & !crate::ir::GLOBAL_KEY;
                let name = prog
                    .symbols
                    .get(s as usize)
                    .map(|s| s.as_str())
                    .unwrap_or("?");
                format!("{{k${}}}", escape_name(name))
            } else {
                let text = prog
                    .consts
                    .get(k as usize)
                    .map(|s| s.as_str())
                    .unwrap_or("?");
                format!("{{k{}}}", escape_name(text))
            }
        }
        ContentKind::MapKey => "{key}".into(),
        ContentKind::Deref => "^".into(),
        ContentKind::Capture => prog.captures.token(prog, *c, escape_name),
        ContentKind::Unknown => "?".into(),
    }
}

/// One access path as the checker parses it: the contents dot-joined, `*`
/// when something below the path is unknown, `e` for the empty path.
pub fn path_token(prog: &Program, p: &Path) -> String {
    let mut out = String::new();
    let mut first = true;
    for c in p.items() {
        if !first {
            out.push('.');
        }
        out.push_str(&content_token(prog, c));
        first = false;
    }
    if p.rest() {
        if !first {
            out.push('.');
        }
        out.push('*');
    } else if first {
        out.push('e');
    }
    out
}

/// The stable reference of a site or step gid: the function name and the
/// function-local index, marked by kind. Replaces the raw gid in the
/// `Src(rule@gid)` and `Endpoint(rule@gid.param)` port forms.
fn site_ref(prog: &Program, gid: u32) -> String {
    match prog.step_of_gid(gid) {
        Some((f, s)) => format!("{}#step{}", prog.funcs[f as usize].name, s),
        None => {
            let (f, s) = prog.site_of_gid(gid);
            format!("{}#site{}", prog.funcs[f as usize].name, s)
        }
    }
}

/// A port as the checker reads it: the function-local forms are the Debug
/// forms (they name no table outside the function); a global names its
/// symbol, a source or endpoint names the function that holds its site.
pub fn port_token(prog: &Program, p: &Port) -> String {
    match p {
        Port::Global(s) => {
            let name = prog.symbols.get(*s as usize).cloned().unwrap_or_default();
            format!("Global({name})")
        }
        Port::Src(r, gid) => format!("Src({r}@{})", site_ref(prog, *gid)),
        Port::Endpoint(r, g, param) => {
            let fname = prog
                .funcs
                .get(*g as usize)
                .map(|f| f.name.as_str())
                .unwrap_or("?");
            format!("Endpoint({r}@{fname}.{param})")
        }
        Port::Fn(base, path, conts) => {
            let mut out = match base {
                Base::Param(i) => format!("Param({i})"),
                Base::Receiver => "Receiver".into(),
            };
            if !path.is_itself() {
                out.push('.');
                out.push_str(&path_token(prog, path));
                out.push_str(".Call");
            }
            for c in conts.iter().flatten() {
                match c {
                    Cont::Parameter(k) => out.push_str(&format!(".Parameter({k})")),
                    Cont::ReturnValue => out.push_str(".ReturnValue"),
                    Cont::ResultAt(j) => out.push_str(&format!(".ReturnValue[{j}]")),
                }
            }
            out
        }
        other => format!("{other:?}"),
    }
}

/// A content path in prose (hop texts): names, no escaping — the texts are
/// read by people, not parsed back.
fn content_disp(prog: &Program, c: &Content) -> String {
    match c.kind() {
        ContentKind::Field => format!("f{}", field_render(prog, c.payload())),
        // a named part renders as a map key did: the hop texts of the
        // findings on record stay the same (see `content_token`)
        ContentKind::MapValueAt | ContentKind::Part => {
            let k = c.payload();
            if k & crate::ir::GLOBAL_KEY != 0 {
                let s = k & !crate::ir::GLOBAL_KEY;
                format!(
                    "{{k${}}}",
                    prog.symbols.get(s as usize).cloned().unwrap_or_default()
                )
            } else {
                format!(
                    "{{k{}}}",
                    prog.consts.get(k as usize).cloned().unwrap_or_default()
                )
            }
        }
        ContentKind::Capture => prog.captures.token(prog, *c, str::to_string),
        _ => content_token(prog, c),
    }
}

/// One alternative route of a finding: a record that shares the stable key
/// of the finding but was reached by another route. Nothing of it is lost:
/// its own route, guesses and marks stand here.
#[derive(Clone, Debug)]
pub struct FindingAlt {
    pub tier: u8,
    pub guesses: Vec<Guess>,
    pub guess_sets: Vec<Vec<Guess>>,
    pub guess_sets_truncated: bool,
    pub reached_from_entry: bool,
    pub plain: bool,
    pub value_types: Vec<String>,
    pub position_ok: bool,
    pub origin_fixed: bool,
    pub unreachable_call: bool,
    pub remote_result: bool,
    pub callback_result: bool,
    pub widened_only: bool,
    /// Internal: the route comes from a route that passes the class.
    pub route_passes: bool,
    /// The cheapest route of this record would not pass the class while a
    /// dearer route passes.
    pub behind_typed: bool,
    pub route: Route,
}

/// The rank under which a route competes to be the primary of a finding: first
/// what keeps it out of the views, then the lowest tier, then not widened, then
/// fewest guesses, then the stable order of the route's own stable form — so the
/// choice does not depend on the order the records were made.
fn route_rank(f: &Finding) -> ((bool, bool, bool), u8, bool, usize, String) {
    let form: String = f
        .route
        .iter()
        .map(|h| {
            format!(
                "{}|{}|{}|{}|{}|{}|{}",
                h.kind as u8,
                h.func,
                h.step.map_or(String::new(), |s| s.to_string()),
                h.site.map_or(String::new(), |s| s.to_string()),
                h.text,
                h.input,
                h.output,
            )
        })
        .collect::<Vec<_>>()
        .join("\u{1}");
    let (is_cut, (is_dead, is_foreign, cost)) = f.standing();
    (
        (is_cut, is_dead, is_foreign),
        f.tier,
        f.widened_only,
        cost,
        form,
    )
}

/// Merge the records that share a stable finding key. The solver dedups by
/// run-local numbers (the source and sink site gids, the rule indexes); two
/// records with the same textual key survive when their sites differ but
/// name the same file, line and function. The stable key says one finding:
/// (source, sink, arg, class). The record keeps every route — the best one
/// as the primary, the others as `alternatives` — and the marks of all the
/// records join.
pub fn merge_by_stable_key(prog: &Program, cat: &Catalog, fs: Vec<Finding>) -> Vec<Finding> {
    if fs.len() < 2 {
        return fs;
    }
    let keys: Vec<String> = fs.iter().map(|f| stable_key_of(prog, cat, f)).collect();
    let mut by_key: BTreeMap<&str, Vec<usize>> = BTreeMap::new();
    for (i, k) in keys.iter().enumerate() {
        by_key.entry(k.as_str()).or_default().push(i);
    }
    let mut out: Vec<Option<Finding>> = fs.into_iter().map(Some).collect();
    for members in by_key.values() {
        if members.len() < 2 {
            continue;
        }
        let mut ranked: Vec<&usize> = members.iter().collect();
        // the input order of the records is load-order dependent; the rank
        // breaks every tie with a stable form
        ranked.sort_by_cached_key(|&i| route_rank(out[*i].as_ref().unwrap()));
        let rep = *ranked[0];
        let mut alternatives = Vec::new();
        let mut first = out[rep].take().unwrap();
        for &m in ranked.iter().skip(1) {
            let mut f = out[*m].take().unwrap();
            first.join(&f);
            alternatives.push(FindingAlt {
                tier: f.tier,
                guesses: std::mem::take(&mut f.guesses),
                guess_sets: std::mem::take(&mut f.guess_sets),
                guess_sets_truncated: f.guess_sets_truncated,
                reached_from_entry: f.reached_from_entry,
                plain: f.plain,
                value_types: std::mem::take(&mut f.value_types),
                position_ok: f.position_ok,
                origin_fixed: f.origin_fixed,
                unreachable_call: f.unreachable_call,
                remote_result: f.remote_result,
                callback_result: f.callback_result,
                widened_only: f.widened_only,
                route_passes: f.route_passes,
                behind_typed: f.behind_typed,
                route: std::mem::take(&mut f.route),
            });
        }
        first.alternatives = alternatives;
        out[rep] = Some(first);
    }
    out.into_iter().flatten().collect()
}

/// The run-stable key of a finding record: the same 12 fields the writer
/// puts into the `key` of a finding, computed from the solver record.
pub fn stable_key_of(prog: &Program, cat: &Catalog, f: &Finding) -> String {
    let endpoint = cat.sources[f.source_rule as usize].endpoint.is_some();
    let (sfile, sline, sfn) = if endpoint {
        let g = &prog.funcs[f.source_site as usize];
        (g.file.clone(), g.line, g.name.clone())
    } else {
        site_pos(prog, f.source_site)
    };
    let (kfile, kline, kfn) = site_pos(prog, f.sink_site);
    let repo = prog
        .repo_name(prog.funcs[f.owner as usize].repo)
        .to_string();
    let sink_rule = match &cat.sinks[f.sink_rule as usize].field {
        Some(fl) => fl.spec.clone(),
        None => crate::like::row_name(prog, &cat.sinks[f.sink_rule as usize].callee, f.sink_site)
            .to_string(),
    };
    format!(
        "{repo}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}|{}",
        cat.sources[f.source_rule as usize].label(),
        sfile,
        sline,
        sfn,
        f.source_param,
        sink_rule,
        f.sink_class,
        kfile,
        kline,
        kfn,
        f.sink_arg
    )
}

/// The position of a site or step gid: (file, line, function name).
pub fn site_pos(prog: &Program, gid: u32) -> (String, u32, String) {
    // a step gid: the position of a field (property) source or sink is
    // the LOAD/STORE step's own line, with the node's line as the fallback
    if let Some((fi, si)) = prog.step_of_gid(gid) {
        let f = &prog.funcs[fi as usize];
        let st = &f.flow.steps[si as usize];
        let at = |n: u32| f.flow.nodes.get(n as usize).map_or(0, |x| x.line);
        let line = if st.line != 0 {
            st.line
        } else {
            at(st.to).max(at(st.from))
        };
        return (f.file.clone(), line, f.name.clone());
    }
    let (fi, si) = prog.site_of_gid(gid);
    let f = &prog.funcs[fi as usize];
    (
        f.file.clone(),
        f.flow.sites[si as usize].line,
        f.name.clone(),
    )
}

/// The names under which catalog rows apply to a call of the method `name`
/// at the call site `gsite`: its own name, and, when no row names it, the
/// interface methods that a row can be written on. These are the interface
/// method that the call site names (an interface call), and the methods of
/// the interfaces that the receiver type of the method satisfies (the type and
/// its pointer type count as one). A row on the concrete method wins over a
/// row on an interface. A call without a known target can have the rows of a
/// function with the same types (see `like`).
pub fn row_names(prog: &Program, cat: &Catalog, gsite: u32, name: &str) -> Vec<String> {
    let mut names = vec![name.to_string()];
    let (fi, si) = prog.site_of_gid(gsite);
    let site = &prog.funcs[fi as usize].sites[si as usize];
    if let Some(like) = &site.like {
        if site
            .candidates
            .iter()
            .any(|c| prog.callee_name(c.callee) == name)
        {
            names.push(like.clone());
        }
    }
    if cat.names_callee(name) {
        return names;
    }
    // A row written on an interface method applies only where the call
    // dispatches through that interface: the site the frontend marked as an
    // interface call. A static call on a concrete type that merely
    // implements the interface takes no interface row — a row on
    // `(expvar.Var).String` must not fire for
    // `(github.com/google/uuid.UUID).String` just because the type
    // satisfies the interface; the concrete call takes its body or the
    // bodyless default.
    if let Some(m) = prog.interface_method(gsite) {
        let known_code = || {
            site.candidates.iter().any(|c| {
                matches!(c.callee, Callee::Func(g) if prog.funcs[g as usize].has_body())
                    && prog.callee_name(c.callee) == name
            })
        };
        if m != name && !(cat.own_code_first(m) && known_code()) {
            names.push(m.to_string());
        }
    }
    names
}
