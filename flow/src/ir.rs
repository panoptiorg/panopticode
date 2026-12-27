//! The program the solver reads: Flow IR functions with their call targets,
//! and a builder for graphs made by hand.

use crate::algebra::{Content, Path};
use crate::proto::{
    self, BodyState, DeriveHow, Dispatch, NodeKind, Op, Outcome, SiteKind, TypeClass,
};

pub use crate::proto::{
    DeriveHow as How, Dispatch as Disp, NodeKind as Kind, Outcome as Out, TypeClass as Class,
};

/// Who is called at a site.
#[derive(Copy, Clone, Eq, PartialEq, Debug)]
pub enum Callee {
    /// A function of the program (its Flow IR may say `BODY_NONE`).
    Func(u32),
    /// A function outside the program, known by name only.
    Extern(u32),
}

/// One candidate of a call site, with the receiver type that it needs.
#[derive(Clone, Debug)]
pub struct Candidate {
    pub callee: Callee,
    /// Index into the type table of the receiver this target accepts; 0 = any.
    pub recv_type: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SiteInfo {
    pub candidates: Vec<Candidate>,
    /// For an interface call: the name of the interface method as written at
    /// the call. A catalog row on the interface method applies to each
    /// candidate that has no body.
    pub interface_method: Option<String>,
    /// The manifest states the site closed (FACT_CLOSED_DISPATCH): the
    /// targets name every callee the call can reach. A closed site with no
    /// target reaches no function; the loader gives it no extern fallback.
    pub closed: bool,
    /// A closed interface site whose static callee carries catalog rows:
    /// the loader added the static callee as a row-only candidate (rows
    /// apply at the site; no body is entered, no typed default runs).
    pub row_only: bool,
    /// A closed site whose targets the frontend named all empty: the call
    /// cannot run. A catalog row on its static callee still applies, and a
    /// finding on it carries the `unreachable_call` mark.
    pub unreachable: bool,
    /// The steps of the function say everything that the call does, so its
    /// callee gets no default flow. The rows of the catalog for a source or a
    /// sink at the callee still count.
    pub stated: bool,
    /// The manifest states the site remote (FACT_REMOTE_SITES): the call
    /// goes to another service through a generated client, and its results
    /// come from the remote server. The typed default leaf at such a site
    /// guesses `RemoteResult`, not `Leaf`, and any catalog row on the
    /// callee wins without a guess.
    pub remote: bool,
    /// The renderings of a sink argument at this site (sink rows with
    /// `via`): a call of the argument's own method that the loader added
    /// to the function, and the result node that the sink reads.
    pub renders: Vec<Render>,
    /// The name of one more function whose rows count for this call (see `like`).
    pub like: Option<String>,
    /// For a call of a function value that a library made: the name that a rule
    /// can have for it, for example `ofetch.$Fetch`. When no rule has this name,
    /// it is a call of a value like any other.
    pub value_name: Option<String>,
}

/// A rendering of a sink argument: the sink rows of `method` and `result`
/// on argument `arg` of the site read `node`, the result of an added call
/// of the method of the argument's concrete type (`site`, a site index of
/// the same function).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Render {
    pub arg: u32,
    pub method: String,
    pub result: u32,
    pub site: u32,
    pub node: u32,
}

/// One entry of a function that outside callers use: the transport kind and
/// the parameters (not counting the receiver) that carry outside data.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct EndpointInfo {
    pub kind: String,
    pub contract: String,
    pub params: Vec<u32>,
    /// Parts of the entered parameters that can only hold one of a set of
    /// constants or the zero value: a source row whose path starts with the
    /// part's path gets the `closed_set` mark. Absent when the frontend
    /// states no closed parts.
    pub closed: Vec<ParamPart>,
    /// The parameters that hold the request in parts of them: the messages of a
    /// gRPC stream, the body and the headers of an HTTP request. Every other
    /// parameter is the request.
    pub requests: Vec<ParamPart>,
    /// The part of a parameter that gets the answer: the messages that the
    /// function sends through a stream. `None`: the first result.
    pub answer: Option<ParamPart>,
}

impl EndpointInfo {
    /// The parts of this parameter that are the request: their paths from its
    /// value. The empty path is the whole parameter.
    pub fn requests_in(&self, param: u32) -> Vec<&[Content]> {
        let parts = self.requests.iter().filter(|r| r.param == param);
        let mut paths: Vec<&[Content]> = parts.map(|r| &r.path[..]).collect();
        if paths.is_empty() {
            paths.push(&[]);
        }
        paths
    }

    /// Does the frontend say where the answer is? gRPC has one answer. A handler of another kind that gives it to a
    /// library has an answer without a place.
    pub fn says_answer(&self) -> bool {
        let is_unknown = self.answer.as_ref().is_some_and(|a| !a.placed);
        !is_unknown || crate::contract::kind(&self.contract).is_none()
    }

    /// Does this entry say where the parts of its request are on the wire?
    pub fn is_placed(&self) -> bool {
        self.requests.iter().any(|r| r.placed)
    }

