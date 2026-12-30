//! Joins the services of a results folder at the calls between them.
//!
//! The join is a set of rule files below `<results>/.links`, which the next scan of a service reads:
//!
//! - `calls/<service>.toml`: each field of a request to another service is an end of routes.
//! - `outside/<service>.toml`: the same for services without results. The route ends there.
//! - `answers/<service>.toml`: which field of a request comes back in which field of the answer, or in the text of
//!   the error.
//!
//! The module `joins` does the same for HTTP, GraphQL and Kafka. All that follows here is about gRPC.
//!
//! A call belongs to a server when both have the same full name of a gRPC method. When the full name of a call or of a
//! server is not known, the name of the generated client can say it, or the type of the request: many services declare
//! their own small interface for a client. A library can hold a copy of the generated code of another service. Then the
//! path of the copy names the service.

use super::contract::{self, base, fields_of};
use super::joins::{self, Joins};
use super::methods::{Call, Methods};
use super::results::folders_with;
use super::rules::Links;
use super::tool::{make_folder, write_new};
use super::wires::fields_on;
use super::{service, LinksArgs, LINKS};
use anyhow::{Context, Result};
use flate2::read::MultiGzDecoder;
use rayon::prelude::*;
use regex::Regex;
use serde::Deserialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::LazyLock;

/// A value that was converted before the border is marked, it is not hidden: an id still crosses, a free text does not.
pub(super) const BARRIERS: &str = r#"["number", "bool", "github.com/google/uuid.UUID", "digest", "text_free", "time.Time", "content_free", "closed_set", "converted"]"#;
/// The engine reads paths of the rules up to this number of steps (fields and slice elements).
const STEPS: usize = 4;
/// Where a stream of a client has the messages that come back, as the frontend writes it.
const RECEIVED: &str = ".<google.golang.org/grpc.ClientStream#Recv>";

pub fn run(a: &LinksArgs) -> Result<i32> {
    if let (Some(name), Some(methods), Some(into)) = (&a.service, &a.methods, &a.into) {
        // the file can be the one of a version that `diff` keeps: a new scan does not write it again
        let own = read_methods(methods, "Remove it and scan again")?;
        for_service(&a.at.results, name, own, into)?;
        return Ok(0);
    }
    let done = refresh(&a.at.results)?;
    let mut text = format!("{} services in {}\n", done.services, a.at.results.display());
    for (kind, count) in Kind::ALL.iter().zip(&done.counts) {
        text += &format!(
            "{}: {} services, {} calls, {} fields\n",
            kind.what(),
            count.services,
            count.calls,
            count.fields
        );
    }
    if done.changed.is_empty() {
        text += "No service needs a new scan.\n";
    } else {
        let names: Vec<&str> = done.changed.iter().map(String::as_str).collect();
        text += &format!(
            "Scan these {} services again: {}\n",
            names.len(),
            names.join(" ")
        );
    }
    let written = std::io::stdout().write_all(text.as_bytes());
    let written = written.map_err(anyhow::Error::from);
    if !super::print::is_cut(&written) {
        written.context("cannot write the links")?;
    }
    Ok(0)
}

/// Writes the links of all services of the results folder. Gives the services whose last scan used other links: they
/// need a new scan.
pub fn update(results: &Path) -> Result<BTreeSet<String>> {
    Ok(refresh(results)?.changed)
}

/// Writes into the folder `links` the links of one version of the service `name`, whose methods are `methods`,
/// against the results of the other services. The rows name packages of the service, so the rows of another version
/// can miss calls: a change can move a package.
fn for_service(results: &Path, name: &str, methods: Methods, links: &Path) -> Result<()> {
    let mut world = World::load(results)?;
    world.replace(name, methods);
    name_the_calls(&mut world.services);
    let servers = world.servers();
    let files = Index::new(&world, &servers).links_of(name);
    for (kind, text) in Kind::ALL.iter().zip(files) {
        write_if_changed(&links.join(kind.folder()), name, &text.text)?;
    }
    Ok(())
}

/// Keeps the links that `for_service` wrote into the folder `made` as the links of the service in the folder `links`.
pub fn keep(made: &Path, links: &Path, name: &str) -> Result<()> {
    for kind in Kind::ALL {
        let file = made.join(kind.folder()).join(format!("{name}.toml"));
        let text = match std::fs::read_to_string(&file) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
        };
        write_if_changed(&links.join(kind.folder()), name, &text)?;
    }
    Ok(())
}

