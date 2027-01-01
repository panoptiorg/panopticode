//! Follows data through all services of a results folder.
//!
//! The results of the services are joined at the calls between them (see `wires`). A way is a list of rows, one for
//! each service: each row ends at a field of a request that the next row reads. No engine runs here.

use super::ask::{
    self, answered, check_kind, count, first_letters, in_points, is_name_of, is_place_of,
    last_part, named, names_of, near_names, no_method, short_path, similar, some_of, step_view,
    tidy, word, write_more, Answer, Code, Options, Spot, StepView,
};
use super::methods::Methods;
use super::names;
use super::results::{
    kind_of, plain_name, read_findings_without_steps, read_json, services, with_package,
    without_key, Level, Place, Route, ScanNote, Service, Step, METHODS, ROUTES, SCAN,
};
use super::wires::{self, Index, Input, Names, Output, Row, WHOLE};
use super::{contract, joins, links, print, service, AskArgs};
use anyhow::{bail, ensure, Result};
use rayon::prelude::*;
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// A function in the code of a service.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct Caller {
    pub service: String,
    pub function: String,
    #[serde(flatten)]
    pub place: Place,
}

/// All services of a results folder as one graph.
pub struct World {
    results: PathBuf,
    rows: Vec<Row>,
    names: Names,
    index: Index,
    /// Row -> the number of its input. Rows of a service that begin at the same field of a request have the same number.
    inputs: Vec<usize>,
    of_service: HashMap<String, Vec<usize>>,
    /// Service -> its methods and their names
    methods: HashMap<String, HashMap<Method, String>>,
    /// Contract -> the services that have it
    servers: HashMap<String, BTreeSet<String>>,
    /// Contract -> the calls of it
    callers: HashMap<String, BTreeSet<Caller>>,
}

/// Indexes into `World::rows`, from the start of the data to its end.
type Way = Vec<usize>;

/// Which rows a search can use, the best first.
const ALLOWED: [fn(&Row) -> bool; 3] = [Row::sure, |row| row.guesses.is_empty(), |_| true];

#[derive(Clone, Copy, PartialEq)]
enum Direction {
    /// To the places where the data goes
    Forward,
    /// To the starts where the data comes from
    Backward,
}

/// A method where data comes into a service: its kind and contract, both empty for a function without a contract, and
/// the function. Two types of a service can have the same method.
type Method = (String, String, String);

/// The methods of one service. Each one has the shortest name that no other method of the service has.
fn methods_of(methods: &Methods) -> HashMap<Method, String> {
    let entries = methods.entries.iter();
    let methods: BTreeSet<Method> = entries
        .map(|e| {
            let kind = if e.contract.is_empty() { "" } else { &e.kind };
            (kind.to_string(), e.contract.clone(), e.func.clone())
        })
        .collect();
    let mut taken: HashMap<String, HashSet<&Method>> = HashMap::new();
    for method in &methods {
        for name in names_of(&method.2, &method.1) {
            taken.entry(name).or_default().insert(method);
        }
    }
    let name = |method: &Method| {
        let is_free = |name: &str| taken.get(name).is_some_and(|methods| methods.len() == 1);
        let (_, contract, function) = method;
        let full = with_package(function);
        // `default` and `$1` say nothing to a reader
        if names::is_nameless(function) || full.ends_with(":default") {
            let address = names::address(contract).unwrap_or_default();
            // another method can have the same address
            let same = methods.iter().filter(|m| m.1 == *contract).count();
            return match address.is_empty() || same > 1 {
                true if is_free(&in_points(&full)) => full,
                true => function.clone(),
                false => address,
            };
        }
        let names = [last_part(&full).to_string(), plain_name(function), full];
        match names.into_iter().find(|name| is_free(&in_points(name))) {
            Some(name) => name,
            None if is_free(function) => function.clone(),
            None => without_key(contract).to_string(),
        }
    };
    methods.iter().map(|m| (m.clone(), name(m))).collect()
}

/// Where a way begins.
#[derive(Clone, PartialEq, Eq, Hash)]
struct Start {
    service: String,
    method: String,
    /// `None`: any field
    field: Option<String>,
}

const ANY_FIELD: &str = "any field";
const WHOLE_REQUEST: &str = "the whole request";

/// The services that get a call of the service. `only`: the host of the request says which one.
fn receivers<'s>(
    servers: &'s BTreeSet<String>,
    service: &str,
    contract: &str,
    only: Option<&str>,
) -> Vec<&'s str> {
    match only {
        Some(name) => servers.get(name).map(String::as_str).into_iter().collect(),
        None => joins::others(servers, service, contract),
    }
}

/// Gives the rows of one service with the same input the same number.
fn numbers_of_inputs(rows: &[Row]) -> Vec<usize> {
    let mut numbers: HashMap<(&str, &Input), usize> = HashMap::new();
    let mut inputs = Vec::with_capacity(rows.len());
    for row in rows {
        let next = numbers.len();
        inputs.push(*numbers.entry((&row.service, &row.input)).or_insert(next));
    }
    inputs
}

impl World {
    fn load(results: &Path) -> Result<World> {
        World::of(results, services(results)?, None)
    }

    /// The same with another version of one service: its result is in the folder `version`.
    pub fn with_version(results: &Path, service: &str, version: &Path) -> Result<World> {
        let mut services = services(results)?;
        if let Err(place) = services.binary_search_by(|name| name.as_str().cmp(service)) {
            services.insert(place, service.to_string());
        }
        World::of(results, services, Some((service, version)))
    }

