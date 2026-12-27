//! Prints routes as text, JSON or SARIF 2.1.0. `scan` calls `routes`; `diff` uses the parts.

use super::ask::{from_root, some_addresses};
use super::names;
use super::results::{
    is_api, kind_of, with_package, without_key, Level, Route, ScanNote, Service, StartKind, KINDS,
};
use super::wires::{self, WHOLE};
use super::{service, Printed, FAILED_ON};
use crate::ids::{hash_parts, hex};
use crate::output::{uri_escape, Format};
use anyhow::Result;
use regex::Regex;
use serde::{Serialize, Serializer};
use serde_json::{json, Value};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::io::Write;
use std::sync::LazyLock;

/// Lines of routes that the text shows for one service.
const TEXT_LINES: usize = 50;
/// Field names that one text line lists, and the characters that they can take together.
const TEXT_FIELDS: usize = 6;
const TEXT_FIELD_CHARS: usize = 90;
/// Characters of a guess in a text line.
const TEXT_GUESS: usize = 100;
/// The kind of a route that ends at a request to another service. It is no problem by itself.
const CALL: &str = "call";
/// The class of the data inside of a log line that is no text.
const LOG_DATA: &str = "log_data";
/// The key of `scan.json` that lists all classes of the rule files of the scan.
pub const CLASSES: &str = "classes";

/// A service that has no result, and why.
#[derive(Serialize)]
pub struct Failed<'s> {
    pub name: &'s str,
    pub reason: &'s str,
}

/// The routes of one or more services, for `scan`. Gives the exit code: 0, or 3 when --fail-on matched.
pub fn routes(
    services: &[Service],
    no_result: &[Failed],
    how: &Printed,
    out: &mut dyn Write,
) -> Result<i32> {
    let fail_on = how
        .fail_on
        .as_deref()
        .map(|spec| FailOn::parse(spec, &known_classes(services)))
        .transpose();
    let fail_on = match fail_on {
        Ok(fail_on) => fail_on,
        Err(message) => {
            eprintln!("error: {message}");
            return Ok(2);
        }
    };
    let printed = match how.format {
        Format::Text => text(services, how.guesses, out),
        Format::Json => json_document(services, no_result, how.guesses, out),
        Format::Sarif => sarif(services, how.guesses, out),
    };
    let is_cut = is_cut(&printed);
    if !is_cut {
        printed?;
    }
    let Some(fail_on) = fail_on else { return Ok(0) };
    let failed: usize = services
        .iter()
        .map(|service| {
            all_routes(service)
                .filter(|r| is_shown(r, how.guesses) && fail_on.matches(service, r))
                .count()
        })
        .sum();
    if failed == 0 {
        return Ok(0);
    }
    // the routes come before this line; the caller reports an error of the output
    let _ = out.flush();
    eprintln!(
        "--fail-on: {}",
        count(failed, "route matches", "routes match")
    );
    Ok(FAILED_ON)
}

/// Did the reader stop early, for example `| head`? It has enough: that is no error.
pub fn is_cut(printed: &Result<()>) -> bool {
    use std::io::{Error, ErrorKind};
    let is_pipe = |e: &(dyn std::error::Error + 'static)| {
        let plain = e.downcast_ref::<Error>().map(Error::kind);
        let json = e.downcast_ref::<serde_json::Error>();
        plain.or_else(|| json.and_then(serde_json::Error::io_error_kind))
            == Some(ErrorKind::BrokenPipe)
    };
    printed.as_ref().is_err_and(|e| e.chain().any(is_pipe))
}

fn all_routes(service: &Service) -> impl Iterator<Item = &Route> {
    service.routes.iter().chain(&service.others)
}

fn is_shown(route: &Route, guesses: bool) -> bool {
    guesses || route.level.strong()
}

// ---- what a route is

/// The class of the end of a route, as `--fail-on` and SARIF name it. A log line with only data in it is also `log`.
pub(crate) fn class_of<'s>(service: &'s Service, route: &'s Route) -> &'s str {
    if route.kind == CALL || route.kind == "log" {
        return &route.kind;
    }
    &service.findings[route.finding].sink_class
}

/// Does a check or a conversion on the way make the data harmless for this place, for each of these fields of the route?
pub(crate) fn is_checked(service: &Service, route: &Route, guesses: bool) -> bool {
    let mut fields = route
        .fields
        .iter()
        .filter(|f| guesses || f.level.strong())
        .peekable();
    if fields.peek().is_none() {
        return !service.findings[route.finding].plain;
    }
    fields.all(|f| !service.findings[f.finding].plain)
}