#[derive(Clone, Copy)]
enum Kind {
    Calls,
    Outside,
    Answers,
}

impl Kind {
    const ALL: [Kind; 3] = [Kind::Calls, Kind::Outside, Kind::Answers];

    fn folder(self) -> &'static str {
        match self {
            Kind::Calls => "calls",
            Kind::Outside => "outside",
            Kind::Answers => "answers",
        }
    }

    fn what(self) -> &'static str {
        match self {
            Kind::Calls => "calls between scanned services",
            Kind::Outside => "calls to services without results",
            Kind::Answers => "answers of other services",
        }
    }
}

/// One rule file, and what it holds.
#[derive(Default)]
pub struct RuleFile {
    pub text: String,
    pub calls: usize,
    pub fields: usize,
}

impl RuleFile {
    /// Adds blocks of rules at the end.
    pub fn add(&mut self, blocks: Vec<String>) {
        if !self.text.is_empty() && !blocks.is_empty() {
            self.text.push('\n');
        }
        self.text.push_str(&blocks.join("\n"));
    }
}

#[derive(Default)]
struct Count {
    services: usize,
    calls: usize,
    fields: usize,
}

struct Done {
    services: usize,
    /// In the order of `Kind::ALL`
    counts: [Count; 3],
    changed: BTreeSet<String>,
}

fn refresh(results: &Path) -> Result<Done> {
    let mut world = World::load(results)?;
    name_the_calls(&mut world.services);
    let servers = world.servers();
    let index = Index::new(&world, &servers);
    let links = results.join(LINKS);
    let write = |(name, _): &(String, Methods)| -> Result<([Count; 3], bool)> {
        let files = index.links_of(name);
        let mut new = false;
        for (kind, file) in Kind::ALL.iter().zip(&files) {
            new |= write_if_changed(&links.join(kind.folder()), name, &file.text)?;
        }
        let changed = match service::used_links(results, name) {
            // another program can have written these links since the last scan of the service
            Some(used) => used != Links::read(&links, name)?.digest(),
            // a service without a result fails with the same links again
            None => new,
        };
        let count = |file: RuleFile| Count {
            services: usize::from(!file.text.is_empty()),
            calls: file.calls,
            fields: file.fields,
        };
        Ok((files.map(count), changed))
    };
    let written: Vec<_> = world
        .services
        .par_iter()
        .map(write)
        .collect::<Result<_>>()?;
    let mut done = Done {
        services: world.services.len(),
        counts: Default::default(),
        changed: BTreeSet::new(),
    };
    for ((name, _), (counts, changed)) in world.services.iter().zip(written) {
        for (sum, count) in done.counts.iter_mut().zip(counts) {
            sum.services += count.services;
            sum.calls += count.calls;
            sum.fields += count.fields;
        }
        if changed {
            done.changed.insert(name.clone());
        }
    }
    Ok(done)
}

/// Writes or removes `<folder>/<service>.toml`. Says whether the file changed. A scan can read the folder at the same
/// time, so the file gets its name only when it is complete.
fn write_if_changed(folder: &Path, service: &str, text: &str) -> Result<bool> {
    folder.parent().map_or(Ok(()), make_folder)?;
    make_folder(folder)?;
    let file = folder.join(format!("{service}.toml"));
    let old = match std::fs::read(&file) {
        Ok(old) => old,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", file.display())),
    };
    if old == text.as_bytes() {
        return Ok(false);
    }
    if text.is_empty() {
        std::fs::remove_file(&file).with_context(|| format!("cannot remove {}", file.display()))?;
    } else {
        let part = folder.join(format!("{service}.toml.{}.new", std::process::id()));
        write_new(&part, text.as_bytes())
            .with_context(|| format!("cannot write {}", part.display()))?;
        std::fs::rename(&part, &file)
            .with_context(|| format!("cannot write {}", file.display()))?;
    }
    Ok(true)
}

