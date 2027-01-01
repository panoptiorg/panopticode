//! One service in, its routes out.
//!
//! The frontend turns the code into facts, and the engine turns the facts into routes. The new result comes into its
//! place only when all of it is there: a scan that fails or is stopped keeps the older result.

use super::ask::count;
use super::language::{self, Language, Run};
use super::print::FailOn;
use super::results::{self, with_package, ScanNote};
use super::rules::{self, Links, RuleFile};
use super::services::Code;
use super::tool::{self, file_digest, Exit, TempFolder, Use};
use super::version::{self, Version};
use super::{
    links, methods, print, services, ScanArgs, ScanOptions, LINKS, NO_RESULT, WRONG_ARGUMENTS,
};
use crate::output::Format;
use anyhow::{anyhow, bail, Context, Result};
use regex::Regex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{self, BufReader, Write};
use std::os::fd::AsRawFd;
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// Limits for the last level. All other settings are the defaults of the engine.
const SMALL: &str = "paths_per_node=16,paths_per_pair=64,rows_per_function=4096";

/// A quarter of the work that a group of functions which call each other gets by default. Most groups need less than
/// this. A group that settles late has long lists of sinks, and then the routes of all callers cost too much.
const LESS_WORK: &str = "work_per_group=10000000";

/// How much the engine follows. Each level is cheaper than the one before.
struct Level {
    /// For the option `--level`. Two tries can have the same number.
    number: u8,
    name: &'static str,
    /// None: the limits that the engine has by itself
    limits: Option<&'static str>,
    requests_only: bool,
    /// Calls to services that are not scanned are ends of routes
    outside: bool,
    /// What the result does not have
    missing: &'static str,
}

const LEVELS: [Level; 5] = [
    Level {
        number: 1,
        name: "all values",
        limits: None,
        requests_only: false,
        outside: true,
        missing: "",
    },
    Level {
        number: 1,
        name: "all values, less work",
        limits: Some(LESS_WORK),
        requests_only: false,
        outside: true,
        missing: "some of the strong routes through functions that call each other",
    },
    Level {
        number: 2,
        name: "requests",
        limits: None,
        requests_only: true,
        outside: true,
        missing: "routes that do not start at the data of a request",
    },
    Level {
        number: 3,
        name: "requests, only calls to scanned services",
        limits: None,
        requests_only: true,
        outside: false,
        missing: "routes that do not start at the data of a request, and routes to services that are not scanned",
    },
    Level {
        number: 4,
        name: "requests, small limits",
        limits: Some(SMALL),
        requests_only: true,
        outside: false,
        missing: "routes that do not start at the data of a request, routes to services that are not scanned, and some of the longest routes",
    },
];

/// The levels from this number on. With free arguments a group of functions has a smaller limit for its work already, so
/// less work is the same try again.
fn levels_from(number: u8, language: Language) -> Vec<&'static Level> {
    let is_new = |l: &&Level| l.limits != Some(LESS_WORK) || language == Language::Go;
    let all = LEVELS.iter().filter(|l| l.number >= number);
    all.filter(is_new).collect()
}

/// Exit code of the engine: it stopped at its memory limit.
const ENGINE_MEMORY: i32 = 3;
/// Exit code of the engine: a rule or an option is wrong.
const ENGINE_INPUT: i32 = 2;

pub const ROUTES: &str = "routes.json.gz";
pub const ANSWERS: &str = "answers.json.gz";
const METHODS: &str = "methods.json";
const NOTE: &str = "scan.json";
pub const FAILED: &str = "failed.json";
/// In a note: the digest of the links that the scan used
const USED_LINKS: &str = "links";
/// In a note: the command that installs the packages of the project. It is there when the scan did not find them
const MISSING_PACKAGES: &str = "missing_packages";
/// The key of `scan.json` with the folder of the repository at the time of the scan.
pub const ROOT: &str = "root";

/// Memory and time that one run of a tool can use.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Limits {
    memory_mb: u64,
    minutes: f64,
}

impl Limits {
    /// What each of `jobs` services can use at first on a machine with this memory. A service that needs more waits for
    /// its turn, and then it can use all. None when there is enough for all of them.
    fn side_by_side(self, jobs: usize, machine_mb: u64) -> Option<Limits> {
        // a quarter is for the frontends, `go` and the system
        let share = machine_mb / 4 * 3 / jobs as u64;
        if jobs == 1 || (1..=share).contains(&self.memory_mb) {
            return None;
        }
        Some(Limits {
            memory_mb: share,
            minutes: self.minutes.min(10.0),
        })
    }

    /// How many services can use all of the limits at the same time. The other half of the memory is for the services
    /// beside them.
    fn places(self, machine_mb: u64) -> usize {
        let count = (machine_mb / 2).checked_div(self.memory_mb);
        count.unwrap_or(1).max(1) as usize
    }
}

/// One frontend can need many GB, but only for a short time.
const MOST_FRONTENDS: usize = 4;

/// Lets only some threads go on at the same time.
struct Places {
    free: Mutex<usize>,
    changed: Condvar,
}

struct Place<'a>(&'a Places);

impl Places {
    fn new(count: usize) -> Places {
        Places {
            free: Mutex::new(count),
            changed: Condvar::new(),
        }
    }

    fn take(&self) -> Place<'_> {
        let free = self.free.lock().unwrap_or_else(|e| e.into_inner());
        let mut free = self
            .changed
            .wait_while(free, |n| *n == 0)
            .unwrap_or_else(|e| e.into_inner());
        *free -= 1;
        Place(self)
    }
}

impl Drop for Place<'_> {
    fn drop(&mut self) {
        *self.0.free.lock().unwrap_or_else(|e| e.into_inner()) += 1;
        self.0.changed.notify_one();
    }
}

/// How the scan of one service ended.
#[derive(Clone, Debug)]
pub struct Outcome {
    pub service: String,
    pub end: End,
}

#[derive(Clone, Debug)]
pub enum End {
    /// All inputs are those of the last scan: its result stays
    Unchanged(ScanNote),
    Done(ScanNote),
    /// There is no new result. The text says why
    Failed(String),
}