/// The checks and conversions on the way of the shown fields.
fn checks_of(service: &Service, route: &Route, guesses: bool) -> BTreeSet<String> {
    let shown = route.fields.iter().filter(|f| guesses || f.level.strong());
    shown
        .map(|f| f.finding)
        .chain([route.finding])
        .flat_map(|f| service.findings[f].value_types.iter().cloned())
        .collect()
}

/// The names of the fields that arrive. An empty list: the whole input, or one value.
fn field_names(route: &Route, guesses: bool) -> Vec<&str> {
    route
        .fields
        .iter()
        .filter(|f| guesses || f.level.strong())
        .map(|f| f.name.as_str())
        .filter(|name| !name.is_empty() && *name != WHOLE)
        .collect()
}

/// `grpc`, `graphql`, `http`, `handler`, `message`, `value`.
fn start_kind<'s>(service: &'s Service, route: &Route) -> &'s str {
    match &route.start {
        Some((StartKind::Http, _)) => "http",
        Some((StartKind::Handler, _)) => "handler",
        Some((StartKind::Message, _)) => "message",
        Some((StartKind::Value, _)) => "value",
        None => service
            .methods
            .entries
            .iter()
            .find(|e| is_api(&e.kind) && e.contract == route.contract && e.func == route.method)
            .map_or("grpc", |e| &e.kind),
    }
}

/// A path of a file of a library, from the folder of the packages on: `acme.com/lib@v1.2.0/log.go`,
/// `@acme/log/dist/index.js`.
pub(crate) fn library_path(file: &str) -> Option<&str> {
    let is_folder = |(before, _): &(&str, &str)| before.is_empty() || before.ends_with('/');
    let package = file.rsplit_once("node_modules/").filter(is_folder);
    if let Some((_, path)) = package {
        return Some(path);
    }
    if !file.starts_with('/') || !file.contains('@') {
        return None;
    }
    file.rsplit_once("/mod/").map(|(_, path)| path)
}

// ---- ids

/// A route with the id that the output gives it.
pub(crate) struct Found<'s> {
    pub route: &'s Route,
    pub id: String,
}

/// All routes of a service (the shown ones and the others), each with its id. The id does not use line numbers, so
/// that it stays when code above a route changes. Routes that are the same in all other ways get a counter, in the
/// order of their lines.
pub(crate) fn found_routes(service: &Service) -> Vec<Found<'_>> {
    let routes: Vec<&Route> = all_routes(service).collect();
    let identities: Vec<Vec<String>> = routes.iter().map(|r| identity(service, r)).collect();
    let mut order: Vec<usize> = (0..routes.len()).collect();
    order.sort_by_key(|&i| {
        (
            &identities[i],
            routes[i].place.line,
            routes[i].entry.line,
            i,
        )
    });
    let mut counters = vec![0usize; routes.len()];
    for pair in order.windows(2) {
        if identities[pair[0]] == identities[pair[1]] {
            counters[pair[1]] = counters[pair[0]] + 1;
        }
    }
    routes
        .into_iter()
        .zip(identities)
        .zip(counters)
        .map(|((route, mut identity), counter)| {
            identity.push(counter.to_string());
            let parts: Vec<&[u8]> = identity.iter().map(|p| p.as_bytes()).collect();
            let mut id = hex(&hash_parts(&parts));
            id.truncate(32);
            Found { route, id }
        })
        .collect()
}

fn identity(service: &Service, route: &Route) -> Vec<String> {
    let unnumbered = names::without_numbers;
    let finding = &service.findings[route.finding];
    let start = match &route.start {
        None => route.contract.clone(),
        Some((_, name)) => match names::in_file(&route.method) {
            // the numbers of the functions without a name change when the code gets one more of them
            Some((file, method)) => match route.addresses.as_slice() {
                [] => format!("{file}:{} {}", unnumbered(method), unnumbered(name)),
                all => format!("{file} {}", all.join(", ")),
            },
            None => format!("{} {name}", route.method),
        },
    };
    let end = match wires::called(&finding.sink_class) {
        Some(called) => [route.to.clone(), called.field.to_string()],
        None => [finding.sink_rule.clone(), finding.sink_arg.to_string()],
    };
    let file = library_path(&route.place.file).unwrap_or(&route.place.file);
    let [end_name, end_argument] = end;
    vec![
        service.name.clone(),
        route.kind.clone(),
        class_of(service, route).to_string(),
        start,
        route
            .fields
            .first()
            .map_or(String::new(), |f| f.name.clone()),
        file.to_string(),
        match names::in_file(&finding.sink_function) {
            Some((_, name)) => unnumbered(name).to_string(),
            None => finding.sink_function.clone(),
        },
        end_name,
        end_argument,
    ]
}