/// One line of `answers.json.gz`. A line without a `result` only says that the service has the method.
#[derive(Deserialize)]
pub struct Answer {
    pub contract: String,
    #[serde(default)]
    pub function: String,
    /// The number of the parameter with the request
    #[serde(default)]
    pub param: u32,
    #[serde(default, rename = "in")]
    pub input: Option<String>,
    #[serde(default)]
    pub result: Option<u32>,
    #[serde(default)]
    pub out: Option<String>,
    #[serde(default)]
    pub keeps: bool,
    #[serde(default)]
    pub guesses: Vec<String>,
    #[serde(default)]
    pub types: BTreeSet<String>,
}

/// Contract key -> the rows of the answer table of one service
pub type Answers = HashMap<String, Vec<Answer>>;
/// Contract key -> the services that have it
pub type Servers = HashMap<String, BTreeSet<String>>;

/// Gives a contract name to each client call that has none that a server knows: same message, same method, same
/// repository or folder -> same contract, when only one contract fits. The services must be sorted by name: the
/// order decides which name a contract gets when clients disagree.
pub fn name_the_calls(services: &mut [(String, Methods)]) {
    let index = ContractIndex::new(services);
    for (name, methods) in services {
        for call in &mut methods.clients {
            call.name = index.name_of(name, call);
        }
    }
}

struct World {
    /// Sorted by name. The order decides which name a contract gets when clients disagree
    services: Vec<(String, Methods)>,
    answers: HashMap<String, Answers>,
}

impl World {
    fn load(results: &Path) -> Result<World> {
        let mut names = folders_with(results, "methods.json")?;
        // the order of the paths `<name>/methods.json`
        names.sort_by_cached_key(|n| format!("{n}/"));
        let mut world = World {
            services: Vec::new(),
            answers: HashMap::new(),
        };
        let read = |name: String| -> Result<(String, Methods, Option<Answers>)> {
            let folder = results.join(&name);
            let methods = read_methods(&folder.join("methods.json"), "Scan the service again")?;
            let table = folder.join("answers.json.gz");
            let answers = table.is_file().then(|| read_answers(&table)).transpose()?;
            Ok((name, methods, answers))
        };
        let all: Vec<_> = names.into_par_iter().map(read).collect::<Result<_>>()?;
        for (name, methods, answers) in all {
            if let Some(answers) = answers {
                world.answers.insert(name.clone(), answers);
            }
            world.services.push((name, methods));
        }
        Ok(world)
    }

    fn replace(&mut self, name: &str, methods: Methods) {
        match self.services.iter_mut().find(|(n, _)| n == name) {
            Some((_, old)) => *old = methods,
            None => self.services.push((name.into(), methods)),
        }
    }

    fn servers(&self) -> Servers {
        let mut out = Servers::new();
        for (name, methods) in &self.services {
            for e in methods.entries.iter().filter(|e| !e.contract.is_empty()) {
                out.entry(e.contract.clone())
                    .or_default()
                    .insert(name.clone());
            }
        }
        out
    }
}

/// What the links of each service need of all the others. It is the same for all services, and it takes longer to make
/// than the links of one service.
struct Index<'w> {
    servers: &'w Servers,
    joins: Joins<'w>,
    world: joins::World<'w>,
    /// Contract key -> the services with an answer table for it
    tables: HashMap<&'w str, BTreeSet<&'w str>>,
}

