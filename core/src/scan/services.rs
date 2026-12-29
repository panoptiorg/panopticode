//! Many services: scans them, joins them, and scans again what the join changed.

use super::language::{service_folder, Language};
use super::results::Service;
use super::service::{self, Outcome, Scanner};
use super::{links, ScanArgs};
use anyhow::{bail, Context, Result};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// A chain of services can need one round for each border. More rounds rarely change a route.
const MOST_ROUNDS: usize = 4;

/// A folder with code, the name of its service and its language.
pub struct Code {
    pub folder: PathBuf,
    pub name: String,
    pub language: Language,
}

/// Scans the services and joins them with each other and with the results that exist, until the links do not change any
/// more. With `--join-later`, each service is scanned once and joined with the results that are there. Gives the
/// outcomes in the order of the folders.
pub fn scan(scanner: &Scanner, services: &[Code], a: &ScanArgs) -> Result<Vec<Outcome>> {
    let results = &a.at.results;
    let mut ends = BTreeMap::new();
    let has_result = |s: &Code| service::last_note(results, &s.name).is_some();
    // the scan of one service makes its own links
    if services.len() > 1 && !a.join_later && services.iter().any(has_result) {
        // the links of the last results are a better start than none
        update_links(results)?;
    }
    let mut todo: Vec<&Code> = services.iter().collect();
    // the longest first: then no long one is left alone at the end
    todo.sort_by_key(|s| {
        std::cmp::Reverse(service::last_note(results, &s.name).map_or(0, |n| service::seconds(&n)))
    });
    let mut changed = BTreeSet::new();
    for number in 1..=MOST_ROUNDS {
        ends.extend(round(scanner, results, &todo, a.jobs));
        if a.join_later {
            break;
        }
        changed = update_links(results)?;
        // a service without a result would fail again
        todo = services
            .iter()
            .filter(|s| changed.contains(&s.name) && ends[&s.name].note().is_some())
            .collect();
        if todo.is_empty() {
            break;
        }
        let names: Vec<&str> = todo.iter().map(|s| s.name.as_str()).collect();
        if number == MOST_ROUNDS {
            eprintln!(
                "stopped after {MOST_ROUNDS} rounds: the links of {} still change. A route through many services can be missing",
                names.join(", ")
            );
        } else {
            eprintln!("round {}: new links for {}", number + 1, names.join(", "));
        }
    }
    let others: Vec<&str> = changed
        .iter()
        .filter(|c| services.iter().all(|s| s.name != **c))
        .map(String::as_str)
        .collect();
    if !others.is_empty() {
        eprintln!(
            "the links of these services changed too, scan them again: {}",
            others.join(", ")
        );
    }
    Ok(services
        .iter()
        .filter_map(|s| ends.remove(&s.name))
        .collect())
}

fn update_links(results: &Path) -> Result<BTreeSet<String>> {
    links::update(results).context("cannot join the services")
}

/// Scans the services, `jobs` at the same time, and prints one line for each.
fn round(
    scanner: &Scanner,
    results: &Path,
    services: &[&Code],
    jobs: usize,
) -> Vec<(String, Outcome)> {
    let next = Mutex::new(services.iter());
    let ends = Mutex::new(Vec::new());
    let work = || loop {
        let Some(service) = next.lock().unwrap_or_else(|e| e.into_inner()).next() else {
            return;
        };
        let outcome = scanner.one(service).unwrap_or_else(|e| Outcome {
            service: service.name.clone(),
            end: service::End::Failed(format!("{e:#}")),
        });
        let routes = match outcome.note() {
            Some(_) => count_routes(results, &service.name),
            None => (0, 0),
        };
        eprintln!("{}", service::describe(&outcome, routes));
        ends.lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((service.name.clone(), outcome));
    };
    std::thread::scope(|threads| {
        for _ in 0..jobs.min(services.len()) {
            threads.spawn(work);
        }
    });
    ends.into_inner().unwrap_or_else(|e| e.into_inner())
}

/// All routes and the strong ones, as a reader sees them: the findings of one method and one place are one route.
fn count_routes(results: &Path, service: &str) -> (usize, usize) {
    let Ok(service) = Service::load(results, service) else {
        return (0, 0);
    };
    let all = || service.routes.iter().chain(&service.others);
    (all().count(), all().filter(|r| r.level.strong()).count())
}

/// Gives each folder its name and its language. Finds all wrong folders before the first scan starts. `language`: what
/// the user wants for all of them.
pub fn name_all(
    folders: &[PathBuf],
    name: Option<&str>,
    language: Option<Language>,
) -> Result<Vec<Code>> {
    if name.is_some() && folders.len() > 1 {
        bail!("--name works only with one folder");
    }
    let mut services: Vec<Code> = Vec::new();
    for folder in folders {
        // the name as the user wrote it: a link to a folder can have the better name
        let written = std::path::absolute(folder).unwrap_or_else(|_| folder.clone());
        let (folder, language) = service_folder(folder, language)?;
        let own = || {
            let last = written.file_name().or(folder.file_name());
            last.map(|n| n.to_string_lossy().into_owned())
        };
        let name = name.map(str::to_string).or_else(own).unwrap_or_default();
        if name.is_empty() || name.starts_with('.') || name.contains(['/', '\\']) {
            bail!("{name:?} is no name for a service. Give a name with --name, without `/` and without `.` at the start");
        }
        // some file systems do not see a difference between upper and lower case
        let same = |s: &&Code| s.name.to_lowercase() == name.to_lowercase();
        if let Some(other) = services.iter().find(same) {
            bail!(
                "the folders {} and {} have the same name. Scan one of them alone with --name",
                other.folder.display(),
                folder.display()
            );
        }
        services.push(Code {
            folder,
            name,
            language,
        });
    }
    Ok(services)
}