// ---- --fail-on

/// All classes of ends that these services can have: the classes of the rule files of their scans, and of their
/// findings.
pub(crate) fn known_classes(services: &[Service]) -> BTreeSet<String> {
    let mut known = BTreeSet::new();
    for service in services {
        known.extend(classes_of(&service.scan).map(String::from));
        let found = service.findings.iter().map(|f| &f.sink_class);
        known.extend(found.filter(|c| wires::called(c).is_none()).cloned());
    }
    known
}

/// The classes of the rule files of one scan.
pub(crate) fn classes_of(note: &ScanNote) -> impl Iterator<Item = &str> {
    let classes = note.more.get(CLASSES).and_then(Value::as_array);
    classes.into_iter().flatten().filter_map(Value::as_str)
}

/// The classes that the texts of rule files name. `scan` writes them to `scan.json` under the key `CLASSES`.
pub fn rule_classes<'a>(texts: impl IntoIterator<Item = &'a str>) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();
    for text in texts {
        let Ok(file) = toml::from_str::<toml::Table>(text) else {
            continue;
        };
        for (table, rows) in &file {
            let key = if table == "class" { "name" } else { "class" };
            let rows = rows.as_array().into_iter().flatten();
            let named = rows.filter_map(|row| row.get(key)?.as_str());
            classes.extend(
                named
                    .filter(|c| wires::called(c).is_none())
                    .map(String::from),
            );
        }
    }
    classes
}

/// `--fail-on`: the classes of routes that fail the run.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum FailOn {
    Any,
    Classes(BTreeSet<String>),
}

impl FailOn {
    /// `any`, or a comma-separated list of classes of `known`. An unknown class is an error: a typo must not make a
    /// pipeline pass.
    pub fn parse(spec: &str, known: &BTreeSet<String>) -> std::result::Result<FailOn, String> {
        let items: Vec<&str> = spec
            .split(',')
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .collect();
        if items.is_empty() {
            return Err("--fail-on needs `any` or a comma-separated list of classes".into());
        }
        if items.contains(&"any") {
            return Ok(FailOn::Any);
        }
        let unknown: Vec<String> = items
            .iter()
            .filter(|c| !known.contains(**c))
            .map(|c| format!("{c:?}"))
            .collect();
        if !unknown.is_empty() {
            let known: Vec<&str> = known.iter().map(String::as_str).collect();
            return Err(format!(
                "--fail-on: unknown class {}. Give `any`, or classes from this list: {}",
                unknown.join(", "),
                known.join(", ")
            ));
        }
        Ok(FailOn::Classes(
            items.into_iter().map(String::from).collect(),
        ))
    }

    /// Does this route fail the run? The caller gives only shown routes. A route that a check marks never does.
    pub fn matches(&self, service: &Service, route: &Route) -> bool {
        if is_checked(service, route, !route.level.strong()) {
            return false;
        }
        match self {
            FailOn::Any => route.kind != CALL,
            FailOn::Classes(classes) => {
                classes.contains(class_of(service, route))
                    || (route.kind == "log" && !route.text && classes.contains(LOG_DATA))
            }
        }
    }
}

// ---- text

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// Names come from the scanned code: a control character must not reach the terminal.
fn clean(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// A guess of the engine without the folders of the import paths.
fn short_guess(guess: &str) -> String {
    static FOLDERS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?:[\w.@-]*/)+").unwrap());
    let short = FOLDERS.replace_all(guess, "");
    match short.char_indices().nth(TEXT_GUESS) {
        Some((end, _)) => format!("{}...", &short[..end]),
        None => short.into_owned(),
    }
}

fn shown_place(file: &str, line: u32) -> String {
    format!("{}:{line}", library_path(file).unwrap_or(file))
}

fn kind_rank(kind: &str) -> usize {
    KINDS.iter().position(|k| *k == kind).unwrap_or(KINDS.len())
}

/// The line that begins the block of a start.
fn start_line(service: &Service, route: &Route) -> String {
    let function = with_package(&route.method);
    let address = match route.addresses.as_slice() {
        [] => String::new(),
        all => format!(" of {}", some_addresses(all)),
    };
    let what = match &route.start {
        None => {
            let kind = match start_kind(service, route) {
                "graphql" => "GraphQL",
                _ => "gRPC",
            };
            format!("{kind} {function}")
        }
        Some((StartKind::Http, _)) => format!("HTTP handler {function}{address}"),
        Some((StartKind::Handler, _)) => format!("handler {function}{address}"),
        Some((StartKind::Message, name)) => {
            format!("message {}, read in {function}", with_package(name))
        }
        Some((StartKind::Value, name)) => {
            format!("value of {}, read in {function}", with_package(name))
        }
    };
    clean(&format!(
        "{what}  ({})",
        shown_place(&route.entry.file, route.entry.line)
    ))
}

