//! Reads the results folder of a service: its routes, with their level, steps and names.
//!
//! The engine writes one finding for each pair of start and end, for each field of a request. People ask about
//! routes: from an API method to a place in the code. A `Route` joins the findings of one method and one place.

use super::ask::from_folder;
use super::language::Language;
use super::methods::{Entry, Methods};
use super::names;
use super::wires::{self, Input, Names, Output, Row};
use super::{contract, print, service};
use anyhow::{bail, ensure, Context, Result};
use regex::Regex;
use serde::de::{DeserializeOwned, IgnoredAny};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::io::BufReader;
use std::path::Path;
use std::sync::LazyLock;

/// The file with the findings of a service, in its results folder.
pub const ROUTES: &str = "routes.json.gz";
pub const METHODS: &str = "methods.json";
pub const SCAN: &str = "scan.json";

/// How sure a route is, the best first.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Level {
    /// Each step is proved
    Sure,
    /// No guess, but the place inside of a value is not exact
    Likely,
    /// One kind of guess
    Guess,
    /// Two or more kinds of guesses
    Weak,
}

impl Level {
    /// The routes that a command shows without `--guesses`.
    pub fn strong(self) -> bool {
        self <= Level::Likely
    }

    pub fn word(self) -> &'static str {
        match self {
            Level::Sure => "sure",
            Level::Likely => "likely",
            Level::Guess => "guess",
            Level::Weak => "weak",
        }
    }
}

/// A line of code. The path of a file of the service starts at the root of its git repository.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Place {
    pub file: String,
    pub line: u32,
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}:{}", self.file, self.line)
    }
}

/// One line of the findings file.
#[derive(Clone, Debug)]
pub struct Finding {
    pub source_rule: String,
    pub source_function: String,
    pub source: Place,
    pub sink_rule: String,
    pub sink_class: String,
    pub sink_function: String,
    pub sink: Place,
    /// Position of the argument at the sink
    pub sink_arg: u32,
    /// 1: no guess
    pub tier: u8,
    /// The steps that the engine cannot prove, sorted. A note that is no guess is not here
    pub guesses: Vec<String>,
    /// The value has no mark of a check or a conversion for this class
    pub plain: bool,
    /// The place inside of the value is the one that the rule asks for
    pub position_ok: bool,
    /// Checks and conversions on the way (`number`, `closed_set`, ...)
    pub value_types: Vec<String>,
    /// Indexes into `Service::hops`
    pub route: Vec<u32>,
}

/// One step of the engine.
#[derive(Clone, Debug)]
pub struct Hop {
    pub kind: String,
    pub function: String,
    pub place: Place,
    pub text: String,
}

/// One step for a reader: steps in the same line are joined, and steps without a line are left out.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Step {
    pub function: String,
    pub file: String,
    pub line: u32,
    pub kind: String,
    pub what: String,
    /// The value goes to another service and comes back in its answer: the contract of the call
    #[serde(skip)]
    pub answer_of: Option<String>,
}

/// A start that is no API method.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartKind {
    /// An HTTP handler
    Http,
    /// Another function that a framework calls
    Handler,
    /// A message that the code reads (from a queue, for example), and that is no part of an API request
    Message,
    /// The result of a library function: a header, a raw message
    Value,
}

/// All findings from one start to one place.
#[derive(Clone, Debug)]
pub struct Route {
    /// The function where the data comes in
    pub method: String,
    pub entry: Place,
    /// Key of the contract of the API method; empty for other starts
    pub contract: String,
    /// Kind and name of a start that is no API method
    pub start: Option<(StartKind, String)>,
    /// How a caller reaches a start that is no API method: `GET /users/{}`. Empty when the frontend does not say it
    pub addresses: Vec<String>,
    /// Where the data goes: `log`, `sql`, `queue`, `cache`, `file`, `http`, `call`, or the class of an own rule
    pub kind: String,
    pub place: Place,
    /// The sink: its rule, or `<service>/<method> field <name>` of a call of another service
    pub call: String,
    /// Key of the contract of the called method (only for kind `call`)
    pub to: String,
    /// The called method and the field of its request (only for kind `call`). No field: the whole request
    pub called: Option<(String, String)>,
    pub level: Level,
    /// The data arrives as text, not only as data inside of a log line
    pub text: bool,
    /// Fields of the request, the best first
    pub fields: Vec<RouteField>,
    /// The best finding: an index into `Service::findings`
    pub finding: usize,
}

/// One field of the request that arrives at the place of a route.
#[derive(Clone, Debug)]
pub struct RouteField {
    pub name: String,
    pub level: Level,
    /// Its best finding: an index into `Service::findings`
    pub finding: usize,
}

/// `scan.json`: how the service was scanned.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct ScanNote {
    pub service: String,
    /// The repository: the origin URL without user names, or the path of the folder
    pub project: String,
    pub commit: String,
    /// The scan read files with changes that are not in the commit
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub changed: bool,
    /// The language of the code. An older note has none: it is about Go
    pub language: Language,
    /// The folder of the service below the root of the git repository, with a `/` at its end. Empty: the root. The names of
    /// the files in the results start at this folder
    pub folder: String,
    /// Hash of all inputs of the scan. The same key: nothing to do
    pub key: String,
    /// The level that gave the result (see `ScanOptions::level`)
    pub level: String,
    pub routes: u64,
    pub sure: u64,
    /// Functions that were too large for the limits
    pub too_large: Vec<String>,
    /// Files with a syntax error, each with the line: `src/a.ts:4`. The frontend reads what it can of them
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub broken_files: Vec<String>,
    /// Other keys of the file (time and memory of each tool, limits)
    #[serde(flatten)]
    pub more: serde_json::Map<String, serde_json::Value>,
}

/// The results of one service.
pub struct Service {
    pub name: String,
    pub scan: ScanNote,
    pub methods: Methods,
    pub findings: Vec<Finding>,
    pub hops: Vec<Hop>,
    /// The routes that start at an API method, the best first
    pub routes: Vec<Route>,
    /// The routes with another start, the best first
    pub others: Vec<Route>,
    /// Places that get data of every request, through an interceptor: (kind, place)
    pub always: BTreeSet<(String, Place)>,
}