impl Outcome {
    /// The note of the result, when there is one for this version of the code.
    pub fn note(&self) -> Option<&ScanNote> {
        match &self.end {
            End::Unchanged(note) | End::Done(note) => Some(note),
            End::Failed(_) => None,
        }
    }
}

/// One line about a finished service. `routes` has the number of its routes and of the strong ones.
pub fn describe(outcome: &Outcome, routes: (usize, usize)) -> String {
    let (note, how) = match &outcome.end {
        End::Failed(reason) => return format!("{}: no result: {reason}", outcome.service),
        End::Unchanged(note) => (note, "unchanged".to_string()),
        End::Done(note) => (note, format!("{} s", seconds(note))),
    };
    let level = LEVELS
        .iter()
        .find(|l| l.name == note.level)
        .map_or(0, |l| l.number);
    format!(
        "{}: {}, {} strong, level {level} ({}), {how}",
        outcome.service,
        count(routes.0, "route", "routes"),
        routes.1,
        note.level
    )
}

/// The time that the tools needed for a result.
pub fn seconds(note: &ScanNote) -> u64 {
    let frontend = field::<Taken>(note, "frontend").map_or(0, |u| u.seconds);
    frontend + engine_runs(note).iter().map(|r| r.seconds).sum::<u64>()
}

#[derive(Deserialize)]
struct Taken {
    seconds: u64,
}

/// One run of the engine, as `scan.json` has it.
#[derive(Clone, Debug, Serialize, Deserialize)]
struct EngineRun {
    level: String,
    exit_code: i32,
    seconds: u64,
    memory_mb: u64,
    /// The run had only the limits for services that run side by side
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    side_by_side: bool,
}

impl EngineRun {
    fn over_a_limit(&self) -> bool {
        self.exit_code == ENGINE_MEMORY || self.exit_code == Exit::TimeOver.number()
    }
}

/// The key of `scan.json` for the ways through shared variables that a limit left out: those with the most guesses.
const WAYS_LEFT_OUT: &str = "ways_left_out";

/// One of the other keys of `scan.json`.
pub fn field<T: serde::de::DeserializeOwned>(note: &ScanNote, name: &str) -> Option<T> {
    T::deserialize(note.more.get(name)?).ok()
}

fn engine_runs(note: &ScanNote) -> Vec<EngineRun> {
    field(note, "engine").unwrap_or_default()
}

/// What the engine says about its run; only the parts that a scan needs.
#[derive(Deserialize)]
struct Stats {
    findings: u64,
    /// Findings without a guess
    tier1: u64,
    #[serde(default)]
    functions_defaulted_by_memory: Vec<String>,
    #[serde(default)]
    events: BTreeMap<String, u64>,
    /// Functions that the engine could not solve with any limits
    #[serde(skip)]
    given_up: Vec<String>,
}

/// What a scan needs for the code of one language.
struct Tools {
    frontend: PathBuf,
    rules: Vec<RuleFile>,
    /// The rows of the rules that are for the frontend
    rows: String,
    /// Hash of the two programs
    programs: String,
}

/// Everything that is the same for all services of one command.
pub struct Scanner<'a> {
    how: &'a ScanOptions,
    results: PathBuf,
    /// The folder that `links` writes
    links: PathBuf,
    /// The results of all services, when the links are made for exactly this version of the code
    others: Option<PathBuf>,
    engine: PathBuf,
    leave_out: Option<Regex>,
    tools: BTreeMap<Language, Tools>,
    frontends: Places,
    limits: Limits,
    /// The limits of a service beside others; None when each service can use all
    side_by_side: Option<Limits>,
    /// For the services that need more
    large: Places,
}