/// As many of the names as fit into a text line, at least one.
fn field_list(names: &[&str]) -> String {
    let (mut listed, mut chars) = (0, 0);
    for name in names.iter().take(TEXT_FIELDS) {
        chars += name.chars().count() + 2;
        if listed > 0 && chars > TEXT_FIELD_CHARS {
            break;
        }
        listed += 1;
    }
    let list = names[..listed].join(", ");
    match names.len() - listed {
        0 => list,
        more => format!("{list} and {more} more"),
    }
}

/// What arrives in the fields of a called method: `Payer <- Email, Note`. The first name is the field of the called
/// method; without the arrow, the start has no names of fields.
fn filled_fields(routes: &[&Route], guesses: bool) -> Vec<String> {
    let mut filled: Vec<String> = Vec::new();
    for route in routes {
        let Some((_, field)) = &route.called else {
            continue;
        };
        let field = if field.is_empty() {
            "the request"
        } else {
            field
        };
        let from = field_names(route, guesses);
        let words = match from.len() {
            0 => field.to_string(),
            1 => format!("{field} <- {}", from[0]),
            _ => format!("{field} <- ({})", field_list(&from)),
        };
        if !filled.contains(&words) {
            filled.push(words);
        }
    }
    filled
}

/// The line of one place, with the kind in a column of `width` letters. `routes` end at the same place; the data comes
/// from the same start, but it can be read at more than one line. The first of them is the best.
fn place_line(service: &Service, routes: &[&Route], guesses: bool, width: usize) -> String {
    let route = routes[0];
    let mut line = format!(
        "  {:width$}  {}",
        route.kind,
        shown_place(&route.place.file, route.place.line)
    );
    if let Some((method, _)) = &route.called {
        let filled = filled_fields(routes, guesses);
        let filled: Vec<&str> = filled.iter().map(String::as_str).collect();
        line.push_str(&format!(
            "  to {}: {}",
            without_key(method),
            field_list(&filled)
        ));
    } else {
        let mut fields: Vec<&str> = Vec::new();
        for name in routes.iter().flat_map(|r| field_names(r, guesses)) {
            if !fields.contains(&name) {
                fields.push(name);
            }
        }
        if !fields.is_empty() {
            line.push_str(&format!("  <- {}", field_list(&fields)));
        }
    }
    let checked = routes.iter().all(|r| is_checked(service, r, guesses));
    // a route with a mark is never `sure`: the mark says it better
    if route.level > Level::Likely || (route.level == Level::Likely && !checked) {
        line.push_str(&format!("  [{}]", route.level.word()));
    }
    if checked {
        line.push_str("  [checked]");
    }
    let found = &service.findings[route.finding].guesses;
    if let Some(guess) = found.first().filter(|_| !route.level.strong()) {
        line.push_str(&format!("  guess: {}", short_guess(guess)));
        if found.len() > 1 {
            line.push_str(&format!(" (+{} more)", found.len() - 1));
        }
    }
    clean(&line)
}

/// The places of one start. Each line of the text has the routes of one place.
struct Block<'s> {
    head: String,
    lines: Vec<Vec<&'s Route>>,
}

/// Takes the most important places that fit into `TEXT_LINES` lines, and joins them by their start. The blocks are in
/// the order of their most important places. Also gives the number of routes in them.
fn blocks<'s>(
    service: &'s Service,
    mut shown: Vec<&'s Route>,
    guesses: bool,
) -> (Vec<Block<'s>>, usize) {
    shown.sort_by_cached_key(|r| {
        (
            kind_rank(&r.kind),
            r.level,
            r.method.clone(),
            r.place.clone(),
        )
    });
    let mut blocks: Vec<Block> = Vec::new();
    let mut by_start = HashMap::new();
    let mut by_place: HashMap<_, (usize, usize)> = HashMap::new();
    let (mut lines, mut taken) = (0, 0);
    for route in shown {
        let start = (&route.contract, start_name(route), &route.method);
        // a request to another service has one line for all fields that arrive in the same way
        let call = route.called.as_ref().map(|(method, _)| {
            let checked = is_checked(service, route, guesses);
            (method, route.level, checked)
        });
        let place = (start, &route.kind, &route.place, call);
        if let Some(&(block, line)) = by_place.get(&place) {
            blocks[block].lines[line].push(route);
            taken += 1;
            continue;
        }
        let number = by_start.get(&start).copied();
        let cost = if number.is_some() { 1 } else { 2 };
        if lines + cost > TEXT_LINES {
            continue;
        }
        lines += cost;
        taken += 1;
        let number = number.unwrap_or_else(|| {
            by_start.insert(start, blocks.len());
            blocks.push(Block {
                head: start_line(service, route),
                lines: Vec::new(),
            });
            blocks.len() - 1
        });
        by_place.insert(place, (number, blocks[number].lines.len()));
        blocks[number].lines.push(vec![route]);
    }
    (blocks, taken)
}