    fn of(results: &Path, services: Vec<String>, version: Option<(&str, &Path)>) -> Result<World> {
        let read = |service: &String| -> Result<(Methods, Vec<Row>, Names)> {
            let folder = match version {
                Some((name, folder)) if name == service => folder.to_path_buf(),
                _ => results.join(service),
            };
            let file = folder.join(METHODS);
            ensure!(
                file.is_file(),
                "the result of the service `{service}` is not complete: {} is missing. Scan the service again",
                file.display()
            );
            let mut methods: Methods = read_json(&file)?;
            let findings = read_findings_without_steps(&folder.join(ROUTES))?;
            let mut names = Names::default();
            let rows = wires::distinct(wires::rows_of(service, &methods, &findings, &mut names));
            // the messages are large, and only the rows need them
            methods.fields.clear();
            methods.types.clear();
            methods.used.clear();
            methods.whole.clear();
            Ok((methods, rows, names))
        };
        let read: Vec<_> = services.par_iter().map(read).collect::<Result<_>>()?;
        let (mut rows, mut names, mut all) = (Vec::new(), Names::default(), Vec::new());
        for (service, (methods, of_service, its_names)) in services.into_iter().zip(read) {
            rows.extend(of_service);
            names.add(its_names);
            all.push((service, methods));
        }
        links::name_the_calls(&mut all);
        Ok(World::new(results, rows, names, &all))
    }

    fn new(results: &Path, rows: Vec<Row>, names: Names, services: &[(String, Methods)]) -> World {
        let mut world = World {
            results: results.to_path_buf(),
            index: Index::new(&rows),
            inputs: numbers_of_inputs(&rows),
            of_service: HashMap::new(),
            methods: HashMap::new(),
            servers: HashMap::new(),
            callers: HashMap::new(),
            rows,
            names,
        };
        for (number, row) in world.rows.iter().enumerate() {
            world
                .of_service
                .entry(row.service.clone())
                .or_default()
                .push(number);
        }
        for (service, methods) in services {
            world.methods.insert(service.clone(), methods_of(methods));
            let contracts = methods.entries.iter().map(|e| &e.contract);
            for contract in contracts.filter(|contract| !contract.is_empty()) {
                let servers = world.servers.entry(contract.clone()).or_default();
                servers.insert(service.clone());
            }
            for call in &methods.clients {
                let Some(name) = contract::of_call(call) else {
                    continue;
                };
                world
                    .callers
                    .entry(contract::key(&name))
                    .or_default()
                    .insert(Caller {
                        service: service.clone(),
                        function: call.func.clone(),
                        place: Place {
                            file: call.file.clone(),
                            line: call.line,
                        },
                    });
            }
        }
        world
    }

    /// Does a request of the service arrive in another service with a result?
    fn goes_on(&self, contract: &str, only: Option<&str>, service: &str) -> bool {
        let servers = self.servers.get(contract);
        servers.is_some_and(|all| !receivers(all, service, contract, only).is_empty())
    }

    /// Does the request at the end of the first row arrive in the service of the second one?
    fn arrives(&self, from: usize, to: usize) -> bool {
        let (from, to) = (&self.rows[from], &self.rows[to]);
        match &from.output {
            Output::Call { contract, only, .. } => {
                self.servers.get(contract).is_some_and(|all| match only {
                    Some(name) => *name == to.service && all.contains(name),
                    None => joins::is_other(all, &from.service, contract, &to.service),
                })
            }
            Output::Sink { .. } => false,
        }
    }

    fn rows_of(&self, service: &str) -> &[usize] {
        self.of_service.get(service).map_or(&[], Vec::as_slice)
    }

    /// The method where a row begins. `None`: the row begins at a message or a value.
    fn start(&self, row: usize) -> Option<Start> {
        let row = &self.rows[row];
        let (key, field) = match &row.input {
            Input::Function { function, field } => {
                ((String::new(), String::new(), function.clone()), field)
            }
            Input::Method {
                kind,
                contract,
                field,
            } => ((kind.clone(), contract.clone(), row.handler.clone()), field),
            Input::Message { .. } | Input::Value { .. } => return None,
        };
        let field = if field == WHOLE {
            None
        } else {
            Some(self.names.input(&row.input).unwrap_or(field))
        };
        Some(Start {
            service: row.service.clone(),
            method: self.methods.get(&row.service)?.get(&key)?.clone(),
            field: field.map(str::to_string),
        })
    }

    /// Goes over the borders from the rows `first`, the nearest rows first. Gives each reached row with the row before
    /// it.
    fn walk(&self, first: &[usize], direction: Direction, allowed: fn(&Row) -> bool) -> Reached {
        let mut reached = Reached::default();
        let mut done = HashSet::new();
        for &row in first {
            if allowed(&self.rows[row]) {
                reached.add(row, None);
            }
        }
        let mut next = 0;
        while let Some(&row) = reached.order.get(next) {
            next += 1;
            // the same rows come before all rows with the same input
            if direction == Direction::Backward && !done.insert(self.inputs[row]) {
                continue;
            }
            let neighbours = match direction {
                Direction::Forward => self.index.next(&self.rows, row),
                Direction::Backward => self.index.previous(&self.rows, row),
            };
            for neighbour in neighbours {
                let arrives = match direction {
                    Direction::Forward => self.arrives(row, neighbour),
                    Direction::Backward => self.arrives(neighbour, row),
                };
                if arrives && allowed(&self.rows[neighbour]) {
                    reached.add(neighbour, Some(row));
                }
            }
        }
        reached
    }

