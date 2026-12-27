//! Reads the facts of a service and writes its API methods, its calls of other services and its messages (`methods.json`).

use super::contract;
use super::message::Part;
use anyhow::{Context, Result};
use flow::proto::{
    content::C, Endpoint, FactKind, FlowFunction, FlowPackage, MessagePart, Node, NodeKind, Op,
    Site, Step,
};
use prost::Message as _;
use rayon::prelude::*;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::Hash;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

/// What `links` and `ask` need to know about a service besides its routes.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Methods {
    /// Name of the service
    pub repo: String,
    pub entries: Vec<Entry>,
    pub clients: Vec<Call>,
    /// Name of a call -> type of its first result
    pub answer_types: BTreeMap<String, String>,
    /// Type -> field -> field number of the contract ("" for the group of a oneof)
    pub fields: BTreeMap<String, BTreeMap<String, String>>,
    /// Type -> field -> type of the field
    pub types: BTreeMap<String, BTreeMap<String, String>>,
    /// How the code of the service uses each field of a message
    #[serde(rename = "use")]
    pub used: Vec<FieldUse>,
    /// Message -> function that gets the whole message -> number of calls
    pub whole: BTreeMap<String, BTreeMap<String, u32>>,
}

/// A function where data comes in: an API method, an HTTP handler, a queue handler.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Entry {
    pub func: String,
    pub file: String,
    pub line: u32,
    /// `grpc`, `graphql`, `http`, `grpc-interceptor`, ...
    pub kind: String,
    /// Key of the contract; empty when the function has no contract
    pub contract: String,
    /// Position of each parameter with outside data, and the type of the request there: the messages of a stream
    pub params: Vec<(u32, String)>,
    /// Where the parts of the request are on the wire. Empty for gRPC, and when the frontend does not say it
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<Part>,
    /// The parameter that gets the answer. `None`: the first result is the answer, or the frontend does not say it
    #[serde(skip_serializing_if = "Option::is_none")]
    pub answer: Option<Part>,
}

/// A call of another service.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Call {
    pub callee: String,
    pub func: String,
    pub file: String,
    pub line: u32,
    /// The frontend proved that the call leaves the program
    pub remote: bool,
    /// Types of the first arguments (the context comes first)
    pub args: Vec<String>,
    /// The call sends its first argument as a message into a stream that is open
    #[serde(skip_serializing_if = "is_false")]
    pub sends: bool,
    /// Type of the messages that come back, when they come through a stream
    #[serde(skip_serializing_if = "String::is_empty")]
    pub stream: String,
    /// Name of the contract: the frontend knows it, or `links` found it by the type of the request
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The host of an HTTP request, when the code says it: `orders:8080`. `/`: the server that gave the page
    #[serde(skip_serializing_if = "String::is_empty")]
    pub host: String,
    /// The parts of the arguments that go over the wire. Empty for gRPC
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<Part>,
    /// The parts of the results that come from the other service
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub responses: Vec<Part>,
}

fn is_false(value: &bool) -> bool {
    !value
}

impl Call {
    /// The topic, when the call gets a message from it.
    pub fn received(&self) -> Option<&str> {
        let name = self.name.as_deref()?;
        let is_topic = flow::contract::kind(name) == Some("kafka");
        (is_topic && self.requests.is_empty() && !self.responses.is_empty()).then_some(name)
    }

    /// The number of the argument with the request, as a rule file counts, and its type.
    pub fn request(&self) -> Option<(u32, &str)> {
        let number = if self.sends { 0 } else { 1 };
        let ty = self.args.get(number)?;
        (!ty.ends_with(CALL_OPTION)).then(|| (number as u32 + 1, ty.trim_start_matches('*')))
    }
}

/// (message, field, reads, calls of the getter, writes, first place that writes it, first place that reads it)
pub type FieldUse = (String, String, u32, u32, u32, String, String);

/// Code that a tool wrote, and test code: what it does with a message says nothing about the service.
static GENERATED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\.pb\.|\.pb$|(^|/)pb/|mock|_test\.go$|\.gen\.go$|/generated/").unwrap()
});
static GETTER: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\(\*?(.+)\)\.Get(\w+)$").unwrap());
const CALL_OPTION: &str = "google.golang.org/grpc.CallOption";