impl<'w> Index<'w> {
    fn new(world: &'w World, servers: &'w Servers) -> Index<'w> {
        let mut tables: HashMap<&str, BTreeSet<&str>> = HashMap::new();
        for (service, answers) in &world.answers {
            for key in answers.keys() {
                tables.entry(key).or_default().insert(service);
            }
        }
        let services = world.services.iter();
        Index {
            servers,
            joins: Joins::new(servers),
            world: joins::World {
                methods: services.map(|(name, m)| (name.as_str(), m)).collect(),
                answers: &world.answers,
            },
            tables,
        }
    }

    /// The three rule files of one service, in the order of `Kind::ALL`.
    fn links_of(&self, name: &str) -> [RuleFile; 3] {
        let Some(methods) = self.world.methods.get(name).copied() else {
            return Default::default();
        };
        let mut files = [
            request_rules(name, methods, self.servers, false),
            request_rules(name, methods, self.servers, true),
            self.answer_rules(name, methods),
        ];
        let [calls, _, answers] = &mut files;
        self.joins.requests(name, methods, &self.world, calls);
        self.joins.answers(name, methods, &self.world, answers);
        files
    }

    /// The rows "field of the request -> field of the answer" for the calls of the service. A server without a table
    /// keeps the guess of the engine.
    fn answer_rules(&self, name: &str, p: &Methods) -> RuleFile {
        let mut file = RuleFile::default();
        let mut blocks = Vec::new();
        let mut seen = HashSet::new();
        for call in &p.clients {
            let Some(contract) = grpc_method(call) else {
                continue;
            };
            let callee = rule_name(call);
            if !seen.insert(callee.clone()) {
                continue;
            }
            let key = contract::key(&contract);
            let others: Vec<&str> = self
                .tables
                .get(key.as_str())
                .into_iter()
                .flatten()
                .copied()
                .filter(|&s| s != name)
                .collect();
            if others.is_empty() {
                continue;
            }
            let rows = self.rows_of_call(p, call, &key, &others);
            let callee = quoted(&callee);
            if rows.is_empty() {
                blocks.push(format!("[[neutral]]\ncallee = {callee}\n"));
            }
            file.calls += 1;
            file.fields += rows.len();
            for ((from, to, flow), (guessed, types)) in rows {
                blocks.push(summary_row(&callee, &from, &to, flow, guessed, &types));
            }
        }
        file.text = blocks.join("\n");
        file
    }

    /// (from, to, flow) -> (only a guess, the checks that every way has) for one call, from the tables of the
    /// services that have its contract.
    fn rows_of_call(&self, p: &Methods, call: &Call, key: &str, servers: &[&str]) -> AnswerRows {
        // the call that opens a stream of requests has none
        let Some((argument, request)) = call.request() else {
            return AnswerRows::new();
        };
        let first_result = || p.answer_types.get(&call.callee).map_or("", String::as_str);
        let (response, answer) = match (call.stream.as_str(), call.sends) {
            ("", false) => (first_result(), None),
            ("", true) => return AnswerRows::new(),
            (messages, false) => (messages, Some("Return(0)")),
            (messages, true) => (messages, Some("ArgOut(0)")),
        };
        let response = response.trim_start_matches('*');
        let paths = |ty: &str| -> HashMap<String, String> {
            fields_of(p, ty)
                .into_iter()
                .map(|f| (f.wire, f.rule))
                .collect()
        };
        let (in_paths, out_paths) = (paths(request), paths(response));
        let mut rows = AnswerRows::new();
        for &server in servers {
            let world = &self.world;
            let (Some(&served), Some(table)) =
                (world.methods.get(server), world.answers.get(server))
            else {
                continue;
            };
            for a in table.get(key).into_iter().flatten() {
                let Some(result) = a.result else { continue };
                let input = fields_on(a.input.as_deref().unwrap_or(""));
                let Some(from) = place(p, request, &in_paths, served, &input) else {
                    continue;
                };
                let to = if result == 0 {
                    let output = fields_on(a.out.as_deref().unwrap_or(""));
                    let Some(to) = place(p, response, &out_paths, served, &output) else {
                        continue;
                    };
                    if answer.is_some() {
                        to.at_most(STEPS - 1)
                    } else {
                        to
                    }
                } else {
                    Place {
                        path: String::new(),
                        exact: false,
                    }
                };
                let exact = a.keeps && from.exact && to.exact && result == 0;
                let to = match answer {
                    Some(stream) => format!("{stream}{RECEIVED}{}", to.path),
                    None => format!("Return({result}){}", to.path),
                };
                let row = (
                    format!("Arg({argument}){}", from.path),
                    to,
                    if exact { "value" } else { "taint" },
                );
                let guessed = a.guesses.iter().any(|g| is_guess(g));
                rows.entry(row)
                    .and_modify(|(g, types)| {
                        *g = *g && guessed;
                        types.retain(|t| a.types.contains(t));
                    })
                    .or_insert_with(|| (guessed, a.types.clone()));
            }
        }
        rows
    }
}