/// A file of the repository that is outside of the folder of the service has its full path in the result. A reader needs
/// its path from the folder of the service on, which is the same on each machine.
fn start_at_folder(
    scan: &ScanNote,
    methods: &mut Methods,
    findings: &mut [Finding],
    hops: &mut [Hop],
) {
    let Some(root) = service::field::<String>(scan, service::ROOT) else {
        return;
    };
    let shorten = |file: &mut String| {
        // the module cache can be in the repository
        if print::library_path(file).is_some() {
            return;
        }
        let inside = file
            .strip_prefix(&root)
            .and_then(|rest| rest.strip_prefix('/'));
        if let Some(inside) = inside {
            *file = from_folder(&scan.folder, inside);
        }
    };
    for entry in &mut methods.entries {
        shorten(&mut entry.file);
    }
    for call in &mut methods.clients {
        shorten(&mut call.file);
    }
    for finding in findings {
        shorten(&mut finding.source.file);
        shorten(&mut finding.sink.file);
    }
    for hop in hops {
        shorten(&mut hop.place.file);
    }
}

impl Service {
    /// Reads the results of the service `name` in the folder `results`.
    pub fn load(results: &Path, name: &str) -> Result<Service> {
        let folder = results.join(name);
        ensure!(
            folder.is_dir(),
            "{} has no results of a service `{name}`: scan it first",
            results.display()
        );
        ensure!(
            folder.join(ROUTES).is_file(),
            "the service `{name}` has no result: its scan did not finish. Nothing is known about it, which does not \
             mean that it has no routes"
        );
        let scan: ScanNote = read_json(&folder.join(SCAN))?;
        let mut methods: Methods = read_json(&folder.join(METHODS))?;
        let (mut findings, mut hops) = read_findings(&folder.join(ROUTES))?;
        start_at_folder(&scan, &mut methods, &mut findings, &mut hops);
        let (routes, others) = routes_of(name, &methods, &findings);
        let always = always_reached(&findings);
        Ok(Service {
            name: name.to_string(),
            scan,
            methods,
            findings,
            hops,
            routes,
            others,
            always,
        })
    }

    /// The steps of a finding for a reader.
    pub fn steps(&self, finding: usize) -> Vec<Step> {
        let mut steps: Vec<Step> = Vec::new();
        for hop in self.hops_of(finding).filter(|hop| hop.is_for_readers()) {
            let file = if hop.place.line == 0 {
                ""
            } else {
                hop.place.file.as_str()
            };
            let text = without_numbers(&hop.text);
            let what = match names::in_file(&hop.function) {
                Some(_) => names::step_in_words(&text).unwrap_or_else(|| in_words(&text)),
                None => in_words(&text),
            };
            let through = text.strip_prefix(THROUGH);
            let answer_of = through.and_then(contract::of_rule);
            match steps.last_mut() {
                Some(last)
                    if last.line == hop.place.line
                        && last.file == file
                        && last.function == hop.function =>
                {
                    last.answer_of = answer_of.or(last.answer_of.take());
                    if let Some(function) = through {
                        last.forget_call(function);
                    }
                    if !last.what.contains(&what) {
                        let and = if last.what.is_empty() { "" } else { "; " };
                        last.what = format!("{}{and}{what}", last.what);
                        if hop.kind != "step" {
                            last.kind.clone_from(&hop.kind);
                        }
                    }
                }
                _ => steps.push(Step {
                    function: hop.function.clone(),
                    file: file.to_string(),
                    line: hop.place.line,
                    kind: hop.kind.clone(),
                    what,
                    answer_of,
                }),
            }
        }
        steps
    }

    /// The functions on the way of a finding: (file, name as the source code of the file has it).
    pub fn functions(&self, finding: usize) -> BTreeSet<(String, String)> {
        self.hops_of(finding)
            .map(|hop| {
                let (file, name) = (&hop.place.file, plain_name(&hop.function));
                let name = names::inside_of_component(file, &name).to_string();
                (file.clone(), name)
            })
            .collect()
    }

    /// The lines of code on the way of a finding.
    pub fn lines(&self, finding: usize) -> BTreeSet<Place> {
        self.hops_of(finding)
            .filter(|hop| hop.place.line != 0)
            .map(|hop| hop.place.clone())
            .collect()
    }

    pub fn hops_of(&self, finding: usize) -> impl Iterator<Item = &Hop> {
        self.findings[finding]
            .route
            .iter()
            .map(|&hop| &self.hops[hop as usize])
    }
}

impl Step {
    /// The engine names a library function two times: as a call, and as a rule. One time is enough.
    fn forget_call(&mut self, function: &str) {
        let start = self.what.rfind("; ").map_or(0, |at| at + 2);
        let call = self.what[start..].strip_prefix("call ");
        if call.is_some_and(|c| c.replace("(*", "(") == function.replace("(*", "(")) {
            self.what.truncate(start.saturating_sub(2));
        }
    }
}

impl Hop {
    /// Some steps of the engine say nothing to a reader: steps without a line, copies inside of a function, and the
    /// generated getters.
    fn is_for_readers(&self) -> bool {
        let has_line = self.place.line != 0;
        let is_note = matches!(self.kind.as_str(), "cut" | "default");
        let is_copy = self.kind == "step" && self.text.starts_with("copy ");
        let is_generated = has_line && self.place.file.ends_with(".pb.go");
        (has_line || is_note) && self.kind != "seed" && !is_copy && !is_generated
    }
}

/// The text of a step without the internal numbers of the engine, and without the method of another service: the end of
/// the route says it.
fn without_numbers(text: &str) -> String {
    static CALL_SITE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r" \(site \d+, line \d+\).*").unwrap());
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" (-> )?\(line \d+\)").unwrap());
    static NODE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r" ?\bn\d+\b").unwrap());
    static METHOD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r" to (?:/[\w.]+/\w+|http:\S+ \S+|(?:graphql|kafka):\S+)").unwrap()
    });
    let text = CALL_SITE.replace_all(text, "");
    let text = LINE.replace_all(&text, "");
    let text = NODE.replace_all(&text, "");
    let text = METHOD.replace(&text, "");
    text.replace(" ->", "").trim().to_string()
}

const THROUGH: &str = "model summary ";