impl<'a> Scanner<'a> {
    /// Checks everything that can be wrong before the first service starts. `languages`: those of the services.
    pub fn new(
        results: &Path,
        how: &'a ScanOptions,
        languages: impl IntoIterator<Item = Language>,
        jobs: usize,
    ) -> Result<Scanner<'a>> {
        if !(how.minutes > 0.0 && how.minutes < 1e6) {
            bail!("--minutes: give a number over 0");
        }
        if how.memory_mb == 0 {
            bail!("--memory-mb: give a number over 0");
        }
        if how.threads == 0 {
            bail!("--threads: give 1 or more");
        }
        let leave_out = how.leave_out.as_deref().map(Regex::new).transpose();
        let leave_out = leave_out.context("--leave-out is no regular expression")?;
        let engine = std::env::current_exe().context("cannot find the own program file")?;
        let engine_digest = file_digest(&engine)?;
        let languages: BTreeSet<Language> = languages.into_iter().collect();
        let tools = languages.into_iter().map(|language| {
            let frontend = language.frontend(how)?;
            let rules = rules::general(language, &how.rules)?;
            rules::check(&rules)?;
            let tools = Tools {
                frontend: frontend.program,
                rows: rules::for_frontend(language, &rules)?,
                rules,
                programs: digest([&frontend.version, &engine_digest]),
            };
            Ok((language, tools))
        });
        let tools = tools.collect::<Result<_>>()?;
        let results = std::path::absolute(results).context("--results")?;
        make_writable(&results)?;
        let limits = Limits {
            memory_mb: how.memory_mb,
            minutes: how.minutes,
        };
        let machine_mb = tool::memory_of_machine_mb();
        Ok(Scanner {
            links: results.join(LINKS),
            others: None,
            how,
            results,
            engine,
            leave_out,
            tools,
            frontends: Places::new(MOST_FRONTENDS),
            limits,
            side_by_side: limits.side_by_side(jobs, machine_mb),
            large: Places::new(limits.places(machine_mb)),
        })
    }

    /// Joins the scanned code with the services in the folder `others`, and not with the links in the results folder.
    /// Those are made for the version that was scanned last, and another version can call other services.
    pub fn joined_with(mut self, others: &Path) -> Result<Scanner<'a>> {
        self.others =
            Some(std::path::absolute(others).context("the folder with the other services")?);
        Ok(self)
    }

    /// Scans a service and writes its result to `<results>/<name>`.
    pub fn one(&self, service: &Code) -> Result<Outcome> {
        // the results of all services can be in the repository too: they are no change of the code
        let results = self.others.as_ref().unwrap_or(&self.results);
        self.scan(service, |folder, temp| {
            version::read(folder, results, service.language, temp)
        })
    }

    /// The same for the files of a commit in the folder `root`, which is no repository. `here` is the version of the
    /// service in its repository.
    pub fn one_commit(
        &self,
        root: &Path,
        commit: &str,
        here: &Version,
        service: &Code,
    ) -> Result<Outcome> {
        let root = &root.canonicalize().context("the files of the commit")?;
        let service = Code {
            folder: root.join(&here.subfolder),
            name: service.name.clone(),
            language: service.language,
        };
        self.scan(&service, |_, _| Ok(here.of_commit(commit, root)))
    }

    fn scan(
        &self,
        service: &Code,
        version: impl FnOnce(&Path, &TempFolder) -> Result<Version>,
    ) -> Result<Outcome> {
        let (name, language) = (service.name.as_str(), service.language);
        let (folder, _) = &language::service_folder(&service.folder, Some(language))?;
        let out = self.results.join(name);
        make_own(&out)?;
        let _alone = lock(&out)?;
        let temp = TempFolder::new()?;
        let mut version = version(folder, &temp)?;
        let settings = language.settings(folder, &version.root, self.time(), &temp)?;
        // the same commit can come with other code from outside, and nobody would see it
        version.exact =
            version.exact && !language.uses_other_code(folder, &version.root, &settings);
        let mut old = read_note(&out);
        if let Some(note) = &old {
            match is_same_service(note, name, &version, &out) {
                Err(_) if self.is_for_comparison() => old = None,
                done => done?,
            }
        }
        let mut work = Work {
            scanner: self,
            tools: &self.tools[&language],
            language,
            folder,
            name,
            links: Links::default(),
            old,
            note: ScanNote {
                service: name.to_string(),
                project: version.project.clone(),
                commit: version.commit.clone(),
                changed: version.changed,
                language,
                folder: version.subfolder.clone(),
                ..ScanNote::default()
            },
            out,
            version,
            settings,
            temp,
        };
        work.links = work.known_links()?;
        if work.version.exact {
            work.note.key = work.key()?;
        }
        let end = match work.unchanged() {
            Some(note) => End::Unchanged(note),
            None => work.scan()?,
        };
        Ok(Outcome {
            service: name.to_string(),
            end,
        })
    }

    /// `diff` keeps the results of the versions apart, and only to make the next comparison faster. There, a result can
    /// take the place of any other one.
    fn is_for_comparison(&self) -> bool {
        self.others
            .as_ref()
            .is_some_and(|others| *others != self.results)
    }

    /// The time limit of each tool.
    fn time(&self) -> Duration {
        Duration::from_secs_f64(self.how.minutes * 60.0)
    }

    /// Has the machine enough memory for so many scans at the same time, each with all of its limits?
    pub fn has_memory_for(&self, scans: usize) -> bool {
        let machine_mb = tool::memory_of_machine_mb();
        self.limits.side_by_side(scans, machine_mb).is_none()
    }

    /// All classes that the rules name, for all languages of the services.
    pub fn classes(&self) -> BTreeSet<String> {
        self.tools.values().flat_map(Tools::classes).collect()
    }
}

impl Tools {
    fn classes(&self) -> BTreeSet<String> {
        print::rule_classes(self.rules.iter().map(|f| f.text.as_str()))
    }
}

/// One scan of one service.
struct Work<'a> {
    scanner: &'a Scanner<'a>,
    tools: &'a Tools,
    language: Language,
    folder: &'a Path,
    name: &'a str,
    out: PathBuf,
    links: Links,
    old: Option<ScanNote>,
    note: ScanNote,
    version: Version,
    /// What is outside of the repository and can change the result
    settings: String,
    temp: TempFolder,
}

/// Why there is no result.
enum Stop {
    /// The code or a limit is the reason: the other services go on
    NoResult(String),
    Error(anyhow::Error),
}

impl<E: Into<anyhow::Error>> From<E> for Stop {
    fn from(e: E) -> Stop {
        Stop::Error(e.into())
    }
}

