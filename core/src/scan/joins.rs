//! Joins services at the calls whose contract is a text: HTTP, GraphQL and Kafka.
//!
//! The frontends write the same text on both sides, for example `graphql:Mutation.createUser`. Only the address of an
//! HTTP request can be another text than the route (see `address`). A call can also go to the service itself: the pages
//! of a web application call its own API. But when another service has the contract too, the call goes there: this is a
//! gateway, which has the routes of the service behind it.
//!
//! The host of an HTTP request says more, when the code has it. A host with the name of a scanned service is this
//! service. An address without a host (`fetch('/api/users')`) is the service itself, when it has the route. A join
//! with another constant host, and a join of a service with itself when the host is not known, are guesses.

use super::address::{Fit, Host, Open, Routes};
use super::contract;
use super::links::{is_guess, quoted, summary_row, Answer, Answers, RuleFile, Servers, BARRIERS};
use super::message::{known, lists_on, places, steps_of, wires, Held, Part};
use super::methods::{Call, Entry, Methods};
use super::wires::{ONLY, WHOLE};
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The contracts of all services.
pub struct Joins<'w> {
    servers: &'w Servers,
    routes: Routes,
    /// The routes of each service
    own: HashMap<&'w str, Routes>,
}

/// A contract that a call goes to.
struct Target {
    contract: String,
    /// The services that have it
    servers: BTreeSet<String>,
    /// Why it is a guess that the call goes there
    open: Vec<Open>,
    /// The host says that the call goes only to this service
    only: Option<String>,
}

/// Does a call of the service go to the service `to`? For gRPC a call to the service itself is no join.
pub fn is_other(servers: &BTreeSet<String>, service: &str, contract: &str, to: &str) -> bool {
    servers.contains(to)
        && (to != service || servers.len() == 1 && contract::kind(contract).is_some())
}

/// The servers that a call of the service goes to.
pub fn others<'s>(servers: &'s BTreeSet<String>, service: &str, contract: &str) -> Vec<&'s str> {
    let servers_of_call = servers.iter().map(String::as_str);
    servers_of_call
        .filter(|to| is_other(servers, service, contract, to))
        .collect()
}