/// Reads the facts in the folder `facts` (all `*.pb` files below it) of the service `service`.
pub fn read(service: &str, facts: &Path) -> Result<Methods> {
    let files = fact_files(facts)?;

    // A request type whose fields no code loads directly is a message too, so the messages of the whole
    // service must be known before the uses of the fields are counted.
    let messages: Vec<HashSet<String>> = files
        .par_iter()
        .map(|f| Ok(message_types(&decode(f)?)))
        .collect::<Result<_>>()?;
    let messages: HashSet<String> = messages.into_iter().flatten().collect();

    let packages: Vec<PackageFacts> = files
        .par_iter()
        .map(|f| Ok(read_package(&decode(f)?, &messages)))
        .collect::<Result<_>>()?;

    Ok(join(service, packages))
}

fn fact_files(dir: &Path) -> Result<Vec<PathBuf>> {
    let mut found = Vec::new();
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let entries = std::fs::read_dir(&folder)
            .with_context(|| format!("cannot read the facts in {}", folder.display()))?;
        for entry in entries {
            let path = entry
                .with_context(|| format!("cannot read the facts in {}", folder.display()))?
                .path();
            if path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with('.'))
            {
                continue;
            }
            if path.is_dir() {
                folders.push(path);
            } else if path.extension().is_some_and(|e| e == "pb") {
                found.push(path);
            }
        }
    }
    // by the whole path as text: the first package that states something wins
    found.sort_by(|a, b| a.as_os_str().cmp(b.as_os_str()));
    Ok(found)
}

fn decode(file: &Path) -> Result<FlowPackage> {
    let bytes = std::fs::read(file).with_context(|| format!("cannot read {}", file.display()))?;
    FlowPackage::decode(bytes.as_slice()).with_context(|| {
        format!(
            "{} is not a Flow IR file. Scan the service again",
            file.display()
        )
    })
}

fn text(table: &[String], index: u32) -> &str {
    table.get(index as usize).map_or("", String::as_str)
}

/// The message types of a package: they have a field with a field number, or a gRPC method or client call takes them.
fn message_types(p: &FlowPackage) -> HashSet<String> {
    let with_number = p
        .fields
        .iter()
        .filter(|f| !f.wire.is_empty())
        .map(|f| text(&p.types, f.owner_type));
    let mut out: HashSet<String> = with_number.map(str::to_string).collect();
    let pointee = |t: &String| t.strip_prefix('*').map(str::to_string);
    for f in &p.functions {
        let grpc = entries_of(p, f).into_iter().filter(|e| e.kind == "grpc");
        out.extend(grpc.flat_map(|e| e.params).filter_map(|(_, t)| pointee(&t)));
        for site in &f.sites {
            let is_grpc = |call: &Call| call.name.as_deref().and_then(contract::kind).is_none();
            if let Some(call) = client_call(p, f, site).filter(is_grpc) {
                out.extend(call.args.iter().filter_map(pointee));
            }
        }
    }
    out
}