impl Work<'_> {
    /// The links before the code is read.
    fn known_links(&self) -> Result<Links> {
        let Some(others) = &self.scanner.others else {
            return Links::read(&self.scanner.links, self.name);
        };
        // the links depend on the calls in the code, and the same code has the same calls
        let same = |n: &ScanNote| n.commit == self.version.commit;
        let methods = self.out.join(METHODS);
        if !self.old.as_ref().is_some_and(same) || !methods.is_file() {
            return Ok(Links::default());
        }
        self.links_to(others, &methods)
    }

    /// The links of code with the methods in this file to the services in the folder `others`.
    ///
    /// The results of many services need a lot of memory, and a program keeps the memory that it had once. So another
    /// program makes the links, and the engine that runs next can have this memory.
    fn links_to(&self, others: &Path, methods: &Path) -> Result<Links> {
        let folder = self.temp.path().join("links");
        let mut join = tool::command(&self.scanner.engine, ["links"]);
        join.arg("--results").arg(others);
        join.arg(format!("--service={}", self.name));
        join.arg("--methods").arg(methods);
        join.arg("--into").arg(&folder);
        let done = tool::output(&mut join, &self.temp, None)?;
        if !done.ok() {
            let why = done.errors.trim();
            if why.is_empty() {
                bail!("the program that joins the services {}", done.exit);
            }
            bail!("{}", why.strip_prefix("Error: ").unwrap_or(why));
        }
        Links::read(&folder, self.name)
    }

    /// Stands for everything that can change the result.
    fn key(&self) -> Result<String> {
        let how = self.scanner.how;
        let links = self.links.scanned.iter().chain(&self.links.outside);
        let texts = |files: &mut dyn Iterator<Item = &RuleFile>| {
            files.map(|f| digest([&f.text])).collect::<Vec<_>>()
        };
        let inputs = serde_json::json!([
            self.version.commit,
            self.version.ignored,
            self.version.subfolder,
            self.name,
            self.tools.programs,
            texts(&mut self.tools.rules.iter()),
            texts(&mut links.into_iter()),
            how.level,
            how.leave_out,
            self.settings,
        ]);
        Ok(digest([serde_json::to_string(&inputs)?]))
    }

    /// Stands for the programs and the limits. With the same ones, a level that was too large is too large again.
    fn tools(&self) -> String {
        let how = self.scanner.how;
        digest([
            self.tools.programs.clone(),
            format!("{} {} {}", how.memory_mb, how.minutes, how.threads),
        ])
    }

    fn unchanged(&self) -> Option<ScanNote> {
        let old = self.old.as_ref()?;
        let how = self.scanner.how;
        let same = !self.note.key.is_empty() && old.key == self.note.key;
        let complete = [ROUTES, ANSWERS, METHODS]
            .iter()
            .all(|f| self.out.join(f).is_file());
        // a cheaper level gave the result: other limits can give a better one
        let first = levels_from(how.level, self.language)[0].name;
        let best = first == old.level || self.old_tools() == self.tools();
        let kept = !how.keep || self.out.join("facts").is_dir();
        (same && complete && best && kept && !how.force).then(|| old.clone())
    }

    fn old_tools(&self) -> String {
        self.old
            .as_ref()
            .and_then(|n| field(n, "tools"))
            .unwrap_or_default()
    }

    fn scan(&mut self) -> Result<End> {
        let log = self.out.join("log");
        if log.exists() {
            fs::remove_dir_all(&log).with_context(|| format!("cannot remove {}", log.display()))?;
        }
        fs::create_dir_all(&log).with_context(|| format!("cannot create {}", log.display()))?;
        // the new files wait here, on the same disk as the result, until all of them are complete
        let new = TempFolder::at(&self.out.join(".new"))?;
        let how = self.scanner.how;
        // file names in the result start at the folder of the service, and not at the root of the repository. A file of the
        // repository that is outside of this folder has its full path on this machine: a reader needs the root for it
        if !self.version.root.as_os_str().is_empty() {
            self.put(ROOT, self.version.root.clone());
        }
        self.put(print::CLASSES, self.tools.classes());
        self.put("tools", self.tools());
        self.put(
            "limits",
            serde_json::json!({"memory_mb": how.memory_mb, "minutes": how.minutes}),
        );
        let missing = self
            .language
            .missing_packages(self.folder, &self.version.root);
        if let Some(command) = missing {
            self.put(MISSING_PACKAGES, command);
        }
        let result = self.make(new.path());
        if how.keep {
            for folder in ["facts", "rules"] {
                replace_folder(&new.path().join(folder), &self.out.join(folder))?;
            }
        }
        match result {
            Ok(()) => {
                write_json(&new.path().join(NOTE), &self.note)?;
                self.publish(new.path())?;
                if self.scanner.others.as_ref() == Some(&self.scanner.results) {
                    // `links` finds them up to date
                    links::keep(
                        &self.temp.path().join("links"),
                        &self.scanner.links,
                        self.name,
                    )?;
                }
                Ok(End::Done(self.note.clone()))
            }
            Err(Stop::Error(e)) => Err(e),
            Err(Stop::NoResult(reason)) => {
                self.put("reason", &reason);
                let file = new.path().join(FAILED);
                write_json(&file, &self.note)?;
                rename(&file, &self.out.join(FAILED))?;
                let older = match self.old {
                    // the last part of the reason can be the output of a tool
                    Some(_) if reason.contains('\n') => "\nThe older result stays",
                    Some(_) => ". The older result stays",
                    None => "",
                };
                Ok(End::Failed(format!("{reason}{older}")))
            }
        }
    }

    fn put(&mut self, name: &str, value: impl Serialize) {
        let value = serde_json::to_value(value).expect("a note has only plain values");
        self.note.more.insert(name.to_string(), value);
    }

    /// Runs the tools. All files of the result except the note are then in `new`.
    fn make(&mut self, new: &Path) -> Result<(), Stop> {
        let kept = if self.scanner.how.keep {
            new
        } else {
            self.temp.path()
        }
        .to_path_buf();
        let facts = kept.join("facts");
        self.run_frontend(&facts)?;
        let found =
            methods::read(self.name, &facts).context("cannot read the facts of the frontend")?;
        let file = new.join(METHODS);
        write_json(&file, &found)?;
        if let Some(others) = &self.scanner.others {
            self.links = self.links_to(others, &file)?;
            if !self.note.key.is_empty() {
                self.note.key = self.key()?;
            }
        }
        self.run_levels(&facts, &kept.join("rules"))?;
        for (from, to) in [("routes.json", ROUTES), ("answers.jsonl", ANSWERS)] {
            pack(&self.temp.path().join(from), &new.join(to))?;
        }
        self.put(USED_LINKS, self.links.digest());
        Ok(())
    }

    fn run_frontend(&mut self, facts: &Path) -> Result<(), Stop> {
        let scanner = self.scanner;
        let run = Run {
            program: &self.tools.frontend,
            folder: self.folder,
            facts,
            leave_out: scanner.leave_out.as_ref(),
            rows: &self.tools.rows,
            memory_mb: scanner.how.memory_mb,
            limit: scanner.time(),
            temp: &self.temp,
        };
        let prepared = self.language.command(&run);
        let mut prepared = prepared.map_err(|e| Stop::NoResult(format!("{e:#}")))?;
        let command = prepared
            .command
            .current_dir(self.folder)
            .env("TMPDIR", self.temp.path());
        let log = self.out.join("log/frontend.txt");
        let place = scanner.frontends.take();
        let used = tool::run(command, &log, Some(scanner.time()))?;
        drop(place);
        let warning = match used.exit {
            Exit::Code(code) => self.language.warning(code),
            _ => None,
        };
        if let Some(warning) = warning {
            self.put("warning", warning);
        } else if used.exit == Exit::TimeOver {
            return Err(Stop::NoResult(format!(
                "the frontend reached the time limit. Give more with --minutes. {}",
                last_lines(&log, 5)
            )));
        } else if used.exit != Exit::Code(0) {
            let end = last_lines(&log, 10);
            let wrong = self.language.is_wrong_program(&self.tools.frontend, &end);
            return Err(match wrong {
                Some(why) => Stop::Error(anyhow!(why)),
                None => Stop::NoResult(format!(
                    "the frontend {}. {}{end}",
                    used.exit,
                    self.language.advice(self.folder)
                )),
            });
        }
        let mut about = prepared.about;
        about.insert("seconds".to_string(), whole_seconds(&used).into());
        about.insert("memory_mb".to_string(), used.memory_mb.into());
        self.put("frontend", about);
        let said = fs::read(&log).unwrap_or_default();
        self.note.broken_files = self.language.broken_files(&String::from_utf8_lossy(&said));
        Ok(())
    }

    /// Tries the levels until one fits into time and memory.
    fn run_levels(&mut self, facts: &Path, rules: &Path) -> Result<(), Stop> {
        let too_large = self.levels_too_large();
        let mut levels = levels_from(self.scanner.how.level, self.language);
        if levels.iter().any(|l| !too_large.contains(l.name)) {
            levels.retain(|l| !too_large.contains(l.name));
        } else {
            levels.drain(..levels.len() - 1);
        }
        if !too_large.is_empty() {
            self.put("levels_too_large", &too_large);
        }
        let general = [self.tools.rules.as_slice(), &self.links.scanned].concat();
        let general = rules::write(&general, rules)?;
        let outside = rules::write(&self.links.outside, &rules.join("outside"))?;
        let mut runs: Vec<EngineRun> = Vec::new();
        let last = levels.len() - 1;
        let mut whole_machine = None;
        for (i, level) in levels.iter().enumerate() {
            if !level.outside && outside.is_empty() && i != 0 && i != last {
                continue; // the same as the level before
            }
            let files: Vec<&PathBuf> = general
                .iter()
                .chain(outside.iter().filter(|_| level.outside))
                .collect();
            if whole_machine.is_none() && !self.was_large() {
                if let Some(limits) = self.scanner.side_by_side {
                    let (run, stats) = self.run_engine(level, facts, &files, limits)?;
                    // the system ends a program with this signal when the memory of the machine is used up
                    let killed = run.exit_code == Exit::Signal(libc::SIGKILL).number();
                    let alone_it_can_fit = killed || run.over_a_limit();
                    runs.push(EngineRun {
                        side_by_side: true,
                        ..run
                    });
                    if let Some(stats) = stats {
                        self.finish(level, &runs, stats);
                        return Ok(());
                    }
                    if !alone_it_can_fit {
                        continue;
                    }
                }
            }
            if self.scanner.side_by_side.is_some() && whole_machine.is_none() {
                whole_machine = Some(self.scanner.large.take());
            }
            let (run, stats) = self.run_engine(level, facts, &files, self.scanner.limits)?;
            runs.push(run);
            if let Some(stats) = stats {
                self.finish(level, &runs, stats);
                return Ok(());
            }
        }
        self.put("engine", &runs);
        let end = runs
            .last()
            .map_or("did not run".to_string(), |r| match r.exit_code {
                ENGINE_MEMORY => "needed more than the memory limit".to_string(),
                code if code == Exit::TimeOver.number() => {
                    "needed more than the time limit".to_string()
                }
                code => format!("stopped with code {code}"),
            });
        Err(Stop::NoResult(format!(
            "the engine did not finish on any level; on the last one it {end}. Give more with --memory-mb or --minutes. The log is {}",
            self.engine_log().display()
        )))
    }

    fn engine_log(&self) -> PathBuf {
        self.out.join("log/engine.txt")
    }

    /// The levels that the last scan with these tools and limits could not finish.
    fn levels_too_large(&self) -> BTreeSet<String> {
        let Some(old) = self.old.as_ref() else {
            return BTreeSet::new();
        };
        if self.scanner.how.force || self.old_tools() != self.tools() {
            return BTreeSet::new();
        }
        let mut all: BTreeSet<String> = field(old, "levels_too_large").unwrap_or_default();
        let over = |r: &EngineRun| !r.side_by_side && r.over_a_limit();
        all.extend(engine_runs(old).into_iter().filter(over).map(|r| r.level));
        all
    }

    /// The last scan needed more than a service can have beside others.
    fn was_large(&self) -> bool {
        let (Some(old), Some(less)) = (self.old.as_ref(), self.scanner.side_by_side) else {
            return false;
        };
        engine_runs(old).last().is_some_and(|r| {
            !r.side_by_side
                && (r.memory_mb > less.memory_mb || r.seconds as f64 > less.minutes * 60.0)
        })
    }

    /// One run of the engine; no statistics when it did not finish.
    fn run_engine(
        &self,
        level: &Level,
        facts: &Path,
        rules: &[&PathBuf],
        limits: Limits,
    ) -> Result<(EngineRun, Option<Stats>), Stop> {
        let file = |name: &str| self.temp.path().join(name);
        let mut command = tool::command(&self.scanner.engine, ["flow", "run"]);
        if let Some(small) = level.limits {
            command.args(["--limits", small]);
        }
        if level.requests_only {
            command.args(["--sources", "requests"]);
        }
        command.arg("--flow-ir").arg(facts);
        for rule in rules {
            command.arg("--rules").arg(rule);
        }
        command.arg("--out").arg(file("routes.json"));
        command.arg("--stats").arg(file("stats.json"));
        command.arg("--answers").arg(file("answers.jsonl"));
        command.args(["--max-rss-mb", &limits.memory_mb.to_string()]);
        if self.scanner.how.threads > 1 {
            command.args(["--threads", &self.scanner.how.threads.to_string()]);
        }
        let log = self.engine_log();
        let log_start = fs::metadata(&log).map_or(0, |m| m.len());
        let time = Duration::from_secs_f64(limits.minutes * 60.0);
        let used = tool::run(&mut command, &log, Some(time))?;
        if used.exit == Exit::Code(ENGINE_INPUT) {
            return Err(Stop::Error(anyhow::anyhow!(
                "the engine does not accept its input. {}",
                last_lines(&log, 5)
            )));
        }
        let mut run = EngineRun {
            level: level.name.to_string(),
            exit_code: used.exit.number(),
            seconds: whole_seconds(&used),
            memory_mb: used.memory_mb,
            side_by_side: false,
        };
        if used.exit != Exit::Code(0) {
            return Ok((run, None));
        }
        let stats = File::open(file("stats.json")).context("the engine wrote no statistics")?;
        let mut stats: Stats = serde_json::from_reader(BufReader::new(stats))
            .context("cannot read the statistics of the engine")?;
        if !stats.functions_defaulted_by_memory.is_empty() {
            // The engine gave up functions one after the other at the memory limit, and found too little to notice it
            // at the end. This is no result: it would look like a service without routes.
            run.exit_code = ENGINE_MEMORY;
            return Ok((run, None));
        }
        stats.given_up = functions_given_up(&log, log_start);
        Ok((run, Some(stats)))
    }

    fn finish(&mut self, level: &Level, runs: &[EngineRun], stats: Stats) {
        self.put("engine", runs);
        self.note.level = level.name.to_string();
        self.note.routes = stats.findings;
        self.note.sure = stats.tier1;
        self.note.too_large = stats.given_up;
        let left_out = stats.events.get("global_fact_limit").copied();
        self.put(WAYS_LEFT_OUT, left_out.unwrap_or_default());
    }

    /// Puts the new files into their place, all of them or none.
    fn publish(&self, new: &Path) -> Result<()> {
        tool::undisturbed(|| {
            for file in [ROUTES, ANSWERS, METHODS, NOTE] {
                rename(&new.join(file), &self.out.join(file))?;
            }
            let _ = fs::remove_file(self.out.join(FAILED));
            Ok(())
        })
    }
}