fn start_name(route: &Route) -> Option<(StartKind, &str)> {
    route
        .start
        .as_ref()
        .map(|(kind, name)| (*kind, name.as_str()))
}

fn text(services: &[Service], guesses: bool, out: &mut dyn Write) -> Result<()> {
    for (number, service) in services.iter().enumerate() {
        if number > 0 {
            writeln!(out)?;
        }
        service_text(service, guesses, out)?;
    }
    Ok(())
}

fn service_text(service: &Service, guesses: bool, out: &mut dyn Write) -> Result<()> {
    let name = clean(&service.name);
    let total = all_routes(service).count();
    let strong = all_routes(service).filter(|r| r.level.strong()).count();
    let methods: HashSet<&str> = service
        .methods
        .entries
        .iter()
        .filter(|e| is_api(&e.kind) && !e.contract.is_empty())
        .map(|e| e.contract.as_str())
        .collect();
    let methods = match methods.len() {
        0 => String::new(),
        n => format!(", {}", count(n, "API method", "API methods")),
    };
    writeln!(
        out,
        "{name}: {}, {strong} strong{methods}",
        count(total, "route", "routes")
    )?;
    let shown: Vec<&Route> = all_routes(service)
        .filter(|r| is_shown(r, guesses))
        .collect();
    let number_shown = shown.len();
    let (blocks, taken) = blocks(service, shown, guesses);
    for block in &blocks {
        writeln!(out, "\n{}", block.head)?;
        let kinds = block.lines.iter().map(|routes| routes[0].kind.len());
        let width = kinds.max().unwrap_or(0).max(5);
        for routes in &block.lines {
            writeln!(out, "{}", place_line(service, routes, guesses, width))?;
        }
    }
    let mut notes = Vec::new();
    if number_shown > taken {
        let guesses = if guesses { " --guesses" } else { "" };
        notes.push(format!(
            "{} not listed here. To see them: --format json{guesses}, or `panopticode ask api {name} <method>`.",
            count(number_shown - taken, "more route is", "more routes are")
        ));
    }
    if blocks
        .iter()
        .flat_map(|b| &b.lines)
        .any(|routes| routes.iter().all(|r| is_checked(service, r, guesses)))
    {
        notes.push(
            "[checked]: a check or a conversion on the way makes the data harmless for this place."
                .into(),
        );
    }
    if !guesses && total > strong {
        notes.push(format!(
            "Not shown: {} with a guess (--guesses shows them).",
            count(total - strong, "route", "routes")
        ));
    }
    if !service.always.is_empty() {
        let places: Vec<String> = service
            .always
            .iter()
            .take(4)
            .map(|(kind, place)| format!("{kind} {}", shown_place(&place.file, place.line)))
            .collect();
        notes.push(clean(&format!(
            "An interceptor also sends each whole gRPC request to: {}{}. The routes do not repeat this.",
            places.join(", "),
            if service.always.len() > 4 { ", ..." } else { "" }
        )));
    }
    let missing = service::missing(&service.name, &service.scan);
    notes.extend(missing.iter().map(|m| clean(m)));
    if total == 0 {
        let mut note = String::from("No route found.");
        let entries = service.methods.entries.iter();
        let starts: BTreeSet<&str> = entries
            .filter(|e| is_api(&e.kind) || e.kind == "http")
            .map(|e| e.func.as_str())
            .collect();
        if !starts.is_empty() {
            note += &format!(
                " Requests come in at {} (see `panopticode ask starts {name}`), but the scan finds no way from there to \
                 an end. Rules of your own can name more ends (--rules).",
                count(starts.len(), "place", "places")
            );
        } else if service.methods.entries.is_empty() {
            note += " A route starts where a request or a message comes in, and the scan sees no gRPC method, GraphQL \
                     resolver or HTTP route in this code. Rules of your own can name other starts (--rules).";
        }
        let frontend = service.scan.more.get("frontend");
        let left_out = frontend.and_then(|f| f.get("left_out")?.as_u64());
        if let Some(number @ 1..) = left_out {
            note += &format!(
                " {} not read, because of `pb`, `mock`, `mocks` or `testdata` in the path.",
                count(number as usize, "package was", "packages were")
            );
        }
        notes.push(note);
    }
    if !notes.is_empty() {
        writeln!(out)?;
        for note in notes {
            writeln!(out, "{note}")?;
        }
    }
    Ok(())
}