/// The step in words for a reader: the engine has short names for its steps.
fn in_words(text: &str) -> String {
    const NAMES: [(&str, &str); 10] = [
        ("derive DeriveConcat", "joins texts"),
        ("derive DeriveConvert", "converts the value"),
        ("derive DeriveArith", "calculates with the value"),
        ("derive DeriveCompare", "compares the value"),
        ("derive DeriveLen", "takes the length"),
        ("derive DeriveSlice", "takes a part"),
        ("derive DeriveTypeName", "takes the name of the type"),
        ("derive DeriveAddress", "takes the address"),
        ("derive DeriveLocalPath", "takes the `..` out of the path"),
        ("derive DeriveOther", "makes a new value"),
    ];
    const STARTS: [(&str, &str); 3] = [
        ("model source ", "comes from "),
        (THROUGH, "goes through "),
        ("model sink ", "ends in "),
    ];
    if let Some((_, words)) = NAMES.iter().find(|(name, _)| *name == text) {
        return words.to_string();
    }
    for (start, words) in STARTS {
        if let Some(rest) = text.strip_prefix(start) {
            return format!("{words}{rest}");
        }
    }
    for (start, words) in [("load ", "reads "), ("store ", "writes ")] {
        if let Some(place) = text.strip_prefix(start) {
            return format!("{words}{}", place_in_words(place));
        }
    }
    text.to_string()
}

fn place_in_words(place: &str) -> String {
    match place {
        "[]" => "an element of a list".into(),
        "{}" => "a value of a map".into(),
        "{key}" => "a key of a map".into(),
        "^" => "the value behind a pointer".into(),
        "?" => "an unknown part".into(),
        "google.golang.org/grpc.ServerStream.Recv" | "google.golang.org/grpc.ClientStream.Recv" => {
            "a message from the stream".into()
        }
        _ => place.into(),
    }
}

/// The names of the services that have a result in the folder, sorted.
pub fn services(results: &Path) -> Result<Vec<String>> {
    folders_with(results, ROUTES)
}

/// The names of the folders in the results folder that have this file, sorted.
pub fn folders_with(results: &Path, file: &str) -> Result<Vec<String>> {
    let cannot = || {
        match results.exists() {
        true => format!("cannot read the results folder {}", results.display()),
        false => format!(
            "there are no results in {}. First scan a service: `panopticode scan <folder>`. Results in another place \
             need --results",
            results.display()
        ),
    }
    };
    let mut names = Vec::new();
    for entry in std::fs::read_dir(results).with_context(cannot)? {
        let entry = entry.with_context(cannot)?;
        let name = entry.file_name().to_string_lossy().into_owned();
        // the folders of the links and of the single versions belong to no service
        if !name.starts_with('.') && entry.path().join(file).is_file() {
            names.push(name);
        }
    }
    names.sort();
    Ok(names)
}

/// `(*pkg.Type[map[string]int]).Method[T]` -> `(*pkg.Type).Method`. A name with a file has none: there, `[id]` is a folder.
fn without_type_arguments(function: &str) -> String {
    if in_file(function).is_some() {
        return function.to_string();
    }
    let mut name = String::with_capacity(function.len());
    let mut depth = 0u32;
    for ch in function.chars() {
        match ch {
            '[' => depth += 1,
            ']' if depth > 0 => depth -= 1,
            _ if depth == 0 => name.push(ch),
            _ => {}
        }
    }
    name
}

/// `(*host/path/pkg.Type[T]).Method$1` -> `Type.Method`, `host/path/pkg.Func` -> `Func`.
/// `src/cart.ts:Cart.add$1` -> `Cart.add`.
pub fn plain_name(function: &str) -> String {
    if let Some((_, name)) = in_file(function) {
        return name.to_string();
    }
    static METHOD: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^\(\*?(.+)\.(\w+)\)\.(\w+)$").unwrap());
    let name = without_type_arguments(function);
    // a function value or a wrapper inside of the function
    let name = name.split(['$', '#', '@']).next().unwrap_or("");
    if let Some(m) = METHOD.captures(name) {
        return format!("{}.{}", &m[2], &m[3]);
    }
    let last = name.rsplit('/').next().unwrap_or("");
    last.split_once('.')
        .map_or(last, |(_, function)| function)
        .to_string()
}

/// `(*host/path/pkg.Type[T]).Method` -> `pkg.Type.Method`, `src/cart.ts:Cart.add` -> `cart.ts:Cart.add`.
pub fn with_package(function: &str) -> String {
    if let Some((file, name)) = in_file(function) {
        return format!("{}:{name}", file.rsplit('/').next().unwrap_or(file));
    }
    let name = without_type_arguments(function)
        .replace("(*", "")
        .replace(['(', ')'], "");
    name.rsplit('/').next().unwrap_or("").to_string()
}

/// The file and the name of a TypeScript function, without the number of a function inside of it. A function without a
/// name has only the number.
fn in_file(function: &str) -> Option<(&str, &str)> {
    let (file, name) = names::in_file(function)?;
    let plain = names::without_numbers(name);
    Some((file, if plain.is_empty() { name } else { plain }))
}

/// The kinds of places that the rules of this program name, and requests to other services: the most important first. A
/// kind of an own rule comes after them.
pub const KINDS: [&str; 14] = [
    "sql",
    "exec",
    "html",
    "file",
    "http",
    "redirect",
    "file_data",
    "http_data",
    "queue",
    "database",
    "search",
    "log",
    "cache",
    "call",
];

/// The kind of a place, by the class of the sink.
pub fn kind_of(class: &str) -> &str {
    match class {
        LOG_DATA => "log",
        other => other,
    }
}

/// The class of the data inside of a log line that is no text.
const LOG_DATA: &str = "log_data";

/// Reads a JSON file of the results. A file that does not exist gives the default.
pub fn read_json<T: DeserializeOwned + Default>(path: &Path) -> Result<T> {
    let file = match File::open(path) {
        Ok(file) => file,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(e).with_context(|| format!("cannot read {}", path.display())),
    };
    serde_json::from_reader(BufReader::new(file))
        .with_context(|| format!("cannot read {}", path.display()))
}

// ---- the findings file

/// The findings file as the engine writes it: tables of strings, and rows of indexes into them. `H` and `R` are the
/// types of the hops table and of a route, so that a reader without need for the steps can skip them.
#[derive(Deserialize)]
struct FindingsFile<H, R> {
    format: String,
    version: u32,
    files: Vec<String>,
    functions: Vec<String>,
    strings: Vec<String>,
    hop_fields: Vec<String>,
    finding_fields: Vec<String>,
    source_fields: Vec<String>,
    sink_fields: Vec<String>,
    hops: H,
    findings: Vec<FindingRow<R>>,
}