    /// The best way to each row that the data reaches: first only proved steps, then also checked values, then guesses.
    fn ways(&self, first: &[usize], direction: Direction, guesses: bool) -> Vec<(usize, Way)> {
        let mut found: Vec<(usize, Way)> = Vec::new();
        let mut done = HashSet::new();
        for allowed in &ALLOWED[..if guesses { 3 } else { 2 }] {
            let reached = self.walk(first, direction, *allowed);
            for &row in &reached.order {
                if done.insert(row) {
                    let mut way = reached.way(row);
                    if direction == Direction::Forward {
                        way.reverse();
                    }
                    found.push((row, way));
                }
            }
        }
        found
    }

    /// The rows of a service that end at a place in its code.
    fn ends_at(&self, service: &str, spot: &Spot) -> Vec<usize> {
        let is_there = |row: &&usize| matches!(&self.rows[**row].output, Output::Sink { place, .. } if spot.is_at(place));
        self.rows_of(service)
            .iter()
            .filter(is_there)
            .copied()
            .collect()
    }

    fn guesses(&self, way: &[usize]) -> BTreeSet<&str> {
        way.iter()
            .flat_map(|&row| &self.rows[row].guesses)
            .map(String::as_str)
            .collect()
    }

    fn level(&self, way: &[usize]) -> Level {
        if way.iter().all(|&row| self.rows[row].sure()) {
            return Level::Sure;
        }
        let guesses = self.guesses(way);
        let kinds: HashSet<&str> = guesses
            .iter()
            .map(|guess| guess.split(':').next().unwrap_or(""))
            .collect();
        match kinds.len() {
            0 => Level::Likely,
            1 => Level::Guess,
            _ => Level::Weak,
        }
    }

    /// The smaller, the better.
    fn rank(&self, way: &[usize]) -> (Level, usize, usize) {
        (self.level(way), self.guesses(way).len(), way.len())
    }

    /// Keeps the better one of two ways.
    fn improve(&self, way: &mut Way, other: Way) {
        if self.rank(&other) < self.rank(way) {
            *way = other;
        }
    }

    fn borders(&self, way: &[usize]) -> Vec<Border> {
        way.windows(2)
            .filter_map(|pair| self.border(pair[0], pair[1]))
            .collect()
    }

    fn border(&self, from: usize, to: usize) -> Option<Border> {
        let Output::Call {
            contract, field, ..
        } = &self.rows[from].output
        else {
            return None;
        };
        Some(Border {
            service: self.rows[to].service.clone(),
            method: self.start(to)?.method,
            field: self
                .names
                .field(contract, field)
                .unwrap_or(WHOLE_REQUEST)
                .to_string(),
        })
    }

    fn view(&self, way: &[usize]) -> WayView {
        WayView {
            level: self.level(way),
            guesses: self.guesses(way).into_iter().map(str::to_string).collect(),
            borders: self.borders(way),
        }
    }

    /// The methods that bring data to the rows `ends`, the best ways first.
    fn origins(&self, service: &str, ends: &[usize], guesses: bool) -> Vec<Origin> {
        let mut places: HashMap<(String, String), usize> = HashMap::new();
        let mut origins: Vec<Origin> = Vec::new();
        for (row, way) in self.ways(ends, Direction::Backward, guesses) {
            let Some(start) = self.start(row) else {
                continue;
            };
            let number = *places
                .entry((start.service.clone(), start.method.clone()))
                .or_insert(origins.len());
            if number == origins.len() {
                origins.push(Origin {
                    service: start.service,
                    method: start.method,
                    fields: BTreeSet::new(),
                    way: way.clone(),
                });
            }
            let origin = &mut origins[number];
            origin
                .fields
                .insert(start.field.unwrap_or_else(|| ANY_FIELD.to_string()));
            self.improve(&mut origin.way, way);
        }
        origins.sort_by_cached_key(|o| {
            (
                self.rank(&o.way),
                o.service != service,
                o.service.clone(),
                o.method.clone(),
            )
        });
        origins
    }

    /// The place where a row ends. A request to a service with a result is no end.
    fn end(&self, row: usize) -> Option<EndPlace> {
        let row = &self.rows[row];
        match &row.output {
            Output::Sink { class, place, .. } => Some(EndPlace {
                service: row.service.clone(),
                kind: kind_of(class).to_string(),
                places: vec![place.clone()],
                as_text: (kind_of(class) == "log").then_some(class != "log_data"),
                to: None,
                to_field: None,
            }),
            Output::Call {
                contract,
                field,
                only,
            } if !self.goes_on(contract, only.as_deref(), &row.service) => {
                let callers = self.callers.get(contract).into_iter().flatten();
                let places: BTreeSet<&Place> = callers
                    .filter(|c| c.service == row.service)
                    .map(|c| &c.place)
                    .collect();
                Some(EndPlace {
                    service: row.service.clone(),
                    kind: "call".to_string(),
                    places: places.into_iter().cloned().collect(),
                    as_text: None,
                    to: Some(without_key(self.names.contract(contract).unwrap_or("?")).to_string()),
                    to_field: Some(
                        self.names
                            .field(contract, field)
                            .unwrap_or(WHOLE_REQUEST)
                            .to_string(),
                    ),
                })
            }
            Output::Call { .. } => None,
        }
    }