    /// Where the values of a source rule with the path `rule` begin at this parameter.
    pub fn starts(&self, param: u32, rule: &Path) -> Vec<Start> {
        let path = |items: &[Content], rest: bool| Path::from_items(items, rest).0;
        if !self.is_placed() {
            let below = |request: &[Content]| [request, rule.items()].concat();
            let requests = self.requests_in(param).into_iter();
            return requests
                .map(|request| Start {
                    input: Path::EMPTY,
                    at: path(&below(request), rule.rest()),
                })
                .collect();
        }
        // the path of the rule begins at the parameter, as the paths of the parts do
        let wanted = rule.items();
        let mut out: Vec<Start> = Vec::new();
        for request in self.requests_in(param) {
            let same = request.iter().zip(wanted).all(|(a, b)| a.matches(*b));
            let at = match request.len() > wanted.len() {
                _ if !same => continue,
                true => path(request, false),
                false => *rule,
            };
            if out.iter().all(|s| s.at != at) {
                out.push(Start { input: at, at });
            }
        }
        // a part inside of another part has its own entry only for its name
        let all = out.clone();
        let inside = |a: &Path, b: &Path| a != b && a.items().starts_with(b.items());
        out.retain(|s| !all.iter().any(|other| inside(&s.at, &other.at)));
        if out.is_empty() {
            // a rule for a part that the facts do not name
            out.push(Start {
                input: *rule,
                at: *rule,
            });
        }
        out
    }
}

/// A part of one endpoint parameter: the path from the parameter value
/// (field, element and deref steps). A closed part is a leaf.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ParamPart {
    pub param: u32,
    pub path: Vec<Content>,
    /// The facts say where this part of the request is on the wire. Then the path of a finding begins at the
    /// parameter, and not at the part: it says which part the value is from.
    pub placed: bool,
    /// Only for an answer: the part is in the first result, and `param` says nothing.
    pub in_result: bool,
}

/// Where the values of a source rule begin at a parameter of an entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Start {
    /// The path of the input, for the reader of a finding
    pub input: Path,
    /// The place of the values, from the parameter on
    pub at: Path,
}

/// A field of a type, as the frontends name it.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct FieldInfo {
    /// Index into the type table of the type that owns the field; 0 = none.
    pub owner: u32,
    pub name: String,
    /// The identity on a service boundary (`pb:<number>`, `json:<key>`); may be empty.
    pub wire: String,
    /// The facts have the field with more than one identity: two types have the
    /// same name.
    pub many_wires: bool,
    /// The value can lead back to an object that has the field.
    pub loops: bool,
}

#[derive(Clone, Debug)]
pub struct Func {
    pub name: String,
    /// The file of the function, as the frontend writes it; empty when unknown.
    pub file: String,
    /// The line of the declaration; 0 when unknown.
    pub line: u32,
    /// The entries of this function; a catalog rule on the kind makes a
    /// parameter a source.
    pub endpoints: Vec<EndpointInfo>,
    /// The id that the frontend uses for this function (FuncRef nodes name it).
    pub iid: String,
    /// The repository this function was loaded from: an index into
    /// `Program::repos`. 0 = the hand-made (or single, unnamed) repo.
    pub repo: u32,
    pub flow: proto::FlowFunction,
    /// The nodes that are variables: the value can be another one at another
    /// time, though the steps only copy it. See `variables::fold_single_writes`.
    pub variables: std::collections::BTreeSet<u32>,
    /// The frontend states when the steps and the calls run (`flow.blocks`,
    /// `Site::step`).
    pub ordered: bool,
    /// Number of declared parameters. Captured variables follow them.
    pub ndecl: u32,
    /// Number of captured variables.
    pub ncap: u32,
    pub sites: Vec<SiteInfo>,
    pub language: Language,
    /// The code of an installed library (`Language.library_folders`).
    pub is_library: bool,
}

/// What the language of a function allows, as its frontend states it.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Language {
    /// A call can give more or fewer arguments than the function declares.
    pub free_arguments: bool,
    /// Two types with the same parts are the same type.
    pub types_by_shape: bool,
    /// A value whose type is an interface with a name is an object, never a
    /// text.
    pub named_interface_is_object: bool,
}

impl Func {
    pub fn has_body(&self) -> bool {
        self.flow.body() == BodyState::BodyAnalysed
    }