/// In the order of `flow::cli::HOP_FIELDS`.
#[derive(Deserialize)]
#[allow(dead_code)] // the ignored columns keep the places of the others
struct HopRow(
    IgnoredAny,
    /// `kind`
    u32,
    /// `function`
    u32,
    IgnoredAny,
    /// `file`
    u32,
    /// `line`
    u32,
    /// `text`
    u32,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
);

/// In the order of `flow::cli::FINDING_FIELDS`.
#[derive(Deserialize)]
#[allow(dead_code)] // the ignored columns keep the places of the others
struct FindingRow<R>(
    /// `source`: rule, file, line, function
    (u32, u32, u32, u32),
    /// `sink`: rule, class, file, line, function, argument
    (u32, u32, u32, u32, u32, u32),
    IgnoredAny,
    IgnoredAny,
    /// `tier`
    u8,
    /// `guesses`
    Vec<u32>,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    /// `route`
    R,
    /// `plain`
    bool,
    /// `value_types`
    Vec<u32>,
    /// `position_ok`
    bool,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
    IgnoredAny,
);

impl<H, R> FindingsFile<H, R> {
    fn check(&self) -> Result<()> {
        ensure!(
            self.format == flow::cli::FINDINGS_FORMAT && self.version == flow::cli::FINDINGS_VERSION,
            "the format is `{}` version {}, this program reads `{}` version {}: scan the service again",
            self.format,
            self.version,
            flow::cli::FINDINGS_FORMAT,
            flow::cli::FINDINGS_VERSION
        );
        for (name, got, want) in [
            ("hop_fields", &self.hop_fields, &flow::cli::HOP_FIELDS[..]),
            (
                "finding_fields",
                &self.finding_fields,
                &flow::cli::FINDING_FIELDS[..],
            ),
            (
                "source_fields",
                &self.source_fields,
                &flow::cli::SOURCE_FIELDS[..],
            ),
            (
                "sink_fields",
                &self.sink_fields,
                &flow::cli::SINK_FIELDS[..],
            ),
        ] {
            ensure!(
                got == want,
                "`{name}` is not as this program expects it: scan the service again"
            );
        }
        Ok(())
    }

    fn file(&self, index: u32) -> Result<String> {
        entry(&self.files, index, "files")
    }

    fn function(&self, index: u32) -> Result<String> {
        entry(&self.functions, index, "functions")
    }

    fn string(&self, index: u32) -> Result<String> {
        entry(&self.strings, index, "strings")
    }

    fn finding(&self, row: &FindingRow<R>, route: Vec<u32>) -> Result<Finding> {
        let (source, sink) = (&row.0, &row.1);
        let mut guesses = Vec::new();
        for &guess in &row.5 {
            guesses.push(self.string(guess)?);
        }
        guesses.retain(|guess| !is_seen_object(guess));
        let sink_class = self.string(sink.1)?;
        let by_address = wires::called(&sink_class).map_or(Vec::new(), |called| called.guesses());
        let tier = if by_address.is_empty() {
            row.4
        } else {
            row.4.max(2)
        };
        guesses.extend(by_address);
        guesses.sort();
        guesses.dedup();
        Ok(Finding {
            source_rule: self.string(source.0)?,
            source_function: self.function(source.3)?,
            source: Place {
                file: self.file(source.1)?,
                line: source.2,
            },
            sink_rule: self.string(sink.0)?,
            sink_class,
            sink_function: self.function(sink.4)?,
            sink: Place {
                file: self.file(sink.2)?,
                line: sink.3,
            },
            sink_arg: sink.5,
            tier,
            guesses,
            plain: row.12,
            position_ok: row.14,
            value_types: row
                .13
                .iter()
                .map(|&ty| self.string(ty))
                .collect::<Result<_>>()?,
            route,
        })
    }
}

fn entry(table: &[String], index: u32, name: &str) -> Result<String> {
    match table.get(index as usize) {
        Some(text) => Ok(text.clone()),
        None => bail!(
            "the table `{name}` has no entry {index}: the file is damaged, scan the service again"
        ),
    }
}

/// The note "the object is a T, one of several types" is no guess: the engine saw an object of this type arrive at
/// the call. The call can also get other types.
fn is_seen_object(guess: &str) -> bool {
    guess.starts_with("dispatch: ") && guess.ends_with("one of several types")
}

fn open_findings<H: DeserializeOwned, R: DeserializeOwned>(
    path: &Path,
) -> Result<FindingsFile<H, R>> {
    let file = File::open(path)?;
    let unpacked = BufReader::with_capacity(1 << 18, flate2::read::MultiGzDecoder::new(file));
    let doc: FindingsFile<H, R> = serde_json::from_reader(unpacked)?;
    doc.check()?;
    Ok(doc)
}

/// Reads the findings of a service and the steps of their routes.
pub fn read_findings(path: &Path) -> Result<(Vec<Finding>, Vec<Hop>)> {
    let read = || -> Result<_> {
        let mut doc: FindingsFile<Vec<HopRow>, Vec<u32>> = open_findings(path)?;
        let mut findings = Vec::with_capacity(doc.findings.len());
        for mut row in std::mem::take(&mut doc.findings) {
            let route = std::mem::take(&mut row.11);
            let known = route.iter().all(|&hop| (hop as usize) < doc.hops.len());
            ensure!(known, "a route has a step that is not in the table `hops`: the file is damaged, scan the service again");
            findings.push(doc.finding(&row, route)?);
        }
        let mut hops = Vec::with_capacity(doc.hops.len());
        for row in &doc.hops {
            hops.push(Hop {
                kind: doc.string(row.1)?,
                function: doc.function(row.2)?,
                place: Place {
                    file: doc.file(row.4)?,
                    line: row.5,
                },
                text: doc.string(row.6)?,
            });
        }
        Ok((findings, hops))
    };
    read().with_context(|| format!("cannot read {}", path.display()))
}

/// Reads the findings of a service without the steps: `Finding::route` stays empty.
pub fn read_findings_without_steps(path: &Path) -> Result<Vec<Finding>> {
    let read = || -> Result<_> {
        let doc: FindingsFile<IgnoredAny, IgnoredAny> = open_findings(path)?;
        doc.findings
            .iter()
            .map(|row| doc.finding(row, Vec::new()))
            .collect()
    };
    read().with_context(|| format!("cannot read {}", path.display()))
}