/// What the result of the service `name` does not have because of the limits, in one sentence for each reason.
pub fn missing(name: &str, note: &ScanNote) -> Vec<String> {
    let mut all = Vec::new();
    let is_less = |l: &&Level| l.name == note.level && !l.missing.is_empty();
    if let Some(level) = LEVELS.iter().find(is_less) {
        all.push(format!(
            "{name} is too large for a full scan. This is the result of level {}, without {}.",
            level.number, level.missing
        ));
    }
    all.extend(broken_files(note));
    if field::<u64>(note, WAYS_LEFT_OUT).is_some_and(|n| n > 0) {
        all.push(format!(
            "Too many ways go through the shared variables of {name}. Routes with several guesses can be missing."
        ));
    }
    let shown: Vec<String> = note
        .too_large
        .iter()
        .take(3)
        .map(|f| with_package(f))
        .collect();
    let (functions, through) = match note.too_large.len() {
        0 => return all,
        1 => ("1 function is".to_string(), "it"),
        n => (format!("{n} functions are"), "them"),
    };
    all.push(format!(
        "{functions} too large for the limits, so routes through {through} can be missing: {}{}.",
        shown.join(", "),
        if note.too_large.len() > shown.len() {
            ", ..."
        } else {
            ""
        }
    ));
    all
}