impl<'w> Joins<'w> {
    pub fn new(servers: &'w Servers) -> Joins<'w> {
        let mut own: HashMap<&str, Vec<&str>> = HashMap::new();
        for (contract, services) in servers {
            for service in services {
                own.entry(service).or_default().push(contract);
            }
        }
        let routes =
            |(service, contracts): (_, Vec<&str>)| (service, Routes::new(contracts.into_iter()));
        Joins {
            routes: Routes::new(servers.keys().map(String::as_str)),
            servers,
            own: own.into_iter().map(routes).collect(),
        }
    }

    /// The routes of this one service that an HTTP request fits to.
    fn of_service(&self, service: &str, contract: &str, by_name: bool) -> Option<Vec<Target>> {
        let own = self.own.get(service)?;
        let Fit { contracts, open } = match by_name {
            true => own.fitting_by_name(contract)?,
            false => own.fitting(contract)?,
        };
        let target = |contract| Target {
            contract,
            servers: BTreeSet::from([service.to_string()]),
            open: open.clone(),
            only: Some(service.to_string()),
        };
        Some(contracts.into_iter().map(target).collect())
    }

    /// Where a call of the service with this contract goes. `host`: what the code says about the host.
    fn targets(&self, service: &str, contract: &str, host: &str) -> Vec<Target> {
        let is_http = contract::kind(contract) == Some("http");
        let host = match is_http {
            true => Host::of(host, self.own.keys().copied()),
            false => Host::Unknown,
        };
        let named = match host {
            Host::Service(named) => self.of_service(named, contract, false),
            // an address that is sure without the name stays sure
            Host::Named(named) => match self.routes.fitting(contract) {
                Some(fit) if fit.open.is_empty() => None,
                _ => self.of_service(named, contract, true),
            },
            Host::SameServer => self.of_service(service, contract, false),
            Host::Unknown | Host::Other => None,
        };
        if let Some(targets) = named {
            return targets;
        }
        let (contracts, open) = match contract::kind(contract) {
            Some("http") => match self.routes.fitting(contract) {
                Some(fit) => (fit.contracts, fit.open),
                None => return Vec::new(),
            },
            Some(_) => (vec![contract.to_string()], Vec::new()),
            None => return Vec::new(),
        };
        let target = |contract: String| {
            let servers = others(self.servers.get(&contract)?, service, &contract);
            let mut open = open.clone();
            if matches!(host, Host::Other | Host::Service(_)) {
                open.push(Open::Host);
            } else if is_http && servers == [service] {
                open.push(Open::Own);
            }
            (!servers.is_empty()).then(|| Target {
                servers: servers.into_iter().map(str::to_string).collect(),
                contract,
                open,
                only: None,
            })
        };
        contracts.into_iter().filter_map(target).collect()
    }

    /// The parts of a call, by the contract that they belong to.
    fn by_contract<'c>(call: &'c Call, parts: &'c [Part]) -> BTreeMap<&'c str, Vec<Part>> {
        let mut out: BTreeMap<&str, Vec<Part>> = BTreeMap::new();
        for part in parts {
            let contract = match part.contract.is_empty() {
                true => call.name.as_deref().unwrap_or(""),
                false => &part.contract,
            };
            out.entry(contract).or_default().push(part.clone());
        }
        out
    }

    /// Adds the ends of routes at the requests of the service.
    pub fn requests(&self, service: &str, p: &Methods, world: &World<'_>, file: &mut RuleFile) {
        let (mut classes, mut rows) = (BTreeSet::new(), BTreeSet::new());
        for (call, name) in calls(p) {
            let before = rows.len();
            for (contract, parts) in Joins::by_contract(call, &call.requests) {
                for target in self.targets(service, contract, &call.host) {
                    for held in with_names(p, &parts, &world.names(&target)) {
                        let class = class_of(&target, &held);
                        rows.insert(format!(
                            "[[sink]]\ncallee = {}\narg = {}\npath = {}\nclass = {}\n",
                            quoted(&name),
                            held.at,
                            quoted(&held.path.join(".")),
                            quoted(&class),
                        ));
                        classes.insert(class);
                    }
                }
            }
            file.calls += usize::from(rows.len() > before);
        }
        file.fields += rows.len();
        let class = |name: &String| {
            format!(
                "[[class]]\nname = {}\nbarrier_types = {BARRIERS}\n",
                quoted(name)
            )
        };
        let blocks: Vec<String> = classes.iter().map(class).chain(rows).collect();
        file.add(blocks);
    }

    /// Adds the rows "part of the request -> part of the answer" for the calls of the service.
    pub fn answers(&self, service: &str, p: &Methods, world: &World<'_>, file: &mut RuleFile) {
        let mut blocks = BTreeSet::new();
        for (call, name) in calls(p) {
            let requests = Joins::by_contract(call, &call.requests);
            let mut rows: BTreeMap<(String, String, &str), (bool, BTreeSet<String>)> =
                BTreeMap::new();
            let mut is_known = false;
            for (contract, responses) in Joins::by_contract(call, &call.responses) {
                let parts = requests.get(contract).map_or(&[][..], Vec::as_slice);
                for target in self.targets(service, contract, &call.host) {
                    for server in &target.servers {
                        let Some((served, table)) = world.table(server, &target.contract) else {
                            continue;
                        };
                        is_known = true;
                        for answer in table {
                            let found = way_back(p, parts, &responses, served, answer);
                            let guessed = !target.open.is_empty()
                                || answer.guesses.iter().any(|g| is_guess(g));
                            for row in found {
                                rows.entry(row)
                                    .and_modify(|(g, types)| {
                                        *g = *g && guessed;
                                        types.retain(|t| answer.types.contains(t));
                                    })
                                    .or_insert_with(|| (guessed, answer.types.clone()));
                            }
                        }
                    }
                }
            }
            if !is_known {
                continue;
            }
            let callee = quoted(&name);
            if rows.is_empty() {
                blocks.insert(format!("[[neutral]]\ncallee = {callee}\n"));
            }
            file.calls += 1;
            file.fields += rows.len();
            for ((from, to, flow), (guessed, types)) in rows {
                blocks.insert(summary_row(&callee, &from, &to, flow, guessed, &types));
            }
        }
        file.add(blocks.into_iter().collect());
    }
}

/// The calls with a contract that is a text, and their names in a rule file.
fn calls(p: &Methods) -> impl Iterator<Item = (&Call, String)> {
    p.clients.iter().filter_map(|call| {
        let contract = call.name.as_deref()?;
        contract::kind(contract)?;
        let contract = flow::contract::with_host(contract, &call.host);
        let name = flow::contract::call_name(&call.callee, &contract);
        Some((call, name))
    })
}

/// The class of a sink at a request: see `wires::called`.
fn class_of(target: &Target, held: &Held) -> String {
    let mut open: Vec<String> = target.open.iter().map(|o| o.word().to_string()).collect();
    open.extend(
        target
            .only
            .as_ref()
            .map(|service| format!("{ONLY}{service}")),
    );
    let mut class = format!(
        "rpc|{}|{}|{}",
        target.contract, held.wire.path, held.wire.shown
    );
    if !open.is_empty() {
        class.push('|');
        class.push_str(&open.join(" "));
    }
    class
}

/// The parts of a request, and the values in them whose names only the server knows.
fn with_names(p: &Methods, parts: &[Part], names: &BTreeSet<String>) -> Vec<Held> {
    let mut out = known(p, parts);
    for name in names {
        for (mut held, exact) in places(p, parts, name, &BTreeSet::new()) {
            if exact && out.iter().all(|h| (h.at, &h.path) != (held.at, &held.path)) {
                held.wire.shown = name.clone();
                held.wire.path = name.clone();
                out.push(held);
            }
        }
    }
    out
}

/// What the joins need of the other services.
pub struct World<'w> {
    pub methods: HashMap<&'w str, &'w Methods>,
    pub answers: &'w HashMap<String, Answers>,
}