    /// The concrete type that each node holds, when the frontend knows it, or
    /// when each copy into it agrees; else 0.
    pub fn concrete_types(&self) -> Vec<u32> {
        let of_interface = |n: &proto::Node| n.type_class() == TypeClass::TypeInterface;
        let mut concrete: Vec<u32> = self
            .flow
            .nodes
            .iter()
            .map(|n| if of_interface(n) { 0 } else { n.r#type })
            .collect();
        loop {
            let mut changed = false;
            let mut seen: std::collections::BTreeMap<u32, Option<u32>> = Default::default();
            for st in &self.flow.steps {
                if st.op() != Op::Copy || !of_interface(&self.flow.nodes[st.to as usize]) {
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
                return concrete;
            }
        }
    }

    /// The functions that a call can reach. `concrete`: the types of the
    /// nodes; an interface call on a receiver of a known type reaches the
    /// functions for this type.
    pub fn candidates_for(&self, si: u32, concrete: &[u32]) -> Vec<Candidate> {
        let site = &self.flow.sites[si as usize];
        let all = &self.sites[si as usize].candidates;
        if site.dispatch() != Dispatch::Interface || all.len() < 2 {
            return all.clone();
        }
        let recv = site.args.first().map_or(0, |a| concrete[*a as usize]);
        if recv == 0 {
            return all.clone();
        }
        let kept: Vec<Candidate> = all
            .iter()
            .filter(|c| c.recv_type == 0 || c.recv_type == recv)
            .cloned()
            .collect();
        if kept.is_empty() {
            all.clone()
        } else {
            kept
        }
    }
}

/// The top bit of the 28 bits of a map key: the key is a global variable.
pub const GLOBAL_KEY: u32 = 1 << 27;

#[derive(Clone, Debug, Default)]
pub struct Program {
    pub funcs: Vec<Func>,
    pub externs: Vec<String>,
    pub types: Vec<String>,
    pub fields: Vec<FieldInfo>,
    pub consts: Vec<String>,
    pub symbols: Vec<String>,
    /// The repositories of the run, in load order; repo 0 is the empty
    /// name (a hand-made program, or a single Flow IR dir that names no
    /// repo). A function names its repo by index; the loader interns one
    /// entry per `--flow-ir` dir.
    pub repos: Vec<String>,
    /// Functions that the loader found twice with equal content and kept once.
    pub duplicate_functions: u32,
    /// The captured variables that `variables::fold_single_writes` replaced
    /// by their values.
    pub folded_variables: u64,
    /// The run knows which places passed a check (`Limits::checked_places`):
    /// a finding can have marks that no step of its route gives.
    pub checked_places: bool,
    /// The places of the captured variables (`captures::number`).
    pub captures: crate::captures::Captures,
    /// The functions that the starts hold (`start_lists::add`).
    pub start_lists: crate::start_lists::StartLists,
    /// The names of the methods of each interface type.
    pub iface_methods: std::collections::BTreeMap<u32, std::collections::BTreeSet<String>>,
    /// What the printing functions of the catalog show (`prints::drop_hidden`).
    pub printers: Option<Vec<crate::algebra::Printer>>,
    /// What `one_body::join_copies` did.
    pub joined: crate::one_body::Joined,
    /// Guard records that sit on a step whose op is not Copy. The engine
    /// reads guards on copies only; elsewhere a guard would silently do
    /// nothing, so the loader counts them and reports the first sites.
    pub guards_on_non_copy: u64,
    /// Packages whose manifest does not name FACT_DECL_TYPES: their steps
    /// carry no `decl_types`, so a field (property) row can never match.
    /// Diagnostic only.
    pub packages_without_decl_types: u64,
    /// Where the guards on non-copy steps sit: (function iid, step index),
    /// the first 20.
    pub guards_on_non_copy_sites: Vec<(String, u32)>,
    /// The concrete receiver type of a method, by the symbol of the method
    /// (an index into `types`, without pointer star).
    receiver_types: std::collections::BTreeMap<String, u32>,
    /// For each concrete type (an index into `types`): the interfaces, declared
    /// out of the analysed scope, that it satisfies, by their full names.
    implements: std::collections::BTreeMap<u32, std::collections::BTreeSet<String>>,
    /// Some package states FACT_TEXT_FREE_TYPES: the frontends that state
    /// declared types also say which of them can hold no text. The indices
    /// are into `types` (the program's table, remapped by the loader).
    pub has_text_free_types: bool,
    /// The text-free types of the run: a value of one of these types can
    /// hold no text (a uuid, a decimal, a parsed date). Empty when the
    /// fact is absent: then no type is text-free and the engine marks
    /// nothing.
    pub text_free_types: std::collections::BTreeSet<u32>,
    /// The language of the functions that the program declares from now on.
    pub language: Language,
    /// The index of each name in `symbols`.
    symbol_ids: std::collections::HashMap<String, u32>,
    /// The functions in the order of their iids, computed in `seal()`.
    by_iid: Vec<u32>,
    /// First global site id of each function.
    site_base: Vec<u32>,
    /// First global STEP id of each function, computed in `seal()`: the
    /// ids continue after the site ids. A field (property) row names a
    /// LOAD/STORE step, not a call site; its port and finding positions
    /// carry the step id, and `step_of_gid` tells the two apart.
    step_base: Vec<u32>,
    /// The number of global site ids: a gid below it is a call site, at or
    /// above it a step.
    step_total: u32,
}

/// Is this the name of a method of a service (`package.Service/Method`)? A
/// frontend gives such a name to the call of a client. The name of a function
/// has a dot after its last slash.
pub fn is_service_method(name: &str) -> bool {
    let word = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
    name.rsplit_once('/').is_some_and(|(service, method)| {
        word(method) && service.contains('.') && service.split('.').all(word)
    })
}

impl Program {
    pub fn new() -> Program {
        Program {
            types: vec![String::new()],
            consts: vec![String::new()],
            repos: vec![String::new()],
            ..Default::default()
        }
    }

    /// Intern the name of a repository; its index names the repo in the
    /// program (a function's `repo`, a finding's repo id).
    pub fn repo_id(&mut self, name: &str) -> u32 {
        if let Some(i) = self.repos.iter().position(|n| n == name) {
            return i as u32;
        }
        self.repos.push(name.to_string());
        (self.repos.len() - 1) as u32
    }

    /// The name of the repo with index `i`; "" when the index names none.
    pub fn repo_name(&self, i: u32) -> &str {
        self.repos.get(i as usize).map(|s| s.as_str()).unwrap_or("")
    }

    /// All functions, also those that come later, have this language.
    pub fn set_language(&mut self, language: Language) {
        self.language = language;
        self.funcs.iter_mut().for_each(|f| f.language = language);
    }

    /// Reserve a function id, so that calls can name it before its body exists.
    pub fn declare(&mut self, name: &str) -> u32 {
        self.funcs.push(Func {
            name: name.to_string(),
            iid: self.funcs.len().to_string(),
            file: String::new(),
            line: 0,
            endpoints: Vec::new(),
            repo: 0,
            flow: proto::FlowFunction {
                body: BodyState::BodyNone as i32,
                ..Default::default()
            },
            variables: Default::default(),
            ordered: false,
            ndecl: 0,
            ncap: 0,
            sites: Vec::new(),
            language: self.language,
            is_library: false,
        });
        (self.funcs.len() - 1) as u32
    }

    pub fn extern_callee(&mut self, name: &str) -> Callee {
        if let Some(i) = self.externs.iter().position(|n| n == name) {
            return Callee::Extern(i as u32);
        }
        self.externs.push(name.to_string());
        Callee::Extern((self.externs.len() - 1) as u32)
    }

    /// A field by name alone: the first field of that name that has no
    /// owner, or a new one. Hand-made programs name fields this way.
    pub fn field(&mut self, name: &str) -> Content {
        if let Some(i) = self
            .fields
            .iter()
            .position(|f| f.owner == 0 && f.name == name && f.wire.is_empty())
        {
            return Content::field(i as u32);
        }
        self.fields.push(FieldInfo {
            owner: 0,
            name: name.to_string(),
            wire: String::new(),
            many_wires: false,
            loops: false,
        });
        Content::field((self.fields.len() - 1) as u32)
    }

    /// The field of an owner type: one value for one (owner, name).
    pub fn field_def(&mut self, owner: &str, name: &str, wire: &str) -> Content {
        let owner = self.type_id(owner);
        if let Some(i) = self
            .fields
            .iter()
            .position(|f| f.owner == owner && f.name == name)
        {
            self.fields[i].many_wires |= self.fields[i].wire != wire;
            if self.fields[i].wire.is_empty() {
                self.fields[i].wire = wire.to_string();
            }
            return Content::field(i as u32);
        }
        self.fields.push(FieldInfo {
            owner,
            name: name.to_string(),
            wire: wire.to_string(),
            many_wires: false,
            loops: false,
        });
        Content::field((self.fields.len() - 1) as u32)
    }

    /// The field that a catalog item names. `name`: the only field of that
    /// name (an error when several owners have one); `owner#name`: that
    /// field of that type; `@wire`: the only field with that wire identity.
    /// A field that no code in the program has is a new field: it matches
    /// nothing, and the catalog stays valid for programs that lack it.
    pub fn resolve_field(&mut self, spec: &str) -> Result<Content, String> {
        if let Some(w) = spec.strip_prefix('@') {
            let hits: Vec<usize> = (0..self.fields.len())
                .filter(|&i| self.fields[i].wire == w)
                .collect();
            return match hits.len() {
                0 => Ok(self.field_def("", &format!("@{w}"), w)),
                1 => Ok(Content::field(hits[0] as u32)),
                _ => Err(format!(
                    "wire {w} names several fields: {}",
                    self.describe_fields(&hits)
                )),
            };
        }
        if let Some((owner, name)) = spec.rsplit_once('#') {
            let known = self.type_of_field(owner, name);
            return Ok(known.unwrap_or_else(|| self.field_def(owner, name, "")));
        }
        let hits: Vec<usize> = (0..self.fields.len())
            .filter(|&i| self.fields[i].name == spec)
            .collect();
        match hits.len() {
            0 => Ok(self.field(spec)),
            1 => Ok(Content::field(hits[0] as u32)),
            _ => Err(format!(
                "field {spec} is ambiguous, write owner#{spec}: {}",
                self.describe_fields(&hits)
            )),
        }
    }

    /// The field of the type, or the field of an instance of this generic type:
    /// `Box#Value` for `Box[int]`. One field stands for all instances (see
    /// `one_body::join_fields`).
    fn type_of_field(&self, owner: &str, name: &str) -> Option<Content> {
        let of = |is: &dyn Fn(&str) -> bool| {
            let mut fields = self.fields.iter();
            fields.position(|f| f.name == name && is(&self.types[f.owner as usize]))
        };
        let instance = |t: &str| t.strip_prefix(owner).is_some_and(|a| a.starts_with('['));
        let found = of(&|t| t == owner).or_else(|| of(&instance));
        found.map(|i| Content::field(i as u32))
    }

    fn describe_fields(&self, hits: &[usize]) -> String {
        hits.iter()
            .take(6)
            .map(|&i| {
                format!(
                    "{}#{}",
                    self.types[self.fields[i].owner as usize], self.fields[i].name
                )
            })
            .collect::<Vec<_>>()
            .join(", ")
    }

    pub fn constant(&mut self, text: &str) -> u32 {
        if let Some(i) = self.consts.iter().position(|n| n == text) {
            return i as u32;
        }
        self.consts.push(text.to_string());
        (self.consts.len() - 1) as u32
    }

    /// Record the concrete receiver type of the method `symbol`.
    pub fn set_receiver_type(&mut self, symbol: &str, ty: u32) {
        self.receiver_types.insert(symbol.to_string(), ty);
    }

    /// The concrete receiver type of the method `symbol`, when a frontend named one.
    pub fn receiver_type(&self, symbol: &str) -> Option<u32> {
        self.receiver_types.get(symbol).copied()
    }

    /// Record that the concrete type `ty` satisfies the interface `iface`.
    pub fn add_implements(&mut self, ty: u32, iface: &str) {
        self.implements
            .entry(ty)
            .or_default()
            .insert(iface.to_string());
    }

    /// The interfaces that the concrete type `ty` satisfies.
    pub fn interfaces_of(&self, ty: u32) -> impl Iterator<Item = &str> {
        self.implements
            .get(&ty)
            .into_iter()
            .flat_map(|s| s.iter().map(|x| x.as_str()))
    }

    /// The map key that a global variable stands for. A key of a constant is
    /// its index in `consts`; a key of a global has the top bit of the
    /// payload set, so the two kinds of key never meet, and one global is one
    /// key in each package.
    pub fn global_key(&self, symbol: &str) -> Option<u32> {
        Some(GLOBAL_KEY | self.symbol_id(symbol)?)
    }

    pub fn symbol(&mut self, name: &str) -> u32 {
        if let Some(i) = self.symbol_id(name) {
            return i;
        }
        let i = self.symbols.len() as u32;
        self.symbols.push(name.to_string());
        self.symbol_ids.insert(name.to_string(), i);
        i
    }

    /// The index of a symbol that the program has.
    pub fn symbol_id(&self, name: &str) -> Option<u32> {
        self.symbol_ids.get(name).copied()
    }

    pub fn type_id(&mut self, name: &str) -> u32 {
        if let Some(i) = self.types.iter().position(|n| n == name) {
            return i as u32;
        }
        self.types.push(name.to_string());
        (self.types.len() - 1) as u32
    }

    /// The interface method that the call site (a global site id) names, when
    /// the call is an interface call.
    pub fn interface_method(&self, gid: u32) -> Option<&str> {
        let (f, s) = self.site_of_gid(gid);
        self.funcs[f as usize].sites[s as usize]
            .interface_method
            .as_deref()
    }

    pub fn callee_name(&self, c: Callee) -> &str {
        match c {
            Callee::Func(i) => &self.funcs[i as usize].name,
            Callee::Extern(i) => &self.externs[i as usize],
        }
    }

    /// A callee id in one number space: functions first, then externs.
    pub fn callee_id(&self, c: Callee) -> u32 {
        match c {
            Callee::Func(i) => i,
            Callee::Extern(i) => self.funcs.len() as u32 + i,
        }
    }

    pub fn callee_from_id(&self, id: u32) -> Callee {
        if (id as usize) < self.funcs.len() {
            Callee::Func(id)
        } else {
            Callee::Extern(id - self.funcs.len() as u32)
        }
    }

    /// The function with this iid; of several, the first one. The program
    /// must be sealed.
    pub fn func_by_iid(&self, iid: &str) -> Option<u32> {
        debug_assert_eq!(
            self.by_iid.len(),
            self.funcs.len(),
            "the program is not sealed"
        );
        let name = |f: &u32| self.funcs[*f as usize].iid.as_str();
        let at = self.by_iid.partition_point(|f| name(f) < iid);
        self.by_iid.get(at).copied().filter(|f| name(f) == iid)
    }

    pub fn field_by_name(&self, name: &str) -> Option<Content> {
        self.fields
            .iter()
            .position(|f| f.name == name)
            .map(|i| Content::field(i as u32))
    }

    /// The name of a field for a report: `Type.name` or the bare name.
    pub fn field_name(&self, i: u32) -> String {
        match self.fields.get(i as usize) {
            Some(f) if f.owner != 0 => format!("{}.{}", self.types[f.owner as usize], f.name),
            Some(f) => f.name.clone(),
            None => format!("field{i}"),
        }
    }

    pub fn const_by_text(&self, text: &str) -> Option<u32> {
        self.consts.iter().position(|n| n == text).map(|i| i as u32)
    }

    /// Fix the global site numbering. Call after the last function is defined.
    pub fn seal(&mut self) {
        let mut base = Vec::with_capacity(self.funcs.len());
        let mut next = 0u32;
        for f in &self.funcs {
            base.push(next);
            next += f.flow.sites.len() as u32;
        }
        self.site_base = base;
        // the step ids continue after the site ids
        self.step_total = next;
        let mut sbase = Vec::with_capacity(self.funcs.len());
        let mut snext = next;
        for f in &self.funcs {
            sbase.push(snext);
            snext += f.flow.steps.len() as u32;
        }
        self.step_base = sbase;
        let mut by_iid: Vec<u32> = (0..self.funcs.len() as u32).collect();
        by_iid.sort_by(|a, b| {
            self.funcs[*a as usize]
                .iid
                .cmp(&self.funcs[*b as usize].iid)
        });
        self.by_iid = by_iid;
    }

    pub fn site_gid(&self, func: u32, site: u32) -> u32 {
        self.site_base[func as usize] + site
    }

    /// The global id of a step of a function: a field (property) row's port
    /// and finding position carry it.
    pub fn step_gid(&self, func: u32, step: u32) -> u32 {
        self.step_base[func as usize] + step
    }

    /// The (function, step) of a gid at or above the site count, or `None`
    /// for a call-site gid.
    pub fn step_of_gid(&self, gid: u32) -> Option<(u32, u32)> {
        if gid < self.step_total {
            return None;
        }
        let f = match self.step_base.binary_search(&gid) {
            Ok(mut i) => {
                // a function without steps shares its base with the next one
                while i + 1 < self.step_base.len() && self.step_base[i + 1] == gid {
                    i += 1;
                }
                i
            }
            Err(i) => i - 1,
        };
        Some((f as u32, gid - self.step_base[f]))
    }

    pub fn site_of_gid(&self, gid: u32) -> (u32, u32) {
        let f = match self.site_base.binary_search(&gid) {
            Ok(mut i) => {
                // a function without sites shares its base with the next one
                while i + 1 < self.site_base.len() && self.site_base[i + 1] == gid {
                    i += 1;
                }
                i
            }
            Err(i) => i - 1,
        };
        (f as u32, gid - self.site_base[f])
    }
}

/// The content of a Flow IR step, in the algebra.
pub fn content_of(c: &proto::Content) -> Content {
    use proto::content::C;
    match c.c.as_ref() {
        Some(C::Field(i)) => Content::field(*i),
        Some(C::Element(_)) => Content::element(),
        Some(C::MapValue(_)) => Content::map_value(),
        Some(C::MapValueAt(k)) => Content::map_value_at(*k),
        Some(C::MapKey(_)) => Content::map_key(),
        Some(C::Deref(_)) => Content::deref(),
        Some(C::Unknown(_)) => Content::unknown(),
        Some(C::Capture(k)) => Content::capture(*k),
        None => Content::unknown(),
    }
}

pub fn proto_content(c: Content) -> proto::Content {
    use crate::algebra::ContentKind as K;
    use proto::content::C;
    let v = match c.kind() {
        K::Field => C::Field(c.payload()),
        K::Element => C::Element(true),
        K::MapValue => C::MapValue(true),
        K::MapValueAt => C::MapValueAt(c.payload()),
        K::MapKey => C::MapKey(true),
        K::Deref => C::Deref(true),
        K::Capture => C::Capture(c.payload()),
        // a named part is internal to the engine (the catalog parser makes it);
        // the frontends never emit one, and no fact carries one
        K::Part => C::Unknown(true),
        K::Unknown => C::Unknown(true),
    };
    proto::Content { c: Some(v) }
}

pub type NodeId = u32;

/// Builds one function of a hand-made program.
pub struct FuncBuilder {
    id: u32,
    name: String,
    flow: proto::FlowFunction,
    sites: Vec<SiteInfo>,
    ndecl: u32,
    ncap: u32,
    endpoints: Vec<EndpointInfo>,
    /// The steps and the calls stand in the order in which they run (see
    /// `Func::ordered`).
    pub ordered: bool,
}

impl FuncBuilder {
    pub fn new(id: u32, name: &str) -> FuncBuilder {
        FuncBuilder {
            id,
            name: name.to_string(),
            flow: proto::FlowFunction {
                body: BodyState::BodyAnalysed as i32,
                ..Default::default()
            },
            sites: Vec::new(),
            ndecl: 0,
            ncap: 0,
            endpoints: Vec::new(),
            ordered: false,
        }
    }

    /// Outside callers enter this function of transport `kind`; `params`
    /// carry outside data.
    pub fn endpoint(&mut self, kind: &str, params: &[u32]) {
        self.endpoints.push(EndpointInfo {
            kind: kind.to_string(),
            contract: String::new(),
            params: params.to_vec(),
            closed: Vec::new(),
            requests: Vec::new(),
            answer: None,
        });
    }

    /// The entry added last has its request in this part of the parameter.
    pub fn request_part(&mut self, param: u32, path: &[Content]) {
        let path = path.to_vec();
        let entry = self.endpoints.last_mut().expect("an entry");
        entry.requests.push(ParamPart {
            param,
            path,
            placed: false,
            in_result: false,
        });
    }

    /// The same, and the facts say where the part is on the wire.
    pub fn placed_part(&mut self, param: u32, path: &[Content]) {
        self.request_part(param, path);
        let entry = self.endpoints.last_mut().expect("an entry");
        entry.requests.last_mut().expect("a part").placed = true;
    }

    /// The entry added last writes its answer into this part of the parameter.
    pub fn answer_part(&mut self, param: u32, path: &[Content]) {
        let path = path.to_vec();
        let entry = self.endpoints.last_mut().expect("an entry");
        entry.answer = Some(ParamPart {
            param,
            path,
            placed: false,
            in_result: false,
        });
    }

    /// The same entry with closed parts: `(param, path)` pairs, the path
    /// from the parameter value. A source rule whose output path starts
    /// with a closed part's path stamps the value `closed_set`.
    pub fn endpoint_with_closed(
        &mut self,
        kind: &str,
        params: &[u32],
        closed: &[(u32, &[Content])],
    ) {
        self.endpoints.push(EndpointInfo {
            kind: kind.to_string(),
            contract: String::new(),
            params: params.to_vec(),
            closed: closed
                .iter()
                .map(|(p, path)| ParamPart {
                    param: *p,
                    path: path.to_vec(),
                    placed: false,
                    in_result: false,
                })
                .collect(),
            requests: Vec::new(),
            answer: None,
        });
    }

    fn node(&mut self, kind: NodeKind, index: u32, class: TypeClass) -> NodeId {
        self.flow.nodes.push(proto::Node {
            kind: kind as i32,
            index,
            type_class: class as i32,
            ..Default::default()
        });
        (self.flow.nodes.len() - 1) as NodeId
    }

    pub fn param(&mut self, i: u32, class: TypeClass) -> NodeId {
        self.ndecl = self.ndecl.max(i + 1);
        self.node(NodeKind::NodeParam, i, class)
    }

    /// A captured variable: parameter `ndecl + k` of the function.
    pub fn capture_param(&mut self, ndecl: u32, k: u32, class: TypeClass) -> NodeId {
        self.ndecl = self.ndecl.max(ndecl);
        self.ncap = self.ncap.max(k + 1);
        self.node(NodeKind::NodeParam, ndecl + k, class)
    }

    pub fn declared(&mut self, ndecl: u32) {
        self.ndecl = self.ndecl.max(ndecl);
    }

    pub fn receiver(&mut self, class: TypeClass) -> NodeId {
        self.node(NodeKind::NodeReceiver, 0, class)
    }

    pub fn ret(&mut self, j: u32, class: TypeClass) -> NodeId {
        self.node(NodeKind::NodeReturn, j, class)
    }

    pub fn local(&mut self, class: TypeClass) -> NodeId {
        self.node(NodeKind::NodeLocal, 0, class)
    }

    pub fn constant(&mut self, prog: &mut Program, text: &str, class: TypeClass) -> NodeId {
        let t = prog.constant(text);
        let n = self.node(NodeKind::NodeConst, 0, class);
        self.flow.nodes[n as usize].const_text = t;
        n
    }

    pub fn global(&mut self, prog: &mut Program, symbol: &str, class: TypeClass) -> NodeId {
        prog.symbol(symbol);
        let n = self.node(NodeKind::NodeGlobal, 0, class);
        self.flow.nodes[n as usize].symbol = symbol.to_string();
        n
    }

    pub fn func_ref(&mut self, target: u32) -> NodeId {
        let n = self.node(NodeKind::NodeFuncRef, 0, TypeClass::TypeFunction);
        self.flow.nodes[n as usize].func = target.to_string();
        n
    }

    pub fn typed(&mut self, n: NodeId, type_index: u32) -> NodeId {
        self.flow.nodes[n as usize].r#type = type_index;
        n
    }

    pub fn line(&mut self, n: NodeId, line: u32) -> NodeId {
        self.flow.nodes[n as usize].line = line;
        n
    }

    fn step(&mut self, from: NodeId, to: NodeId, op: Op) -> &mut proto::Step {
        self.flow.steps.push(proto::Step {
            from,
            to,
            op: op as i32,
            ..Default::default()
        });
        self.flow.steps.last_mut().unwrap()
    }

    pub fn copy(&mut self, from: NodeId, to: NodeId) {
        self.step(from, to, Op::Copy);
    }

    pub fn copy_clearing(&mut self, from: NodeId, to: NodeId, c: Content) {
        self.step(from, to, Op::Copy).clear = Some(proto_content(c));
    }

    pub fn copy_guarded(
        &mut self,
        from: NodeId,
        to: NodeId,
        site: u32,
        result: u32,
        outcome: Outcome,
        arg: u32,
    ) {
        self.step(from, to, Op::Copy).guard = Some(proto::Guard {
            site,
            result,
            outcome: outcome as i32,
            arg,
            test: 0,
        });
    }

    /// A copy guarded by a constant test: `test_node` is the bool node of
    /// the test, `consts` the CONST nodes of the membership test. The
    /// guard's `test` is the 1-based index of the ConstTest record this
    /// call pushes into `FlowFunction.tests`; `site` and `arg` stay 0 —
    /// they are not used when `test` is set.
    pub fn copy_test_guarded(
        &mut self,
        from: NodeId,
        to: NodeId,
        test_node: NodeId,
        _test_result: u32,
        outcome: Outcome,
        negated: bool,
        consts: &[NodeId],
    ) {
        self.step(from, to, Op::Copy).guard = Some(proto::Guard {
            site: 0,
            result: 0,
            outcome: outcome as i32,
            arg: 0,
            test: 0,
        });
        let g = self.flow.steps.last_mut().unwrap().guard.as_mut().unwrap();
        let t = self.flow.tests.len() as u32 + 1;
        g.test = t;
        self.flow.tests.push(proto::ConstTest {
            result: test_node,
            value: from,
            consts: consts.to_vec(),
            negated,
            kind: proto::ConstTestKind::ConstTestEquals as i32,
            subject: 0,
        });
    }

    /// The same guard with the test kind the caller names: MAP_KEYS for a
    /// map-membership test, EQUALS otherwise.
    pub fn copy_test_kind_guarded(
        &mut self,
        from: NodeId,
        to: NodeId,
        test_node: NodeId,
        outcome: Outcome,
        negated: bool,
        kind: proto::ConstTestKind,
        consts: &[NodeId],
    ) {
        self.copy_test_guarded(from, to, test_node, 0, outcome, negated, consts);
        let t = self.flow.tests.last_mut().unwrap();
        t.kind = kind as i32;
    }

    pub fn load(&mut self, from: NodeId, c: Content, to: NodeId) {
        self.step(from, to, Op::Load).content = Some(proto_content(c));
    }

    pub fn store(&mut self, from: NodeId, c: Content, to: NodeId) {
        self.step(from, to, Op::Store).content = Some(proto_content(c));
    }

    pub fn derive(&mut self, from: NodeId, to: NodeId, how: DeriveHow) {
        self.step(from, to, Op::Derive).how = how as i32;
    }

    /// One part of a string concatenation: `part` is the 1-based index of
    /// this non-constant operand in the whole build, `prefix` is the
    /// constant text the build holds before this part, `exact` says no
    /// non-constant part stands before it. A part past the first with a
    /// safe URL prefix (see the solver) puts the value after the prefix —
    /// past the origin of a URL.
    pub fn concat_part(
        &mut self,
        prog: &mut Program,
        from: NodeId,
        to: NodeId,
        part: u32,
        prefix: &str,
        exact: bool,
    ) {
        let st = self.step(from, to, Op::Derive);
        st.how = DeriveHow::DeriveConcat as i32;
        st.part = part;
        st.prefix = prog.constant(prefix);
        st.prefix_exact = exact;
    }

    pub fn same(&mut self, a: NodeId, b: NodeId) {
        self.flow.same.push(proto::Same { a, b });
    }

    /// A call site. `results` gives the type class of each result component;
    /// the result nodes are created and returned.
    pub fn call(
        &mut self,
        dispatch: Dispatch,
        candidates: Vec<Candidate>,
        has_receiver: bool,
        args: &[NodeId],
        results: &[TypeClass],
    ) -> (u32, Vec<NodeId>) {
        let site = self.flow.sites.len() as u32;
        let mut res = Vec::new();
        for (j, c) in results.iter().enumerate() {
            let n = self.node(NodeKind::NodeResult, j as u32, *c);
            self.flow.nodes[n as usize].site = site;
            res.push(n);
        }
        self.flow.sites.push(proto::Site {
            cgf_site: site,
            kind: SiteKind::SiteCall as i32,
            dispatch: dispatch as i32,
            func_value: 0,
            has_receiver,
            args: args.to_vec(),
            results: res.clone(),
            line: 0,
            col: 0,
            ..Default::default()
        });
        self.sites.push(SiteInfo {
            candidates,
            interface_method: None,
            closed: false,
            row_only: false,
            unreachable: false,
            stated: false,
            remote: false,
            renders: Vec::new(),
            like: None,
            value_name: None,
        });
        (site, res)
    }

    /// A call of the function value held by `value`.
    pub fn call_value(
        &mut self,
        value: NodeId,
        args: &[NodeId],
        results: &[TypeClass],
    ) -> (u32, Vec<NodeId>) {
        let (s, r) = self.call(Dispatch::FuncValue, Vec::new(), false, args, results);
        self.flow.sites[s as usize].func_value = value;
        (s, r)
    }

    /// Name the interface method that the call site `site` calls.
    pub fn set_interface_method(&mut self, site: u32, name: &str) {
        self.sites[site as usize].interface_method = Some(name.to_string());
    }

    /// Mark the call site `site` closed: its targets are every function
    /// the call can reach, so an empty target list reaches no function.
    pub fn site_closed(&mut self, site: u32) {
        self.flow.sites[site as usize].closed = true;
    }

    /// The steps of the function say everything that the call `site` does.
    pub fn site_stated(&mut self, site: u32) {
        let info = &mut self.sites[site as usize];
        info.stated = true;
        info.closed = true;
    }

    pub fn finish(self, prog: &mut Program) {
        let f = &mut prog.funcs[self.id as usize];
        f.name = self.name;
        f.flow = self.flow;
        f.ordered = self.ordered;
        f.sites = self.sites;
        f.ndecl = self.ndecl;
        f.ncap = self.ncap;
        f.endpoints = self.endpoints;
    }
}

pub fn static_call(callee: Callee) -> Vec<Candidate> {
    vec![Candidate {
        callee,
        recv_type: 0,
    }]
}

/// The rule of a guard by a constant test (a check against constants).
/// The test record says "the value holds one
/// of `consts`" exactly when the outcome of the guard matches the sense
/// of the test: the outcome TRUE of a plain test, or the outcome FALSE of
/// a negated one. On a copy under such a guard the value read is equal to
/// one of the constants (or one of the keys the map can hold, for
/// MAP_KEYS), so the copy passes and the value carries the `closed_set`
/// mark: the classes that list `closed_set` cut it. In the other two
/// cases the test says "the value is none of the constants" and the copy
/// passes all kinds unlabeled; an outcome other than TRUE or FALSE marks
/// nothing.
pub fn const_test_one_of(t: &proto::ConstTest, outcome: Outcome) -> bool {
    matches!(
        (outcome, t.negated),
        (Outcome::True, false) | (Outcome::False, true)
    )
}