// ---- JSON

/// Serializes the items as a list while it makes them, so that a large result is not in memory two times.
struct Lazy<F>(F);

impl<F, I> Serialize for Lazy<F>
where
    F: Fn() -> I,
    I: Iterator,
    I::Item: Serialize,
{
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        serializer.collect_seq((self.0)())
    }
}

/// The output of `scan --format json`.
#[derive(Serialize)]
struct Document<'s, S> {
    /// Version of this format
    version: u32,
    /// The services without a result: nothing is known about them
    #[serde(skip_serializing_if = "<[Failed]>::is_empty")]
    no_result: &'s [Failed<'s>],
    services: S,
}

/// One scanned service.
#[derive(Serialize)]
struct ServiceJson<'s, R> {
    name: &'s str,
    /// The repository of the service
    project: &'s str,
    /// The commit that the scan read; empty without git
    commit: &'s str,
    /// The scan read files with changes that are not in the commit
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    changed: bool,
    /// The folder of the service below the root of the repository, with a `/` at its end; empty for the root
    folder: &'s str,
    /// The level of the scan: `all values`, or a smaller one when the service did not fit into the limits
    level: &'s str,
    /// Functions that were too large for the limits
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    too_large: &'s [String],
    /// Files with a syntax error
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    broken_files: &'s [String],
    /// Places that get each whole gRPC request, because an interceptor runs before each method
    #[serde(skip_serializing_if = "Vec::is_empty")]
    always: Vec<AlwaysJson<'s>>,
    routes: R,
}

#[derive(Serialize)]
struct AlwaysJson<'s> {
    kind: &'s str,
    file: &'s str,
    line: u32,
}

/// All ways from one start to one place.
#[derive(Serialize)]
pub(crate) struct RouteJson<'s> {
    /// The same for the same route in a later scan, also when lines move
    id: String,
    /// `sure`, `likely`, `guess` or `weak`
    level: Level,
    /// `sql`, `exec`, `file`, `http`, `queue`, `log`, `cache`, `call`, or the class of an own rule
    kind: &'s str,
    /// The class of the rule, as `--fail-on` takes it
    class: &'s str,
    start: StartJson<'s>,
    end: EndJson<'s>,
    /// The way of the data, from the start to the end
    steps: Vec<StepJson>,
    /// The steps that the engine cannot prove, on the best way
    guesses: &'s [String],
    /// Checks and conversions on the way, for example `number` or `closed_set`
    checks: BTreeSet<String>,
    /// A check or a conversion on the way makes the data harmless for this place
    checked: bool,
}

#[derive(Serialize)]
struct StartJson<'s> {
    /// `grpc`, `graphql`, `http`, `handler`, `message` or `value`
    kind: &'s str,
    /// The function where the data comes in
    method: &'s str,
    /// The key of the contract of an API method; empty for other starts
    contract: &'s str,
    /// How a caller reaches a handler: `GET /users/{}`
    #[serde(skip_serializing_if = "<[String]>::is_empty")]
    addresses: &'s [String],
    /// The fields of the input that arrive. Empty: the whole input, or one value
    fields: Vec<&'s str>,
}

#[derive(Serialize)]
struct EndJson<'s> {
    /// From the folder of the service (see `folder`); absolute for a file of a library
    file: &'s str,
    line: u32,
    function: &'s str,
    /// The function that the rule of the end names, or the called method of another service
    rule: &'s str,
    /// Only for the kind `call`
    #[serde(skip_serializing_if = "Option::is_none")]
    called: Option<CalledJson<'s>>,
}

/// The field of a request to another service.
#[derive(Serialize)]
struct CalledJson<'s> {
    /// The same key as `start.contract` of the routes of the called service
    contract: &'s str,
    /// Empty: the whole request
    field: &'s str,
}

#[derive(Serialize)]
struct StepJson {
    file: String,
    line: u32,
    function: String,
    what: String,
}