// ---- from findings to routes

/// The places that get each whole request, because an interceptor runs before each method.
fn always_reached(findings: &[Finding]) -> BTreeSet<(String, Place)> {
    let is_whole_request = |f: &&Finding| {
        f.source_rule.ends_with("grpc-interceptor") && f.tier == 1 && f.guesses.is_empty()
    };
    let found = findings.iter().filter(is_whole_request);
    found
        .map(|f| (kind_of(&f.sink_class).to_string(), f.sink.clone()))
        .collect()
}

/// The function or the value where the data of a route comes in.
#[derive(Clone, PartialEq, Eq, Hash)]
enum Origin {
    /// Kind, contract and function of an API method. More than one function can serve a contract
    Method(String, String, String),
    /// Kind, name, function and place of another start. The instances of a generic function are one start.
    Other(StartKind, String, String, Place),
}

/// Knows which starts of rows are starts of routes.
struct Origins<'m> {
    with_contract: HashMap<(&'m str, &'m str, &'m str), &'m Entry>,
    without_contract: HashMap<&'m str, &'m Entry>,
    /// Function -> its addresses. One function can serve more than one
    addresses: HashMap<&'m str, Vec<String>>,
    /// The messages of all requests, and the messages inside of them
    request_parts: HashSet<String>,
}

impl<'m> Origins<'m> {
    fn new(methods: &'m Methods) -> Self {
        let mut origins = Origins {
            with_contract: HashMap::new(),
            without_contract: HashMap::new(),
            addresses: HashMap::new(),
            request_parts: request_parts(methods),
        };
        for entry in &methods.entries {
            if let Some(address) = names::address(&entry.contract) {
                let known = origins.addresses.entry(&entry.func).or_default();
                if !known.contains(&address) {
                    known.push(address);
                }
            }
            if !entry.contract.is_empty() {
                origins
                    .with_contract
                    .insert((&entry.kind, &entry.contract, &entry.func), entry);
            } else if entry.kind != "grpc-interceptor" {
                origins.without_contract.insert(&entry.func, entry);
            }
        }
        origins
    }

    /// Where the data of a row comes in. `None`: at an interceptor (`Service::always` has these places), or at a part
    /// of a request (the route of the request says it).
    fn of(&self, row: &Row, finding: &Finding) -> Option<Origin> {
        let of_value = |kind, name: &str| {
            Origin::Other(
                kind,
                name.to_string(),
                without_type_arguments(&finding.source_function),
                finding.source.clone(),
            )
        };
        let is_call = !finding.source_rule.starts_with("endpoint");
        let handler = match &row.input {
            // a message from a call: the reader of the code looks for the call
            Input::Method { contract, .. } if is_call && contract::kind(contract).is_some() => {
                let rule = &finding.source_rule;
                let function = rule
                    .split_once(" @ ")
                    .map_or(rule.as_str(), |(name, _)| name);
                return Some(of_value(StartKind::Value, function));
            }
            Input::Method { kind, contract, .. } => {
                let key = (kind.as_str(), contract.as_str(), &*finding.source_function);
                let entry = self.with_contract.get(&key)?;
                if is_api(kind) {
                    let function = entry.func.clone();
                    return Some(Origin::Method(kind.clone(), contract.clone(), function));
                }
                entry
            }
            Input::Function { function, .. } => self.without_contract.get(function.as_str())?,
            Input::Message { ty, .. } => {
                return (!self.request_parts.contains(ty))
                    .then(|| of_value(StartKind::Message, ty));
            }
            Input::Value { rule } => return Some(of_value(StartKind::Value, rule)),
        };
        let kind = if handler.kind == "http" {
            StartKind::Http
        } else {
            StartKind::Handler
        };
        let place = Place {
            file: handler.file.clone(),
            line: handler.line,
        };
        Some(Origin::Other(
            kind,
            plain_name(&handler.func),
            without_type_arguments(&handler.func),
            place,
        ))
    }
}

/// The kinds of the entries that are API methods.
pub fn is_api(kind: &str) -> bool {
    matches!(kind, "grpc" | "graphql")
}

/// The types of the requests, and all types inside of them: the types of the fields, nested messages, the cases of a
/// oneof.
fn request_parts(methods: &Methods) -> HashSet<String> {
    static TYPE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\w./~-]+\.\w+").unwrap());
    let types_in = |text: &str| {
        TYPE.find_iter(text)
            .map(|m| m.as_str().to_string())
            .collect::<Vec<_>>()
    };
    let mut nested: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for ty in methods.types.keys() {
        let name_at = ty.rfind('.').map_or(0, |dot| dot + 1);
        for (end, _) in ty[name_at..].match_indices('_') {
            nested
                .entry(ty[..name_at + end].to_string())
                .or_default()
                .push(ty);
        }
    }
    let with_contract = methods.entries.iter().filter(|e| !e.contract.is_empty());
    let mut todo: Vec<String> = with_contract
        .flat_map(|e| &e.params)
        .flat_map(|(_, t)| types_in(t))
        .collect();
    let mut parts = HashSet::new();
    while let Some(ty) = todo.pop() {
        let Some(fields) = methods.types.get(&ty) else {
            continue;
        };
        if parts.contains(&ty) {
            continue;
        }
        todo.extend(
            nested
                .get(&ty)
                .into_iter()
                .flatten()
                .map(|inner| inner.to_string()),
        );
        todo.extend(fields.values().flat_map(|field| types_in(field)));
        parts.insert(ty);
    }
    parts
}

/// How sure one row is.
fn level_of(row: &Row) -> Level {
    if row.sure() {
        return Level::Sure;
    }
    let kinds: HashSet<&str> = row
        .guesses
        .iter()
        .map(|guess| guess.split(':').next().unwrap_or(""))
        .collect();
    match kinds.len() {
        0 => Level::Likely,
        1 => Level::Guess,
        _ => Level::Weak,
    }
}

/// The smaller, the better: level, number of guesses, number of steps, and the index of the finding.
type Quality = (Level, usize, usize, usize);

/// The best findings of one field of a request at one place.
#[derive(Default)]
struct BestOfField {
    best: Option<Quality>,
    /// The same for the class of the data inside of a log line. It exists next to the class of the text
    as_data: Option<Quality>,
}