fn node_type<'p>(p: &'p FlowPackage, f: &FlowFunction, node: u32) -> &'p str {
    text(&p.types, f.nodes.get(node as usize).map_or(0, |n| n.r#type))
}

fn entries_of(p: &FlowPackage, f: &FlowFunction) -> Vec<Entry> {
    if f.endpoints.is_empty() {
        return Vec::new();
    }
    let is_param = |n: &&Node| n.kind == NodeKind::NodeParam as i32;
    let params: HashMap<u32, &str> = f
        .nodes
        .iter()
        .filter(is_param)
        .map(|n| (n.index, text(&p.types, n.r#type)))
        .collect();
    let request_type = |e: &Endpoint, param: u32| {
        let messages = e.requests.iter().find(|m| m.param == param);
        let of_param = || params.get(&param).copied().unwrap_or("");
        messages.map_or_else(of_param, |m| text(&p.types, m.r#type))
    };
    f.endpoints
        .iter()
        .map(|e| Entry {
            func: text(&p.strings, f.symbol).into(),
            file: text(&p.strings, f.file).into(),
            line: f.line,
            kind: text(&p.strings, e.kind).into(),
            contract: text(&p.strings, e.contract).into(),
            params: e
                .params
                .iter()
                .map(|&i| (i, request_type(e, i).to_string()))
                .collect(),
            requests: match states_requests(p) {
                true => {
                    let placed = e.requests.iter().filter(|m| m.place != 0);
                    placed.map(|m| Part::new(p, m)).collect()
                }
                false => Vec::new(),
            },
            answer: match (states_requests(p), &e.answer) {
                (true, Some(m)) if m.place != 0 => Some(Part::new(p, m)),
                _ => None,
            },
        })
        .collect()
}

/// A function that gets a message from a topic at a call begins with the message, as a handler does.
fn readers_of(p: &FlowPackage, f: &FlowFunction) -> Vec<Entry> {
    let mut out: Vec<Entry> = Vec::new();
    for call in f.sites.iter().filter_map(|site| client_call(p, f, site)) {
        let Some(contract) = call.received() else {
            continue;
        };
        if out.iter().all(|e| e.contract != contract) {
            out.push(Entry {
                func: call.func.clone(),
                file: call.file.clone(),
                line: f.line,
                kind: "kafka".into(),
                contract: contract.to_string(),
                ..Entry::default()
            });
        }
    }
    out
}

/// Does the package say where the parts of the requests are on the wire?
fn states_requests(p: &FlowPackage) -> bool {
    let facts = p.manifest.as_ref().map_or(&[][..], |m| &m.facts);
    facts.contains(&(FactKind::FactRequests as i32))
}

/// The call at `site`, when it can be a call of another service.
fn client_call(p: &FlowPackage, f: &FlowFunction, site: &Site) -> Option<Call> {
    let callee = text(&p.strings, site.callee);
    let takes_options = || {
        site.args
            .iter()
            .any(|&a| node_type(p, f, a).ends_with(CALL_OPTION))
    };
    let leaves = site.remote
        || site.rpc != 0
        || (site.callee != 0 && (contract::of_callee(callee).is_some() || takes_options()));
    leaves.then(|| Call {
        callee: callee.into(),
        func: text(&p.strings, f.symbol).into(),
        file: text(&p.strings, f.file).into(),
        line: site.line,
        remote: site.remote,
        args: site
            .args
            .iter()
            .skip(1)
            .take(3)
            .map(|&a| node_type(p, f, a).to_string())
            .collect(),
        sends: site.sends,
        stream: text(&p.types, site.answer).into(),
        name: (site.rpc != 0).then(|| text(&p.strings, site.rpc).into()),
        host: text(&p.strings, site.host).into(),
        requests: {
            let part = |m: &MessagePart| {
                let value = site.args.get(m.param as usize)?;
                Some(Part::of_argument(p, f, *value, m))
            };
            site.request.iter().filter_map(part).collect()
        },
        responses: site.response.iter().map(|m| Part::new(p, m)).collect(),
    })
}

/// A map that keeps the order in which the keys came.
struct Ordered<K, V> {
    index: HashMap<K, usize>,
    items: Vec<(K, V)>,
}

impl<K: Clone + Eq + Hash, V: Default> Ordered<K, V> {
    fn new() -> Self {
        Ordered {
            index: HashMap::new(),
            items: Vec::new(),
        }
    }

    fn entry(&mut self, key: K) -> &mut V {
        let at = *self.index.entry(key.clone()).or_insert_with(|| {
            self.items.push((key, V::default()));
            self.items.len() - 1
        });
        &mut self.items[at].1
    }
}

#[derive(Default)]
struct Uses {
    reads: u32,
    getter_calls: u32,
    writes: u32,
    first_write: String,
    first_read: String,
}

fn keep_first(place: &mut String, other: impl FnOnce() -> String) {
    if place.is_empty() {
        *place = other();
    }
}

type Field = (String, String);
type Counts = BTreeMap<String, BTreeMap<String, u32>>;

struct PackageFacts {
    entries: Vec<Entry>,
    clients: Vec<Call>,
    /// Type -> field -> field number
    fields: BTreeMap<String, BTreeMap<String, String>>,
    /// (type, field) -> type of the value that the code loads or stores there
    value_types: HashMap<Field, String>,
    used: Ordered<Field, Uses>,
    whole: Counts,
    /// Callee -> type of its first result, for each callee with a result
    results: HashMap<String, String>,
}

fn read_package(p: &FlowPackage, messages: &HashSet<String>) -> PackageFacts {
    let mut out = PackageFacts {
        entries: Vec::new(),
        clients: Vec::new(),
        fields: BTreeMap::new(),
        value_types: HashMap::new(),
        used: Ordered::new(),
        whole: BTreeMap::new(),
        results: HashMap::new(),
    };
    for f in &p.fields {
        let owner = text(&p.types, f.owner_type);
        if f.r#type != 0 {
            let key = (owner.to_string(), f.name.clone());
            out.value_types.insert(key, text(&p.types, f.r#type).into());
        }
        let exported = |s: &str| s.chars().next().is_some_and(char::is_uppercase);
        // without a number: kept for now, it can be the group of a oneof
        if !f.wire.is_empty()
            || (exported(&f.name) && exported(owner.rsplit('.').next().unwrap_or("")))
        {
            out.fields
                .entry(owner.into())
                .or_default()
                .insert(f.name.clone(), f.wire.clone());
        }
    }
    for f in &p.functions {
        out.entries.extend(entries_of(p, f));
        out.entries.extend(readers_of(p, f));
        let own = !GENERATED.is_match(text(&p.strings, f.file));
        for step in &f.steps {
            read_step(p, f, step, own, messages, &mut out);
        }
        for site in &f.sites {
            read_site(p, f, site, own, messages, &mut out);
        }
    }
    out
}

fn read_step(
    p: &FlowPackage,
    f: &FlowFunction,
    step: &Step,
    own: bool,
    messages: &HashSet<String>,
    out: &mut PackageFacts,
) {
    let field = match step.content.as_ref().and_then(|c| c.c.as_ref()) {
        Some(C::Field(i)) => p.fields.get(*i as usize),
        _ => None,
    };
    let Some(field) = field else {
        // A copy into another type (an interface): code that sees only the interface can read the message.
        if own {
            let from = node_type(p, f, step.from).trim_start_matches('*');
            if messages.contains(from) && node_type(p, f, step.to).trim_start_matches('*') != from {
                *out.whole
                    .entry(from.into())
                    .or_default()
                    .entry("an interface".into())
                    .or_default() += 1;
            }
        }
        return;
    };
    let load = step.op == Op::Load as i32;
    if !load && step.op != Op::Store as i32 {
        return;
    }
    let owner = text(&p.types, field.owner_type);
    let key = (owner.to_string(), field.name.clone());
    if own && messages.contains(owner) {
        let line = |node: u32| f.nodes.get(node as usize).map_or(0, |n| n.line);
        let place = || {
            let line = [line(step.to), line(step.from)]
                .into_iter()
                .find(|&l| l != 0)
                .unwrap_or(f.line);
            format!("{}:{line}", text(&p.strings, f.file))
        };
        let u = out.used.entry(key.clone());
        if load {
            u.reads += 1;
            keep_first(&mut u.first_read, place);
        } else {
            u.writes += 1;
            keep_first(&mut u.first_write, place);
        }
    }
    if out
        .fields
        .get(owner)
        .is_some_and(|fields| fields.contains_key(&field.name))
    {
        let value = if load { step.to } else { step.from };
        out.value_types
            .entry(key)
            .or_insert_with(|| node_type(p, f, value).into());
    }
}

fn read_site(
    p: &FlowPackage,
    f: &FlowFunction,
    site: &Site,
    own: bool,
    messages: &HashSet<String>,
    out: &mut PackageFacts,
) {
    let callee = text(&p.strings, site.callee);
    if let Some(&first) = site.results.first() {
        if !out.results.contains_key(callee) {
            out.results
                .insert(callee.into(), node_type(p, f, first).into());
        }
    }
    if own && site.callee != 0 {
        if let Some(getter) = GETTER.captures(callee).filter(|g| messages.contains(&g[1])) {
            let u = out.used.entry((getter[1].into(), getter[2].into()));
            u.getter_calls += 1;
            keep_first(&mut u.first_read, || {
                format!("{}:{}", text(&p.strings, f.file), site.line)
            });
        }
        for &arg in &site.args {
            let message = node_type(p, f, arg).trim_start_matches('*');
            // a method of the message itself does not take the message away
            let method = callee.starts_with(&format!("(*{message})."))
                || callee.starts_with(&format!("({message})."));
            if messages.contains(message) && !method {
                *out.whole
                    .entry(message.into())
                    .or_default()
                    .entry(callee.into())
                    .or_default() += 1;
            }
        }
    }
    out.clients.extend(client_call(p, f, site));
}

/// Puts the facts of the packages together, in the order of the packages.
fn join(service: &str, packages: Vec<PackageFacts>) -> Methods {
    let mut out = Methods {
        repo: service.into(),
        ..Methods::default()
    };
    let mut fields: BTreeMap<String, BTreeMap<String, String>> = BTreeMap::new();
    let mut value_types: HashMap<Field, String> = HashMap::new();
    let mut used: Ordered<Field, Uses> = Ordered::new();
    let mut results = Vec::new();
    for p in packages {
        out.entries.extend(p.entries);
        out.clients.extend(p.clients);
        for (key, u) in p.used.items {
            let sum = used.entry(key);
            sum.reads += u.reads;
            sum.getter_calls += u.getter_calls;
            sum.writes += u.writes;
            keep_first(&mut sum.first_write, || u.first_write);
            keep_first(&mut sum.first_read, || u.first_read);
        }
        for (message, callees) in p.whole {
            for (callee, n) in callees {
                *out.whole
                    .entry(message.clone())
                    .or_default()
                    .entry(callee)
                    .or_default() += n;
            }
        }
        for (key, ty) in p.value_types {
            value_types.entry(key).or_insert(ty);
        }
        for (ty, f) in p.fields {
            fields.entry(ty).or_default().extend(f);
        }
        results.push(p.results);
    }
    let calls: HashSet<&str> = out.clients.iter().map(|c| c.callee.as_str()).collect();
    for (callee, ty) in results.into_iter().flatten() {
        if calls.contains(callee.as_str()) || contract::of_callee(&callee).is_some() {
            out.answer_types.entry(callee).or_insert(ty);
        }
    }
    out.fields = message_fields(fields);
    for ((ty, field), value) in value_types {
        if let Some(f) = out.fields.get(&ty) {
            let kept = f.contains_key(&field);
            let types = out.types.entry(ty).or_default();
            if kept {
                types.insert(field, value);
            }
        }
    }
    out.used = used
        .items
        .into_iter()
        .map(|((ty, field), u)| {
            (
                ty,
                field,
                u.reads,
                u.getter_calls,
                u.writes,
                u.first_write,
                u.first_read,
            )
        })
        .collect();
    out
}

/// Keeps a type when it is a message (a field has a number), and its fields without a number only when a wrapper
/// type of a oneof case exists.
fn message_fields(
    all: BTreeMap<String, BTreeMap<String, String>>,
) -> BTreeMap<String, BTreeMap<String, String>> {
    let numbered: HashSet<&String> = all
        .iter()
        .filter(|(_, f)| f.values().any(|w| !w.is_empty()))
        .map(|(t, _)| t)
        .collect();
    let wrapped: HashSet<String> = numbered
        .iter()
        .filter(|t| t.rsplit('.').next().unwrap_or("").contains('_'))
        .filter_map(|t| t.rsplit_once('_').map(|(message, _)| message.to_string()))
        .collect();
    let keep: HashSet<String> = numbered
        .iter()
        .map(|t| t.to_string())
        .chain(wrapped.iter().cloned())
        .collect();
    all.into_iter()
        .filter(|(t, _)| keep.contains(t))
        .map(|(t, mut fields)| {
            if !wrapped.contains(&t) {
                fields.retain(|_, wire| !wire.is_empty());
            }
            (t, fields)
        })
        .collect()
}