fn broken_files(note: &ScanNote) -> Option<String> {
    let files = &note.broken_files;
    let (count, through) = match files.len() {
        0 => return None,
        1 => ("1 file has".to_string(), "it"),
        n => (format!("{n} files have"), "them"),
    };
    let more = if files.len() > 3 { ", ..." } else { "" };
    Some(format!(
        "{count} a syntax error, so routes through {through} can be missing: {}{more}.",
        files[..files.len().min(3)].join(", ")
    ))
}

/// The functions that the engine could not solve, from its log. One run starts at the byte `start`.
fn functions_given_up(log: &Path, start: u64) -> Vec<String> {
    let text = fs::read(log).unwrap_or_default();
    let run = text.get(start as usize..).unwrap_or_default();
    let names: BTreeSet<String> = String::from_utf8_lossy(run)
        .lines()
        .filter_map(|l| {
            l.strip_prefix("flow: function ")?
                .split_once(" is defaulted to its bodyless default")
        })
        .map(|(function, _)| function.to_string())
        .collect();
    names.into_iter().collect()
}

fn whole_seconds(used: &Use) -> u64 {
    used.time.as_secs_f64().round() as u64
}

/// The last lines of a log with the name of the file.
fn last_lines(log: &Path, most: usize) -> String {
    let text = String::from_utf8_lossy(&fs::read(log).unwrap_or_default()).into_owned();
    let lines: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return format!("The log {} is empty", log.display());
    }
    let last = lines[lines.len().saturating_sub(most)..].join("\n");
    format!("The last lines of {}:\n{last}", log.display())
}

/// The note of the last result.
fn read_note(out: &Path) -> Option<ScanNote> {
    serde_json::from_slice(&fs::read(out.join(NOTE)).ok()?).ok()
}

/// The digest of the links that the last scan of a service used, when that scan gave a result.
pub fn used_links(results: &Path, service: &str) -> Option<String> {
    let folder = results.join(service);
    if folder.join(FAILED).exists() {
        return None;
    }
    field(&read_note(&folder)?, USED_LINKS)
}

/// The note of the last result of a service, when it has one.
pub fn last_note(results: &Path, service: &str) -> Option<ScanNote> {
    read_note(&results.join(service))
}

fn write_json(file: &Path, value: &impl Serialize) -> Result<()> {
    let mut text = serde_json::to_vec_pretty(value).context("cannot write JSON")?;
    text.push(b'\n');
    fs::write(file, text).with_context(|| format!("cannot write {}", file.display()))
}

fn rename(from: &Path, to: &Path) -> Result<()> {
    fs::rename(from, to).with_context(|| format!("cannot write {}", to.display()))
}

/// `from` takes the place of `to`. No `from`: nothing changes.
fn replace_folder(from: &Path, to: &Path) -> Result<()> {
    if !from.exists() {
        return Ok(());
    }
    if to.exists() {
        fs::remove_dir_all(to).with_context(|| format!("cannot remove {}", to.display()))?;
    }
    rename(from, to)
}