/// The row of a rule file for a value that comes back. `callee`: a TOML string. `types`: the checks that it has.
pub fn summary_row(
    callee: &str,
    from: &str,
    to: &str,
    flow: &str,
    guessed: bool,
    types: &BTreeSet<String>,
) -> String {
    let (from, to) = (quoted(from), quoted(to));
    let mut row = format!(
        "[[summary]]\ncallee = {callee}\nfrom = {from}\nto = {to}\nflow = \"{flow}\"\nguessed = {guessed}\n"
    );
    if !types.is_empty() {
        let list: Vec<String> = types.iter().map(|t| quoted(t)).collect();
        row.push_str(&format!("types = [{}]\n", list.join(", ")));
    }
    row
}

/// The contract of a call of gRPC. The other calls belong to `joins`.
fn grpc_method(call: &Call) -> Option<String> {
    contract::of_call(call).filter(|contract| contract::kind(contract).is_none())
}

type AnswerRows = BTreeMap<(String, String, &'static str), (bool, BTreeSet<String>)>;

fn read_methods(file: &Path, advice: &str) -> Result<Methods> {
    let again = || format!("cannot read {}. {advice}", file.display());
    let bytes = std::fs::read(file).with_context(again)?;
    serde_json::from_slice(&bytes).with_context(again)
}

fn read_answers(file: &Path) -> Result<Answers> {
    let again = || format!("cannot read {}. Scan the service again", file.display());
    let reader = BufReader::new(MultiGzDecoder::new(
        std::fs::File::open(file).with_context(again)?,
    ));
    let mut out = Answers::new();
    for line in reader.lines() {
        let line = line.with_context(again)?;
        let answer: Answer = serde_json::from_str(&line).with_context(again)?;
        if answer.contract.is_empty() {
            continue;
        }
        let rows = out.entry(answer.contract.clone()).or_default();
        if answer.result.is_some() {
            rows.push(answer);
        }
    }
    Ok(out)
}

/// The note "the object is a T, one of several types" is not a guess: the engine saw an object of type T arrive at
/// this call.
pub fn is_guess(note: &str) -> bool {
    !(note.starts_with("dispatch: ") && note.ends_with("one of several types"))
}

/// The ends of routes at the requests of the service to the other services (`outside` = false), or to the services
/// without results (`outside` = true).
fn request_rules(name: &str, p: &Methods, servers: &Servers, outside: bool) -> RuleFile {
    let mut classes = Vec::new();
    let mut known = HashSet::new();
    let mut rows = Vec::new();
    let mut seen = HashSet::new();
    let mut file = RuleFile::default();
    for call in &p.clients {
        let Some((argument, request)) = call.request() else {
            continue;
        };
        let Some(contract) = grpc_method(call) else {
            continue;
        };
        // a gateway can have the method itself, and call it at the service behind it
        let by = servers.get(&contract::key(&contract)).into_iter().flatten();
        let is_scanned = by.into_iter().any(|server| server != name);
        let callee = rule_name(call);
        if is_scanned == outside || !seen.insert((callee.clone(), request)) {
            continue;
        }
        let fields = fields_of(p, request);
        file.calls += usize::from(!fields.is_empty());
        for f in fields {
            let class = format!("rpc|{contract}|{}|{}", f.wire, f.name);
            rows.push(format!(
                "[[sink]]\ncallee = {}\narg = {argument}\npath = {}\nclass = {}\n",
                quoted(&callee),
                quoted(&f.rule),
                quoted(&class),
            ));
            if known.insert(class.clone()) {
                classes.push(format!(
                    "[[class]]\nname = {}\nbarrier_types = {BARRIERS}\n",
                    quoted(&class)
                ));
            }
        }
    }
    file.fields = rows.len();
    classes.extend(rows);
    file.text = classes.join("\n");
    file
}

/// The name of the called function in a rule file. Streams of two methods can have the same messages, so they have the
/// same type. The name of a call that sends into one of them ends with the method, as the engine reads it.
fn rule_name(call: &Call) -> String {
    match &call.name {
        Some(method) if call.sends => format!("{} to {method}", call.callee),
        _ => call.callee.clone(),
    }
}

/// A TOML string.
pub fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '"' | '\\' => out.extend(['\\', c]),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A message type as far as it names a contract: (repository or "", last folder, name). A copy of the generated code
/// of another service lies below `internal/pb/`.
fn message(ty: &str) -> (String, String, String) {
    static REPOSITORY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^([\w-]+\.[\w.-]+/(?:[\w.-]+/)*?[\w.-]+)/(?:pkg|api|internal|proto)(?:/|$)")
            .unwrap()
    });
    let ty = ty.trim_start_matches('*');
    let ty = ty.rsplit("/internal/pb/").next().unwrap_or(ty);
    let (package, name) = ty.rsplit_once('.').unwrap_or(("", ty));
    let repository = REPOSITORY
        .captures(&format!("{package}/"))
        .map_or(String::new(), |c| c[1].to_string());
    let folder = package
        .rsplit('/')
        .next()
        .unwrap_or("")
        .replace('-', "_")
        .to_lowercase();
    (repository, folder, name.to_string())
}