    /// What limited the scans of these services.
    fn limits(&self, services: &BTreeSet<&str>) -> Result<Vec<String>> {
        let mut notes = Vec::new();
        for service in services {
            let note: ScanNote = read_json(&self.results.join(service).join(SCAN))?;
            notes.extend(service::missing(service, &note));
        }
        Ok(notes)
    }

    fn services_on<'w>(&'w self, ways: impl Iterator<Item = &'w Way>) -> BTreeSet<&'w str> {
        ways.flatten()
            .map(|&row| self.rows[row].service.as_str())
            .collect()
    }
}

/// The rows that a search reached, in the order of the search.
#[derive(Default)]
struct Reached {
    order: Vec<usize>,
    before: HashMap<usize, Option<usize>>,
}

impl Reached {
    fn add(&mut self, row: usize, before: Option<usize>) {
        if let std::collections::hash_map::Entry::Vacant(free) = self.before.entry(row) {
            free.insert(before);
            self.order.push(row);
        }
    }

    /// From this row back to the first one.
    fn way(&self, row: usize) -> Way {
        std::iter::successors(Some(row), |row| self.before.get(row).copied().flatten()).collect()
    }
}

/// A method that brings data to a place.
struct Origin {
    service: String,
    method: String,
    fields: BTreeSet<String>,
    way: Way,
}

// ---- the data of the answers

/// The way of the data over the borders.
#[derive(Debug, Serialize)]
pub struct WayView {
    pub level: Level,
    /// The steps that the engine cannot prove
    pub guesses: Vec<String>,
    /// The requests that carry the data from service to service
    pub borders: Vec<Border>,
}

/// The data goes into this field of a request to this service.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Border {
    pub service: String,
    pub method: String,
    pub field: String,
}

/// Where data goes at the end.
#[derive(Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize)]
pub struct EndPlace {
    pub service: String,
    pub kind: String,
    /// One place, or for a `call` all lines with this request
    pub places: Vec<Place>,
    /// Only for a log: the data arrives as text, not only as a value
    #[serde(skip_serializing_if = "Option::is_none")]
    pub as_text: Option<bool>,
    /// Only for a `call`: the method that no other scanned service has, and the field of its request
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to_field: Option<String>,
}

/// One method and the way of its data.
#[derive(Debug, Serialize)]
pub struct OriginView {
    pub service: String,
    pub method: String,
    pub fields: Vec<String>,
    #[serde(flatten)]
    pub way: WayView,
}

/// The answer to `into`.
#[derive(Debug, Serialize)]
pub struct IntoAnswer {
    pub service: String,
    pub line: String,
    pub methods: Vec<OriginView>,
    /// Calls of the methods on the way, by services whose data is not known to arrive there
    pub other_callers: Vec<Caller>,
    pub notes: Vec<String>,
}

/// The answer to `from`.
#[derive(Debug, Serialize)]
pub struct FromAnswer {
    pub service: String,
    pub method: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub field: Option<String>,
    pub places: Vec<TargetView>,
    pub notes: Vec<String>,
}

/// A place that gets data of the method.
#[derive(Debug, Serialize)]
pub struct TargetView {
    pub end: EndPlace,
    /// The fields of the request of the method that arrive there
    pub fields: Vec<String>,
    #[serde(flatten)]
    pub way: WayView,
}

/// The answer to `borders`.
#[derive(Debug, Serialize)]
pub struct BordersAnswer {
    pub kind: String,
    pub routes: Vec<BorderRoute>,
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct BorderRoute {
    #[serde(flatten)]
    pub from: OriginView,
    pub end: EndPlace,
}

/// The answer to `path`.
#[derive(Debug, Serialize)]
pub struct PathAnswer {
    pub service: String,
    pub method: String,
    pub to_service: String,
    pub line: String,
    /// `None`: no way is known
    pub way: Option<WayView>,
    /// The steps in each service
    pub parts: Vec<PathPart>,
    pub notes: Vec<String>,
}

#[derive(Debug, Serialize)]
pub struct PathPart {
    pub service: String,
    pub steps: Vec<StepView>,
    /// The request that carries the data to the next service
    #[serde(skip_serializing_if = "Option::is_none")]
    pub goes_into: Option<Border>,
}

// ---- the questions

const NO_PROOF: &str = "A way that is missing here can still exist: services without a result, and data that waits in \
    a database, a queue or a task between two requests, are not in the answer.";

fn no_guesses(shown: bool) -> Option<String> {
    (!shown).then(|| "Ways with a guess are not shown, use --guesses.".to_string())
}

/// Which methods bring data to a line?
pub fn into(a: &AskArgs, service: &str, line: &str) -> Result<IntoAnswer> {
    let spot = Spot::parse(line)?;
    let world = World::load(&a.at.results)?;
    let ends = world.ends_at(service, &spot);
    let origins = world.origins(service, &ends, a.guesses);
    let mut notes = Vec::new();
    if ends.is_empty() {
        let places =
            world
                .rows_of(service)
                .iter()
                .filter_map(|&row| match &world.rows[row].output {
                    Output::Sink { place, .. } => Some(place),
                    Output::Call { .. } => None,
                });
        notes.push(spot.other_lines(places));
    }
    let mut on_the_way = world.services_on(origins.iter().map(|o| &o.way));
    on_the_way.insert(service);
    let read_there = |row: &usize| match &world.rows[*row].input {
        Input::Method { kind, contract, .. } if wires::is_called(kind, contract) => {
            Some(contract.as_str())
        }
        _ => None,
    };
    let contracts: BTreeSet<&str> = ends
        .iter()
        .chain(origins.iter().flat_map(|o| &o.way))
        .filter_map(read_there)
        .collect();
    let callers = contracts
        .iter()
        .filter_map(|contract| world.callers.get(*contract))
        .flatten();
    let other_callers: BTreeSet<&Caller> = callers
        .filter(|caller| !on_the_way.contains(caller.service.as_str()))
        .collect();
    notes.extend(world.limits(&on_the_way)?);
    notes.push(NO_PROOF.to_string());
    notes.extend(no_guesses(a.guesses));
    Ok(IntoAnswer {
        service: service.to_string(),
        line: line.to_string(),
        other_callers: other_callers.into_iter().cloned().collect(),
        methods: origins.into_iter().map(|o| world.origin_view(o)).collect(),
        notes,
    })
}

impl World {
    fn origin_view(&self, origin: Origin) -> OriginView {
        OriginView {
            way: self.view(&origin.way),
            service: origin.service,
            method: origin.method,
            fields: origin.fields.into_iter().collect(),
        }
    }