impl<'w> World<'w> {
    fn entries(&self, server: &str, contract: &'w str) -> impl Iterator<Item = &'w Entry> {
        let methods = self.methods.get(server).copied();
        let entries = methods.into_iter().flat_map(|m| &m.entries);
        entries.filter(move |e| e.contract == contract)
    }

    /// The names on the wire that the servers of the contract say.
    fn names(&self, target: &Target) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        for server in &target.servers {
            let Some(methods) = self.methods.get(server.as_str()) else {
                continue;
            };
            for entry in methods
                .entries
                .iter()
                .filter(|e| e.contract == target.contract)
            {
                let held = known(methods, &entry.requests).into_iter();
                out.extend(held.map(|h| h.wire.path).filter(|path| path != WHOLE));
            }
        }
        out
    }

    /// The methods of a server, and what comes back from its handlers of the contract. `None`: no scan says it.
    fn table(&self, server: &str, contract: &str) -> Option<(&'w Methods, &'w Vec<Answer>)> {
        let rows = self.answers.get(server)?.get(contract)?;
        Some((self.methods.get(server)?, rows))
    }
}

/// The rows (from, to, flow) at the client for one row of the answer table of a server.
fn way_back(
    p: &Methods,
    requests: &[Part],
    responses: &[Part],
    served: &Methods,
    answer: &Answer,
) -> Vec<(String, String, &'static str)> {
    // an error of a handler has no place in the answer that both sides know
    if answer.result != Some(0) {
        return Vec::new();
    }
    let of_handler = |e: &&Entry| e.contract == answer.contract && e.func == answer.function;
    let Some(entry) = served.entries.iter().find(of_handler) else {
        return Vec::new();
    };
    let steps = |path: &Option<String>| steps_of(path.as_deref().unwrap_or(""));
    let inputs = wires(served, &entry.requests, answer.param, &steps(&answer.input));
    // the table has the path of the answer from its part on
    let sent = Part {
        at: 0,
        path: Vec::new(),
        ..entry.answer.clone().unwrap_or_else(|| Part {
            place: match entry.kind.as_str() {
                "graphql" => "data".into(),
                _ => "body".into(),
            },
            ..Part::default()
        })
    };
    let out = steps(&answer.out);
    let all = lists_on(served, &sent, &out);
    // `send(...args)`: the list at the top can also be the one of the arguments of the call that answers
    let top = sent.wire(&[]).path;
    let below: BTreeSet<String> = all.iter().filter(|path| **path != top).cloned().collect();
    let lists = match below == all {
        true => vec![all],
        false => vec![below, all],
    };
    let outputs = wires(served, &[sent], 0, &out);
    let mut rows = Vec::new();
    for from in inputs
        .iter()
        .flat_map(|wire| places(p, requests, &wire.path, &BTreeSet::new()))
    {
        for to in outputs.iter().flat_map(|wire| {
            let of = |lists| places(p, responses, &wire.path, lists);
            lists.iter().flat_map(of).collect::<Vec<_>>()
        }) {
            let exact = answer.keeps && from.1 && to.1;
            let row = (
                place_text("Arg", &from.0),
                place_text("Return", &to.0),
                if exact { "value" } else { "taint" },
            );
            if !rows.contains(&row) {
                rows.push(row);
            }
        }
    }
    rows
}

/// `Arg(1).<object#body>`
fn place_text(slot: &str, held: &Held) -> String {
    let steps = held.path.iter().map(|step| format!(".{step}"));
    format!("{slot}({}){}", held.at, steps.collect::<String>())
}