/// The last part of a name after `/` and `.`
fn method_of(name: &str) -> &str {
    name.rsplit(['/', '.']).next().unwrap_or(name)
}

/// What the servers and the generated clients say about contracts.
struct ContractIndex {
    /// (method, message) -> contract -> (repository, folder) of the message at a server
    by_message: HashMap<(String, String), BTreeMap<String, BTreeSet<(String, String)>>>,
    /// Contract -> the services that have it
    served: Servers,
    /// Contract -> the name that a generated client says
    names: HashMap<String, String>,
}

impl ContractIndex {
    fn new(services: &[(String, Methods)]) -> ContractIndex {
        let mut index = ContractIndex {
            by_message: HashMap::new(),
            served: HashMap::new(),
            names: HashMap::new(),
        };
        for (service, methods) in services {
            for e in methods
                .entries
                .iter()
                .filter(|e| e.kind == "grpc" && !e.contract.is_empty())
            {
                index
                    .served
                    .entry(e.contract.clone())
                    .or_default()
                    .insert(service.clone());
                let method = e.func.rsplit('.').next().unwrap_or("");
                for (_, ty) in &e.params {
                    let (repository, folder, name) = message(ty);
                    let contracts = index.by_message.entry((method.into(), name)).or_default();
                    contracts
                        .entry(e.contract.clone())
                        .or_default()
                        .insert((repository, folder));
                }
            }
            for c in &methods.clients {
                if let Some(name) = contract::of_callee(&c.callee) {
                    index.names.insert(contract::key(&name), name);
                }
            }
        }
        index
    }

    /// The contract name of a call. `None`: only its callee can name it.
    fn name_of(&self, service: &str, call: &Call) -> Option<String> {
        if call.name.as_deref().and_then(contract::kind).is_some() {
            return call.name.clone();
        }
        let full = call.name.as_ref().filter(|name| contract::is_full(name));
        if full.is_some_and(|name| self.served.contains_key(name)) {
            return full.cloned();
        }
        contract::of_callee(&call.callee)
            .filter(|name| self.served.contains_key(&contract::key(name)))
            .or_else(|| self.by_request(service, call, full.is_some()))
            .or_else(|| full.cloned())
    }

    /// The contract that fits to the message and the method of a call. Two full names that are not the same are two
    /// methods, so a call with a full name fits only to a contract without one.
    fn by_request(&self, service: &str, call: &Call, has_full_name: bool) -> Option<String> {
        let request = call.args.iter().find(|a| {
            let name = a.rsplit('.').next().unwrap_or("");
            name.chars().next().is_some_and(char::is_uppercase)
                && !a.contains("CallOption")
                && *a != "context.Context"
        })?;
        let method = method_of(match &call.name {
            Some(name) if call.sends => name,
            _ => &call.callee,
        });
        let (repository, folder, name) = message(request);
        let contracts = self.by_message.get(&(method.to_string(), name))?;
        let fitting = |fits: &dyn Fn(&str, &BTreeSet<(String, String)>) -> bool| -> Vec<&String> {
            contracts
                .iter()
                .filter(|(k, _)| !(has_full_name && contract::is_full(k)))
                .filter(|(k, at)| fits(k, at))
                .map(|(k, _)| k)
                .collect()
        };
        let here = (repository.clone(), folder.clone());
        let mut hits = fitting(&|_, at| !repository.is_empty() && at.contains(&here));
        if hits.is_empty() {
            hits = fitting(&|_, at| {
                !repository.is_empty() && at.iter().any(|(r, _)| *r == repository)
            });
        }
        if hits.is_empty() && repository.is_empty() {
            hits = fitting(&|_, at| at.iter().any(|(_, f)| *f == folder));
        }
        if hits.is_empty() {
            // a library with a copy of the generated code: the path of the copy names the service
            let copy = request.trim_start_matches('*');
            let parts: HashSet<&str> = copy
                .rsplit_once('.')
                .map_or("", |(path, _)| path)
                .split('/')
                .collect();
            hits = fitting(&|key, at| {
                !self.served.get(key).is_some_and(|by| by.contains(service))
                    && at.iter().any(|(r, f)| {
                        *f == folder
                            && !r.is_empty()
                            && parts.contains(r.rsplit('/').next().unwrap_or(""))
                    })
            });
        }
        let [key] = hits[..] else { return None };
        if contract::is_full(key) {
            return Some(key.clone());
        }
        Some(match self.names.get(key) {
            Some(known) => known.clone(),
            None => format!("h.{key}.{folder}/{method}"),
        })
    }
}