/// Packs a file piece by piece: it can be larger than the memory.
fn pack(from: &Path, to: &Path) -> Result<()> {
    let work = || -> io::Result<()> {
        let mut input = File::open(from)?;
        let mut packed =
            flate2::write::GzEncoder::new(File::create(to)?, flate2::Compression::fast());
        io::copy(&mut input, &mut packed)?;
        packed.finish()?;
        Ok(())
    };
    work().with_context(|| format!("cannot pack {} into {}", from.display(), to.display()))
}

/// Makes the folder for the result of a service. A scan removes and replaces files there, so it must not be a folder
/// with other files: `--results .` and a service `api` beside a folder `api` with code.
fn make_own(out: &Path) -> Result<()> {
    tool::make_folder(out)?;
    let mut files =
        fs::read_dir(out).with_context(|| format!("cannot read the folder {}", out.display()))?;
    if files.next().is_some() && !is_result(out) {
        bail!(
            "{} has files that no scan wrote, and a scan would replace files there. Give another folder with \
             --results, or another name for the service with --name",
            out.display()
        );
    }
    Ok(())
}

/// Did a scan write this folder? A result has the note with the name of the service. A scan that was stopped at its start
/// left the lock, and only names that a scan uses.
fn is_result(out: &Path) -> bool {
    let read = |name: &str| fs::read(out.join(name)).ok();
    let note = read(NOTE).or_else(|| read(FAILED));
    let note = note.and_then(|text| serde_json::from_slice::<ScanNote>(&text).ok());
    if note.is_some_and(|n| !n.service.is_empty()) {
        return true;
    }
    let own = [
        LOCK, ".new", "log", "facts", "rules", ROUTES, ANSWERS, METHODS,
    ];
    let names = fs::read_dir(out).into_iter().flatten().flatten();
    fs::symlink_metadata(out.join(LOCK)).is_ok_and(|m| m.is_file() && m.len() == 0)
        && names
            .map(|e| e.file_name())
            .all(|n| own.iter().any(|own| n == *own))
}

/// The names of the services must differ. Without this check, the result of one service takes the place of another one,
/// and nobody notices it.
fn is_same_service(old: &ScanNote, name: &str, version: &Version, out: &Path) -> Result<()> {
    let same_project = version::same_project(&old.project, &version.project);
    // the origin of the repository can change
    let root = field::<PathBuf>(old, ROOT).unwrap_or_default();
    let same_root = !root.as_os_str().is_empty() && root == version.root;
    // the same folder can be in another repository now, or in none. Outside of a repository, the project is its path
    let place = |project: &str, root: &Path, folder: &str| {
        if root.as_os_str().is_empty() {
            PathBuf::from(project)
        } else {
            root.join(folder)
        }
    };
    let same_place = place(&old.project, &root, &old.folder)
        == place(&version.project, &version.root, &version.subfolder);
    // without an origin, the project is the path of the folder, and the folder can have moved
    let path = Path::new(&old.project);
    let moved = path.is_absolute() && !path.exists();
    // a service can move inside of its repository
    let has_moved = |folder: &str| !old.language.is_in(&version.root.join(folder));
    let same_folder = old.folder == version.subfolder || has_moved(&old.folder);
    let same = same_place || moved || same_folder && (same_project || same_root);
    if old.service == name && same {
        return Ok(());
    }
    bail!(
        "{} already has the result of another service: `{}` from {} {}. Give this service another name with --name, or \
         another folder with --results. When it replaces the other one, remove that folder first",
        out.display(),
        old.service,
        old.project,
        old.folder
    )
}

const LOCK: &str = ".lock";

/// Only one scan at a time can write the result of a service. The lock ends with the program, also after a crash.
fn lock(out: &Path) -> Result<File> {
    let path = out.join(LOCK);
    // the folder can come with a repository from somebody else: a link there must not lead to another file
    let file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags(libc::O_NOFOLLOW)
        .open(&path)
        .with_context(|| format!("cannot write {}", path.display()))?;
    let lock = |how| unsafe { libc::flock(file.as_raw_fd(), how) } == 0;
    if !lock(libc::LOCK_EX | libc::LOCK_NB) {
        eprintln!(
            "panopticode: another scan writes to {} now. This one waits until it ends",
            out.display()
        );
        while !lock(libc::LOCK_EX) {
            let error = io::Error::last_os_error();
            if error.kind() != io::ErrorKind::Interrupted {
                return Err(error).with_context(|| format!("cannot lock {}", path.display()));
            }
        }
    }
    Ok(file)
}

/// Makes the results folder when it does not exist, and tries to write into it.
pub fn make_writable(results: &Path) -> Result<()> {
    let test = results.join(format!(".test-{}", std::process::id()));
    let new = !results.exists();
    let cannot = || {
        format!(
            "cannot write to the results folder {}. Choose another one with --results",
            results.display()
        )
    };
    tool::make_folder(results).with_context(cannot)?;
    tool::write_new(&test, b"")
        .and_then(|()| fs::remove_file(&test))
        .and_then(|()| match new {
            // the folder is often in a repository, and results are no code
            true => fs::write(results.join(".gitignore"), "*\n"),
            false => Ok(()),
        })
        .with_context(cannot)
}

pub fn digest<T: AsRef<[u8]>>(parts: impl IntoIterator<Item = T>) -> String {
    let mut all = Sha256::new();
    for part in parts {
        all.update((part.as_ref().len() as u64).to_le_bytes());
        all.update(part.as_ref());
    }
    hex::encode(all.finalize())
}

/// Says that the packages of a project are not installed, when the scan did not find them.
pub fn packages_warning(name: &str, note: &ScanNote) -> Option<String> {
    let command: String = field(note, MISSING_PACKAGES)?;
    Some(format!(
        "{name}: the packages of this project are not installed, so many routes are missing. Run `{command}` in its \
         folder and scan again"
    ))
}