    /// The names of the methods that fit to `wanted`. An unknown method is an error.
    fn methods_named(&self, service: &str, wanted: &str) -> Result<BTreeSet<&str>> {
        let methods = || self.methods.get(service).into_iter().flatten();
        let found = named(service, wanted, |wanted| {
            let fits = |((_, contract, function), _): &(&Method, &String)| {
                is_name_of(wanted, function, contract, None)
                    || is_place_of(wanted, function, contract)
            };
            methods()
                .filter(fits)
                .map(|(_, name)| name.as_str())
                .collect::<BTreeSet<&str>>()
        });
        match found {
            Some((_, found)) => Ok(found),
            None => {
                let methods: Methods = read_json(&self.results.join(service).join(METHODS))?;
                bail!("{}", no_method(service, wanted, &methods))
            }
        }
    }

    /// The rows that begin at one of these methods of the service.
    fn starts_of(&self, service: &str, methods: &BTreeSet<&str>) -> Vec<(usize, Start)> {
        let rows = self.rows_of(service).iter();
        rows.filter_map(|&row| Some((row, self.start(row)?)))
            .filter(|(_, start)| methods.contains(start.method.as_str()))
            .collect()
    }
}

/// The name for an answer about the methods that fit to a name, and a note when they are more than one.
fn one_name(methods: &BTreeSet<&str>, wanted: &str) -> (String, Option<String>) {
    let mut names = methods.iter();
    match (names.next(), names.next()) {
        (Some(name), None) => (name.to_string(), None),
        _ => {
            let names: Vec<String> = methods.iter().map(|name| format!("`{name}`")).collect();
            let names: Vec<&str> = names.iter().map(String::as_str).collect();
            let all = some_of(&names, 6);
            (
                wanted.to_string(),
                Some(format!("More than one method has this name: {all}.")),
            )
        }
    }
}

/// A place that gets data, with the best way to it.
struct Target {
    end: EndPlace,
    fields: BTreeSet<String>,
    way: Way,
}

/// What other services have to do with one flow of a service.
#[derive(Debug, Default, Serialize)]
pub struct Elsewhere {
    /// Only for a request to another service: does a scanned service have the called method?
    #[serde(skip_serializing_if = "Option::is_none")]
    pub scanned: Option<bool>,
    /// Where the called services bring the value
    pub goes_on_to: Vec<EndPlace>,
    /// Fields of requests to other services that arrive in the field where the flow starts
    pub filled_by: Vec<RequestField>,
}

/// A field of the request of an API method.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize)]
pub struct RequestField {
    pub service: String,
    pub method: String,
    /// `None`: any field
    pub field: Option<String>,
}

impl World {
    /// The places that the rows `first` reach, the best ways first.
    fn targets(&self, first: &[usize], guesses: bool) -> Vec<Target> {
        let mut places: HashMap<EndPlace, usize> = HashMap::new();
        let mut targets: Vec<Target> = Vec::new();
        // a walk keeps one way to each place, so each field of the request needs a walk of its own
        let mut by_field: BTreeMap<Option<String>, Vec<usize>> = BTreeMap::new();
        for &row in first {
            if let Some(start) = self.start(row) {
                by_field.entry(start.field).or_default().push(row);
            }
        }
        let ways = by_field.values();
        for (row, way) in ways.flat_map(|rows| self.ways(rows, Direction::Forward, guesses)) {
            let (Some(end), Some(start)) = (self.end(row), self.start(way[0])) else {
                continue;
            };
            // text and value at one place are one end
            let key = EndPlace {
                as_text: None,
                ..end.clone()
            };
            let number = *places.entry(key).or_insert(targets.len());
            if number == targets.len() {
                targets.push(Target {
                    end: end.clone(),
                    fields: BTreeSet::new(),
                    way: way.clone(),
                });
            }
            let target = &mut targets[number];
            target.end.as_text = target.end.as_text.max(end.as_text);
            target
                .fields
                .insert(start.field.unwrap_or_else(|| ANY_FIELD.to_string()));
            self.improve(&mut target.way, way);
        }
        targets.sort_by_cached_key(|t| {
            (
                t.way.len() > 1,
                self.rank(&t.way),
                t.end.service.clone(),
                places_in_words(&t.end.places),
            )
        });
        targets
    }