impl BestOfField {
    fn add(&mut self, quality: Quality, is_data: bool) {
        let best = if is_data {
            &mut self.as_data
        } else {
            &mut self.best
        };
        if best.is_none_or(|old| quality < old) {
            *best = Some(quality);
        }
    }

    /// The class of the text knows the checks on the way, so its finding speaks for the route. The finding of the
    /// data does it when the text has only a guess, and the data has none.
    fn choose(&self) -> Option<Quality> {
        match (self.best, self.as_data) {
            (Some(text), Some(data)) if data.0.strong() && !text.0.strong() => Some(data),
            (text, data) => text.or(data),
        }
    }
}

/// A route while its findings are collected.
struct Draft {
    origin: Origin,
    kind: String,
    place: Place,
    call: String,
    to: String,
    text: bool,
    fields: BTreeMap<String, BestOfField>,
}

fn routes_of(service: &str, methods: &Methods, findings: &[Finding]) -> (Vec<Route>, Vec<Route>) {
    let mut names = Names::default();
    let rows = wires::rows_of(service, methods, findings, &mut names);
    let origins = Origins::new(methods);
    let mut places: HashMap<(Origin, String, Place, String), usize> = HashMap::new();
    let mut drafts: Vec<Draft> = Vec::new();
    for row in &rows {
        let finding = &findings[row.finding];
        let Some(origin) = origins.of(row, finding) else {
            continue;
        };
        let (kind, call, to) = target_of(row, finding);
        let is_data = finding.sink_class == LOG_DATA;
        let quality = (
            level_of(row),
            row.guesses.len(),
            finding.route.len(),
            row.finding,
        );
        // two calls in one line are two routes; two rules for one place are one route
        let same_call = if to.is_empty() {
            String::new()
        } else {
            call.clone()
        };
        let number = *places
            .entry((
                origin.clone(),
                kind.clone(),
                finding.sink.clone(),
                same_call,
            ))
            .or_insert_with(|| {
                drafts.push(Draft {
                    origin,
                    kind: kind.clone(),
                    place: finding.sink.clone(),
                    call: call.clone(),
                    to,
                    text: false,
                    fields: BTreeMap::new(),
                });
                drafts.len() - 1
            });
        let draft = &mut drafts[number];
        draft.text |= kind == "log" && !is_data;
        draft
            .fields
            .entry(field_of(row, &names))
            .or_default()
            .add(quality, is_data);
    }
    let (mut routes, mut others) = (Vec::new(), Vec::new());
    for draft in drafts {
        let of_api = matches!(draft.origin, Origin::Method(..));
        if let Some(route) = draft.finish(&origins, findings) {
            if of_api { &mut routes } else { &mut others }.push(route);
        }
    }
    sort_routes(&mut routes);
    sort_routes(&mut others);
    (routes, others)
}

/// The best first, then log lines, then by method and place.
fn sort_routes(routes: &mut [Route]) {
    routes.sort_by_cached_key(|r| {
        (
            r.level,
            r.kind != "log",
            r.method.clone(),
            r.place.to_string(),
        )
    });
}

/// Stands between a called method and the field of its request.
const FIELD: &str = " field ";

/// Kind of the end of a row, the sink in words, and the key of the called contract.
fn target_of(row: &Row, finding: &Finding) -> (String, String, String) {
    match (&row.output, wires::called(&finding.sink_class)) {
        (Output::Call { contract, .. }, Some(called)) => {
            let method = without_key(called.contract);
            let call = if called.field.is_empty() {
                method.to_string()
            } else {
                format!("{method}{FIELD}{}", called.field)
            };
            ("call".to_string(), call, contract.clone())
        }
        _ => (
            kind_of(&finding.sink_class).to_string(),
            finding.sink_rule.clone(),
            String::new(),
        ),
    }
}

/// The name of a contract as a person reads it: without the first `/` of a full name, and without the key that `links`
/// writes before it when no client says the name.
pub fn without_key(contract: &str) -> &str {
    static KEY: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:h\.[0-9a-f]{20,}\.|/)").unwrap());
    KEY.find(contract)
        .map_or(contract, |m| &contract[m.end()..])
}

/// The field of the input where a row begins, in words.
fn field_of(row: &Row, names: &Names) -> String {
    let field = match &row.input {
        Input::Method { field, .. }
        | Input::Function { field, .. }
        | Input::Message { field, .. } => field.as_str(),
        Input::Value { .. } => "",
    };
    names.input(&row.input).unwrap_or(field).to_string()
}