pub(crate) fn route_json<'s>(
    service: &'s Service,
    found: &Found<'s>,
    guesses: bool,
) -> RouteJson<'s> {
    let route = found.route;
    let finding = &service.findings[route.finding];
    RouteJson {
        id: found.id.clone(),
        level: route.level,
        kind: &route.kind,
        class: class_of(service, route),
        start: StartJson {
            kind: start_kind(service, route),
            method: &route.method,
            contract: &route.contract,
            addresses: &route.addresses,
            fields: field_names(route, guesses),
        },
        end: EndJson {
            file: &route.place.file,
            line: route.place.line,
            function: &finding.sink_function,
            rule: match &route.called {
                Some((method, _)) => without_key(method),
                None => &route.call,
            },
            called: route.called.as_ref().map(|(_, field)| CalledJson {
                contract: &route.to,
                field,
            }),
        },
        steps: service
            .steps(route.finding)
            .into_iter()
            .map(|step| StepJson {
                file: step.file,
                line: step.line,
                function: step.function,
                what: step.what,
            })
            .collect(),
        guesses: &finding.guesses,
        checks: checks_of(service, route, guesses),
        checked: is_checked(service, route, guesses),
    }
}

fn json_document(
    services: &[Service],
    no_result: &[Failed],
    guesses: bool,
    out: &mut dyn Write,
) -> Result<()> {
    let services = Lazy(|| {
        services.iter().map(move |service| ServiceJson {
            name: &service.name,
            project: &service.scan.project,
            commit: &service.scan.commit,
            changed: service.scan.changed,
            folder: &service.scan.folder,
            level: &service.scan.level,
            too_large: &service.scan.too_large,
            broken_files: &service.scan.broken_files,
            always: service
                .always
                .iter()
                .map(|(kind, place)| AlwaysJson {
                    kind,
                    file: &place.file,
                    line: place.line,
                })
                .collect(),
            routes: Lazy(move || {
                found_routes(service)
                    .into_iter()
                    .filter(move |f| is_shown(f.route, guesses))
                    .map(move |f| route_json(service, &f, guesses))
            }),
        })
    });
    write_json(
        &Document {
            version: 1,
            no_result,
            services,
        },
        out,
    )
}

pub(crate) fn write_json(document: &impl Serialize, out: &mut dyn Write) -> Result<()> {
    let mut out = std::io::BufWriter::new(out);
    serde_json::to_writer_pretty(&mut out, document)?;
    writeln!(out)?;
    out.flush()?;
    Ok(())
}

// ---- SARIF

/// The base of paths of files of the repository, and of files in the module cache of Go.
const SOURCE_ROOT: &str = "%SRCROOT%";
const MODULE_CACHE: &str = "GOMODCACHE";

/// `folder`: the folder of the service below the root of the repository. Code scanning tools need paths from the root.
fn physical(folder: &str, file: &str, line: u32) -> Value {
    // the folders `node_modules` are in the repository
    let in_cache = library_path(file).filter(|_| !file.contains("node_modules/"));
    let artifact = match in_cache {
        Some(path) => json!({ "uri": uri_escape(path), "uriBaseId": MODULE_CACHE }),
        None if file.starts_with('/') => json!({ "uri": format!("file://{}", uri_escape(file)) }),
        None => {
            json!({ "uri": uri_escape(&from_root(folder, file)), "uriBaseId": SOURCE_ROOT })
        }
    };
    let mut location = json!({ "artifactLocation": artifact });
    if line > 0 {
        location["region"] = json!({ "startLine": line });
    }
    location
}

fn end_words(kind: &str) -> String {
    match kind {
        "sql" => "the text of an SQL statement".into(),
        "exec" => "a command".into(),
        "html" => "the HTML of a page".into(),
        "redirect" => "the address of a redirect".into(),
        "file" => "the path of a file".into(),
        "file_data" => "the content of a file".into(),
        "http" => "the address of an outgoing HTTP request".into(),
        "http_data" => "the headers or the body of an outgoing HTTP request".into(),
        "queue" => "a message in a queue".into(),
        "log" => "a log line".into(),
        "cache" => "a cache".into(),
        "search" => "a search request".into(),
        "database" => "a value for the database".into(),
        other => format!("a `{other}` sink"),
    }
}

fn message(route: &Route, guesses: bool) -> String {
    let fields = field_names(route, guesses);
    let data = match fields.len() {
        0 => "Data".to_string(),
        1 => format!("The field `{}`", fields[0]),
        _ => format!("The fields `{}`", fields.join("`, `")),
    };
    let verb = if fields.len() > 1 { "reach" } else { "reaches" };
    let function = with_package(&route.method);
    let address = match route.addresses.as_slice() {
        [] => String::new(),
        all => format!(" `{}`", some_addresses(all)),
    };
    let origin = match &route.start {
        None => format!("of the API method `{function}`"),
        Some((StartKind::Http, _)) => format!("of the HTTP request{address} of `{function}`"),
        Some((StartKind::Handler, _)) => format!("of the input{address} of `{function}`"),
        Some((StartKind::Message, name)) => {
            format!(
                "of the message `{}`, read in `{function}`,",
                with_package(name)
            )
        }
        Some((StartKind::Value, name)) => {
            format!(
                "of the value of `{}`, read in `{function}`,",
                with_package(name)
            )
        }
    };
    format!(
        "{data} {origin} {verb} {} at {}.",
        end_words(&route.kind),
        shown_place(&route.place.file, route.place.line)
    )
}