    /// What other services have to do with the flow of these fields on a route of the service. `sink_class` is the
    /// class of the finding of the route.
    pub fn elsewhere(
        &self,
        service: &str,
        route: &Route,
        fields: &[&str],
        sink_class: &str,
        guesses: bool,
    ) -> Elsewhere {
        let begins = |row: &&usize| match &self.rows[**row].input {
            input @ Input::Method {
                contract, field, ..
            } => {
                *contract == route.contract
                    && self.rows[**row].handler == route.method
                    && fields.contains(&self.names.input(input).unwrap_or(field))
            }
            _ => false,
        };
        let rows: Vec<usize> = self
            .rows_of(service)
            .iter()
            .filter(begins)
            .copied()
            .collect();
        let mut found = Elsewhere::default();
        if let Some(called) = wires::called(sink_class) {
            let is_call = |row: &&usize| matches!(&self.rows[**row].output, Output::Call { contract, field, .. } if *contract == route.to && field == called.wire);
            let calls: Vec<usize> = rows.iter().filter(is_call).copied().collect();
            let further = self.targets(&calls, guesses).into_iter();
            found.scanned = Some(self.goes_on(&route.to, called.only, service));
            found.goes_on_to = further.filter(|t| t.way.len() > 1).map(|t| t.end).collect();
        }
        let starts = self.ways(&rows, Direction::Backward, guesses).into_iter();
        let starts: BTreeSet<RequestField> = starts
            .filter(|(row, _)| self.rows[*row].service != service)
            .filter_map(|(row, _)| self.start(row))
            .map(|start| RequestField {
                service: start.service,
                method: start.method,
                field: start.field,
            })
            .collect();
        found.filled_by = starts.into_iter().collect();
        found
    }
}

/// Where does the data of a method go?
pub fn from(
    a: &AskArgs,
    options: &Options,
    service: &str,
    method: &str,
    field: Option<&str>,
) -> Result<FromAnswer> {
    let world = World::load(&a.at.results)?;
    options.check_kinds(&world.kinds()?)?;
    let methods = world.methods_named(service, method)?;
    let starts = world.starts_of(service, &methods);
    let (name, more_than_one) = one_name(&methods, method);
    let has_field = |start: &Start| match (field, &start.field) {
        (Some(wanted), Some(path)) => {
            path.split('.')
                .any(|part| part.eq_ignore_ascii_case(wanted))
                || path.eq_ignore_ascii_case(wanted)
        }
        _ => true,
    };
    let first: Vec<usize> = starts
        .iter()
        .filter(|(_, start)| has_field(start))
        .map(|(row, _)| *row)
        .collect();
    let mut targets = world.targets(&first, a.guesses);
    targets.retain(|t| options.wants(&t.end.kind));
    let mut notes: Vec<String> = more_than_one.into_iter().collect();
    if let (Some(field), true) = (field, first.is_empty()) {
        let known: BTreeSet<String> = starts
            .iter()
            .filter_map(|(_, start)| start.field.clone())
            .collect();
        let known: Vec<String> = known.into_iter().collect();
        let near = near_names(field, &known);
        notes.push(format!(
            "No route begins at the field `{field}` of this method. {}.",
            similar(&near)
        ));
    }
    let mut on_the_way = world.services_on(targets.iter().map(|t| &t.way));
    on_the_way.insert(service);
    notes.extend(world.limits(&on_the_way)?);
    notes.push(NO_PROOF.to_string());
    notes.extend(no_guesses(a.guesses));
    let view = |t: Target| TargetView {
        way: world.view(&t.way),
        end: t.end,
        fields: t.fields.into_iter().collect(),
    };
    Ok(FromAnswer {
        service: service.to_string(),
        method: name,
        field: field.map(str::to_string),
        places: targets.into_iter().map(view).collect(),
        notes,
    })
}

impl World {
    /// The kinds of all places in the results.
    /// The kinds of places that the rules of the scans name, also those that no route reaches.
    fn kinds(&self) -> Result<BTreeSet<String>> {
        let ends = self.rows.iter().filter_map(|row| match &row.output {
            Output::Sink { class, .. } => Some(kind_of(class).to_string()),
            Output::Call { .. } => None,
        });
        let mut kinds: BTreeSet<String> = ends.collect();
        for service in services(&self.results)? {
            let note: ScanNote = read_json(&self.results.join(service).join(SCAN))?;
            kinds.extend(print::classes_of(&note).map(|class| kind_of(class).to_string()));
        }
        Ok(kinds)
    }
}

/// Prints each route over a border that ends at a place of these kinds, one answer for each kind. Gives the exit code.
pub fn borders(a: &AskArgs, options: &Options, kinds: &[String]) -> Result<i32> {
    let world = World::load(&a.at.results)?;
    let known = world.kinds()?;
    for kind in kinds {
        check_kind(kind, &known)?;
        if kind == "call" {
            bail!("a call is the border itself: ask for a kind of place where the data ends, for example `log`");
        }
    }
    for (number, kind) in kinds.iter().enumerate() {
        if number > 0 && !options.json {
            // a reader that has enough is no error, as in `print`
            let _ = std::io::Write::write_all(&mut std::io::stdout(), b"\n");
        }
        borders_to(&world, kind, a.guesses).print(options)?;
    }
    Ok(0)
}

fn borders_to(world: &World, kind: &str, guesses: bool) -> BordersAnswer {
    // (service, place) -> the rows that end there
    let mut ends: BTreeMap<(&str, &Place), Vec<usize>> = BTreeMap::new();
    for (number, row) in world.rows.iter().enumerate() {
        let of_method = matches!(&row.input, Input::Method { kind, contract, .. } if wires::is_called(kind, contract));
        match &row.output {
            Output::Sink { class, place, .. } if of_method && kind_of(class) == kind => {
                ends.entry((&row.service, place)).or_default().push(number);
            }
            _ => {}
        }
    }
    let routes_to = |((service, _), rows): (&(&str, &Place), &Vec<usize>)| {
        let mut found = rows.iter().filter_map(|&row| world.end(row));
        let Some(mut end) = found.next() else {
            return Vec::new();
        };
        for other in found {
            end.as_text = end.as_text.max(other.as_text);
        }
        let origins = world.origins(service, rows, guesses).into_iter();
        let over_a_border = origins.filter(|o| o.way.len() > 1);
        over_a_border.map(|origin| (origin, end.clone())).collect()
    };
    let routes: Vec<Vec<(Origin, EndPlace)>> = ends.par_iter().map(routes_to).collect();
    let mut routes: Vec<(Origin, EndPlace)> = routes.into_iter().flatten().collect();
    routes.sort_by_cached_key(|(o, _)| (world.rank(&o.way), o.service.clone(), o.method.clone()));
    let mut notes = vec![NO_PROOF.to_string()];
    notes.extend(no_guesses(guesses));
    let view = |(origin, end)| BorderRoute {
        from: world.origin_view(origin),
        end,
    };
    BordersAnswer {
        kind: kind.to_string(),
        routes: routes.into_iter().map(view).collect(),
        notes,
    }
}

/// The steps of the best way from a method to a line of another service.
pub fn path(
    a: &AskArgs,
    service: &str,
    method: &str,
    to_service: &str,
    line: &str,
) -> Result<PathAnswer> {
    let spot = Spot::parse(line)?;
    let world = World::load(&a.at.results)?;
    let methods = world.methods_named(service, method)?;
    let (name, more_than_one) = one_name(&methods, method);
    let ends = world.ends_at(to_service, &spot);
    let origins = world.origins(to_service, &ends, true);
    let best = origins
        .into_iter()
        .find(|o| o.service == service && methods.contains(o.method.as_str()));
    let mut answer = PathAnswer {
        service: service.to_string(),
        method: best.as_ref().map_or(name, |o| o.method.clone()),
        to_service: to_service.to_string(),
        line: line.to_string(),
        way: None,
        parts: Vec::new(),
        notes: Vec::new(),
    };
    let Some(best) = best else {
        answer.notes = world.limits(&BTreeSet::from([service, to_service]))?;
        answer.notes.extend(more_than_one);
        answer.notes.push(NO_PROOF.to_string());
        return Ok(answer);
    };
    let servers = ask::load_servers(&a.at.results)?;
    for (number, &row) in best.way.iter().enumerate() {
        let of = Service::load(&a.at.results, &world.rows[row].service)?;
        let code = if a.code {
            Some(Code::open(a.repo.as_deref(), &of.name, &of.scan)?)
        } else {
            None
        };
        if let Some(note) = code.as_ref().and_then(|code| code.note.as_ref()) {
            answer.notes.push(format!("{}: {note}", of.name));
        }
        let mut steps = of.steps(world.rows[row].finding);
        steps.retain(|step| step.line != 0);
        let view = |step: Step| {
            let contract = step.answer_of.as_deref();
            let answered_by = contract.and_then(|c| answered(&of, c, &servers));
            step_view(step, code.as_ref(), answered_by)
        };
        answer.parts.push(PathPart {
            service: of.name.clone(),
            steps: steps.into_iter().map(view).collect(),
            goes_into: best
                .way
                .get(number + 1)
                .and_then(|&next| world.border(row, next)),
        });
    }
    answer.way = Some(world.view(&best.way));
    answer
        .notes
        .extend(world.limits(&world.services_on(std::iter::once(&best.way)))?);
    Ok(answer)
}

// ---- the text

/// The first fields in words.
fn fields_in_words(fields: &[String]) -> String {
    let fields: Vec<&str> = fields.iter().map(String::as_str).collect();
    some_of(&fields, 6)
}

fn places_in_words(places: &[Place]) -> String {
    const MOST: usize = 3;
    let shown = ask::join(
        places
            .iter()
            .take(MOST)
            .map(|p| format!("{}:{}", short_path(&p.file), p.line)),
    );
    match places.len() {
        0 => "at a place that is not known".to_string(),
        all if all > MOST => format!("`{shown}` and {} more", all - MOST),
        _ => format!("`{shown}`"),
    }
}

impl WayView {
    fn borders_in_words(&self) -> String {
        let mut out = String::new();
        for b in &self.borders {
            let _ = write!(out, " → field {} of `{}.{}`", b.field, b.service, b.method);
        }
        out
    }