/// The command `scan`.
pub fn run(a: &ScanArgs) -> Result<i32> {
    if a.jobs == 0 {
        bail!("--jobs: give 1 or more");
    }
    let services = services::name_all(&a.folders, a.name.as_deref(), a.how.language)?;
    let languages = services.iter().map(|s| s.language);
    let mut scanner = Scanner::new(&a.at.results, &a.how, languages, a.jobs)?;
    if services.len() == 1 || a.join_later {
        // its links are made while it is scanned; the links of many services are made for all together, round by round
        scanner = scanner.joined_with(&a.at.results)?;
    }
    if let Some(classes) = &a.print.fail_on {
        // a typo must show before the scan, and not after an hour
        if let Err(message) = FailOn::parse(classes, &scanner.classes()) {
            eprintln!("error: {message}");
            return Ok(WRONG_ARGUMENTS);
        }
    }
    let outcomes = services::scan(&scanner, &services, a)?;
    let (mut found, mut no_result) = (Vec::new(), Vec::new());
    for outcome in &outcomes {
        let note = match &outcome.end {
            End::Unchanged(note) | End::Done(note) => note,
            End::Failed(reason) => {
                no_result.push(print::Failed {
                    name: &outcome.service,
                    reason,
                });
                continue;
            }
        };
        if let Some(warning) = field::<String>(note, "warning") {
            eprintln!("{}: {warning}", outcome.service);
        }
        if let Some(warning) = packages_warning(&outcome.service, note) {
            eprintln!("{warning}");
        }
        if !matches!(a.print.format, Format::Text) {
            // the text has these sentences, but nobody reads the other formats
            for sentence in missing(&outcome.service, note) {
                eprintln!("{sentence}");
            }
        }
        found.push(results::Service::load(&a.at.results, &outcome.service)?);
    }
    let mut out = io::stdout().lock();
    let code = print::routes(&found, &no_result, &a.print, &mut out)?;
    let written = out.flush().map_err(anyhow::Error::from);
    if !print::is_cut(&written) {
        written.context("cannot write the routes")?;
    }
    // a service without a result weighs more than a route that --fail-on names: something is not known
    if !no_result.is_empty() {
        return Ok(NO_RESULT);
    }
    Ok(code)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_second_scan_waits_for_the_first_one() {
        use std::sync::atomic::{AtomicBool, Ordering};
        let temp = TempFolder::new().unwrap();
        let first = lock(temp.path()).unwrap();
        let first_is_done = AtomicBool::new(false);
        std::thread::scope(|threads| {
            threads.spawn(|| {
                let _second = lock(temp.path()).unwrap();
                assert!(first_is_done.load(Ordering::SeqCst));
            });
            std::thread::sleep(Duration::from_millis(100));
            first_is_done.store(true, Ordering::SeqCst);
            drop(first);
        });
    }

    #[test]
    fn less_work_comes_before_a_level_that_leaves_routes_out() {
        let names = |number, language| -> Vec<&str> {
            let levels = levels_from(number, language);
            levels.iter().map(|l| l.name).collect()
        };
        let go = names(1, Language::Go);
        assert_eq!(go[..3], ["all values", "all values, less work", "requests"]);
        assert_eq!(
            names(1, Language::TypeScript)[..2],
            ["all values", "requests"]
        );
        for language in [Language::Go, Language::TypeScript] {
            assert_eq!(names(2, language)[0], "requests");
            assert_eq!(names(4, language), ["requests, small limits"]);
        }
    }

    #[test]
    fn a_result_with_less_work_says_so() {
        let mut note = ScanNote::default();
        for (level, sentences) in [("all values", 0), ("all values, less work", 1)] {
            note.level = level.to_string();
            assert_eq!(missing("web", &note).len(), sentences, "{level}");
        }
    }

    #[test]
    fn a_result_without_all_ways_says_so() {
        let mut note = ScanNote::default();
        for (left_out, sentences) in [(0, 0), (7, 1)] {
            note.more.insert(WAYS_LEFT_OUT.to_string(), left_out.into());
            assert_eq!(missing("web", &note).len(), sentences);
        }
    }

    #[test]
    fn names_only_the_functions_of_the_last_run() {
        let temp = TempFolder::new().unwrap();
        let log = temp.path().join("engine.txt");
        let line = |name: &str| {
            format!("flow: function {name} is defaulted to its bodyless default with a guess\n")
        };
        let first = line("old.F");
        fs::write(
            &log,
            format!("{first}other text\n{}{}", line("b.F"), line("a.F")),
        )
        .unwrap();
        assert_eq!(functions_given_up(&log, first.len() as u64), ["a.F", "b.F"]);
    }

    #[test]
    fn services_side_by_side_share_the_memory_of_the_machine() {
        let all = Limits {
            memory_mb: 14_000,
            minutes: 30.0,
        };
        let share = |jobs, machine_mb| all.side_by_side(jobs, machine_mb);
        let less = |memory_mb, minutes| Some(Limits { memory_mb, minutes });
        assert_eq!(share(8, 64_000), less(6_000, 10.0));
        assert_eq!(share(4, 16_000), less(3_000, 10.0));
        assert_eq!(share(2, 64_000), None);
        assert_eq!(share(1, 8_000), None);
        assert_eq!(all.places(64_000), 2);
        assert_eq!(all.places(16_000), 1);

        let no_memory_limit = Limits {
            memory_mb: 0,
            minutes: 5.0,
        };
        let beside = no_memory_limit.side_by_side(4, 16_000);
        assert_eq!(beside, less(3_000, 5.0));
        assert_eq!(no_memory_limit.places(16_000), 1);
    }

    #[test]
    fn a_place_is_free_again_after_its_use() {
        let places = Places::new(1);
        let busy = Mutex::new((0, 0));
        std::thread::scope(|threads| {
            for _ in 0..4 {
                threads.spawn(|| {
                    let _place = places.take();
                    let mut b = busy.lock().unwrap();
                    b.0 += 1;
                    b.1 = b.1.max(b.0);
                    drop(b);
                    std::thread::sleep(Duration::from_millis(5));
                    busy.lock().unwrap().0 -= 1;
                });
            }
        });
        assert_eq!(*busy.lock().unwrap(), (0, 1));
    }
}