/// The SARIF result of one route. The caller does not give calls of other services.
pub(crate) fn sarif_result(service: &Service, found: &Found, guesses: bool) -> Value {
    let route = found.route;
    let folder = service.scan.folder.as_str();
    let steps = service.steps(route.finding);
    // a guess has no place of its own, and the viewers show only a step with a place: it gets the place before it
    let mut place = steps
        .iter()
        .find(|step| !step.file.is_empty())
        .map_or((&route.place.file, route.place.line), |step| {
            (&step.file, step.line)
        });
    let mut flow: Vec<Value> = Vec::with_capacity(steps.len());
    for step in &steps {
        if !step.file.is_empty() {
            place = (&step.file, step.line);
        }
        let what = format!("{}: {}", with_package(&step.function), step.what);
        flow.push(json!({ "location": {
            "message": { "text": what },
            "physicalLocation": physical(folder, place.0, place.1),
        } }));
    }
    let mut result = json!({
        "ruleId": class_of(service, route),
        "level": if route.level.strong() { "warning" } else { "note" },
        "message": { "text": message(route, guesses) },
        "locations": [{ "physicalLocation": physical(folder, &route.place.file, route.place.line) }],
        "partialFingerprints": { "panopticodeRoute/v2": found.id },
        "properties": {
            "level": route.level,
            "guesses": service.findings[route.finding].guesses,
            "checks": checks_of(service, route, guesses),
            "checked": is_checked(service, route, guesses),
        },
    });
    if !flow.is_empty() {
        result["codeFlows"] = json!([{ "threadFlows": [{ "locations": flow }] }]);
    }
    result
}

/// One SARIF run: the results of one service.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct SarifRun<R> {
    tool: Value,
    /// Code scanning tools need it to keep the runs of the services apart
    automation_details: Value,
    original_uri_base_ids: Value,
    results: R,
}

/// `classes`: the `ruleId` of each result.
pub(crate) fn sarif_run<R>(service: &str, classes: &BTreeSet<&str>, results: R) -> SarifRun<R> {
    let rules: Vec<Value> = classes
        .iter()
        .map(|class| {
            json!({
                "id": class,
                "name": class,
                "shortDescription": { "text": format!("Data from outside reaches {}", end_words(kind_of(class))) },
                "properties": { "tags": ["security"] },
            })
        })
        .collect();
    SarifRun {
        tool: json!({ "driver": {
            "name": "panopticode",
            "version": env!("CARGO_PKG_VERSION"),
            "informationUri": "https://panopti.org",
            "rules": rules,
        } }),
        automation_details: json!({ "id": format!("panopticode/{service}/") }),
        original_uri_base_ids: json!({
            SOURCE_ROOT: { "description": { "text": "the root of the git repository" } },
            MODULE_CACHE: { "description": { "text": "the module cache of Go" } },
        }),
        results,
    }
}

#[derive(Serialize)]
struct SarifLog<R> {
    #[serde(rename = "$schema")]
    schema: &'static str,
    version: &'static str,
    runs: R,
}

pub(crate) fn write_sarif(runs: impl Serialize, out: &mut dyn Write) -> Result<()> {
    write_json(
        &SarifLog {
            schema: "https://json.schemastore.org/sarif-2.1.0.json",
            version: "2.1.0",
            runs,
        },
        out,
    )
}

fn sarif(services: &[Service], guesses: bool, out: &mut dyn Write) -> Result<()> {
    let is_result = move |r: &Route| r.kind != CALL && is_shown(r, guesses);
    let runs = Lazy(|| {
        services.iter().map(move |service| {
            let classes: BTreeSet<&str> = all_routes(service)
                .filter(|r| is_result(r))
                .map(|r| class_of(service, r))
                .collect();
            let results = Lazy(move || {
                found_routes(service)
                    .into_iter()
                    .filter(move |f| is_result(f.route))
                    .map(move |f| sarif_result(service, &f, guesses))
            });
            sarif_run(&service.name, &classes, results)
        })
    });
    write_sarif(runs, out)
}

#[cfg(test)]
mod tests;