    /// The first guess on a line of its own.
    fn write_guess(&self, out: &mut String) {
        if let Some(guess) = self.guesses.first() {
            let more = if self.guesses.len() > 1 {
                format!(" (+{} more)", self.guesses.len() - 1)
            } else {
                String::new()
            };
            let _ = writeln!(out, "   guess: {}{more}", first_letters(&tidy(guess), 200));
        }
    }
}

impl OriginView {
    fn in_words(&self) -> String {
        format!(
            "{}: `{}` of `{}.{}`{}",
            self.way.level.word(),
            fields_in_words(&self.fields),
            self.service,
            self.method,
            self.way.borders_in_words()
        )
    }
}

impl EndPlace {
    pub fn in_words(&self) -> String {
        let places = places_in_words(&self.places);
        match (&self.to, &self.to_field) {
            (Some(to), Some(field)) => format!(
                "field `{field}` of `{to}`, request in `{}` {places}; no other scanned service has this method",
                self.service
            ),
            _ => {
                let form = match self.as_text {
                    Some(true) => " (text)",
                    Some(false) => " (value)",
                    None => "",
                };
                format!("{}{form} of `{}` {places}", word(&self.kind), self.service)
            }
        }
    }
}

const HOW_TO_SEE_STEPS: &str =
    "All steps of one way: `panopticode ask path <service> <method> <service of the line> <file:line>`\n\n";

impl Answer for IntoAnswer {
    fn text(&self, options: &Options) -> String {
        let methods = count(self.methods.len(), "API method brings", "API methods bring");
        let mut out = format!(
            "**{} {}: {methods} data here.**\n\n",
            self.service, self.line
        );
        for (number, method) in self.methods.iter().take(options.most).enumerate() {
            let _ = writeln!(out, "{}. {}", number + 1, method.in_words());
            method.way.write_guess(&mut out);
        }
        write_more(&mut out, self.methods.len(), options.most);
        if !self.methods.is_empty() {
            let _ = write!(out, "\n{HOW_TO_SEE_STEPS}");
        }
        if !self.other_callers.is_empty() {
            out.push_str("## Not known\n\nThese calls reach a method on the way, but no data of a request is known there:\n\n");
            for c in self.other_callers.iter().take(options.most) {
                let _ = writeln!(
                    out,
                    "- `{}` at `{}:{}`",
                    c.service,
                    short_path(&c.place.file),
                    c.place.line
                );
            }
            write_more(&mut out, self.other_callers.len(), options.most);
            out.push('\n');
        }
        ask::write_notes(&mut out, &self.notes);
        out
    }
}

impl Answer for FromAnswer {
    fn text(&self, options: &Options) -> String {
        let leaving = self.places.iter().filter(|p| p.end.kind == "call").count();
        let mut out = format!(
            "**{}.{}: the data goes to {}",
            self.service,
            self.method,
            count(self.places.len(), "place", "places")
        );
        match leaving {
            0 => {}
            1 => out.push_str(", 1 of them is a request that no other scanned service answers"),
            _ => {
                let _ = write!(
                    out,
                    ", {leaving} of them are requests that no other scanned service answers"
                );
            }
        }
        out.push_str(".**\n\n");
        for (number, place) in self.places.iter().take(options.most).enumerate() {
            let _ = writeln!(
                out,
                "{}. {}: `{}`{} -> {}",
                number + 1,
                place.way.level.word(),
                fields_in_words(&place.fields),
                place.way.borders_in_words(),
                place.end.in_words()
            );
            place.way.write_guess(&mut out);
        }
        write_more(&mut out, self.places.len(), options.most);
        if !self.places.is_empty() {
            let _ = write!(out, "\n{HOW_TO_SEE_STEPS}");
        }
        ask::write_notes(&mut out, &self.notes);
        out
    }
}

impl Answer for BordersAnswer {
    fn text(&self, options: &Options) -> String {
        let routes = count(self.routes.len(), "route crosses", "routes cross");
        let mut out = format!(
            "**{routes} a border between services and end at: {}.**\n\n",
            word(&self.kind)
        );
        if self.routes.len() == 1 {
            out = out.replace(" and end at", " and ends at");
        }
        for (number, route) in self.routes.iter().take(options.most).enumerate() {
            let places = places_in_words(&route.end.places);
            let _ = writeln!(out, "{}. {} -> {places}", number + 1, route.from.in_words());
            route.from.way.write_guess(&mut out);
        }
        write_more(&mut out, self.routes.len(), options.most);
        if !self.routes.is_empty() {
            let _ = write!(out, "\n{HOW_TO_SEE_STEPS}");
        }
        ask::write_notes(&mut out, &self.notes);
        out
    }
}

impl Answer for PathAnswer {
    fn text(&self, _options: &Options) -> String {
        let ends = format!(
            "`{}.{}` to `{}` `{}`",
            self.service, self.method, self.to_service, self.line
        );
        let mut out = String::new();
        match &self.way {
            None => {
                let _ = writeln!(
                    out,
                    "**No way from {ends} is known.** This does not mean that there is none.\n"
                );
            }
            Some(way) => {
                let through = count(self.parts.len(), "service", "services");
                let _ = writeln!(out, "**{}: {ends}, through {through}**\n", way.level.word());
                for part in &self.parts {
                    let _ = writeln!(out, "## {}\n", part.service);
                    for (number, step) in part.steps.iter().enumerate() {
                        step.write(&mut out, number + 1);
                    }
                    if let Some(b) = &part.goes_into {
                        let (field, service, method) = (&b.field, &b.service, &b.method);
                        let _ = writeln!(
                            out,
                            "\nThe value goes into the field `{field}` of the request `{service}.{method}`."
                        );
                    }
                    out.push('\n');
                }
                if !way.guesses.is_empty() {
                    out.push_str("Check this first (the engine guessed it):\n\n");
                    for guess in &way.guesses {
                        let _ = writeln!(out, "- {}", first_letters(&tidy(guess), 200));
                    }
                    out.push('\n');
                }
            }
        }
        ask::write_notes(&mut out, &self.notes);
        out
    }
}