/// A path at the client that stands for a path of the server.
struct Place {
    /// Empty (the whole message) or `.<type#field>...` as a rule file writes it
    path: String,
    /// It is exactly the place of the server, not a place that holds it
    exact: bool,
}

impl Place {
    /// The place, or the one above it that a path with this number of steps can name.
    fn at_most(self, steps: usize) -> Place {
        static STEP: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"\.(?:<[^<>]*>|\[\])").unwrap());
        match STEP.find_iter(&self.path).nth(steps) {
            Some(too_deep) => Place {
                path: self.path[..too_deep.start()].to_string(),
                exact: false,
            },
            None => self,
        }
    }
}

/// The type and field of the last step of a path in a rule file.
static LAST_STEP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<([^<>]+)#([^<>#]+)>$").unwrap());

/// The path at the client `p` for the fields `its` of the server `server`. `ty` is the message type at the client,
/// `known` maps the field numbers to the paths of the fields that the client has. `None`: there is no such place.
fn place(
    p: &Methods,
    ty: &str,
    known: &HashMap<String, String>,
    server: &Methods,
    its: &[(String, String)],
) -> Option<Place> {
    // the path ends at the first field that is no field of a message
    let fields: Vec<(&str, &str)> = its
        .iter()
        .map_while(|(t, n)| Some((n.as_str(), server.fields.get(t)?.get(n)?.as_str())))
        .collect();
    let Some(last) = fields.iter().rposition(|(_, wire)| !wire.is_empty()) else {
        return Some(Place {
            path: String::new(),
            exact: true,
        });
    };
    let mut path = String::new();
    // the message below `path`, and the slice steps to reach it
    let mut below = Some(ty.to_string());
    let mut slices = String::new();
    let mut group = None;
    let mut wires: Vec<&str> = Vec::new();
    for (i, &(name, wire)) in fields.iter().enumerate() {
        if wire.is_empty() {
            group = Some(name); // a oneof group has no number
            continue;
        }
        wires.push(wire);
        if let Some(rule) = known.get(&wires.join(".")) {
            path = rule.clone();
            group = None;
            let field_type = LAST_STEP
                .captures(rule)
                .and_then(|m| p.types.get(&m[1])?.get(&m[2]));
            let (inner, steps) = base(field_type.map_or("", String::as_str));
            below = (inner.contains('/') && !inner.contains('[')).then(|| inner.to_string());
            slices = steps;
            continue;
        }
        let shorter = |path: String| {
            (!path.is_empty()).then(|| Place {
                path: format!(".{path}"),
                exact: false,
            })
        };
        let Some(message) = &below else {
            return shorter(path);
        };
        let step = match group {
            Some(group) => format!("<{message}#{group}>.<{message}_{name}#{name}>"),
            None => format!("<{message}#{name}>"),
        };
        let full = if path.is_empty() {
            step
        } else {
            format!("{path}{slices}.{step}")
        };
        if full.matches('<').count() + full.matches("[]").count() > STEPS {
            return shorter(path);
        }
        // a field that the program of the client does not have: only a whole message carries it
        return Some(Place {
            path: format!(".{full}"),
            exact: i == last,
        });
    }
    Some(Place {
        path: format!(".{path}"),
        exact: true,
    })
}