impl Draft {
    fn finish(self, origins: &Origins, findings: &[Finding]) -> Option<Route> {
        let (method, entry, contract, start) = match self.origin {
            Origin::Method(kind, contract, function) => {
                let entry = origins.with_contract.get(&(
                    kind.as_str(),
                    contract.as_str(),
                    function.as_str(),
                ))?;
                (
                    entry.func.clone(),
                    Place {
                        file: entry.file.clone(),
                        line: entry.line,
                    },
                    contract,
                    None,
                )
            }
            Origin::Other(kind, name, function, place) => {
                (function, place, String::new(), Some((kind, name)))
            }
        };
        let is_handler = matches!(start, Some((StartKind::Http | StartKind::Handler, _)));
        let addresses = match is_handler {
            true => origins.addresses.get(method.as_str()).cloned(),
            false => None,
        };
        let mut best: Option<Quality> = None;
        let mut fields = Vec::new();
        for (name, of_field) in self.fields {
            let quality = of_field.choose()?;
            best = Some(best.map_or(quality, |old| old.min(quality)));
            fields.push(RouteField {
                name,
                level: quality.0,
                finding: quality.3,
            });
        }
        fields.sort_by_key(|field| field.level);
        let (level, _, _, finding) = best?;
        // a call keeps the name of the called method; each other end has the name of its rule
        let call = if self.to.is_empty() {
            findings[finding].sink_rule.clone()
        } else {
            self.call
        };
        Some(Route {
            method,
            entry,
            contract,
            start,
            addresses: addresses.unwrap_or_default(),
            kind: self.kind,
            place: self.place,
            called: (!self.to.is_empty()).then(|| match call.split_once(FIELD) {
                Some((method, field)) => (method.to_string(), field.to_string()),
                None => (call.clone(), String::new()),
            }),
            call,
            to: self.to,
            level,
            text: self.text,
            fields,
            finding,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn a_file_outside_of_the_folder_of_the_service_has_a_short_path() {
        let mut scan = ScanNote {
            folder: "shop/orders/".into(),
            ..ScanNote::default()
        };
        let mut shown = |root: Option<&str>, file: &str| {
            if let Some(root) = root {
                scan.more.insert(service::ROOT.into(), root.into());
            }
            let mut methods = Methods::default();
            methods.entries.push(Entry {
                file: file.into(),
                ..Entry::default()
            });
            start_at_folder(&scan, &mut methods, &mut [], &mut []);
            methods.entries.remove(0).file
        };
        let shared = "/home/u/code/shop/lib/log.go";
        assert_eq!(shown(None, shared), shared);
        let root = Some("/home/u/code");
        for (file, name) in [
            (shared, "../lib/log.go"),
            ("/home/u/code/tools/log.go", "../../tools/log.go"),
            ("server.go", "server.go"),
            ("/home/u/code2/log.go", "/home/u/code2/log.go"),
            (
                "/home/u/code/.go/pkg/mod/acme.com/lib@v1.2.0/log.go",
                "/home/u/code/.go/pkg/mod/acme.com/lib@v1.2.0/log.go",
            ),
        ] {
            assert_eq!(shown(root, file), name);
        }
    }

    #[test]
    fn names_for_people() {
        for (function, name) in [
            ("(*h/a/pkg.Type[h/b.T[int]]).Method$1", "Type.Method"),
            ("h/a/pkg.Func", "Func"),
            ("(h/a.T).M", "T.M"),
            ("h/a/pkg.Gen[h/b.T]", "Gen"),
            ("src/routes/[id]/cart.ts:Cart.add", "Cart.add"),
            ("src/cart.ts:load$2", "load"),
            ("src/cart.ts:$store", "$store"),
        ] {
            assert_eq!(plain_name(function), name);
        }
        assert_eq!(
            with_package("(*h/a/pkg.Type[map[string]int]).Method[h/b.T]"),
            "pkg.Type.Method"
        );
        assert_eq!(
            with_package("src/routes/(app)/cart.ts:Cart.add$1"),
            "cart.ts:Cart.add"
        );
        // a folder of SvelteKit and Next.js is no type argument
        for name in ["src/routes/a/[id]/+server.ts:GET", "h/a.T"] {
            assert_eq!(without_type_arguments(name), name);
        }
        assert_eq!(
            without_key(&format!("h.{}.pb.Ledger/Add", "ab".repeat(32))),
            "pb.Ledger/Add"
        );
    }

    #[test]
    fn the_finding_of_the_text_speaks_for_a_log_line() {
        // level, guesses, steps, index of the finding
        let marked_text = (Level::Likely, 0, 4, 1);
        let guessed_text = (Level::Guess, 1, 4, 2);
        let data = (Level::Sure, 0, 4, 3);
        let choose = |found: &[(Quality, bool)]| {
            let mut best = BestOfField::default();
            for &(quality, is_data) in found {
                best.add(quality, is_data);
            }
            best.choose()
        };
        assert_eq!(
            choose(&[(data, true), (marked_text, false)]),
            Some(marked_text)
        );
        // the text has only a guess, but the data arrives for sure
        assert_eq!(choose(&[(guessed_text, false), (data, true)]), Some(data));
        assert_eq!(choose(&[(data, true)]), Some(data));
        assert_eq!(
            choose(&[(guessed_text, false), (marked_text, false)]),
            Some(marked_text)
        );
        assert_eq!(choose(&[]), None);
    }

    #[test]
    fn the_text_of_a_step_has_no_internal_numbers() {
        assert_eq!(
            without_numbers("call fmt.Sprint (site 12, line 7) more"),
            "call fmt.Sprint"
        );
        assert_eq!(
            without_numbers("n12 -> n14 through x -> (line 3)"),
            "through x"
        );
    }

    #[test]
    fn the_messages_of_a_request() {
        let methods: Methods = serde_json::from_str(
            r#"{"entries": [{"func": "f", "kind": "grpc", "contract": "c", "params": [[1, "*a.Order"]]}],
                "types": {"a.Order": {"Items": "[]*a.Item"}, "a.Order_Card": {"Card": "a.Card"}, "a.Item": {}, "a.Card": {},
                          "a.Event": {}}}"#,
        )
        .unwrap();
        let mut parts: Vec<_> = request_parts(&methods).into_iter().collect();
        parts.sort();
        assert_eq!(parts, ["a.Card", "a.Item", "a.Order", "a.Order_Card"]);
    }

    /// A folder with the results of one small service `orders`: the method `Buy` writes a field of its request to a
    /// log (two findings) and to a request of `billing`, and a function reads a message.
    struct Folder(std::path::PathBuf);

    impl Folder {
        fn new(name: &str, format: &str) -> Folder {
            let folder = std::env::temp_dir()
                .join(format!("panopticode-results-{name}-{}", std::process::id()));
            let service = folder.join("orders");
            std::fs::create_dir_all(&service).unwrap();
            let methods = serde_json::json!({
                "entries": [{"func": "(*acme.com/orders/app.Server).Buy", "file": "app/server.go", "line": 5,
                             "kind": "grpc", "contract": "c1", "params": [[1, "*a.Order"]]}],
                "fields": {"a.Order": {"ID": "1", "Email": "2"}},
                "types": {"a.Order": {"ID": "string", "Email": "string"}}});
            std::fs::write(service.join(METHODS), methods.to_string()).unwrap();
            let hop = |kind: u32, function: u32, file: u32, line: u32, text: u32| {
                serde_json::json!([
                    0, kind, function, 0, file, line, text, null, null, null, 0, 0, 0, 0, 0, 0, 0
                ])
            };
            let finding =
                |source: [u32; 4], sink: [u32; 6], tier: u32, guesses: &[u32], route: &[u32]| {
                    serde_json::json!([
                        source,
                        sink,
                        [],
                        0,
                        tier,
                        guesses,
                        [],
                        [],
                        false,
                        true,
                        [],
                        route,
                        true,
                        [],
                        true,
                        false,
                        false,
                        null,
                        [],
                        [],
                        0,
                        0,
                        [],
                        false,
                        []
                    ])
                };
            let doc = serde_json::json!({
            "format": format, "version": flow::cli::FINDINGS_VERSION,
            "files": ["", "app/server.go", "app/log.go"],
            "functions": ["(*acme.com/orders/app.Server).Buy", "acme.com/orders/app.write", "acme.com/orders/app.listen",
                          "acme.com/orders/app.page[int]$1", "acme.com/orders/app.page[string]$1"],
            "strings": ["", "endpoint grpc @ fa%2eOrder%23ID", "endpoint grpc @ fa%2eOrder%23Email", "log.Print", "log",
                        "rpc|pb.Billing/Charge|1|Payer", "(*a.Event).GetText", "dispatch: a guess",
                        "dispatch: the object is a T, one of several types", "step", "seed", "read x (line 5)", "pass y"],
            "hop_fields": flow::cli::HOP_FIELDS, "finding_fields": flow::cli::FINDING_FIELDS,
            "source_fields": flow::cli::SOURCE_FIELDS, "sink_fields": flow::cli::SINK_FIELDS,
            "hops": [hop(10, 0, 1, 5, 0), hop(9, 0, 1, 5, 11), hop(9, 0, 1, 5, 12), hop(9, 1, 2, 9, 12), hop(9, 1, 0, 0, 12)],
            "alt_fields": [], "alts": [],
            "findings": [
                finding([1, 1, 5, 0], [3, 4, 2, 9, 1, 0], 2, &[7], &[0, 1, 3]),
                finding([1, 1, 5, 0], [3, 4, 2, 9, 1, 1], 1, &[8], &[0, 1, 2, 3, 4]),
                finding([2, 1, 5, 0], [3, 4, 2, 9, 1, 0], 2, &[7], &[0, 1, 3]),
                finding([1, 1, 5, 0], [3, 5, 1, 7, 0, 1], 1, &[], &[0, 1]),
                finding([6, 1, 30, 2], [3, 4, 2, 9, 1, 0], 1, &[], &[]),
                finding([6, 1, 40, 3], [3, 4, 2, 9, 1, 0], 1, &[], &[]),
                finding([6, 1, 40, 4], [3, 4, 2, 9, 1, 0], 1, &[], &[]),
            ]});
            let mut file = flate2::write::GzEncoder::new(
                File::create(service.join(ROUTES)).unwrap(),
                flate2::Compression::fast(),
            );
            file.write_all(doc.to_string().as_bytes()).unwrap();
            file.finish().unwrap();
            Folder(folder)
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_service_has_its_routes_the_best_first() {
        let folder = Folder::new("routes", flow::cli::FINDINGS_FORMAT);
        assert_eq!(services(&folder.0).unwrap(), ["orders"]);
        let s = Service::load(&folder.0, "orders").unwrap();
        let seen: Vec<_> = s
            .routes
            .iter()
            .map(|r| {
                (
                    r.kind.as_str(),
                    r.level,
                    r.place.to_string(),
                    r.call.as_str(),
                )
            })
            .collect();
        assert_eq!(
            seen,
            [
                ("log", Level::Sure, "app/log.go:9".to_string(), "log.Print"),
                (
                    "call",
                    Level::Sure,
                    "app/server.go:7".to_string(),
                    "pb.Billing/Charge field Payer"
                ),
            ]
        );
        let log = &s.routes[0];
        assert_eq!(
            (log.finding, log.contract.as_str(), log.entry.to_string()),
            (1, "c1", "app/server.go:5".to_string())
        );
        let fields: Vec<_> = log
            .fields
            .iter()
            .map(|f| (f.name.as_str(), f.level, f.finding))
            .collect();
        assert_eq!(fields, [("ID", Level::Sure, 1), ("Email", Level::Guess, 2)]);
        // the note about an object that the engine saw is no guess
        assert!(s.findings[1].guesses.is_empty());
        assert_eq!(
            s.others[0].start,
            Some((StartKind::Message, "a.Event".to_string()))
        );
        // two instances of one generic function are one start
        let functions: Vec<_> = s.others.iter().map(|r| r.method.as_str()).collect();
        assert_eq!(
            functions,
            ["acme.com/orders/app.listen", "acme.com/orders/app.page$1"]
        );
    }

    #[test]
    fn steps_in_one_line_are_one_step() {
        let folder = Folder::new("steps", flow::cli::FINDINGS_FORMAT);
        let s = Service::load(&folder.0, "orders").unwrap();
        let steps: Vec<_> = s
            .steps(1)
            .into_iter()
            .map(|step| (step.file, step.line, step.what))
            .collect();
        let step = |file: &str, line, what: &str| (file.to_string(), line, what.to_string());
        assert_eq!(
            steps,
            [
                step("app/server.go", 5, "read x; pass y"),
                step("app/log.go", 9, "pass y")
            ]
        );
        assert!(s
            .functions(1)
            .contains(&("app/server.go".to_string(), "Server.Buy".to_string())));
        assert!(s.lines(1).contains(&Place {
            file: "app/log.go".into(),
            line: 9
        }));
    }

    #[test]
    fn a_step_is_shown_in_words() {
        for (engine, words) in [
            ("derive DeriveConcat n17 -> n19 (line 48)", "joins texts"),
            (
                "load example.com/shop.mail.To n7 -> n9 (line 41)",
                "reads example.com/shop.mail.To",
            ),
            ("store [] n7 -> n9 (line 41)", "writes an element of a list"),
            (
                "load google.golang.org/grpc.ServerStream.Recv n1 -> n4 (line 12)",
                "reads a message from the stream",
            ),
            (
                "model sink (shop.Orders).Send to /shop.v1.Shop/Watch",
                "ends in (shop.Orders).Send",
            ),
            (
                "model sink (*net/http.Client).Do",
                "ends in (*net/http.Client).Do",
            ),
            (
                "call app.handle (site 3, line 33) row Param(2) -> SinkClass(2) at x",
                "call app.handle",
            ),
        ] {
            assert_eq!(in_words(&without_numbers(engine)), words);
        }
    }

    #[test]
    fn a_wrong_file_and_a_wrong_name_say_what_to_do() {
        let folder = Folder::new("wrong", "other-findings");
        let error = |name| format!("{:#}", Service::load(&folder.0, name).err().unwrap());
        assert!(
            error("orders").contains("scan the service again"),
            "{}",
            error("orders")
        );
        assert!(error("nobody").contains("scan it first"));
    }
}
